//! Off-thread compilation and bounded, single-pass stereo graph execution.
//!
//! Project routing lowers to this graph; the explicit runtime API remains supported.
//! Every reachable node executes once per nonempty render quantum. Structural
//! changes prepare a new Engine outside rendering; live playback can hand it
//! off at a block boundary without closing the device. All cycles are
//! rejected, including cycles containing Delay (feedback is not implemented).
use crate::{
    ClapInsert, Result,
    live::PluginSlot,
    notes::{KEYS, LiveKey, LiveKeys, NoteSchedule},
    plugins::Role,
};
use resonara_clap::{MAX_NOTE_EVENTS, NoteEvent, NoteEventKind, PluginOwner, RealtimePlugin};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u64);

#[derive(Clone, Debug)]
pub enum Processor {
    /// External effect prepared on the control thread. Unknown identities are dry placeholders.
    Clap {
        plugin: ClapInsert,
    },
    /// The clip mix before the track fader. Mute/solo gate this source, including sends.
    TrackSource {
        track: usize,
    },
    /// The track's notes played by its plug-in, before the track fader.
    /// Unknown identities are silent placeholders.
    Instrument {
        track: usize,
        plugin: ClapInsert,
    },
    /// Applies the referenced track's gain/pan and publishes its post-fader peak.
    TrackFader {
        track: usize,
    },
    /// Gates a post-insert pre-fader tap, including stored DSP tails.
    TrackGate {
        track: usize,
    },
    /// Sums inputs and gates a bus source/tap using its live mute control.
    BusGate {
        bus: usize,
    },
    /// Applies the referenced bus gain/pan and publishes its post-fader peak.
    BusFader {
        bus: usize,
    },
    /// Sums all incoming routes. Aux returns and the master can both use this.
    Bus,
    Gain {
        gain: f32,
    },
    /// Applies a send level sampled from Controls once per render quantum.
    SendGain {
        send: usize,
    },
    /// Feed-forward sample delay. This does not permit a cyclic graph.
    Delay {
        frames: usize,
    },
    /// Stateful test/useful basic insert: y = (1 - coefficient) * x + coefficient * previous.
    OnePole {
        coefficient: f32,
    },
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: NodeId,
    pub processor: Processor,
}
#[derive(Clone, Copy, Debug)]
pub struct Route {
    pub from: NodeId,
    pub to: NodeId,
    pub gain: f32,
}
#[derive(Clone, Debug)]
pub struct RoutingGraph {
    pub nodes: Vec<Node>,
    pub routes: Vec<Route>,
    /// Signals that external effects listen to beside their input.
    pub sidechains: Vec<Route>,
    pub output: NodeId,
}
impl RoutingGraph {
    /// The existing track -> fader -> master signal path, in stable track order.
    pub fn tracks_to_master(tracks: usize) -> Self {
        let output = NodeId(tracks as u64 * 2);
        let mut graph = Self {
            nodes: Vec::with_capacity(tracks * 2 + 1),
            routes: Vec::with_capacity(tracks * 2),
            sidechains: vec![],
            output,
        };
        for track in 0..tracks {
            let source = NodeId(track as u64 * 2);
            let fader = NodeId(source.0 + 1);
            graph.nodes.push(Node {
                id: source,
                processor: Processor::TrackSource { track },
            });
            graph.nodes.push(Node {
                id: fader,
                processor: Processor::TrackFader { track },
            });
            graph.routes.push(Route {
                from: source,
                to: fader,
                gain: 1.0,
            });
            graph.routes.push(Route {
                from: fader,
                to: output,
                gain: 1.0,
            });
        }
        graph.nodes.push(Node {
            id: output,
            processor: Processor::Bus,
        });
        graph
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GraphLimits {
    /// Maximum internal block size; device callbacks are split without allocation.
    pub quantum: usize,
    pub max_nodes: usize,
    pub max_edges: usize,
    /// Audio arena and planar plug-in host buffers. Model/plan metadata and
    /// shared source assets are separate.
    pub max_scratch_bytes: usize,
    /// Persistent audio delay buffers, separate from the scratch arena.
    pub max_delay_bytes: usize,
}
impl Default for GraphLimits {
    fn default() -> Self {
        Self {
            quantum: 128,
            max_nodes: 4096,
            max_edges: 65536,
            max_scratch_bytes: 64 * 1024 * 1024,
            max_delay_bytes: 64 * 1024 * 1024,
        }
    }
}
#[derive(Clone, Debug)]
pub struct GraphInfo {
    /// Reachable scheduled nodes/edges, after discarding disconnected DAGs.
    pub nodes: usize,
    pub edges: usize,
    pub quantum: usize,
    pub scratch_bytes: usize,
    pub delay_bytes: usize,
    pub buffer_slots: usize,
    /// Frames by which the output is late, with every path aligned.
    pub latency: usize,
    /// Active reachable plug-ins that could not be loaded or activated.
    pub unavailable_plugins: u32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderCounts {
    pub quanta: u64,
    pub nodes: u64,
    pub edges: u64,
}
#[derive(Clone, Copy, Default)]
pub(crate) struct BlockMixer {
    pub gain: f32,
    pub pan: f32,
    pub audible: bool,
    /// The buttons of a track, of which `audible` follows without automation.
    pub mute: bool,
    pub solo: bool,
    pub peak: [f32; 2],
}
impl BlockMixer {
    fn measure(&mut self, block: &[[f32; 2]]) {
        for sample in block {
            for (peak, value) in self.peak.iter_mut().zip(sample) {
                *peak = peak.max(value.abs().min(f32::MAX));
            }
        }
    }
}
struct Input {
    slot: usize,
    gain: f32,
    sidechain: bool,
}

/// Delays a signal by a fixed number of frames, possibly none.
#[derive(Default)]
struct DelayLine {
    ring: Vec<[f32; 2]>,
    cursor: usize,
}
impl DelayLine {
    fn new(frames: usize) -> Self {
        Self {
            ring: vec![[0.; 2]; frames],
            cursor: 0,
        }
    }
    fn next(&mut self, sample: [f32; 2]) -> [f32; 2] {
        if self.ring.is_empty() {
            return sample;
        }
        let late = std::mem::replace(&mut self.ring[self.cursor], sample);
        self.cursor += 1;
        if self.cursor == self.ring.len() {
            self.cursor = 0;
        }
        late
    }
    fn clear(&mut self) {
        self.ring.fill([0.; 2]);
        self.cursor = 0;
    }
}

/// What the compensation depends on besides the latencies: for each operation,
/// the operations that feed it and its plug-in, counted in schedule order.
#[derive(Clone, Default)]
pub(crate) struct LatencyPlan {
    operations: Vec<(Vec<usize>, Option<usize>)>,
    /// Bytes left for the delays.
    budget: usize,
}
impl LatencyPlan {
    /// Delay whatever would arrive early anywhere, for plug-ins with these
    /// latencies.
    pub(crate) fn compensate(&self, latencies: &[u32]) -> Result<Compensation> {
        let mut arrivals: Vec<usize> = Vec::with_capacity(self.operations.len());
        let mut frames = 0usize;
        let mut result = Compensation::default();
        // Check the size before allocating: collect lengths first.
        let mut lengths = Vec::with_capacity(self.operations.len());
        for (inputs, plugin) in &self.operations {
            let latest = inputs.iter().map(|&from| arrivals[from]).max().unwrap_or(0);
            let own = plugin
                .and_then(|plugin| latencies.get(plugin))
                .map_or(0, |&frames| frames as usize);
            let waits: Vec<_> = inputs.iter().map(|&from| latest - arrivals[from]).collect();
            frames = waits
                .iter()
                .try_fold(frames.saturating_add(own), |sum, &wait| {
                    sum.checked_add(wait)
                })
                .ok_or("Latency compensation size overflow")?;
            lengths.push((waits, own, latest));
            arrivals.push(latest + own);
        }
        result.bytes = frames
            .checked_mul(std::mem::size_of::<[f32; 2]>())
            .filter(|bytes| *bytes <= self.budget)
            .ok_or("Latency compensation budget exceeded")?;
        // The output is the last operation of the schedule.
        result.latency = arrivals.last().copied().unwrap_or(0);
        result.operations = lengths
            .into_iter()
            .map(|(waits, own, arrival)| OperationDelays {
                arrival,
                inputs: waits.into_iter().map(DelayLine::new).collect(),
                dry: DelayLine::new(own),
            })
            .collect();
        Ok(result)
    }
}
#[derive(Default)]
struct OperationDelays {
    /// How late the operation gets its input.
    arrival: usize,
    /// In the order of the operation's inputs.
    inputs: Vec<DelayLine>,
    /// The way past a bypassed insert, as late as the insert itself.
    dry: DelayLine,
}
/// Delays that let every path of a graph arrive together.
#[derive(Default)]
pub(crate) struct Compensation {
    operations: Vec<OperationDelays>,
    /// Of the graph's output.
    pub latency: usize,
    bytes: usize,
}
impl Compensation {
    fn clear(&mut self) {
        for delays in &mut self.operations {
            for line in &mut delays.inputs {
                line.clear();
            }
            delays.dry.clear();
        }
    }
}
enum RuntimeProcessor {
    Clap(RealtimePlugin),
    MissingClap,
    Instrument {
        track: usize,
        plugin: RealtimePlugin,
        voices: Box<Voices>,
    },
    MissingInstrument,
    Plain(Processor),
    Delay(DelayLine),
    OnePole {
        coefficient: f32,
        previous: [f32; 2],
    },
}
/// Notes of one block: the arrangement, and keys played by hand.
#[derive(Clone, Copy)]
pub(crate) struct NoteInput<'a> {
    pub schedules: &'a [NoteSchedule],
    pub keys: &'a LiveKeys,
    /// Project frame of the first device frame, and the distance to the next.
    pub from: f64,
    pub step: f64,
    pub playing: bool,
}

/// What an instrument has been told to sound. Allocated during preparation.
struct Voices {
    /// Keys held by the arrangement, one bit each.
    scheduled: u128,
    /// Keys held by hand.
    played: u128,
    /// Hand-played keys as of the previous block; none after a restart, where
    /// only keys that are still down count as pressed.
    seen: Option<[LiveKey; KEYS]>,
    /// The arrangement moved: compare held keys with it before playing on.
    resync: bool,
    /// The arrangement starts over: strike held notes again.
    repeat: bool,
    events: Vec<NoteEvent>,
}
impl Voices {
    fn new() -> Self {
        Self {
            scheduled: 0,
            played: 0,
            seen: None,
            resync: true,
            repeat: false,
            events: Vec::with_capacity(MAX_NOTE_EVENTS),
        }
    }
    /// The plug-in has dropped every voice.
    fn clear(&mut self) {
        self.scheduled = 0;
        self.played = 0;
        self.seen = None;
        self.resync = true;
        self.repeat = false;
    }
    fn pressed(&self, key: usize, state: LiveKey) -> bool {
        match &self.seen {
            Some(seen) => state.pressed_since(seen[key]),
            None => state.velocity() != 0,
        }
    }
    fn on(&mut self, time: u32, key: u8, velocity: u8) {
        self.events.push(NoteEvent {
            time,
            key,
            kind: NoteEventKind::On {
                velocity: velocity as f32 / 127.,
            },
        });
    }
    fn off(&mut self, time: u32, key: u8) {
        self.events.push(NoteEvent {
            time,
            key,
            kind: NoteEventKind::Off,
        });
    }
    /// Collect the events of a block. At most four per key precede the
    /// arrangement's own; when those do not fit, the rest is caught up by the
    /// next block's comparison.
    fn collect(&mut self, track: usize, frames: usize, input: NoteInput) {
        self.events.clear();
        let targeted = input.keys.targeted() == Some(track);
        let mut seen = [LiveKey::default(); KEYS];
        // A key can be held by hand and by the arrangement: it ends when both
        // have let go.
        for key in 0..KEYS {
            let bit = 1u128 << key;
            let state = input.keys.state(key);
            let pressed = targeted && self.pressed(key, state);
            seen[key] = state;
            let down = targeted && state.velocity() != 0;
            if self.played & bit != 0 && (!down || pressed) {
                if self.scheduled & bit == 0 {
                    self.off(0, key as u8);
                }
                self.played &= !bit;
            }
            if pressed {
                // A press that is already over still sounds for this block.
                self.on(0, key as u8, state.velocity().max(1));
                self.played |= bit;
            }
        }
        self.seen = Some(seen);
        if std::mem::replace(&mut self.repeat, false) || !input.playing {
            if self.scheduled != 0 {
                for key in 0..KEYS as u8 {
                    if self.scheduled & !self.played & 1 << key != 0 {
                        self.off(0, key);
                    }
                }
                self.scheduled = 0;
            }
            self.resync = true;
        }
        if !input.playing {
            return;
        }
        let Some(schedule) = input.schedules.get(track) else {
            return;
        };
        if std::mem::replace(&mut self.resync, false) {
            for key in 0..KEYS as u8 {
                let bit = 1u128 << key;
                match schedule.held(key, input.from) {
                    Some(velocity) if self.scheduled & bit == 0 => {
                        self.on(0, key, velocity);
                        self.scheduled |= bit;
                    }
                    None if self.scheduled & bit != 0 => {
                        if self.played & bit == 0 {
                            self.off(0, key);
                        }
                        self.scheduled &= !bit;
                    }
                    _ => {}
                }
            }
        }
        let to = input.from + input.step * frames as f64;
        for event in schedule.between(input.from, to) {
            if self.events.len() == MAX_NOTE_EVENTS {
                self.resync = true;
                break;
            }
            let bit = 1u128 << event.key;
            let time =
                (((event.frame - input.from) / input.step).ceil() as usize).min(frames - 1) as u32;
            if event.velocity != 0 {
                self.on(time, event.key, event.velocity);
                self.scheduled |= bit;
            } else if self.scheduled & bit != 0 {
                if self.played & bit == 0 {
                    self.off(time, event.key);
                }
                self.scheduled &= !bit;
            }
        }
    }
}

struct Operation {
    id: NodeId,
    processor: RuntimeProcessor,
    inputs: Vec<Input>,
    slot: usize,
    calls: u64,
    insert_control: Option<usize>,
}

/// Owns its immutable schedule, scratch storage and audio-thread-exclusive DSP state.
/// Construction and destruction must happen outside the audio callback.
pub struct CompiledGraph {
    operations: Vec<Operation>,
    // Field drop order matters: retire audio handles before owner-thread destroy.
    plugin_owners: Vec<PluginOwner>,
    scratch: Vec<[f32; 2]>,
    /// The side chain of the operation at hand; empty without any.
    key: Vec<[f32; 2]>,
    output_slot: usize,
    plan: LatencyPlan,
    compensation: Compensation,
    info: GraphInfo,
    counts: RenderCounts,
}
impl CompiledGraph {
    /// Validate and prepare outside the audio thread. No runtime topology traversal.
    pub fn compile(graph: &RoutingGraph, tracks: usize, limits: GraphLimits) -> Result<Self> {
        Self::compile_with_buses(graph, tracks, 0, limits)
    }
    /// Session-aware admission, retaining `compile` for graphs without bus controls.
    pub fn compile_with_buses(
        graph: &RoutingGraph,
        tracks: usize,
        buses: usize,
        limits: GraphLimits,
    ) -> Result<Self> {
        Self::compile_with_buses_at_rate(graph, tracks, buses, limits, 48000)
    }
    /// Prepare external plug-ins for the actual device rate, off the audio thread.
    pub fn compile_with_buses_at_rate(
        graph: &RoutingGraph,
        tracks: usize,
        buses: usize,
        limits: GraphLimits,
        sample_rate: u32,
    ) -> Result<Self> {
        Self::compile_with_sends_at_rate(graph, tracks, buses, 0, limits, sample_rate)
    }
    /// Session-aware preparation with live send controls. The older compile
    /// entry points retain their fixed-route-gain behavior and accept no sends.
    pub fn compile_with_sends_at_rate(
        graph: &RoutingGraph,
        tracks: usize,
        buses: usize,
        sends: usize,
        limits: GraphLimits,
        sample_rate: u32,
    ) -> Result<Self> {
        if sample_rate == 0 {
            return Err("Device sample rate must be nonzero".into());
        }
        if limits.quantum == 0 || limits.quantum > 65536 {
            return Err("Graph quantum must be between 1 and 65536 frames".into());
        }
        if graph.nodes.len() > limits.max_nodes
            || graph.routes.len().saturating_add(graph.sidechains.len()) > limits.max_edges
        {
            return Err("Graph node/route budget exceeded".into());
        }
        let mut ids = BTreeMap::new();
        let mut plugin_state_bytes = 0usize;
        for (index, node) in graph.nodes.iter().enumerate() {
            if ids.insert(node.id, index).is_some() {
                return Err(format!("Duplicate graph node {:?}", node.id).into());
            }
            match node.processor {
                Processor::Instrument { track, .. } if track >= tracks => {
                    return Err(format!("Unknown track {track}").into());
                }
                Processor::Clap { ref plugin } | Processor::Instrument { ref plugin, .. } => {
                    plugin.validate()?;
                    plugin_state_bytes = plugin_state_bytes
                        .checked_add(plugin.state.len())
                        .ok_or("CLAP state size overflow")?;
                    if plugin_state_bytes > crate::plugins::MAX_PROJECT_STATE_BYTES {
                        return Err("Graph CLAP state storage budget exceeded".into());
                    }
                }
                Processor::TrackSource { track }
                | Processor::TrackFader { track }
                | Processor::TrackGate { track }
                    if track >= tracks =>
                {
                    return Err(format!("Unknown track {track}").into());
                }
                Processor::BusGate { bus } | Processor::BusFader { bus } if bus >= buses => {
                    return Err(format!("Unknown bus {bus}").into());
                }
                Processor::SendGain { send } if send >= sends => {
                    return Err(format!("Unknown send {send}").into());
                }
                Processor::Gain { gain } if !gain.is_finite() => {
                    return Err("Insert gain must be finite".into());
                }
                Processor::Delay { frames: 0 } => {
                    return Err("Delay must contain at least one frame".into());
                }
                Processor::OnePole { coefficient }
                    if !coefficient.is_finite() || !(0.0..1.0).contains(&coefficient) =>
                {
                    return Err("One-pole coefficient must be in [0, 1)".into());
                }
                _ => {}
            }
        }
        let output = *ids.get(&graph.output).ok_or("Missing graph output")?;
        let mut incoming = vec![Vec::new(); graph.nodes.len()];
        let mut outgoing = vec![Vec::new(); graph.nodes.len()];
        let mut indegree = vec![0usize; graph.nodes.len()];
        let routes = graph.routes.iter().map(|route| (route, false));
        let sidechains = graph.sidechains.iter().map(|route| (route, true));
        for (route, sidechain) in routes.chain(sidechains) {
            let from = *ids.get(&route.from).ok_or("Unknown route source")?;
            let to = *ids.get(&route.to).ok_or("Unknown route destination")?;
            if !route.gain.is_finite() {
                return Err("Route gain must be finite".into());
            }
            if matches!(
                graph.nodes[to].processor,
                Processor::TrackSource { .. } | Processor::Instrument { .. }
            ) {
                return Err("Track sources cannot have input routes".into());
            }
            if sidechain && !matches!(graph.nodes[to].processor, Processor::Clap { .. }) {
                return Err("Only external effects have a side chain".into());
            }
            incoming[to].push((from, route.gain, sidechain));
            outgoing[from].push(to);
            indegree[to] += 1;
        }
        // Stable NodeId ordering also fixes floating-point summation order,
        // independent of the storage order in nodes/routes.
        for inputs in &mut incoming {
            inputs.sort_by_key(|&(from, gain, sidechain)| {
                (graph.nodes[from].id, gain.to_bits(), sidechain)
            });
        }
        let mut ready = BinaryHeap::new();
        for (index, &degree) in indegree.iter().enumerate() {
            if degree == 0 {
                ready.push(Reverse((graph.nodes[index].id, index)));
            }
        }
        let mut order = Vec::with_capacity(graph.nodes.len());
        while let Some(Reverse((_, index))) = ready.pop() {
            order.push(index);
            for &to in &outgoing[index] {
                indegree[to] -= 1;
                if indegree[to] == 0 {
                    ready.push(Reverse((graph.nodes[to].id, to)));
                }
            }
        }
        // Validate even disconnected components so an invalid saved edit cannot
        // become a hidden feedback loop when reconnected later.
        if order.len() != graph.nodes.len() {
            let blocked: Vec<_> = ids
                .iter()
                .filter(|&(_, &index)| indegree[index] > 0)
                .map(|(&id, _)| id)
                .take(8)
                .collect();
            return Err(format!("Routing cycle blocks nodes {blocked:?}; feedback routes, including delayed feedback, are not supported").into());
        }
        let mut reachable = vec![false; graph.nodes.len()];
        let mut stack = vec![output];
        while let Some(index) = stack.pop() {
            if std::mem::replace(&mut reachable[index], true) {
                continue;
            }
            stack.extend(incoming[index].iter().map(|&(from, ..)| from));
        }
        order.retain(|&index| reachable[index]);
        let mut last_use = vec![0; graph.nodes.len()];
        for (position, &index) in order.iter().enumerate() {
            last_use[index] = last_use[index].max(position);
            for &(from, ..) in &incoming[index] {
                last_use[from] = position;
            }
        }
        last_use[output] = order.len();
        let mut release_after = vec![Vec::new(); order.len()];
        for &index in &order {
            if index != output {
                release_after[last_use[index]].push(index);
            }
        }
        let mut slots = vec![0; graph.nodes.len()];
        let mut free_slots = Vec::new();
        let mut buffer_slots = 0usize;
        for (position, &index) in order.iter().enumerate() {
            slots[index] = free_slots.pop().unwrap_or_else(|| {
                let slot = buffer_slots;
                buffer_slots += 1;
                slot
            });
            // Release only AFTER allocating/writing this operation's output;
            // its input slots must remain intact throughout the operation.
            for &expired in &release_after[position] {
                free_slots.push(slots[expired]);
            }
        }
        let scratch_frames = buffer_slots
            .checked_mul(limits.quantum)
            .ok_or("Scratch size overflow")?;
        // Effects have two main input/output planes and at most two disconnected
        // sidechain planes. Instruments may have many discarded outputs.
        let plugin_planes = order
            .iter()
            .map(|&index| match graph.nodes[index].processor {
                Processor::Clap { .. } => 6,
                Processor::Instrument { .. } => resonara_clap::MAX_PORT_CHANNELS,
                _ => 0,
            })
            .sum::<usize>();
        let plugin_scratch_bytes = plugin_planes
            .checked_mul(limits.quantum)
            .and_then(|frames| frames.checked_mul(std::mem::size_of::<f32>()))
            .ok_or("CLAP scratch size overflow")?;
        let key_frames = if graph.sidechains.is_empty() {
            0
        } else {
            limits.quantum
        };
        let scratch_bytes = scratch_frames
            .checked_add(key_frames)
            .ok_or("Scratch size overflow")?
            .checked_mul(std::mem::size_of::<[f32; 2]>())
            .and_then(|bytes| bytes.checked_add(plugin_scratch_bytes))
            .ok_or("Scratch size overflow")?;
        if scratch_bytes > limits.max_scratch_bytes {
            return Err("Graph scratch budget exceeded".into());
        }
        let mut delay_bytes = 0usize;
        for &index in &order {
            if let Processor::Delay { frames } = graph.nodes[index].processor {
                delay_bytes = frames
                    .checked_mul(std::mem::size_of::<[f32; 2]>())
                    .and_then(|bytes| delay_bytes.checked_add(bytes))
                    .ok_or("Delay size overflow")?;
                if delay_bytes > limits.max_delay_bytes {
                    return Err("Graph delay budget exceeded".into());
                }
            }
        }
        let edges = order.iter().map(|&index| incoming[index].len()).sum();
        let mut plugin_owners = Vec::new();
        let mut unavailable_plugins = 0u32;
        let operations = order
            .iter()
            .map(|&index| {
                let processor = match graph.nodes[index].processor {
                    Processor::Clap { ref plugin } => {
                        match crate::plugins::activate(
                            plugin,
                            Role::Effect,
                            sample_rate,
                            limits.quantum,
                            incoming[index].iter().any(|&(.., sidechain)| sidechain),
                        ) {
                            Ok((owner, processor)) => {
                                plugin_owners.push(owner);
                                RuntimeProcessor::Clap(processor)
                            }
                            Err(_) => {
                                unavailable_plugins = unavailable_plugins.saturating_add(1);
                                RuntimeProcessor::MissingClap
                            }
                        }
                    }
                    Processor::Instrument { track, ref plugin } => {
                        match crate::plugins::activate(
                            plugin,
                            Role::Instrument,
                            sample_rate,
                            limits.quantum,
                            false,
                        ) {
                            Ok((owner, plugin)) => {
                                plugin_owners.push(owner);
                                RuntimeProcessor::Instrument {
                                    track,
                                    plugin,
                                    voices: Box::new(Voices::new()),
                                }
                            }
                            Err(_) => {
                                unavailable_plugins = unavailable_plugins.saturating_add(1);
                                RuntimeProcessor::MissingInstrument
                            }
                        }
                    }
                    Processor::Delay { frames } => RuntimeProcessor::Delay(DelayLine::new(frames)),
                    Processor::OnePole { coefficient } => RuntimeProcessor::OnePole {
                        coefficient,
                        previous: [0.0; 2],
                    },
                    ref processor => RuntimeProcessor::Plain(processor.clone()),
                };
                Operation {
                    id: graph.nodes[index].id,
                    processor,
                    inputs: incoming[index]
                        .iter()
                        .map(|&(from, gain, sidechain)| Input {
                            slot: slots[from],
                            gain,
                            sidechain,
                        })
                        .collect(),
                    slot: slots[index],
                    calls: 0,
                    insert_control: None,
                }
            })
            .collect::<Vec<_>>();
        let mut positions = vec![0; graph.nodes.len()];
        for (position, &index) in order.iter().enumerate() {
            positions[index] = position;
        }
        let mut plugins = 0;
        let plan = LatencyPlan {
            operations: order
                .iter()
                .zip(&operations)
                .map(|(&index, op)| {
                    let inputs = incoming[index].iter().map(|&(from, ..)| positions[from]);
                    let plugin = matches!(
                        op.processor,
                        RuntimeProcessor::Clap(_) | RuntimeProcessor::Instrument { .. }
                    )
                    .then(|| {
                        plugins += 1;
                        plugins - 1
                    });
                    (inputs.collect(), plugin)
                })
                .collect(),
            budget: limits.max_delay_bytes - delay_bytes,
        };
        let latencies = plugin_owners
            .iter()
            .map(PluginOwner::latency)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let compensation = plan.compensate(&latencies)?;
        Ok(Self {
            operations,
            plugin_owners,
            scratch: vec![[0.0; 2]; scratch_frames],
            key: vec![[0.0; 2]; key_frames],
            output_slot: slots[output],
            plan,
            info: GraphInfo {
                nodes: order.len(),
                edges,
                quantum: limits.quantum,
                scratch_bytes,
                delay_bytes: delay_bytes + compensation.bytes,
                buffer_slots,
                latency: compensation.latency,
                unavailable_plugins,
            },
            compensation,
            counts: RenderCounts::default(),
        })
    }
    /// Keep these on the construction thread while transferring the render
    /// engine. Drop them only after its realtime handles have been retired.
    pub fn take_plugin_owners(&mut self) -> Vec<PluginOwner> {
        std::mem::take(&mut self.plugin_owners)
    }
    pub(crate) fn take_keyed_plugin_owners(&mut self) -> Vec<(PluginSlot, PluginOwner)> {
        let slots: Vec<_> = self
            .operations
            .iter()
            .filter_map(|op| match op.processor {
                RuntimeProcessor::Clap(_) => Some(op.insert_control.map(PluginSlot::Insert)),
                RuntimeProcessor::Instrument { track, .. } => {
                    Some(Some(PluginSlot::Instrument(track)))
                }
                _ => None,
            })
            .collect();
        slots
            .into_iter()
            .zip(self.take_plugin_owners())
            .filter_map(|(slot, owner)| slot.map(|slot| (slot, owner)))
            .collect()
    }
    pub(crate) fn latency_plan(&self) -> LatencyPlan {
        self.plan.clone()
    }
    /// Exchange the delays for others of the same plan. The caller frees the
    /// old ones, so that this can run on the audio thread.
    pub(crate) fn swap_compensation(&mut self, next: &mut Compensation) {
        std::mem::swap(&mut self.compensation, next);
        self.info.latency = self.compensation.latency;
        self.info.delay_bytes = self.info.delay_bytes - next.bytes + self.compensation.bytes;
    }
    pub(crate) fn set_insert_controls(&mut self, controls: &[(NodeId, usize)]) {
        for op in &mut self.operations {
            op.insert_control = controls
                .iter()
                .find(|(id, _)| *id == op.id)
                .map(|(_, slot)| *slot);
        }
    }
    /// `bypassed` tells which inserts are bypassed throughout.
    pub(crate) fn refresh_unavailable(&mut self, bypassed: impl Fn(usize) -> bool) -> u32 {
        self.info.unavailable_plugins = self
            .operations
            .iter()
            .filter(|op| {
                matches!(op.processor, RuntimeProcessor::MissingInstrument)
                    || matches!(op.processor, RuntimeProcessor::MissingClap)
                        && !op.insert_control.is_some_and(&bypassed)
            })
            .count() as u32;
        self.info.unavailable_plugins
    }
    pub(crate) fn flush_plugins(&mut self) -> bool {
        for op in &mut self.operations {
            if let RuntimeProcessor::Clap(plugin) | RuntimeProcessor::Instrument { plugin, .. } =
                &mut op.processor
                && plugin.flush_pending().is_err()
            {
                return false;
            }
        }
        true
    }
    /// The arrangement's notes were replaced.
    pub(crate) fn resync_notes(&mut self) {
        for op in &mut self.operations {
            if let RuntimeProcessor::Instrument { voices, .. } = &mut op.processor {
                voices.resync = true;
            }
        }
    }
    /// The transport went back to the start of its loop. Effects ring on.
    pub(crate) fn repeat_notes(&mut self) {
        for op in &mut self.operations {
            if let RuntimeProcessor::Instrument { voices, .. } = &mut op.processor {
                voices.repeat = true;
            }
        }
    }
    /// Keys are down, or have changed since the last rendered block.
    pub(crate) fn keys_pending(&self, keys: &LiveKeys) -> bool {
        self.operations.iter().any(|op| match &op.processor {
            RuntimeProcessor::Instrument { track, voices, .. } => {
                voices.played != 0
                    || keys.targeted() == Some(*track)
                        && (0..KEYS).any(|key| voices.pressed(key, keys.state(key)))
            }
            _ => false,
        })
    }
    pub(crate) fn reset_transport(&mut self) {
        self.compensation.clear();
        for op in &mut self.operations {
            match &mut op.processor {
                RuntimeProcessor::Clap(plugin) => plugin.reset_transport(),
                RuntimeProcessor::Instrument { plugin, voices, .. } => {
                    plugin.reset_transport();
                    voices.clear();
                }
                RuntimeProcessor::Delay(line) => line.clear(),
                RuntimeProcessor::OnePole { previous, .. } => *previous = [0.; 2],
                _ => {}
            }
        }
    }
    pub fn info(&self) -> &GraphInfo {
        &self.info
    }
    pub fn counts(&self) -> RenderCounts {
        self.counts
    }
    pub fn node_process_count(&self, id: NodeId) -> Option<u64> {
        self.operations
            .iter()
            .find(|op| op.id == id)
            .map(|op| op.calls)
    }
    pub(crate) fn process(
        &mut self,
        frames: usize,
        mixers: &mut [BlockMixer],
        buses: &mut [BlockMixer],
        sends: &[(f32, bool)],
        insert_bypasses: &[bool],
        notes: NoteInput,
        moves: crate::automation::MoveInput,
        parameters: &mut crate::automation::ParameterMoves,
        mut source: impl FnMut(usize, &mut [[f32; 2]]),
    ) -> bool {
        debug_assert!(frames > 0 && frames <= self.info.quantum);
        let quantum = self.info.quantum;
        for (op, delays) in self
            .operations
            .iter_mut()
            .zip(&mut self.compensation.operations)
        {
            let start = op.slot * quantum;
            self.scratch[start..start + frames].fill([0.0; 2]);
            let mut keyed = false;
            for (input, line) in op.inputs.iter().zip(&mut delays.inputs) {
                let input_start = input.slot * quantum;
                debug_assert_ne!(input.slot, op.slot);
                // Split the arena once per edge, exposing disjoint contiguous
                // slices without unsafe aliasing or per-sample index checks.
                let (output, input_block) = if input_start < start {
                    let (before, after) = self.scratch.split_at_mut(start);
                    (
                        &mut after[..frames],
                        &before[input_start..input_start + frames],
                    )
                } else {
                    let (before, after) = self.scratch.split_at_mut(input_start);
                    (&mut before[start..start + frames], &after[..frames])
                };
                let output = if input.sidechain {
                    let key = &mut self.key[..frames];
                    if !std::mem::replace(&mut keyed, true) {
                        key.fill([0.0; 2]);
                    }
                    key
                } else {
                    output
                };
                for (output, &sample) in output.iter_mut().zip(input_block) {
                    let sample = line.next(sample);
                    output[0] += sample[0] * input.gain;
                    output[1] += sample[1] * input.gain;
                }
            }
            let block = &mut self.scratch[start..start + frames];
            if op
                .insert_control
                .is_some_and(|slot| moves.bypassed(slot, delays.arrival, insert_bypasses[slot]))
            {
                // Dry passthrough retains DSP/GUI lifetime. Still deliver GUI
                // parameter edits on this same symbolic audio thread.
                if let RuntimeProcessor::Clap(plugin) = &mut op.processor
                    && plugin.flush_pending().is_err()
                {
                    return false;
                }
                for sample in block {
                    *sample = delays.dry.next(*sample);
                }
                op.calls = op.calls.saturating_add(1);
                continue;
            }
            // Keep the dry way filled for a bypass at any time.
            if !delays.dry.ring.is_empty() {
                for sample in block.iter() {
                    delays.dry.next(*sample);
                }
            }
            match &mut op.processor {
                RuntimeProcessor::Clap(plugin) => {
                    let key = keyed.then(|| &self.key[..frames]);
                    let events = match op.insert_control {
                        Some(slot) => parameters.events(slot, &moves, delays.arrival, frames),
                        None => &[],
                    };
                    if plugin.process_with_events(block, key, &[], events).is_err() {
                        // No allocation, logging, unloading, or further plug-in
                        // calls after a failed process; the Engine latches it.
                        return false;
                    }
                }
                RuntimeProcessor::MissingClap | RuntimeProcessor::MissingInstrument => {}
                RuntimeProcessor::Instrument {
                    track,
                    plugin,
                    voices,
                } => {
                    // A muted instrument keeps following its notes, so it is in
                    // the right state when it becomes audible again.
                    voices.collect(*track, frames, notes);
                    if plugin.process_with_notes(block, &voices.events).is_err() {
                        return false;
                    }
                    let late = delays.arrival + delays.dry.ring.len();
                    moves.apply_gate(*track, late, &mixers[*track], block);
                }
                RuntimeProcessor::Plain(Processor::TrackSource { track }) => {
                    if mixers[*track].audible || moves.gates(*track) {
                        source(*track, block);
                        moves.apply_gate(*track, delays.arrival, &mixers[*track], block);
                    }
                }
                RuntimeProcessor::Plain(Processor::TrackGate { track }) => {
                    moves.apply_gate(*track, delays.arrival, &mixers[*track], block);
                }
                RuntimeProcessor::Plain(Processor::BusGate { bus }) => {
                    if !buses[*bus].audible {
                        block.fill([0.0; 2]);
                    }
                }
                RuntimeProcessor::Plain(Processor::TrackFader { track }) => {
                    let mix = &mut mixers[*track];
                    if moves.fades(*track) {
                        moves.apply_fader(*track, delays.arrival, mix, block);
                        mix.measure(block);
                    } else {
                        apply_fader(block, mix);
                    }
                }
                RuntimeProcessor::Plain(Processor::BusFader { bus }) => {
                    apply_fader(block, &mut buses[*bus]);
                }
                RuntimeProcessor::Plain(Processor::Gain { gain }) => {
                    for sample in block {
                        sample[0] *= *gain;
                        sample[1] *= *gain;
                    }
                }
                RuntimeProcessor::Plain(Processor::SendGain { send }) => {
                    let (gain, enabled) = sends[*send];
                    moves.apply_send(*send, delays.arrival, gain, enabled, block);
                }
                RuntimeProcessor::Delay(line) => {
                    for sample in block {
                        *sample = line.next(*sample);
                    }
                }
                RuntimeProcessor::OnePole {
                    coefficient,
                    previous,
                } => {
                    for sample in block {
                        for channel in 0..2 {
                            sample[channel] = (1.0 - *coefficient) * sample[channel]
                                + *coefficient * previous[channel];
                        }
                        *previous = *sample;
                    }
                }
                RuntimeProcessor::Plain(Processor::Bus) => {}
                RuntimeProcessor::Plain(
                    Processor::Delay { .. }
                    | Processor::OnePole { .. }
                    | Processor::Clap { .. }
                    | Processor::Instrument { .. },
                ) => {
                    unreachable!("stateful processor compiled as plain")
                }
            }
            op.calls = op.calls.saturating_add(1);
        }
        self.counts.quanta = self.counts.quanta.saturating_add(1);
        self.counts.nodes = self.counts.nodes.saturating_add(self.info.nodes as u64);
        self.counts.edges = self.counts.edges.saturating_add(self.info.edges as u64);
        true
    }
    pub(crate) fn output(&self, frames: usize) -> &[[f32; 2]] {
        let start = self.output_slot * self.info.quantum;
        &self.scratch[start..start + frames]
    }
}

fn apply_fader(block: &mut [[f32; 2]], mix: &mut BlockMixer) {
    if mix.audible {
        let [left, right] = crate::automation::sides(mix.gain, mix.pan);
        for sample in &mut *block {
            sample[0] *= left;
            sample[1] *= right;
        }
        mix.measure(block);
    } else {
        block.fill([0.0; 2]);
    }
}

#[cfg(test)]
mod voice_tests {
    use super::*;
    use crate::{Instrument, Note, NoteRegion};

    /// One region at the project start; a tick lasts one frame.
    fn schedule(notes: &[(u64, u64, u8)]) -> NoteSchedule {
        let plugin = ClapInsert {
            library: "a.clap".into(),
            plugin_id: "a".into(),
            name: "A".into(),
            state: vec![],
            parameters: vec![],
        };
        let notes = notes
            .iter()
            .map(|&(start, length, key)| Note {
                start,
                length,
                key,
                velocity: 127,
            })
            .collect();
        let regions = vec![NoteRegion {
            start: 0,
            offset: 0,
            length: 100_000,
            notes,
        }];
        NoteSchedule::prepare(&Instrument { plugin, regions }, 1.)
    }
    struct Player {
        voices: Voices,
        schedules: Vec<NoteSchedule>,
        keys: LiveKeys,
        step: f64,
    }
    impl Player {
        fn new(notes: &[(u64, u64, u8)]) -> Self {
            Self {
                voices: Voices::new(),
                schedules: vec![schedule(notes)],
                keys: LiveKeys::default(),
                step: 1.,
            }
        }
        /// Events of a 128-frame block as (time, key, strikes).
        fn block(&mut self, from: f64, playing: bool) -> Vec<(u32, u8, bool)> {
            let input = NoteInput {
                schedules: &self.schedules,
                keys: &self.keys,
                from,
                step: self.step,
                playing,
            };
            self.voices.collect(0, 128, input);
            self.voices
                .events
                .iter()
                .map(|e| (e.time, e.key, e.kind != NoteEventKind::Off))
                .collect()
        }
    }

    #[test]
    fn notes_strike_and_end_on_their_frames_across_blocks() {
        let mut player = Player::new(&[(10, 200, 60), (128, 1, 62)]);
        assert_eq!(player.block(0., true), [(10, 60, true)]);
        assert_eq!(
            player.block(128., true),
            [(0, 62, true), (1, 62, false), (82, 60, false)]
        );
        assert_eq!(player.block(256., true), []);
    }
    #[test]
    fn a_fractional_step_never_places_a_note_before_its_time_or_outside_the_block() {
        let mut player = Player::new(&[(1, 254, 60)]);
        player.step = 2.;
        // Frame 1 lies between the first two samples; frame 255 after the last.
        assert_eq!(player.block(0., true), [(1, 60, true), (127, 60, false)]);
    }
    #[test]
    fn starting_inside_a_note_strikes_it() {
        let mut player = Player::new(&[(10, 1000, 60), (300, 10, 62)]);
        assert_eq!(
            player.block(200., true),
            [(0, 60, true), (100, 62, true), (110, 62, false)]
        );
    }
    #[test]
    fn stopping_releases_and_resuming_strikes_again() {
        let mut player = Player::new(&[(0, 1000, 60)]);
        player.block(0., true);
        assert_eq!(player.block(128., false), [(0, 60, false)]);
        assert_eq!(player.block(128., false), []);
        assert_eq!(player.block(128., true), [(0, 60, true)]);
    }
    #[test]
    fn an_edit_during_playback_ends_removed_notes_and_keeps_the_rest() {
        let mut player = Player::new(&[(0, 1000, 60), (0, 1000, 62)]);
        player.block(0., true);
        player.schedules = vec![schedule(&[(0, 1000, 60), (50, 1000, 64)])];
        player.voices.resync = true;
        assert_eq!(player.block(128., true), [(0, 62, false), (0, 64, true)]);
    }
    #[test]
    fn a_key_held_twice_ends_with_the_last_hold() {
        let mut player = Player::new(&[(0, 100, 60)]);
        player.keys.target(Some(0));
        player.keys.press(60, 80);
        assert_eq!(player.block(0., true), [(0, 60, true), (0, 60, true)]);
        assert_eq!(player.block(128., true), []);
        player.keys.release(60);
        assert_eq!(player.block(256., true), [(0, 60, false)]);
    }
    #[test]
    fn a_press_shorter_than_a_block_sounds_for_one() {
        let mut player = Player::new(&[]);
        player.keys.target(Some(0));
        assert_eq!(player.block(0., false), []);
        player.keys.press(60, 80);
        player.keys.release(60);
        assert_eq!(player.block(0., false), [(0, 60, true)]);
        assert_eq!(player.block(0., false), [(0, 60, false)]);
    }
    #[test]
    fn presses_before_the_graph_existed_do_not_sound_unless_still_down() {
        let mut player = Player::new(&[]);
        player.keys.target(Some(0));
        player.keys.press(60, 80);
        player.keys.release(60);
        player.keys.press(62, 80);
        assert_eq!(player.block(0., false), [(0, 62, true)]);
    }
    #[test]
    fn retargeting_releases_the_previous_track() {
        let mut player = Player::new(&[]);
        player.keys.target(Some(0));
        player.keys.press(60, 80);
        player.block(0., false);
        player.keys.target(Some(1));
        assert_eq!(player.block(0., false), [(0, 60, false)]);
    }
    #[test]
    fn a_loop_strikes_a_note_that_lasts_through_it_again() {
        let mut player = Player::new(&[(0, 5000, 60)]);
        assert_eq!(player.block(0., true).len(), 1);
        assert!(player.block(64., true).is_empty());
        player.voices.repeat = true;
        assert_eq!(player.block(10., true), [(0, 60, false), (0, 60, true)]);
        assert!(player.block(74., true).is_empty());
    }
    #[test]
    fn a_crowded_block_catches_up_in_the_next() {
        let crowd: Vec<_> = (0..12)
            .flat_map(|step| (0..128).map(move |key| (step * 8, 4, key)))
            .chain([(100, 1000, 5)])
            .collect();
        let mut player = Player::new(&crowd);
        assert_eq!(player.block(0., true).len(), MAX_NOTE_EVENTS);
        player.block(128., true);
        assert_eq!(player.voices.scheduled, 1 << 5);
    }
}
