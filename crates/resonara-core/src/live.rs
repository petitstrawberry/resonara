//! Control-thread preparation and bounded, lock-free audio graph handoff.
use crate::automation::{self, Automated};
use crate::graph::{Compensation, LatencyPlan};
use crate::{Controls, Engine, OutputSample, PluginOwner, Project, RegionSources, Result};
use resonara_clap::WindowChoice;
use std::{
    collections::HashMap,
    marker::PhantomData,
    ptr,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicPtr, Ordering},
    },
};

/// A plug-in of the prepared project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginSlot {
    /// Index among all inserts, in the order of `Project::channel_routings`.
    Insert(usize),
    /// The instrument of a track.
    Instrument(usize),
}
impl PluginSlot {
    pub fn get(self, project: &Project) -> Option<&crate::ClapInsert> {
        match self {
            Self::Insert(slot) => match &project
                .channel_routings()
                .flat_map(|routing| &routing.inserts)
                .nth(slot)?
                .kind
            {
                crate::InsertKind::Clap { plugin } => Some(plugin),
                _ => None,
            },
            Self::Instrument(track) => {
                Some(&project.tracks.get(track)?.instrument.as_ref()?.plugin)
            }
        }
    }
    pub fn get_mut(self, project: &mut Project) -> Option<&mut crate::ClapInsert> {
        match self {
            Self::Insert(slot) => match &mut project
                .channel_routings_mut()
                .flat_map(|routing| &mut routing.inserts)
                .nth(slot)?
                .kind
            {
                crate::InsertKind::Clap { plugin } => Some(plugin),
                _ => None,
            },
            Self::Instrument(track) => {
                Some(&mut project.tracks.get_mut(track)?.instrument.as_mut()?.plugin)
            }
        }
    }
}

enum PreparedUpdate {
    Graph(Box<Engine>),
    /// Parts of the running graph.
    Parts {
        /// The Engine allocation identifies the exact routing generation.
        generation: usize,
        sources: Option<RegionSources>,
        compensation: Option<Compensation>,
    },
}

struct Slots {
    pending: AtomicPtr<PreparedUpdate>,
    retired: AtomicPtr<PreparedUpdate>,
}
impl Drop for Slots {
    fn drop(&mut self) {
        // The last Arc proves that neither endpoint can access these slots.
        for slot in [&mut self.pending, &mut self.retired] {
            let pointer = *slot.get_mut();
            if !pointer.is_null() {
                unsafe {
                    drop(Box::from_raw(pointer));
                }
            }
        }
    }
}

/// Retain on the creating thread. The backend must destroy/join the renderer
/// before dropping this owner, just as for Engine::take_plugin_owners.
pub struct Playback {
    slots: Arc<Slots>,
    owners: HashMap<usize, Vec<(PluginSlot, PluginOwner)>>,
    project: Project,
    current: usize,
    /// Of the current generation, with the latencies that are compensated.
    plan: LatencyPlan,
    latencies: Vec<u32>,
    device_rate: u32,
    /// Parameters that automation has set in the current generation. Without it
    /// they have to return to their own values.
    automated: Automated,
    pub controls: Arc<Controls>,
    _owner_thread: PhantomData<Rc<()>>,
}

/// The sole audio-thread endpoint. Swaps boxes without allocating or freeing
/// engines; their destruction and plugin lifecycle stay on the control thread.
pub struct PlaybackRenderer {
    active: Box<Engine>,
    slots: Arc<Slots>,
}

impl Playback {
    pub fn new(
        project: &Project,
        device_rate: u32,
        start: u64,
        metronome: bool,
    ) -> Result<(Self, PlaybackRenderer)> {
        let controls = Arc::new(Controls::new(project));
        controls.metronome.store(metronome, Ordering::Relaxed);
        controls.cycle.set(project.cycle);
        let mut engine = Box::new(Engine::try_new(
            project,
            controls.clone(),
            device_rate,
            start,
        )?);
        let prepared = engine.take_keyed_plugin_owners();
        let latencies = latencies(&prepared)?;
        let plan = engine.latency_plan();
        let mut owners = HashMap::new();
        owners.insert((&*engine as *const Engine) as usize, prepared);
        let slots = Arc::new(Slots {
            pending: AtomicPtr::new(ptr::null_mut()),
            retired: AtomicPtr::new(ptr::null_mut()),
        });
        let current = (&*engine as *const Engine) as usize;
        let renderer = PlaybackRenderer {
            active: engine,
            slots: slots.clone(),
        };
        Ok((
            Self {
                slots,
                owners,
                project: project.clone(),
                current,
                plan,
                latencies,
                device_rate,
                automated: automation::automated(project),
                controls,
                _owner_thread: PhantomData,
            },
            renderer,
        ))
    }

    /// Prepare before publishing. A failure leaves the live graph untouched.
    /// Pending rapid edits coalesce; the callback always adopts a complete graph.
    pub fn update(&mut self, project: &Project) -> Result<()> {
        project.validate_routing()?;
        self.collect_retired();
        if same_structure(&self.project, project) {
            // Prepare all fallible source work before changing live controls.
            let sources = if same_sources(&self.project, project) {
                None
            } else {
                let mut sources = RegionSources::prepare(project)?;
                sources.rest_parameters(project, &mut self.automated);
                Some(sources)
            };
            for (control, track) in self.controls.tracks.iter().zip(&project.tracks) {
                control.set(track);
            }
            for (control, bus) in self.controls.buses.iter().zip(&project.buses) {
                control.set(bus);
            }
            let sends = project
                .channel_routings()
                .flat_map(|routing| &routing.sends);
            for ((gain, switch), send) in self
                .controls
                .send_gains
                .iter()
                .zip(&self.controls.send_switches)
                .zip(sends)
            {
                gain.store(send.gain.to_bits(), Ordering::Relaxed);
                switch.store(send.enabled, Ordering::Relaxed);
            }
            self.controls.cycle.set(project.cycle);
            self.controls
                .master
                .store(project.master.to_bits(), Ordering::Relaxed);
            for (control, insert) in self.controls.insert_bypasses.iter().zip(
                project
                    .channel_routings()
                    .flat_map(|routing| &routing.inserts),
            ) {
                control.store(insert.bypass, Ordering::Relaxed);
            }
            // Report the edited session immediately, without waiting for the
            // callback. A bypassed missing insert remains a dry placeholder.
            let owners = &self.owners[&self.current];
            let missing = project
                .channel_routings()
                .flat_map(|routing| &routing.inserts)
                .enumerate()
                .filter(|(slot, insert)| {
                    !insert.is_always_bypassed()
                        && matches!(insert.kind, crate::InsertKind::Clap { .. })
                        && !owners
                            .iter()
                            .any(|(owned, _)| *owned == PluginSlot::Insert(*slot))
                })
                .count()
                + project
                    .tracks
                    .iter()
                    .enumerate()
                    .filter(|(track, item)| {
                        item.instrument.is_some()
                            && !owners
                                .iter()
                                .any(|(owned, _)| *owned == PluginSlot::Instrument(*track))
                    })
                    .count();
            let missing = missing as u32;
            self.controls
                .unavailable_plugins
                .store(missing, Ordering::Relaxed);
            if let Some(sources) = sources {
                self.publish(Some(sources), None);
            }
            self.project = project.clone();
            return Ok(());
        }
        let controls = Controls::new(project);
        controls.metronome.store(
            self.controls.metronome.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        let start = self.controls.position.load(Ordering::Relaxed);
        let mut engine = Box::new(Engine::try_new(
            project,
            Arc::new(controls),
            self.device_rate,
            start,
        )?);
        // Preparation used private transport atomics and never rewound the live
        // clock. Join them only after all fallible work has succeeded.
        let controls = Arc::get_mut(&mut engine.controls).expect("unpublished controls are unique");
        controls.position = self.controls.position.clone();
        controls.seek = self.controls.seek.clone();
        controls.playing = self.controls.playing.clone();
        controls.error = self.controls.error.clone();
        controls.metronome = self.controls.metronome.clone();
        controls.keys = self.controls.keys.clone();
        controls.cycle = self.controls.cycle.clone();
        controls.cycle.set(project.cycle);
        let next_controls = engine.controls.clone();
        self.close_editors()?;
        let owners = engine.take_keyed_plugin_owners();
        let generation = (&*engine as *const Engine) as usize;
        self.latencies = latencies(&owners)?;
        self.plan = engine.latency_plan();
        self.owners.insert(generation, owners);
        let pointer = Box::into_raw(Box::new(PreparedUpdate::Graph(engine)));
        // swap transfers sole ownership of the old pending box to this thread;
        // a concurrent consumer either takes it first or takes the new box.
        self.current = generation;
        let superseded = self.slots.pending.swap(pointer, Ordering::AcqRel);
        self.dispose(superseded);
        self.controls = next_controls;
        self.automated = automation::automated(project);
        self.project = project.clone();
        Ok(())
    }

    /// Compensate the latencies that plug-ins have announced since the last call.
    fn follow_latencies(&mut self) -> Result<()> {
        let Some(owners) = self.owners.get(&self.current) else {
            return Ok(());
        };
        let mut changed = false;
        for (_, owner) in owners {
            changed |= owner.take_latency_changed();
        }
        if !changed {
            return Ok(());
        }
        let latencies = latencies(owners)?;
        if latencies != self.latencies {
            let compensation = self.plan.compensate(&latencies)?;
            self.latencies = latencies;
            self.publish(None, Some(compensation));
        }
        Ok(())
    }

    fn publish(
        &mut self,
        mut sources: Option<RegionSources>,
        mut compensation: Option<Compensation>,
    ) {
        // There is one producer. Taking the pending command gives this thread
        // exclusive ownership; a racing callback either took it first or sees
        // an empty mailbox for this block. A pending graph must survive newer
        // region edits so the source data can never target the wrong layout.
        let pending = self.slots.pending.swap(ptr::null_mut(), Ordering::AcqRel);
        if !pending.is_null() {
            match unsafe { &mut *pending } {
                PreparedUpdate::Graph(engine)
                    if (&**engine as *const Engine) as usize == self.current =>
                {
                    // What is replaced here was never played, and is destroyed
                    // on this control thread.
                    if let Some(sources) = &mut sources {
                        engine.swap_sources(sources);
                    }
                    if let Some(compensation) = &mut compensation {
                        engine.swap_compensation(compensation);
                    }
                    self.slots.pending.store(pending, Ordering::Release);
                    return;
                }
                // Keep the other part, which is still to be adopted.
                PreparedUpdate::Parts {
                    generation,
                    sources: waiting_sources,
                    compensation: waiting_compensation,
                } if *generation == self.current => {
                    sources = sources.or_else(|| waiting_sources.take());
                    compensation = compensation.or_else(|| waiting_compensation.take());
                }
                _ => {}
            }
            self.dispose(pending);
        }
        let update = Box::new(PreparedUpdate::Parts {
            generation: self.current,
            sources,
            compensation,
        });
        self.slots
            .pending
            .store(Box::into_raw(update), Ordering::Release);
    }

    /// Slots refer to this generation.
    /// Replacements close windows before retiring their exact DSP instances.
    pub fn open_editor(&self, slot: PluginSlot) -> Result<bool> {
        let owner = self
            .owners
            .get(&self.current)
            .and_then(|owners| owners.iter().find(|(index, _)| *index == slot));
        match owner {
            Some((_, owner)) => Ok(owner.open_editor()?),
            None => Ok(false),
        }
    }
    fn owner(&self, slot: PluginSlot) -> Option<&PluginOwner> {
        let owners = self.owners.get(&self.current)?;
        owners
            .iter()
            .find(|(index, _)| *index == slot)
            .map(|(_, owner)| owner)
    }
    /// Show the host's controls in the window of a plug-in: its bypass and the
    /// names of the side-chain sources, of which one is selected.
    pub fn offer_controls(
        &self,
        slot: PluginSlot,
        bypassed: bool,
        sources: &[String],
        selected: usize,
    ) {
        if let Some(owner) = self.owner(slot) {
            owner.offer_controls(bypassed, sources, selected);
        }
    }
    /// A choice that was made in a window since the last call. The windows show
    /// what is bypassed now.
    pub fn take_choice(&self) -> Option<(PluginSlot, WindowChoice)> {
        let owners = self.owners.get(&self.current)?;
        for (slot, owner) in owners {
            if let Some(choice) = owner.take_choice() {
                return Some((*slot, choice));
            }
            if let PluginSlot::Insert(index) = slot
                && let Some(bypass) = self.controls.insert_bypasses.get(*index)
            {
                owner.show_bypass(bypass.load(Ordering::Relaxed));
            }
        }
        None
    }
    pub fn place_editor(&self, slot: PluginSlot, place: (f64, f64)) {
        if let Some(owner) = self.owner(slot) {
            owner.place_editor(place);
        }
    }
    pub fn has_open_editors(&self) -> Result<bool> {
        for owners in self.owners.values() {
            for (_, owner) in owners {
                if owner.editor_is_open()? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
    pub fn close_editors(&self) -> Result<()> {
        for owners in self.owners.values() {
            for (_, owner) in owners {
                owner.close_editor()?;
            }
        }
        Ok(())
    }
    /// Poll owner callbacks and snapshot GUI changes without rebuilding DSP.
    pub fn poll_plugins(
        &mut self,
        force: bool,
    ) -> Result<Vec<(PluginSlot, crate::plugins::ClapInsert)>> {
        for owners in self.owners.values() {
            for (_, owner) in owners {
                owner.service_main_thread()?;
            }
        }
        self.follow_latencies()?;
        let mut changes = Vec::new();
        if let Some(owners) = self.owners.get(&self.current) {
            for (slot, owner) in owners {
                if let Some(plugin) = slot.get(&self.project)
                    && let Some(next) =
                        crate::plugins::snapshot_live(owner, plugin, force, |id| match slot {
                            PluginSlot::Insert(slot) => self.automated.contains(&(*slot, id)),
                            PluginSlot::Instrument(_) => false,
                        })?
                    && next != *plugin
                {
                    changes.push((*slot, next));
                }
            }
        }
        for (slot, next) in &changes {
            if let Some(plugin) = slot.get_mut(&mut self.project) {
                *plugin = next.clone();
            }
        }
        Ok(changes)
    }
    pub fn collect_retired(&mut self) {
        let retired = self.slots.retired.swap(ptr::null_mut(), Ordering::AcqRel);
        self.dispose(retired);
    }

    fn dispose(&mut self, pointer: *mut PreparedUpdate) {
        if !pointer.is_null() {
            // Removed atomically from a mailbox; no renderer can access it.
            let update = unsafe { Box::from_raw(pointer) };
            let generation = match &*update {
                PreparedUpdate::Graph(engine) => Some((&**engine as *const Engine) as usize),
                PreparedUpdate::Parts { .. } => None,
            };
            drop(update);
            if let Some(generation) = generation {
                self.owners.remove(&generation);
            }
        }
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.collect_retired();
        let pending = self.slots.pending.swap(ptr::null_mut(), Ordering::AcqRel);
        self.dispose(pending);
        // Backend shutdown has already destroyed the active realtime proxies.
        self.owners.clear();
    }
}
impl PlaybackRenderer {
    /// Call at the start of a device callback/producer block. If reclamation
    /// has not caught up, keep rendering the current graph instead of waiting.
    pub fn apply_pending(&mut self) {
        if !self.slots.retired.load(Ordering::Acquire).is_null() {
            return;
        }
        let next = self.slots.pending.swap(ptr::null_mut(), Ordering::AcqRel);
        if next.is_null() {
            return;
        }
        // The mailbox grants this endpoint exclusive ownership of the box.
        let mut update = unsafe { Box::from_raw(next) };
        match &mut *update {
            PreparedUpdate::Graph(next) => {
                next.continue_from(&self.active);
                std::mem::swap(&mut self.active, next);
            }
            PreparedUpdate::Parts {
                generation,
                sources,
                compensation,
            } => {
                if *generation == (&*self.active as *const Engine) as usize {
                    if let Some(sources) = sources {
                        self.active.swap_sources(sources);
                    }
                    if let Some(compensation) = compensation {
                        self.active.swap_compensation(compensation);
                    }
                }
                // A mismatched snapshot is retired intact, never dropped in
                // the callback. Publication normally prevents this case.
            }
        }
        // Reuse the prepared command allocation to retire the old graph or
        // sources. Adopting either kind performs neither allocation nor free.
        self.slots
            .retired
            .store(Box::into_raw(update), Ordering::Release);
    }
    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.active
    }
    pub fn render<T: OutputSample>(&mut self, output: &mut [T], channels: usize) {
        self.apply_pending();
        self.active.render(output, channels);
    }
}

fn latencies(owners: &[(PluginSlot, PluginOwner)]) -> Result<Vec<u32>> {
    owners
        .iter()
        .map(|(_, owner)| Ok(owner.latency()?))
        .collect()
}

// Metadata and already-atomic mixer values do not invalidate the prepared graph.
fn same_structure(a: &Project, b: &Project) -> bool {
    a.sample_rate == b.sample_rate
        && a.tempo == b.tempo
        && a.time_signature == b.time_signature
        && a.tracks.len() == b.tracks.len()
        && a.buses.len() == b.buses.len()
        && a.tracks.iter().zip(&b.tracks).all(|(a, b)| {
            same_routing(&a.routing, &b.routing)
                && a.instrument.as_ref().map(|i| &i.plugin)
                    == b.instrument.as_ref().map(|i| &i.plugin)
        })
        && same_routing(&a.master_routing, &b.master_routing)
        && a.buses
            .iter()
            .zip(&b.buses)
            .all(|(a, b)| a.id == b.id && same_routing(&a.routing, &b.routing))
}
fn same_sources(a: &Project, b: &Project) -> bool {
    a.tracks.len() == b.tracks.len()
        && a.channel_routings()
            .flat_map(|routing| &routing.inserts)
            .map(|insert| (&insert.automation, &insert.bypass_automation))
            .eq(b
                .channel_routings()
                .flat_map(|routing| &routing.inserts)
                .map(|insert| (&insert.automation, &insert.bypass_automation)))
        && a.channel_routings()
            .flat_map(|routing| &routing.sends)
            .map(|send| &send.automation)
            .eq(b
                .channel_routings()
                .flat_map(|routing| &routing.sends)
                .map(|send| &send.automation))
        && a.tracks.iter().zip(&b.tracks).all(|(a, b)| {
            a.automation == b.automation
                && a.instrument.as_ref().map(|i| &i.regions)
                    == b.instrument.as_ref().map(|i| &i.regions)
                && a.clips.len() == b.clips.len()
                && a.clips.iter().zip(&b.clips).all(|(a, b)| {
                    a.start == b.start
                        && a.frames == b.frames
                        && a.source_offset == b.source_offset
                        && a.source_channels == b.source_channels
                        && a.edit == b.edit
                        && Arc::ptr_eq(&a.samples, &b.samples)
                })
        })
}
fn same_routing(a: &crate::ChannelRouting, b: &crate::ChannelRouting) -> bool {
    a.output == b.output
        && a.inserts.len() == b.inserts.len()
        && a.inserts
            .iter()
            .zip(&b.inserts)
            .all(|(a, b)| a.kind == b.kind && a.sidechain == b.sidechain)
        && a.sends.len() == b.sends.len()
        && a.sends
            .iter()
            .zip(&b.sends)
            .all(|(a, b)| a.target == b.target && a.pre_fader == b.pre_fader)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires built bundled CLAP effect; set RESONARA_CLAP_LIBRARY"]
    fn region_snapshots_keep_the_exact_live_clap_owner_and_proxy() {
        let plugin = crate::plugins::load_bundled_gain().unwrap();
        let mut project = Project::demo();
        project.tracks.truncate(1);
        project.tracks[0].routing.inserts.push(crate::Insert {
            kind: crate::InsertKind::Clap { plugin },
            bypass: false,
            sidechain: None,
            automation: Default::default(),
            bypass_automation: Default::default(),
        });
        let (mut playback, mut renderer) = Playback::new(&project, 48_000, 0, false).unwrap();
        let generation = playback.current;
        assert_eq!(playback.owners[&generation].len(), 1);
        let owner = &playback.owners[&generation][0].1 as *const PluginOwner;
        let engine = renderer.engine_mut() as *const Engine;
        let controls = playback.controls.clone();
        let mut samples = [0.; 16];
        for change in 0..6 {
            let clip = &mut project.tracks[0].clips[0];
            match change {
                0 => clip.set_gain_db(-3.).unwrap(),
                1 => clip.set_reversed(true),
                2 => clip.set_fades(1000, 2000).unwrap(),
                3 => clip.trim_relative(100, clip.frames - 100).unwrap(),
                4 => {
                    clip.samples = Arc::new(vec![[0.125; 2]; clip.frames]);
                    clip.source_offset = 0;
                }
                _ => {
                    let right = clip.split_relative(clip.frames / 2).unwrap();
                    project.tracks[0].clips.push(right);
                }
            }
            playback.update(&project).unwrap();
            renderer.render(&mut samples, 2);
            assert_eq!(playback.current, generation);
            assert_eq!(renderer.engine_mut() as *const Engine, engine);
            assert!(Arc::ptr_eq(&controls, &playback.controls));
            assert_eq!(
                &playback.owners[&generation][0].1 as *const PluginOwner,
                owner
            );
            assert!(playback.owners[&generation][0].1.realtime_alive());
            assert!(
                playback.owners[&generation][0]
                    .1
                    .editor_snapshot(true)
                    .unwrap()
                    .is_some()
            );
            assert!(!controls.error.load(Ordering::Relaxed));
            assert!(controls.playing.load(Ordering::Relaxed));
        }
        drop(renderer);
        playback.collect_retired();
    }

    /// Other latencies are compensated in the running graph, with the plug-ins
    /// left as they are and the transport going on.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_changed_latency_exchanges_only_the_delays() {
        let plugin = crate::plugins::load_installed(&crate::plugins::ClapChoice {
            library: crate::plugins::AUDIO_UNIT_LIBRARY.into(),
            plugin_id: "aufx.lmtr.appl".into(),
            name: String::new(),
            vendor: String::new(),
        })
        .unwrap();
        let mut project = Project::demo();
        project.tracks[0].routing.inserts.push(crate::Insert {
            kind: crate::InsertKind::Clap { plugin },
            bypass: false,
            sidechain: None,
            automation: Default::default(),
            bypass_automation: Default::default(),
        });
        let (mut playback, mut renderer) = Playback::new(&project, 48_000, 0, false).unwrap();
        let late = playback.latencies[0];
        let engine = renderer.engine_mut() as *const Engine;
        let mut samples = [0.; 2000];
        renderer.render(&mut samples, 2);
        renderer.render(&mut samples, 2);
        let position = |playback: &Playback| playback.controls.position.load(Ordering::Relaxed);
        assert_eq!(position(&playback), 2000 - u64::from(late));
        let mut frames = 2000;
        for next in [late + 300, 0, late] {
            let compensation = playback.plan.compensate(&[next]).unwrap();
            // A region edit published at the same time does not displace it.
            playback.publish(None, Some(compensation));
            playback.publish(Some(RegionSources::prepare(&project).unwrap()), None);
            renderer.render(&mut samples, 2);
            frames += 1000;
            assert_eq!(renderer.engine_mut().graph_info().latency, next as usize);
            assert_eq!(position(&playback), frames - u64::from(late));
            assert_eq!(renderer.engine_mut() as *const Engine, engine);
            playback.collect_retired();
        }
        drop(renderer);
    }
}
