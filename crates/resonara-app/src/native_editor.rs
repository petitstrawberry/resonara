//! Native CLAP editors are serviced on the application main thread, beside SGFX.
use super::*;
use resonara_core::{WindowChoice, live::PluginSlot};

impl Daw {
    fn insert_slot(&self, target: RoutingTarget, slot: usize) -> Option<PluginSlot> {
        let m = self.model.borrow();
        let channel = target.channel(&m.project)?;
        let routing = target.get(&m.project)?;
        if slot >= routing.inserts.len() {
            return None;
        }
        Some(PluginSlot::Insert(
            m.project
                .channel_routings()
                .take(channel)
                .map(|r| r.inserts.len())
                .sum::<usize>()
                + slot,
        ))
    }
    /// The channel and the place of an insert.
    fn insert_target(&self, slot: PluginSlot) -> Option<(RoutingTarget, usize)> {
        let PluginSlot::Insert(mut slot) = slot else {
            return None;
        };
        let m = self.model.borrow();
        let tracks = m.project.tracks.len();
        for (channel, routing) in m.project.channel_routings().enumerate() {
            if slot < routing.inserts.len() {
                let target = if channel < tracks {
                    RoutingTarget::Track(channel)
                } else {
                    m.project
                        .buses
                        .get(channel - tracks)
                        .map_or(RoutingTarget::Master, |bus| RoutingTarget::Bus(bus.id))
                };
                return Some((target, slot));
            }
            slot -= routing.inserts.len();
        }
        None
    }
    /// Offer the bypass and the side-chain sources in the window of an insert.
    fn offer_window_controls(&self, slot: PluginSlot) {
        let Some((target, index)) = self.insert_target(slot) else {
            return;
        };
        let choices = self.sidechain_choices(target);
        let m = self.model.borrow();
        let Some(insert) = target
            .get(&m.project)
            .and_then(|routing| routing.inserts.get(index))
        else {
            return;
        };
        let selected = insert
            .sidechain
            .and_then(|current| choices.iter().position(|(source, _)| *source == current))
            .map_or(0, |place| place + 1);
        let names: Vec<_> = std::iter::once("None".to_owned())
            .chain(choices.into_iter().map(|(_, name)| name))
            .collect();
        if let Some(audio) = m.audio.as_ref().or(m.retired_audio.as_ref()) {
            audio
                .playback()
                .offer_controls(slot, insert.bypass, &names, selected);
        }
    }
    /// Take a choice made in the title bar of a plug-in window.
    fn follow_window_choice(&self) {
        let choice = {
            let m = self.model.borrow();
            m.audio
                .as_ref()
                .or(m.retired_audio.as_ref())
                .and_then(|audio| audio.playback().take_choice())
        };
        let Some((slot, choice)) = choice else {
            return;
        };
        let Some((target, index)) = self.insert_target(slot) else {
            return;
        };
        match choice {
            WindowChoice::Bypass(bypassed) => {
                let current = target
                    .get(&self.model.borrow().project)
                    .and_then(|routing| routing.inserts.get(index))
                    .map(|insert| insert.bypass);
                if current == Some(!bypassed) {
                    self.toggle_insert(target, index);
                }
            }
            WindowChoice::Source(choice, place) => {
                let source = match choice.checked_sub(1) {
                    None => None,
                    Some(choice) => match self.sidechain_choices(target).get(choice) {
                        Some((source, _)) => Some(*source),
                        None => return,
                    },
                };
                // The graph is prepared again, and the window returns to its place.
                self.set_sidechain(target, index, source);
                if self.open_plugin_editor(slot) {
                    let m = self.model.borrow();
                    if let Some(audio) = m.audio.as_ref().or(m.retired_audio.as_ref()) {
                        audio.playback().place_editor(slot, place);
                    }
                }
            }
        }
    }
    pub(super) fn open_native_editor(&self, target: RoutingTarget, slot: usize) -> bool {
        self.insert_slot(target, slot)
            .is_some_and(|slot| self.open_plugin_editor(slot))
    }
    /// The plug-in's own editor, or `false` when it has none.
    pub(super) fn open_plugin_editor(&self, slot: PluginSlot) -> bool {
        #[cfg(not(any(target_os = "macos", target_os = "scarlet")))]
        {
            let _ = slot;
            return false;
        }
        #[cfg(any(target_os = "macos", target_os = "scarlet"))]
        {
            self.close_inactive_editor();
            if slot.get(&self.model.borrow().project).is_none() {
                return false;
            }
            let mut created_session = false;
            let result = {
                let mut m = self.model.borrow_mut();
                if m.audio.is_none() && m.retired_audio.is_none() {
                    match Audio::start_paused(&m.project) {
                        Ok(audio) => {
                            m.retired_audio = Some(audio);
                            created_session = true;
                        }
                        Err(error) => {
                            self.fail(format!("Plug-in GUI unavailable: {error}"));
                            return false;
                        }
                    }
                }
                m.audio
                    .as_ref()
                    .or(m.retired_audio.as_ref())
                    .unwrap()
                    .open_editor(slot)
            };
            if created_session && !matches!(result, Ok(true)) {
                self.model.borrow_mut().retired_audio = None;
            }
            match result {
                Ok(opened) => {
                    if opened {
                        self.offer_window_controls(slot);
                    }
                    opened
                }
                Err(error) => {
                    self.fail(format!("Plug-in GUI unavailable: {error}"));
                    false
                }
            }
        }
    }
    pub(super) fn poll_native_editors(&self, force: bool) {
        if !force {
            self.follow_window_choice();
        }
        if self.native_edit_group.get() && self.native_edit_time.get().elapsed().as_millis() >= 300
        {
            self.native_edit_group.set(false);
        }
        let mut changes = Vec::new();
        let live = {
            let mut m = self.model.borrow_mut();
            let m = &mut *m;
            m.audio
                .as_mut()
                .or(m.retired_audio.as_mut())
                .map(|audio| audio.poll_plugins(force))
                .transpose()
        };
        match live {
            Ok(Some(updates)) => changes.extend(updates),
            Err(error) => self
                .status
                .set(format!("Plug-in editor update failed: {error}")),
            _ => {}
        }
        let mut stopped = None;
        let mut closed = false;
        {
            let mut editor = self.native_editor.borrow_mut();
            if let Some((target, slot, session)) = editor.as_mut() {
                let result = session.poll().and_then(|open| {
                    closed = !open;
                    session.snapshot(force || closed)
                });
                match result {
                    Ok(Some(plugin)) => stopped = Some((*target, *slot, plugin)),
                    Err(error) => self
                        .status
                        .set(format!("Plug-in editor update failed: {error}")),
                    _ => {}
                }
            }
        }
        if let Some((target, slot, plugin)) = stopped
            && let Some(slot) = self.insert_slot(target, slot)
        {
            changes.push((slot, plugin));
        }
        if closed {
            self.native_editor.borrow_mut().take();
        }
        if changes.is_empty() {
            return;
        }
        let mut m = self.model.borrow_mut();
        let changed = changes.iter().any(|(slot, plugin)| {
            slot.get(&m.project)
                .is_some_and(|current| current != plugin)
        });
        if !changed {
            return;
        }
        if !self.native_edit_group.replace(true) {
            let before = Self::snapshot(&m);
            Self::history(&mut m, before, "Plug-in GUI change");
        }
        self.native_edit_time.set(Instant::now());
        for (slot, plugin) in changes {
            if let Some(current) = slot.get_mut(&mut m.project) {
                *current = plugin;
            }
        }
        drop(m);
        self.changed();
    }
    pub(super) fn close_inactive_editor(&self) {
        if let Some((_, _, editor)) = self.native_editor.borrow().as_ref()
            && let Err(error) = editor.close()
        {
            self.status
                .set(format!("Plug-in GUI close failed: {error}"));
        }
        self.poll_native_editors(true);
        self.native_editor.borrow_mut().take();
    }
    pub(super) fn close_native_editors(&self) {
        if let Some(audio) = {
            let m = self.model.borrow();
            m.audio
                .as_ref()
                .or(m.retired_audio.as_ref())
                .map(|audio| audio.close_editors())
        } && let Err(error) = audio
        {
            self.status
                .set(format!("Plug-in GUI close failed: {error}"));
        }
        self.close_inactive_editor();
    }
}
