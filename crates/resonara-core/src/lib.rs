//! OS and UI independent project model and allocation-free render loop.
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
pub mod audio;
pub mod audio_edit;
pub mod graph;
pub mod live;
pub mod midi_file;
pub mod notes;
pub mod pitch;
pub mod plugins;
pub use notes::{Instrument, LiveKeys, Note, NoteRegion};
pub use plugins::{ClapInsert, ClapParameter};
pub use resonara_clap::{PluginOwner, WindowChoice};
pub mod automation;
pub mod export;
pub mod fader;
pub use automation::{AutomationLane, AutomationPoint, AutomationTarget, Curve, Scale};
pub use export::{ExportFormat, SampleDepth};
pub mod cycle;
pub use cycle::{Cycle, CycleControl};
pub mod regions;
pub use regions::{RegionCopy, RegionId};
pub mod routing;
pub use routing::{
    Bus, BusId, BusKind, ChannelRouting, Destination, Insert, InsertKind, Send, SendAutomation,
    SidechainSource,
};
mod region_edit;
pub use region_edit::ClipEdit;
mod metronome;
mod wav;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Clip {
    /// Original source channel count. Internal mono samples are duplicated to L/R.
    /// Older projects did not retain this information; conservatively show stereo.
    #[serde(default = "default_source_channels")]
    pub source_channels: u16,
    pub start: u64,
    pub source_offset: usize,
    pub frames: usize,
    pub samples: Arc<Vec<[f32; 2]>>,
    #[serde(default)]
    pub edit: ClipEdit,
}
fn default_source_channels() -> u16 {
    2
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Track {
    pub name: String,
    pub clips: Vec<Clip>,
    pub gain: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    #[serde(default)]
    pub routing: ChannelRouting,
    /// Notes and the plug-in that plays them. Such a track has no audio clips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument: Option<Instrument>,
    /// Volume and pan along the arrangement, one lane each at most.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub automation: Vec<AutomationLane>,
}
impl Default for Track {
    fn default() -> Self {
        Self {
            name: String::new(),
            clips: Vec::new(),
            gain: 1.,
            pan: 0.,
            mute: false,
            solo: false,
            routing: ChannelRouting::default(),
            instrument: None,
            automation: vec![],
        }
    }
}
/// Display meter; tempo remains quarter notes per minute and audio stays sample based.
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct TimeSignature {
    pub numerator: u8,
    pub denominator: u8,
}
impl Default for TimeSignature {
    fn default() -> Self {
        Self {
            numerator: 4,
            denominator: 4,
        }
    }
}
impl TimeSignature {
    pub fn valid(self) -> bool {
        (1..=32).contains(&self.numerator) && [1, 2, 4, 8, 16, 32].contains(&self.denominator)
    }
    pub fn beat_seconds(self, tempo: f64) -> f64 {
        60. / tempo * 4. / self.denominator as f64
    }
    pub fn ticks_per_beat(self) -> u64 {
        3840 / self.denominator as u64
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Project {
    pub version: u32,
    pub sample_rate: u32,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub buses: Vec<Bus>,
    pub master: f32,
    /// Inserts of the stereo output, before its fader. It has no sends.
    #[serde(default, skip_serializing_if = "ChannelRouting::is_empty")]
    pub master_routing: ChannelRouting,
    #[serde(default = "default_tempo")]
    pub tempo: f64,
    #[serde(default)]
    pub time_signature: TimeSignature,
    /// Repeated by playback, not by exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle: Option<Cycle>,
}
fn default_tempo() -> f64 {
    120.
}
impl Default for Project {
    fn default() -> Self {
        Self {
            version: 1,
            sample_rate: 48000,
            tracks: vec![],
            buses: vec![],
            master: 1.0,
            master_routing: ChannelRouting::default(),
            tempo: default_tempo(),
            time_signature: TimeSignature::default(),
            cycle: None,
        }
    }
}
impl Project {
    pub fn validate(&self) -> Result<()> {
        if self.version != 1
            || !(8000..=192000).contains(&self.sample_rate)
            || !self.master.is_finite()
            || !(0.0..=2.0).contains(&self.master)
            || !self.time_signature.valid()
            || !self.tempo.is_finite()
            || !(20.0..=400.0).contains(&self.tempo)
            || self.cycle.is_some_and(|cycle| !cycle.valid())
        {
            return Err("Invalid project header".into());
        }
        self.validate_routing()?;
        for t in &self.tracks {
            if !t.gain.is_finite()
                || !(0.0..=2.0).contains(&t.gain)
                || !t.pan.is_finite()
                || !(-1.0..=1.0).contains(&t.pan)
            {
                return Err("Invalid mixer value".into());
            }
            t.validate_automation()?;
            if let Some(instrument) = &t.instrument {
                instrument.validate()?;
                if !t.clips.is_empty() {
                    return Err("An instrument track cannot contain audio".into());
                }
            }
            for c in &t.clips {
                if !(1..=2).contains(&c.source_channels)
                    || !c.edit.valid(c.frames)
                    || c.source_offset
                        .checked_add(c.frames)
                        .is_none_or(|end| end > c.samples.len())
                    || c.start.checked_add(c.frames as u64).is_none()
                    || c.samples.iter().any(|frame| {
                        !frame[0].is_finite()
                            || !frame[1].is_finite()
                            || (c.source_channels == 1 && frame[0] != frame[1])
                    })
                {
                    return Err("Invalid clip".into());
                }
            }
        }
        Ok(())
    }
    /// End of the last region, in frames.
    pub fn duration(&self) -> u64 {
        self.tracks
            .iter()
            .map(|track| {
                let notes = track.instrument.as_ref().map_or(0, Instrument::end);
                track
                    .clips
                    .iter()
                    .map(|clip| clip.start + clip.frames as u64)
                    .max()
                    .unwrap_or(0)
                    .max(self.ticks_to_frames(notes).ceil() as u64)
            })
            .max()
            .unwrap_or(0)
    }
    /// Append one instrument track for each part of a MIDI file, all played by
    /// `plugin`. An empty project also takes the file's tempo and meter.
    pub fn import_midi(&mut self, path: &std::path::Path, plugin: &ClapInsert) -> Result<()> {
        let file = midi_file::read(path)?;
        if file.tracks.is_empty() {
            return Err("MIDI file has no notes".into());
        }
        if self.tracks.is_empty() {
            if let Some(tempo) = file.tempo {
                self.tempo = tempo.clamp(20., 400.);
            }
            if let Some(signature) = file.time_signature {
                self.time_signature = signature;
            }
        }
        let bar = self.time_signature.ticks_per_beat() * self.time_signature.numerator as u64;
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let parts = file.tracks.len();
        for (index, part) in file.tracks.into_iter().enumerate() {
            let end = part.notes.iter().map(Note::end).max().unwrap_or(0);
            let name = part.name.unwrap_or_else(|| match parts {
                1 => stem.to_string(),
                _ => format!("{stem} {}", index + 1),
            });
            self.tracks.push(Track {
                name,
                instrument: Some(Instrument {
                    plugin: plugin.clone(),
                    regions: vec![NoteRegion {
                        start: 0,
                        offset: 0,
                        length: end.next_multiple_of(bar),
                        notes: part.notes,
                    }],
                }),
                ..Default::default()
            });
        }
        Ok(())
    }
    pub fn import_wav(&mut self, path: &std::path::Path) -> Result<()> {
        let decoded = audio::read_wav(path)?;
        self.insert_audio(path, decoded)
    }
    pub fn import_audio(&mut self, path: &std::path::Path) -> Result<()> {
        let decoded = audio::read(path)?;
        self.insert_audio(path, decoded)
    }
    fn insert_audio(&mut self, path: &std::path::Path, decoded: audio::Decoded) -> Result<()> {
        if !(8000..=192000).contains(&self.sample_rate) {
            return Err("Invalid project sample rate".into());
        }
        let source = decoded.samples;
        let length = (source.len() as u64 * self.sample_rate as u64 / decoded.rate as u64) as usize;
        let samples = (0..length)
            .map(|i| {
                let x = i as f64 * decoded.rate as f64 / self.sample_rate as f64;
                let a = x as usize;
                let b = (a + 1).min(source.len() - 1);
                let f = x.fract() as f32;
                [
                    source[a][0] * (1. - f) + source[b][0] * f,
                    source[a][1] * (1. - f) + source[b][1] * f,
                ]
            })
            .collect();
        self.tracks.push(Track {
            name: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            clips: vec![Clip {
                source_channels: decoded.channels,
                start: 0,
                source_offset: 0,
                frames: length,
                samples: Arc::new(samples),
                edit: ClipEdit::default(),
            }],
            ..Default::default()
        });
        Ok(())
    }
    pub fn split(&mut self, track: usize, at: u64) -> Result<()> {
        let tick = self.frames_to_ticks(at as f64);
        let t = self.tracks.get_mut(track).ok_or("Select a track")?;
        if let Some(instrument) = &mut t.instrument {
            let index = instrument
                .regions
                .iter()
                .position(|region| tick > region.start && tick < region.end())
                .ok_or("Split position must be inside a region")?;
            let left = tick - instrument.regions[index].start;
            let right = instrument.regions[index].split_relative(left)?;
            instrument.regions.insert(index + 1, right);
            return Ok(());
        }
        let i = t
            .clips
            .iter()
            .position(|c| at > c.start && at < c.start + c.frames as u64)
            .ok_or("Split position must be inside a clip")?;
        let left = (at - t.clips[i].start) as usize;
        let right = t.clips[i].split_relative(left)?;
        t.clips.insert(i + 1, right);
        Ok(())
    }
    pub fn trim(&mut self, track: usize, from: u64, to: u64) -> Result<()> {
        if from >= to {
            return Err("Trim end must follow start".into());
        }
        let ticks = [from, to].map(|frame| self.frames_to_ticks(frame as f64));
        let t = self.tracks.get_mut(track).ok_or("Select a track")?;
        if let Some(instrument) = &mut t.instrument {
            instrument.regions.retain_mut(|region| {
                let from = ticks[0].max(region.start);
                let to = ticks[1].min(region.end());
                from < to
                    && region
                        .trim_relative(from - region.start, to - region.start)
                        .is_ok()
            });
            return Ok(());
        }
        t.clips.retain_mut(|c| {
            let a = from.max(c.start);
            let b = to.min(c.start + c.frames as u64);
            if a >= b {
                return false;
            }
            // Valid intersections cannot fail and preserve the original
            // reverse direction and fade envelope at both new edges.
            c.trim_relative((a - c.start) as usize, (b - c.start) as usize)
                .expect("valid clip intersection");
            true
        });
        Ok(())
    }
    pub fn save(&self, path: &std::path::Path) -> Result<()> {
        use std::io::{BufWriter, Write};
        self.validate()?;
        let tmp = path.with_extension("resonara.tmp");
        // JSON emits tiny writes for embedded samples; batch them before file I/O.
        let mut file = BufWriter::with_capacity(256 * 1024, std::fs::File::create(&tmp)?);
        serde_json::to_writer(&mut file, self)?;
        file.flush()?;
        file.get_ref().sync_all()?;
        drop(file);
        std::fs::rename(tmp, path)?;
        Ok(())
    }
    pub fn load(path: &std::path::Path) -> Result<Self> {
        let p: Self = serde_json::from_reader(std::io::BufReader::with_capacity(
            256 * 1024,
            std::fs::File::open(path)?,
        ))?;
        p.validate()?;
        Ok(p)
    }
    /// Export stereo 32-bit float samples.
    pub fn export_wav(&self, path: &std::path::Path) -> Result<()> {
        self.export(path, ExportFormat::FLOAT).map(|_| ())
    }
    /// Export a stereo WAV at the project rate. Returns how many samples were
    /// above full scale and had to be cut, which float samples never are.
    pub fn export(&self, path: &std::path::Path, format: ExportFormat) -> Result<u64> {
        self.validate()?;
        let controls = Arc::new(Controls::new(self));
        let mut engine = Engine::try_new(self, controls, self.sample_rate, 0)?;
        engine.limits_output = false;
        if engine.graph_info().unavailable_plugins > 0 {
            return Err(
                "Cannot export: an active CLAP plug-in is unavailable or incompatible".into(),
            );
        }
        let mut writer = export::Writer::create(path, self.sample_rate, format)?;
        let mut block = [0f32; 1024];
        // The compensated paths start late: leave that beginning out.
        let mut late = engine.graph_info().latency;
        let mut remaining = self.duration();
        while remaining > 0 {
            let frames = remaining.saturating_add(late as u64).min(512) as usize;
            engine.render(&mut block[..frames * 2], 2);
            if engine.controls.error.load(Ordering::Relaxed) {
                return Err("Export stopped after an audio processing failure".into());
            }
            let skipped = late.min(frames);
            late -= skipped;
            for s in &block[skipped * 2..frames * 2] {
                writer.write(*s)?;
            }
            remaining -= (frames - skipped) as u64;
        }
        writer.finish()
    }
    pub fn demo() -> Self {
        let mut p = Self::default();
        for (name, hz, start) in [
            ("Warm keys", 220., 0),
            ("Air melody", 330., 24000),
            ("Bass", 110., 48000),
        ] {
            let samples = (0..144000)
                .map(|i| {
                    let env = (1. - i as f32 / 144000.) * 0.2;
                    let s = (i as f32 * hz * std::f32::consts::TAU / 48000.).sin() * env;
                    [s, s]
                })
                .collect();
            p.tracks.push(Track {
                name: name.into(),
                clips: vec![Clip {
                    source_channels: 1,
                    start,
                    source_offset: 0,
                    frames: 144000,
                    samples: Arc::new(samples),
                    edit: ClipEdit::default(),
                }],
                ..Default::default()
            });
        }
        p
    }
}
pub struct Mixer {
    pub gain: AtomicU32,
    pub pan: AtomicU32,
    pub mute: AtomicBool,
    pub solo: AtomicBool,
    /// Compatibility max(L, R) peak. UI consumers clear with swap(0).
    pub peak: AtomicU32,
    /// Independent post-fader/pan peaks, positive f32 bits; clear with swap(0).
    pub peak_left: AtomicU32,
    pub peak_right: AtomicU32,
}
impl Mixer {
    pub fn set(&self, t: &Track) {
        self.gain.store(t.gain.to_bits(), Ordering::Relaxed);
        self.pan.store(t.pan.to_bits(), Ordering::Relaxed);
        self.mute.store(t.mute, Ordering::Relaxed);
        self.solo.store(t.solo, Ordering::Relaxed);
    }
}
/// Live bus controls and post-fader stereo telemetry, in Project.buses order.
pub struct BusMixer {
    pub gain: AtomicU32,
    pub pan: AtomicU32,
    pub mute: AtomicBool,
    pub peak: AtomicU32,
    pub peak_left: AtomicU32,
    pub peak_right: AtomicU32,
}
impl BusMixer {
    pub fn set(&self, bus: &Bus) {
        self.gain.store(bus.gain.to_bits(), Ordering::Relaxed);
        self.pan.store(bus.pan.to_bits(), Ordering::Relaxed);
        self.mute.store(bus.mute, Ordering::Relaxed);
    }
}
pub struct Controls {
    pub tracks: Vec<Mixer>,
    pub buses: Vec<BusMixer>,
    /// Live send levels, as f32 bits, in track-then-bus/send-slot order.
    /// Includes disabled slots; use Project::send_control_index off the audio thread.
    pub send_gains: Vec<AtomicU32>,
    /// In the order of `send_gains`.
    pub send_switches: Vec<AtomicBool>,
    /// Live insert bypass, in track-then-bus/insert-slot order.
    pub insert_bypasses: Vec<AtomicBool>,
    pub master: AtomicU32,
    /// Playback monitoring only. Exports construct disabled controls.
    pub metronome: Arc<AtomicBool>,
    /// Actual stereo master sum after master gain, before clipping/device mapping.
    /// Positive f32 bits, accumulated until consumed with swap(0).
    pub master_peak_left: AtomicU32,
    pub master_peak_right: AtomicU32,
    pub position: Arc<AtomicU64>,
    /// Coalesced transport seek, consumed only by the audio thread.
    pub seek: Arc<AtomicU64>,
    pub playing: Arc<AtomicBool>,
    /// Repeated by playback. New controls have no loop, so exports do not either.
    pub cycle: Arc<CycleControl>,
    pub error: Arc<AtomicBool>,
    /// Keys played by hand, which sound also while the transport is stopped.
    pub keys: Arc<LiveKeys>,
    /// Active reachable CLAP inserts that could not be prepared. Playback uses
    /// dry placeholders; export refuses to create a file in this condition.
    pub unavailable_plugins: AtomicU32,
}
impl Controls {
    pub fn new(p: &Project) -> Self {
        Self {
            tracks: p
                .tracks
                .iter()
                .map(|t| Mixer {
                    gain: AtomicU32::new(t.gain.to_bits()),
                    pan: AtomicU32::new(t.pan.to_bits()),
                    mute: AtomicBool::new(t.mute),
                    solo: AtomicBool::new(t.solo),
                    peak: AtomicU32::new(0),
                    peak_left: AtomicU32::new(0),
                    peak_right: AtomicU32::new(0),
                })
                .collect(),
            buses: p
                .buses
                .iter()
                .map(|bus| BusMixer {
                    gain: AtomicU32::new(bus.gain.to_bits()),
                    pan: AtomicU32::new(bus.pan.to_bits()),
                    mute: AtomicBool::new(bus.mute),
                    peak: AtomicU32::new(0),
                    peak_left: AtomicU32::new(0),
                    peak_right: AtomicU32::new(0),
                })
                .collect(),
            send_gains: p
                .channel_routings()
                .flat_map(|routing| &routing.sends)
                .map(|send| AtomicU32::new(send.gain.to_bits()))
                .collect(),
            send_switches: p
                .channel_routings()
                .flat_map(|routing| &routing.sends)
                .map(|send| AtomicBool::new(send.enabled))
                .collect(),
            insert_bypasses: p
                .channel_routings()
                .flat_map(|routing| &routing.inserts)
                .map(|insert| AtomicBool::new(insert.bypass))
                .collect(),
            master: AtomicU32::new(p.master.to_bits()),
            metronome: Arc::new(AtomicBool::new(false)),
            master_peak_left: AtomicU32::new(0),
            master_peak_right: AtomicU32::new(0),
            position: Arc::new(AtomicU64::new(0)),
            seek: Arc::new(AtomicU64::new(u64::MAX)),
            playing: Arc::new(AtomicBool::new(true)),
            cycle: Arc::default(),
            error: Arc::new(AtomicBool::new(false)),
            keys: Arc::new(LiveKeys::default()),
            unavailable_plugins: AtomicU32::new(0),
        }
    }
}
/// How long instruments keep sounding after the last hand-played key while the
/// transport is stopped.
const MONITOR_SECONDS: u64 = 8;
/// Owns one prepared snapshot; render does not lock, allocate or destroy graphs.
pub struct Engine {
    sources: RegionSources,
    pub controls: Arc<Controls>,
    /// The next frame that enters the graph.
    position: f64,
    /// The next frame that leaves it, after `wait` more device frames.
    heard: f64,
    wait: u64,
    step: f64,
    clock_only: bool,
    /// Ends of the loop, in project frames.
    cycle: Option<(u64, u64)>,
    metronome: metronome::Metronome,
    graph: graph::CompiledGraph,
    faulted: bool,
    /// Devices get at most full scale. Exports see what is above it.
    limits_output: bool,
    /// Frames left to render while stopped, so that released keys fade out.
    monitor: u64,
    device_rate: u32,
    positions: Vec<f64>,
    /// Of the frames that leave the graph; not a number before the first one.
    heard_positions: Vec<f64>,
    block_mixers: Vec<graph::BlockMixer>,
    block_bus_mixers: Vec<graph::BlockMixer>,
    /// The level of each send, and whether it is on.
    block_sends: Vec<(f32, bool)>,
    block_insert_bypasses: Vec<bool>,
}

/// Immutable source data prepared independently from routing and DSP owners.
/// A live edit swaps this whole value and retires the old one on the control thread.
pub(crate) struct RegionSources {
    clips: Vec<Vec<Clip>>,
    clip_interpolation_ends: Vec<Vec<usize>>,
    clip_gains: Vec<Vec<f32>>,
    /// Per track; empty for audio tracks.
    notes: Vec<notes::NoteSchedule>,
    moves: automation::Moves,
    parameters: automation::ParameterMoves,
    duration: u64,
}
impl RegionSources {
    pub(crate) fn prepare(project: &Project) -> Result<Self> {
        for clip in project.tracks.iter().flat_map(|track| &track.clips) {
            if !clip.edit.valid(clip.frames)
                || !(1..=2).contains(&clip.source_channels)
                || clip.start.checked_add(clip.frames as u64).is_none()
                || clip
                    .source_offset
                    .checked_add(clip.frames)
                    .is_none_or(|end| end > clip.samples.len())
            {
                return Err("Invalid region source or edit metadata".into());
            }
        }
        for instrument in project.tracks.iter().filter_map(|t| t.instrument.as_ref()) {
            instrument.validate()?;
        }
        for track in &project.tracks {
            track.validate_automation()?;
        }
        for insert in project.channel_routings().flat_map(|r| &r.inserts) {
            insert.validate_automation()?;
        }
        Ok(Self {
            clips: project
                .tracks
                .iter()
                .map(|track| track.clips.clone())
                .collect(),
            // Splitting must not change interpolation at the cut. Only a true
            // continuation of the same edited source receives lookahead.
            clip_interpolation_ends: project
                .tracks
                .iter()
                .map(|track| {
                    track
                        .clips
                        .iter()
                        .map(|clip| {
                            if track.clips.iter().any(|next| clip.continues_into(next)) {
                                clip.frames
                            } else {
                                clip.frames.saturating_sub(1)
                            }
                        })
                        .collect()
                })
                .collect(),
            clip_gains: project
                .tracks
                .iter()
                .map(|track| {
                    track
                        .clips
                        .iter()
                        .map(|clip| clip.edit.gain_linear())
                        .collect()
                })
                .collect(),
            notes: project
                .tracks
                .iter()
                .map(|track| {
                    track
                        .instrument
                        .as_ref()
                        .map(|instrument| {
                            notes::NoteSchedule::prepare(instrument, project.frames_per_tick())
                        })
                        .unwrap_or_default()
                })
                .collect(),
            moves: automation::Moves::prepare(project),
            parameters: automation::ParameterMoves::prepare(project),
            duration: project.duration(),
        })
    }
    pub(crate) fn rest_parameters(
        &mut self,
        project: &Project,
        automated: &mut automation::Automated,
    ) {
        self.parameters.rest(project, automated);
    }
}
impl Engine {
    pub fn new(p: &Project, controls: Arc<Controls>, device_rate: u32, start: u64) -> Self {
        Self::try_new(p, controls, device_rate, start)
            .expect("Project routing must be valid and within engine budgets")
    }
    /// Prepare persistent routing outside the callback; invalid routes fail cleanly.
    pub fn try_new(
        p: &Project,
        controls: Arc<Controls>,
        device_rate: u32,
        start: u64,
    ) -> Result<Self> {
        let (routing, insert_controls) = p.routing_graph_with_insert_controls()?;
        let limits = p.routing_limits();
        let mut engine = Self::with_graph(p, controls, device_rate, start, &routing, limits)?;
        engine.graph.set_insert_controls(&insert_controls);
        engine.refresh_insert_controls();
        engine
            .controls
            .unavailable_plugins
            .store(engine.graph.info().unavailable_plugins, Ordering::Relaxed);
        Ok(engine)
    }
    /// Prepare an explicit runtime graph outside the audio callback, overriding
    /// persistent routing for this engine only. No graph mutation during playback.
    pub fn with_graph(
        p: &Project,
        controls: Arc<Controls>,
        device_rate: u32,
        start: u64,
        routing: &graph::RoutingGraph,
        limits: graph::GraphLimits,
    ) -> Result<Self> {
        if device_rate == 0 {
            return Err("Device sample rate must be nonzero".into());
        }
        let sources = RegionSources::prepare(p)?;
        let sends = p
            .channel_routings()
            .map(|routing| routing.sends.len())
            .sum();
        if controls.send_gains.len() != sends || controls.send_switches.len() != sends {
            return Err("Send controls do not match project routing".into());
        }
        let graph = graph::CompiledGraph::compile_with_sends_at_rate(
            routing,
            p.tracks.len(),
            p.buses.len(),
            sends,
            limits,
            device_rate,
        )?;
        controls
            .unavailable_plugins
            .store(graph.info().unavailable_plugins, Ordering::Relaxed);
        let duration = sources.duration;
        let clock_only = duration == 0 && controls.metronome.load(Ordering::Relaxed);
        let inserts = controls.insert_bypasses.len();
        // The UI may read transport state before the first device callback.
        // Publish the requested start immediately rather than briefly jumping
        // to zero (which can be outside a panned arrangement viewport).
        let looped = controls
            .cycle
            .read(None)
            .is_some_and(|(_, end)| start < end);
        controls.position.store(
            if clock_only || looped {
                start
            } else {
                start.min(duration)
            },
            Ordering::Relaxed,
        );
        Ok(Self {
            sources,
            controls,
            position: start as f64,
            heard: start as f64,
            wait: graph.info().latency as u64,
            step: p.sample_rate as f64 / device_rate as f64,
            clock_only,
            cycle: None,
            metronome: metronome::Metronome::new(p, device_rate),
            graph,
            faulted: false,
            limits_output: true,
            monitor: 0,
            device_rate,
            positions: vec![0.0; limits.quantum],
            heard_positions: vec![0.0; limits.quantum],
            block_mixers: vec![graph::BlockMixer::default(); p.tracks.len()],
            block_bus_mixers: vec![graph::BlockMixer::default(); p.buses.len()],
            block_sends: vec![(0.0, false); sends],
            block_insert_bypasses: vec![false; inserts],
        })
    }
    /// Transfer main-thread plug-in lifecycle guards before sending the Engine
    /// to an audio worker. Retain and drop them on this thread after the worker
    /// and all callbacks stop. Offline rendering can leave ownership here.
    pub fn take_plugin_owners(&mut self) -> Vec<PluginOwner> {
        self.graph.take_plugin_owners()
    }
    pub(crate) fn take_keyed_plugin_owners(&mut self) -> Vec<(live::PluginSlot, PluginOwner)> {
        self.graph.take_keyed_plugin_owners()
    }
    pub(crate) fn swap_sources(&mut self, sources: &mut RegionSources) {
        std::mem::swap(&mut self.sources, sources);
        self.graph.resync_notes();
        self.clock_only =
            self.sources.duration == 0 && self.controls.metronome.load(Ordering::Relaxed);
    }
    /// Adopt the exact next sample at a live graph boundary, including the
    /// fractional project-frame position when device and project rates differ.
    pub(crate) fn continue_from(&mut self, previous: &Self) {
        let scale = if self.step == previous.step {
            1.
        } else {
            self.step / previous.step
        };
        self.cycle = previous.cycle;
        self.position = previous.position * scale;
        self.heard = previous.heard * scale;
        self.wait = previous.wait;
        self.retime(previous.graph.info().latency);
        self.faulted = previous.faulted;
        self.controls
            .position
            .store(self.heard as u64, Ordering::Relaxed);
    }
    pub(crate) fn latency_plan(&self) -> graph::LatencyPlan {
        self.graph.latency_plan()
    }
    /// Exchange the delays of the paths without touching the plug-ins.
    pub(crate) fn swap_compensation(&mut self, next: &mut graph::Compensation) {
        let before = self.graph.info().latency;
        self.graph.swap_compensation(next);
        self.retime(before);
    }
    /// The latency was `before`: what is heard goes on in time, so what enters
    /// the graph has to move.
    fn retime(&mut self, before: usize) {
        let latency = self.graph.info().latency;
        if latency == before {
            return;
        }
        if self.wait > 0 {
            // Nothing has been heard yet.
            self.position = self.heard;
            self.wait = latency as u64;
            return;
        }
        let mut position = self.position + (latency as f64 - before as f64) * self.step;
        if let Some((start, end)) = self.cycle {
            let (start, end) = (start as f64, end as f64);
            if self.position < end && position >= end {
                position = start + (position - end) % (end - start);
            } else if self.heard > self.position && position < start {
                position = end - (start - position) % (end - start);
            }
        }
        self.position = position.max(0.);
        self.graph.resync_notes();
    }
    /// The loop changed: derive what is heard from what enters the graph.
    fn follow_position(&mut self) {
        if self.wait == 0 {
            let heard = self.position - self.graph.info().latency as f64 * self.step;
            self.heard = heard.max(0.);
            self.wait = (-heard / self.step).ceil().max(0.) as u64;
        }
    }
    fn refresh_insert_controls(&mut self) {
        for (bypass, control) in self
            .block_insert_bypasses
            .iter_mut()
            .zip(&self.controls.insert_bypasses)
        {
            *bypass = control.load(Ordering::Relaxed);
        }
        let (bypasses, moves) = (&self.block_insert_bypasses, &self.sources.moves);
        self.graph
            .refresh_unavailable(|slot| bypasses[slot] && !moves.bypasses(slot));
    }
    /// Control thread requests a new position; DSP and GUI instances survive.
    pub fn request_seek(controls: &Controls, start: u64) {
        controls
            .seek
            .store(start.min((1u64 << 63) - 2), Ordering::Release);
    }
    /// Resume and seek are adopted together at the next audio block boundary,
    /// even when the previous block reached EOF while the request was queued.
    pub fn request_resume(controls: &Controls, start: u64) {
        controls.seek.store(
            start.min((1u64 << 63) - 2) | (1u64 << 63),
            Ordering::Release,
        );
        controls.playing.store(true, Ordering::Release);
    }
    pub fn graph_info(&self) -> &graph::GraphInfo {
        self.graph.info()
    }
    pub fn render_counts(&self) -> graph::RenderCounts {
        self.graph.counts()
    }
    pub fn node_process_count(&self, id: graph::NodeId) -> Option<u64> {
        self.graph.node_process_count(id)
    }
    pub fn render<T: OutputSample>(&mut self, out: &mut [T], channels: usize) {
        if channels == 0 {
            return;
        }
        if self.faulted {
            out.fill(T::from_f32(0.0));
            self.controls.error.store(true, Ordering::Relaxed);
            self.controls.playing.store(false, Ordering::Relaxed);
            return;
        }
        let solo = self
            .controls
            .tracks
            .iter()
            .zip(0..self.block_mixers.len())
            .any(|(m, track)| m.solo.load(Ordering::Relaxed) && !self.sources.moves.solos(track));
        let master = f32::from_bits(self.controls.master.load(Ordering::Relaxed));
        let metronome_enabled = self.controls.metronome.load(Ordering::Relaxed);
        self.clock_only |= self.sources.duration == 0 && metronome_enabled;
        let quantum = self.graph.info().quantum;
        let mut rest = out;
        while !rest.is_empty() {
            self.refresh_insert_controls();
            let seek = self.controls.seek.swap(u64::MAX, Ordering::AcqRel);
            if seek != u64::MAX {
                if seek & (1u64 << 63) != 0 {
                    self.controls.playing.store(true, Ordering::Relaxed);
                }
                let start = seek & !(1u64 << 63);
                self.cycle = self.controls.cycle.read(self.cycle);
                self.position = self.reachable(start) as f64;
                self.heard = self.position;
                self.wait = self.graph.info().latency as u64;
                self.graph.reset_transport();
            }
            let cycle = self.controls.cycle.read(self.cycle);
            if std::mem::replace(&mut self.cycle, cycle) != cycle {
                self.follow_position();
            }
            // Playback that began behind the loop goes on to the end.
            let cycle = self
                .cycle
                .map(|(start, end)| (start as f64, end as f64))
                .filter(|(_, end)| self.position < *end);
            let mut frames = rest.len().div_ceil(channels).min(quantum);
            if let Some((_, end)) = cycle {
                // A block ends with the loop.
                let left = ((end - self.position) / self.step).ceil().max(1.);
                frames = frames.min(left as usize);
                if self.heard < end {
                    let left = ((end - self.heard) / self.step).ceil().max(1.);
                    frames = frames.min((left as usize).saturating_add(self.wait as usize));
                }
            }
            let (chunk, later) = rest.split_at_mut((frames * channels).min(rest.len()));
            rest = later;
            let mut active = 0;
            let from = self.position;
            let wrapped = cycle.filter(|_| self.heard > from);
            let playing = self.controls.playing.load(Ordering::Acquire);
            if !self.faulted && playing {
                for (position, heard) in self.positions[..frames]
                    .iter_mut()
                    .zip(&mut self.heard_positions)
                {
                    if !self.clock_only
                        && cycle.is_none()
                        && self.heard >= self.sources.duration as f64
                    {
                        break;
                    }
                    *position = self.position;
                    self.position += self.step;
                    if self.wait > 0 {
                        self.wait -= 1;
                        *heard = f64::NAN;
                    } else {
                        *heard = self.heard;
                        self.heard += self.step;
                    }
                    active += 1;
                }
            }
            if playing && active < frames && self.controls.seek.load(Ordering::Acquire) == u64::MAX
            {
                self.controls.playing.store(false, Ordering::Relaxed);
            }
            // Hand-played keys keep instruments and their effects running.
            if self.graph.keys_pending(&self.controls.keys) {
                self.monitor = MONITOR_SECONDS * self.device_rate as u64;
            }
            let monitoring = active == 0 && !self.faulted && self.monitor > 0;
            let rendered = if monitoring { frames } else { active };
            self.monitor = self.monitor.saturating_sub(frames as u64);
            if rendered > 0 {
                for (index, mix) in self.block_mixers.iter_mut().enumerate() {
                    *mix = if let Some(control) = self.controls.tracks.get(index) {
                        let muted = control.mute.load(Ordering::Relaxed);
                        let soloed = control.solo.load(Ordering::Relaxed);
                        graph::BlockMixer {
                            gain: f32::from_bits(control.gain.load(Ordering::Relaxed)),
                            pan: f32::from_bits(control.pan.load(Ordering::Relaxed)),
                            audible: !muted && (!solo || soloed),
                            mute: muted,
                            solo: soloed,
                            peak: [0.0; 2],
                        }
                    } else {
                        graph::BlockMixer::default()
                    };
                }
                for (index, mix) in self.block_bus_mixers.iter_mut().enumerate() {
                    *mix = if let Some(control) = self.controls.buses.get(index) {
                        graph::BlockMixer {
                            gain: f32::from_bits(control.gain.load(Ordering::Relaxed)),
                            pan: f32::from_bits(control.pan.load(Ordering::Relaxed)),
                            audible: !control.mute.load(Ordering::Relaxed),
                            ..Default::default()
                        }
                    } else {
                        graph::BlockMixer::default()
                    };
                }
                for (send, (gain, switch)) in self.block_sends.iter_mut().zip(
                    self.controls
                        .send_gains
                        .iter()
                        .zip(&self.controls.send_switches),
                ) {
                    *send = (
                        f32::from_bits(gain.load(Ordering::Relaxed)),
                        switch.load(Ordering::Relaxed),
                    );
                }
                let clips = &self.sources.clips;
                let interpolation_ends = &self.sources.clip_interpolation_ends;
                let clip_gains = &self.sources.clip_gains;
                let positions = &self.positions;
                let processed = self.graph.process(
                    rendered,
                    &mut self.block_mixers,
                    &mut self.block_bus_mixers,
                    &self.block_sends,
                    &self.block_insert_bypasses,
                    graph::NoteInput {
                        schedules: &self.sources.notes,
                        keys: &self.controls.keys,
                        from,
                        step: self.step,
                        playing: !monitoring,
                    },
                    automation::MoveInput {
                        moves: &self.sources.moves,
                        solo,
                        from,
                        step: self.step,
                        wrapped,
                        playing: !monitoring,
                    },
                    &mut self.sources.parameters,
                    |track, block| {
                        if monitoring {
                            return;
                        }
                        // Visit each clip's block intersection, retaining clip
                        // summation order and sample-by-sample transport positions.
                        let positions = &positions[..block.len()];
                        for ((clip, &interpolation_end), &gain) in clips[track]
                            .iter()
                            .zip(&interpolation_ends[track])
                            .zip(&clip_gains[track])
                        {
                            let begin =
                                positions.partition_point(|&p| p - (clip.start as f64) < 0.0);
                            let end = begin
                                + positions[begin..].partition_point(|&p| {
                                    p - (clip.start as f64) < clip.frames as f64
                                });
                            for (sample, &position) in
                                block[begin..end].iter_mut().zip(&positions[begin..end])
                            {
                                let x = position - clip.start as f64;
                                let frame = clip.sample_with_gain(x, interpolation_end, gain);
                                for (channel, value) in sample.iter_mut().enumerate() {
                                    *value += frame[channel];
                                }
                            }
                        }
                    },
                );
                if !processed {
                    self.faulted = true;
                    self.controls.error.store(true, Ordering::Relaxed);
                    self.controls.playing.store(false, Ordering::Relaxed);
                }
                for (mix, control) in self.block_mixers.iter().zip(&self.controls.tracks) {
                    control
                        .peak
                        .fetch_max(mix.peak[0].max(mix.peak[1]).to_bits(), Ordering::Relaxed);
                    control
                        .peak_left
                        .fetch_max(mix.peak[0].to_bits(), Ordering::Relaxed);
                    control
                        .peak_right
                        .fetch_max(mix.peak[1].to_bits(), Ordering::Relaxed);
                }
                for (mix, control) in self.block_bus_mixers.iter().zip(&self.controls.buses) {
                    control
                        .peak
                        .fetch_max(mix.peak[0].max(mix.peak[1]).to_bits(), Ordering::Relaxed);
                    control
                        .peak_left
                        .fetch_max(mix.peak[0].to_bits(), Ordering::Relaxed);
                    control
                        .peak_right
                        .fetch_max(mix.peak[1].to_bits(), Ordering::Relaxed);
                }
            }
            if rendered == 0 && !self.faulted && !self.graph.flush_plugins() {
                self.faulted = true;
                self.controls.error.store(true, Ordering::Relaxed);
                self.controls.playing.store(false, Ordering::Relaxed);
            }
            // Playback ends with the last region; effect tails are cut there.
            let output = self.graph.output(rendered);
            let mut master_peak = [0.0f32; 2];
            for (index, frame) in chunk.chunks_mut(channels).enumerate() {
                let mut sum = output.get(index).copied().unwrap_or([0.0; 2]);
                if metronome_enabled && index < active && !self.heard_positions[index].is_nan() {
                    let click = self.metronome.sample(self.heard_positions[index]);
                    sum[0] += click;
                    sum[1] += click;
                }
                if !self.faulted {
                    for channel in 0..2 {
                        // Keep overrange peaks visible. Nonfinite faults saturate
                        // telemetry while the output guard below fail-stops audio.
                        master_peak[channel] =
                            master_peak[channel].max((sum[channel] * master).abs().min(f32::MAX));
                    }
                }
                for (channel, value) in frame.iter_mut().enumerate() {
                    let sample = if channels == 1 {
                        (sum[0] + sum[1]) * 0.5
                    } else if channel < 2 {
                        sum[channel]
                    } else {
                        0.0
                    };
                    let scaled = sample * master;
                    // Finite parameters can still overflow a large graph. Never
                    // hand NaN/Inf to the device. Faults are latched: normal
                    // playback requires a newly prepared Engine, never reusing
                    // potentially poisoned filter/delay state after a gain reset.
                    let safe = if self.faulted {
                        0.0
                    } else if scaled.is_finite() {
                        if self.limits_output {
                            scaled.clamp(-1.0, 1.0)
                        } else {
                            scaled
                        }
                    } else {
                        self.faulted = true;
                        self.controls.error.store(true, Ordering::Relaxed);
                        self.controls.playing.store(false, Ordering::Relaxed);
                        0.0
                    };
                    *value = T::from_f32(safe);
                }
            }
            self.controls
                .master_peak_left
                .fetch_max(master_peak[0].to_bits(), Ordering::Relaxed);
            self.controls
                .master_peak_right
                .fetch_max(master_peak[1].to_bits(), Ordering::Relaxed);
            if let Some((start, end)) = cycle.filter(|(_, end)| self.position >= *end) {
                self.position = start + (self.position - end) % (end - start);
                self.graph.repeat_notes();
            }
            // What is heard follows once it reaches the end of the loop.
            if let Some((start, end)) = cycle
                && self.heard >= end
                && self.position < self.heard
            {
                self.heard = start + (self.heard - end) % (end - start);
            }
        }
        self.controls
            .position
            .store(self.reachable(self.heard as u64), Ordering::Relaxed);
    }
    /// A position, or the end of the project if playback would stop there.
    fn reachable(&self, frame: u64) -> u64 {
        if self.clock_only || self.cycle.is_some_and(|(_, end)| frame < end) {
            frame
        } else {
            frame.min(self.sources.duration)
        }
    }
}
pub trait OutputSample: Copy {
    fn from_f32(value: f32) -> Self;
}
impl OutputSample for f32 {
    fn from_f32(v: f32) -> Self {
        v
    }
}
impl OutputSample for i16 {
    fn from_f32(v: f32) -> Self {
        (v * 32767.).round() as i16
    }
}
impl OutputSample for u16 {
    fn from_f32(v: f32) -> Self {
        ((v + 1.) * 32767.5).round() as u16
    }
}
