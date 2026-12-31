//! Persistent channel routing, validated without allocating DSP or audio buffers.
//! Structural edits are applied by preparing a new Engine outside the callback.
use crate::{
    ClapInsert, Curve, Project, Result, Track,
    graph::{Node, NodeId, Processor, Route, RoutingGraph},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Stable session identity, independent of bus order or display name.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(transparent)]
pub struct BusId(pub u64);

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum BusKind {
    Aux,
    Group,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Destination {
    #[default]
    Master,
    Bus(BusId),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum InsertKind {
    Clap {
        plugin: ClapInsert,
    },
    Gain {
        gain: f32,
    },
    OnePole {
        coefficient: f32,
    },
    /// Device-rate frames, matching the runtime graph's delay processor.
    Delay {
        frames: usize,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Insert {
    pub kind: InsertKind,
    #[serde(default)]
    pub bypass: bool,
    /// What the plug-in listens to beside its own channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain: Option<SidechainSource>,
    /// Parameters of the plug-in along the arrangement, by their ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub automation: BTreeMap<u32, Curve>,
    /// The bypass along the arrangement.
    #[serde(default, skip_serializing_if = "Curve::is_unused")]
    pub bypass_automation: Curve,
}
/// A channel after its inserts and before its fader.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum SidechainSource {
    /// The place of a track, which `Project::insert_track` and its companions
    /// keep up to date.
    Track(usize),
    Bus(BusId),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Send {
    pub target: BusId,
    pub gain: f32,
    #[serde(default)]
    pub pre_fader: bool,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "SendAutomation::is_unused")]
    pub automation: SendAutomation,
}
/// The controls of a send along the arrangement.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SendAutomation {
    #[serde(default, skip_serializing_if = "Curve::is_unused")]
    pub level: Curve,
    /// 1 while the send is off, otherwise 0.
    #[serde(default, skip_serializing_if = "Curve::is_unused")]
    pub mute: Curve,
}
impl SendAutomation {
    fn is_unused(&self) -> bool {
        self.level.is_unused() && self.mute.is_unused()
    }
}
fn enabled() -> bool {
    true
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ChannelRouting {
    #[serde(default)]
    pub inserts: Vec<Insert>,
    #[serde(default)]
    pub output: Destination,
    #[serde(default)]
    pub sends: Vec<Send>,
}
impl ChannelRouting {
    /// Straight to the stereo output.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Bus {
    pub id: BusId,
    pub name: String,
    pub kind: BusKind,
    pub gain: f32,
    pub pan: f32,
    pub mute: bool,
    #[serde(default)]
    pub routing: ChannelRouting,
}

impl Project {
    /// Index into `Controls::send_gains` for this prepared routing snapshot.
    /// Select exactly one track or bus. Disabled sends retain their slots;
    /// adding, removing, or reordering channels/sends requires new controls.
    pub fn send_control_index(
        &self,
        track: Option<usize>,
        bus: Option<BusId>,
        slot: usize,
    ) -> Option<usize> {
        let channel = match (track, bus) {
            (Some(track), None) if track < self.tracks.len() => track,
            (None, Some(bus)) => self
                .tracks
                .len()
                .checked_add(self.buses.iter().position(|item| item.id == bus)?)?,
            _ => return None,
        };
        let mut offset = 0usize;
        for (index, routing) in self.channel_routings().enumerate() {
            if index == channel {
                return (slot < routing.sends.len())
                    .then(|| offset.checked_add(slot))
                    .flatten();
            }
            offset = offset.checked_add(routing.sends.len())?;
        }
        None
    }
    /// Of the tracks, then of the buses, then of the stereo output.
    pub fn channel_routings(&self) -> impl Iterator<Item = &ChannelRouting> {
        self.tracks
            .iter()
            .map(|track| &track.routing)
            .chain(self.buses.iter().map(|bus| &bus.routing))
            .chain(std::iter::once(&self.master_routing))
    }
    pub fn channel_routings_mut(&mut self) -> impl Iterator<Item = &mut ChannelRouting> {
        self.tracks
            .iter_mut()
            .map(|track| &mut track.routing)
            .chain(self.buses.iter_mut().map(|bus| &mut bus.routing))
            .chain(std::iter::once(&mut self.master_routing))
    }
    /// Insert a track and keep side chains with the tracks they listen to. Those
    /// of `track` itself count the places before the insertion.
    pub fn insert_track(&mut self, at: usize, track: Track) {
        self.tracks.insert(at, track);
        self.renumber_sidechains(|index| Some(index + usize::from(index >= at)));
    }
    /// Remove a track together with the side chains that listen to it.
    pub fn remove_track(&mut self, at: usize) -> Track {
        let track = self.tracks.remove(at);
        self.renumber_sidechains(|index| match index.cmp(&at) {
            std::cmp::Ordering::Less => Some(index),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(index - 1),
        });
        track
    }
    pub fn move_track(&mut self, from: usize, to: usize) {
        let track = self.tracks.remove(from);
        self.tracks.insert(to, track);
        self.renumber_sidechains(|index| {
            Some(if index == from {
                to
            } else {
                let index = index - usize::from(index > from);
                index + usize::from(index >= to)
            })
        });
    }
    fn renumber_sidechains(&mut self, place: impl Fn(usize) -> Option<usize>) {
        for insert in self.channel_routings_mut().flat_map(|r| &mut r.inserts) {
            if let Some(SidechainSource::Track(index)) = insert.sidechain {
                insert.sidechain = place(index).map(SidechainSource::Track);
            }
        }
    }
    /// The place of a source in the order of `channel_routings`.
    fn sidechain_channel(&self, source: SidechainSource) -> Option<usize> {
        match source {
            SidechainSource::Track(index) => (index < self.tracks.len()).then_some(index),
            SidechainSource::Bus(id) => {
                Some(self.tracks.len() + self.buses.iter().position(|bus| bus.id == id)?)
            }
        }
    }
    /// The channels that each channel feeds, by any output, send or side chain,
    /// whether it is enabled or not.
    fn channel_edges(&self) -> Result<Vec<Vec<usize>>> {
        let master = self.tracks.len() + self.buses.len();
        let bus = |id| {
            self.sidechain_channel(SidechainSource::Bus(id))
                .ok_or_else(|| format!("Unknown bus {}", id.0))
        };
        let mut edges = vec![Vec::new(); master + 1];
        for (channel, routing) in self.channel_routings().enumerate() {
            if channel != master {
                edges[channel].push(match routing.output {
                    Destination::Master => master,
                    Destination::Bus(id) => bus(id)?,
                });
            }
            for send in &routing.sends {
                edges[channel].push(bus(send.target)?);
            }
            for source in routing.inserts.iter().filter_map(|i| i.sidechain) {
                let from = self
                    .sidechain_channel(source)
                    .ok_or("Unknown side-chain source")?;
                edges[from].push(channel);
            }
        }
        Ok(edges)
    }
    /// What an insert of a channel, in the order of `channel_routings`, can
    /// listen to without feedback.
    pub fn sidechain_choices(&self, channel: usize) -> Vec<SidechainSource> {
        let Ok(edges) = self.channel_edges() else {
            return vec![];
        };
        let mut fed = vec![false; edges.len()];
        let mut pending = vec![channel];
        while let Some(channel) = pending.pop() {
            if channel < fed.len() && !std::mem::replace(&mut fed[channel], true) {
                pending.extend(&edges[channel]);
            }
        }
        (0..self.tracks.len())
            .map(SidechainSource::Track)
            .chain(self.buses.iter().map(|bus| SidechainSource::Bus(bus.id)))
            .enumerate()
            .filter(|(channel, _)| !fed[*channel])
            .map(|(_, source)| source)
            .collect()
    }
    /// IDs remain stable when buses are renamed, reordered, or saved/loaded.
    pub fn add_bus(&mut self, name: impl Into<String>, kind: BusKind) -> BusId {
        let mut candidate = self
            .buses
            .iter()
            .map(|bus| bus.id.0)
            .max()
            .unwrap_or(0)
            .wrapping_add(1);
        // The wraparound case is unlikely, but loading u64::MAX must still work.
        while self.buses.iter().any(|bus| bus.id.0 == candidate) {
            candidate = candidate.wrapping_add(1);
        }
        let id = BusId(candidate);
        self.buses.push(Bus {
            id,
            name: name.into(),
            kind,
            gain: 1.0,
            pan: 0.0,
            mute: false,
            routing: ChannelRouting::default(),
        });
        id
    }
    pub fn bus(&self, id: BusId) -> Option<&Bus> {
        self.buses.iter().find(|bus| bus.id == id)
    }
    pub fn bus_mut(&mut self, id: BusId) -> Option<&mut Bus> {
        self.buses.iter_mut().find(|bus| bus.id == id)
    }
    /// Remove a bus, reroute its dependents to master, and delete sends to it.
    pub fn remove_bus(&mut self, id: BusId) -> bool {
        let before = self.buses.len();
        self.buses.retain(|bus| bus.id != id);
        if before == self.buses.len() {
            return false;
        }
        for routing in self
            .tracks
            .iter_mut()
            .map(|track| &mut track.routing)
            .chain(self.buses.iter_mut().map(|bus| &mut bus.routing))
        {
            if routing.output == Destination::Bus(id) {
                routing.output = Destination::Master;
            }
            routing.sends.retain(|send| send.target != id);
        }
        for insert in self.channel_routings_mut().flat_map(|r| &mut r.inserts) {
            if insert.sidechain == Some(SidechainSource::Bus(id)) {
                insert.sidechain = None;
            }
        }
        true
    }
    /// Keep large legacy flat sessions usable without letting new routing data
    /// automatically increase its own admission budget.
    pub(crate) fn routing_limits(&self) -> crate::graph::GraphLimits {
        let defaults = crate::graph::GraphLimits::default();
        let flat_nodes = self.tracks.len().saturating_mul(2).saturating_add(1);
        crate::graph::GraphLimits {
            max_nodes: defaults.max_nodes.max(flat_nodes),
            max_edges: defaults.max_edges.max(self.tracks.len().saturating_mul(2)),
            max_scratch_bytes: defaults.max_scratch_bytes.max(
                flat_nodes
                    .saturating_mul(defaults.quantum)
                    .saturating_mul(8),
            ),
            ..defaults
        }
    }
    /// Check saved topology size before constructing adjacency or graph metadata.
    /// Bypassed inserts/disabled sends count too, so saved edits stay safe to enable.
    fn validate_routing_budgets(&self) -> Result<()> {
        let limits = self.routing_limits();
        let channels = self
            .tracks
            .len()
            .checked_add(self.buses.len())
            .ok_or("Routing size overflow")?;
        let mut edges = channels.checked_mul(2).ok_or("Routing size overflow")?;
        let mut nodes = edges.checked_add(1).ok_or("Routing size overflow")?;
        let mut delay_bytes = 0usize;
        let mut plugin_state_bytes = 0usize;
        for instrument in self.tracks.iter().filter_map(|t| t.instrument.as_ref()) {
            plugin_state_bytes = plugin_state_bytes
                .checked_add(instrument.plugin.state.len())
                .ok_or("CLAP state size overflow")?;
            if plugin_state_bytes > crate::plugins::MAX_PROJECT_STATE_BYTES {
                return Err("Project CLAP state storage budget exceeded".into());
            }
        }
        for routing in self.channel_routings() {
            let gate = usize::from(routing.sends.iter().any(|send| send.pre_fader));
            nodes = nodes
                .checked_add(routing.inserts.len())
                .and_then(|count| count.checked_add(gate))
                .and_then(|count| count.checked_add(routing.sends.len()))
                .ok_or("Routing size overflow")?;
            edges = edges
                .checked_add(routing.inserts.len())
                .and_then(|count| count.checked_add(gate))
                .and_then(|count| count.checked_add(routing.sends.len()))
                .and_then(|count| count.checked_add(routing.sends.len()))
                .ok_or("Routing size overflow")?;
            for insert in &routing.inserts {
                if let InsertKind::Clap { ref plugin } = insert.kind {
                    plugin_state_bytes = plugin_state_bytes
                        .checked_add(plugin.state.len())
                        .ok_or("CLAP state size overflow")?;
                    if plugin_state_bytes > crate::plugins::MAX_PROJECT_STATE_BYTES {
                        return Err("Project CLAP state storage budget exceeded".into());
                    }
                }
                if let InsertKind::Delay { frames } = insert.kind {
                    delay_bytes = frames
                        .checked_mul(std::mem::size_of::<[f32; 2]>())
                        .and_then(|bytes| delay_bytes.checked_add(bytes))
                        .ok_or("Delay size overflow")?;
                    if delay_bytes > limits.max_delay_bytes {
                        return Err("Delay storage budget exceeded".into());
                    }
                }
            }
        }
        if nodes > limits.max_nodes || edges > limits.max_edges {
            return Err("Routing node/route budget exceeded".into());
        }
        Ok(())
    }
    /// Structural/parameter checks only: no clip scans, graph compilation, or DSP allocation.
    /// Disabled sends and bypassed inserts remain valid editable parts of the session.
    pub fn validate_routing(&self) -> Result<()> {
        self.validate_routing_budgets()?;
        if self.master_routing.output != Destination::Master
            || !self.master_routing.sends.is_empty()
        {
            return Err("The stereo output cannot be routed or sent elsewhere".into());
        }
        let mut ids = BTreeMap::new();
        for (index, bus) in self.buses.iter().enumerate() {
            if ids.insert(bus.id, index).is_some() {
                return Err(format!("Duplicate bus ID {}", bus.id.0).into());
            }
            if !bus.gain.is_finite()
                || !(0.0..=2.0).contains(&bus.gain)
                || !bus.pan.is_finite()
                || !(-1.0..=1.0).contains(&bus.pan)
            {
                return Err(format!("Invalid mixer value for bus {}", bus.name).into());
            }
        }
        for routing in self.channel_routings() {
            for insert in &routing.inserts {
                insert.validate_automation()?;
                match insert.kind {
                    InsertKind::Clap { ref plugin } => plugin.validate()?,
                    InsertKind::Gain { gain } if !gain.is_finite() => {
                        return Err("Insert gain must be finite".into());
                    }
                    InsertKind::OnePole { coefficient }
                        if !coefficient.is_finite() || !(0.0..1.0).contains(&coefficient) =>
                    {
                        return Err("One-pole coefficient must be in [0, 1)".into());
                    }
                    InsertKind::Delay { frames: 0 } => {
                        return Err("Delay must contain at least one frame".into());
                    }
                    InsertKind::Delay { frames } if frames.checked_mul(8).is_none() => {
                        return Err("Delay size overflow".into());
                    }
                    _ => {}
                }
            }
            if let Destination::Bus(id) = routing.output {
                if !ids.contains_key(&id) {
                    return Err(format!("Unknown output bus {}", id.0).into());
                }
            }
            for send in &routing.sends {
                if !ids.contains_key(&send.target) {
                    return Err(format!("Unknown send bus {}", send.target.0).into());
                }
                if !send.gain.is_finite() {
                    return Err("Send gain must be finite".into());
                }
                send.validate_automation()?;
            }
        }
        // All output, send and side-chain choices participate, even disabled or
        // zero-gain sends. This keeps enabling a send or raising its gain from
        // revealing feedback.
        let outgoing = self.channel_edges()?;
        let mut indegree = vec![0usize; outgoing.len()];
        for &to in outgoing.iter().flatten() {
            indegree[to] += 1;
        }
        let mut ready: Vec<_> = indegree
            .iter()
            .enumerate()
            .filter_map(|(i, &degree)| (degree == 0).then_some(i))
            .collect();
        let mut visited = 0;
        while let Some(index) = ready.pop() {
            visited += 1;
            for &to in &outgoing[index] {
                indegree[to] -= 1;
                if indegree[to] == 0 {
                    ready.push(to);
                }
            }
        }
        if visited != outgoing.len() {
            return Err("Routing cycle: feedback through outputs, sends or side chains is not supported, even when they are disabled".into());
        }
        Ok(())
    }
    /// Lower the persistent session to one DAG. Inserts execute once regardless
    /// of fan-out; pre-fader sends tap after inserts, post-fader sends after pan.
    /// This only builds graph metadata. Engine setup compiles/allocates it once.
    pub fn routing_graph(&self) -> Result<RoutingGraph> {
        self.lower_routing_graph(false).map(|(graph, _)| graph)
    }
    /// The graph with everything that a control can switch on.
    pub(crate) fn routing_graph_with_insert_controls(
        &self,
    ) -> Result<(RoutingGraph, Vec<(NodeId, usize)>)> {
        self.lower_routing_graph(true)
    }
    fn lower_routing_graph(&self, live: bool) -> Result<(RoutingGraph, Vec<(NodeId, usize)>)> {
        self.validate_routing()?;
        let sends = |send: &Send| live || send.enabled || send.automation.mute.is_active();
        let mut insert_controls = Vec::new();
        let mut insert_offset = 0;
        let mut graph = RoutingGraph {
            nodes: Vec::new(),
            routes: Vec::new(),
            sidechains: Vec::new(),
            output: NodeId(0),
        };
        // Reserve track source/fader pairs first for compatibility with the old
        // flat graph's IDs; bus source/fader pairs follow, then master/inserts.
        for (track, channel) in self.tracks.iter().enumerate() {
            graph.nodes.push(Node {
                id: NodeId(graph.nodes.len() as u64),
                processor: match &channel.instrument {
                    Some(instrument) => Processor::Instrument {
                        track,
                        plugin: instrument.plugin.clone(),
                    },
                    None => Processor::TrackSource { track },
                },
            });
            graph.nodes.push(Node {
                id: NodeId(graph.nodes.len() as u64),
                processor: Processor::TrackFader { track },
            });
        }
        let mut bus_sources = BTreeMap::new();
        for (bus, channel) in self.buses.iter().enumerate() {
            let source = NodeId(graph.nodes.len() as u64);
            bus_sources.insert(channel.id, source);
            graph.nodes.push(Node {
                id: source,
                processor: Processor::BusGate { bus },
            });
            graph.nodes.push(Node {
                id: NodeId(graph.nodes.len() as u64),
                processor: Processor::BusFader { bus },
            });
        }
        let mix = NodeId(graph.nodes.len() as u64);
        graph.output = mix;
        graph.nodes.push(Node {
            id: mix,
            processor: Processor::Bus,
        });
        let mut send_offset = 0;
        // Where each channel is tapped, and which inserts listen to which channel.
        let mut taps = Vec::new();
        let mut listeners = Vec::new();
        for (channel, routing) in self.channel_routings().enumerate() {
            let master = channel == self.tracks.len() + self.buses.len();
            let source = if master {
                mix
            } else {
                NodeId(channel as u64 * 2)
            };
            let fader = NodeId(source.0 + 1);
            let mut tap = source;
            for (slot, insert) in routing.inserts.iter().enumerate() {
                // Live bypass keeps every processor (and its GUI) allocated.
                // Static/offline routing can still omit disabled inserts.
                if insert.bypass && !live {
                    continue;
                }
                let id = NodeId(graph.nodes.len() as u64);
                insert_controls.push((id, insert_offset + slot));
                if matches!(insert.kind, InsertKind::Clap { .. })
                    && let Some(source) = insert.sidechain
                {
                    listeners.push((id, source));
                }
                let processor = match insert.kind {
                    InsertKind::Clap { ref plugin } => Processor::Clap {
                        plugin: plugin.clone(),
                    },
                    InsertKind::Gain { gain } => Processor::Gain { gain },
                    InsertKind::OnePole { coefficient } => Processor::OnePole { coefficient },
                    InsertKind::Delay { frames } => Processor::Delay { frames },
                };
                graph.nodes.push(Node { id, processor });
                graph.routes.push(Route {
                    from: tap,
                    to: id,
                    gain: 1.0,
                });
                tap = id;
            }
            if master {
                // The engine applies the master fader to what leaves the graph.
                graph.output = tap;
                break;
            }
            // A gated pre-fader tap prevents insert tails escaping a muted strip.
            if routing
                .sends
                .iter()
                .any(|send| sends(send) && send.pre_fader)
            {
                let id = NodeId(graph.nodes.len() as u64);
                let processor = if channel < self.tracks.len() {
                    Processor::TrackGate { track: channel }
                } else {
                    Processor::BusGate {
                        bus: channel - self.tracks.len(),
                    }
                };
                graph.nodes.push(Node { id, processor });
                graph.routes.push(Route {
                    from: tap,
                    to: id,
                    gain: 1.0,
                });
                tap = id;
            }
            taps.push(tap);
            graph.routes.push(Route {
                from: tap,
                to: fader,
                gain: 1.0,
            });
            let to = match routing.output {
                Destination::Master => mix,
                Destination::Bus(id) => bus_sources[&id],
            };
            graph.routes.push(Route {
                from: fader,
                to,
                gain: 1.0,
            });
            for (slot, send) in routing.sends.iter().enumerate() {
                if !sends(send) {
                    continue;
                }
                let id = NodeId(graph.nodes.len() as u64);
                graph.nodes.push(Node {
                    id,
                    processor: Processor::SendGain {
                        send: send_offset + slot,
                    },
                });
                graph.routes.push(Route {
                    from: if send.pre_fader { tap } else { fader },
                    to: id,
                    gain: 1.0,
                });
                graph.routes.push(Route {
                    from: id,
                    to: bus_sources[&send.target],
                    gain: 1.0,
                });
            }
            send_offset += routing.sends.len();
            insert_offset += routing.inserts.len();
        }
        for (to, source) in listeners {
            let from = self
                .sidechain_channel(source)
                .ok_or("Unknown side-chain source")?;
            graph.sidechains.push(Route {
                from: taps[from],
                to,
                gain: 1.0,
            });
        }
        Ok((graph, insert_controls))
    }
}
