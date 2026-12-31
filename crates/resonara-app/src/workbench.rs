//! Track management and timeline navigation, independent of native menu APIs.
use super::*;
#[derive(Clone, Copy, PartialEq)]
pub(super) struct TrackMenu {
    pub target: Option<usize>,
    pub bus: Option<BusId>,
    pub anchor: Point,
}
impl TrackMenu {
    fn items(self) -> &'static [(&'static str, TrackAction)] {
        if self.bus.is_some() {
            &[("Delete aux", TrackAction::Delete)]
        } else if self.target.is_some() {
            &[
                ("Add audio track", TrackAction::Add),
                ("Duplicate track", TrackAction::Duplicate),
                ("Delete track", TrackAction::Delete),
            ]
        } else {
            &[("Add audio track", TrackAction::Add)]
        }
    }

    fn height(self) -> f32 {
        self.items().len() as f32 * 32. + 12.
    }
}
#[derive(Clone, Copy)]
pub(super) enum TrackAction {
    Add,
    Duplicate,
    Delete,
}
const MENU_WIDTH: f32 = 220.;
#[derive(Clone, Copy)]
pub(super) struct RulerDrag {
    before: f64,
    resume: bool,
    start: f64,
    span: f64,
    width: f32,
}
impl Daw {
    pub(super) fn follow_position(&self, position: f64) {
        if !self.follow_playhead.get()
            || self.follow_suspended.get()
            || self.ruler_drag.borrow().is_some()
        {
            return;
        }
        let start = self.view_start.get();
        let span = self.view_span.get();
        if position < start || position >= start + span * 0.9 {
            let next = (position - span * 0.1).max(0.);
            if next != start {
                self.view_start.set(next);
                self.refresh(true);
            }
        }
    }
    pub(super) fn toggle_follow(&self) {
        self.follow_suspended.set(false);
        self.follow_playhead.set(!self.follow_playhead.get());
        self.follow_position(self.playhead.get());
    }
    pub(super) fn suspend_follow(&self) {
        if self.follow_playhead.get() && self.model.borrow().audio.is_some() {
            self.follow_suspended.set(true);
        }
    }
    pub(super) fn scroll_timeline(&self, delta: f64) {
        self.suspend_follow();
        self.view_start.set((self.view_start.get() + delta).max(0.));
        self.refresh(true);
    }
    pub(super) fn add_track(&self, after: Option<usize>) {
        let lanes = self.take_lanes();
        let at = after.map_or(lanes.len(), |i| (i + 1).min(lanes.len()));
        self.edit("Add audio track", |m| {
            m.project.insert_track(
                at,
                resonara_core::Track {
                    name: format!("Audio track {}", m.project.tracks.len() + 1),
                    clips: vec![],
                    gain: 1.,
                    pan: 0.,
                    mute: false,
                    solo: false,
                    routing: Default::default(),
                    instrument: None,
                    automation: vec![],
                },
            );
            m.selected = at;
            m.selected_bus = None;
            m.clip = None;
            Ok(())
        });
        if self.model.borrow().project.tracks.len() > lanes.len() {
            self.place_lanes(&lanes, |i| (i != at).then(|| i - usize::from(i > at)));
        }
    }
    pub(super) fn open_track_menu(&self, target: Option<usize>, anchor: Point) {
        if self.busy() || self.dialog.get() != Dialog::None {
            return;
        }
        if let Some(i) = target {
            if i >= self.model.borrow().project.tracks.len() {
                return;
            }
            self.choose(i, None);
        }
        self.show_channel_menu(TrackMenu {
            target,
            bus: None,
            anchor,
        });
    }
    pub(super) fn open_aux_menu(&self, id: BusId, anchor: Point) {
        if self.busy() || self.dialog.get() != Dialog::None {
            return;
        }
        if self.model.borrow().project.bus(id).is_none() {
            return;
        }
        self.choose_bus(id);
        self.show_channel_menu(TrackMenu {
            target: None,
            bus: Some(id),
            anchor,
        });
    }
    fn show_channel_menu(&self, mut menu: TrackMenu) {
        let size = self.size.get();
        menu.anchor = Point::new(
            menu.anchor.x.clamp(0., (size.width - MENU_WIDTH).max(0.)),
            menu.anchor
                .y
                .clamp(0., (size.height - menu.height()).max(0.)),
        );
        self.routing_menu.set(None);
        self.menu_choice.set(0);
        self.track_menu.set(Some(menu));
    }
    pub(super) fn track_menu_action(&self, action: TrackAction) {
        let Some(menu) = self.track_menu.get() else {
            return;
        };
        self.track_menu.set(None);
        if let Some(id) = menu.bus {
            if matches!(action, TrackAction::Delete)
                && self.model.borrow().project.bus(id).is_some()
            {
                self.delete_bus(id);
            }
            return;
        }
        if let Some(i) = menu.target {
            if i >= self.model.borrow().project.tracks.len() {
                return;
            }
            self.choose(i, None);
        }
        match action {
            TrackAction::Add => self.add_track(menu.target),
            TrackAction::Duplicate if menu.target.is_some() => self.duplicate(),
            TrackAction::Delete if menu.target.is_some() => self.delete(true),
            _ => {}
        }
    }
    fn ruler_position(&self, x: f32, drag: RulerDrag) -> f64 {
        let m = self.model.borrow();
        let end = if m.project.duration() == 0 && self.metronome.get() {
            86400.
        } else {
            m.project.duration() as f64 / m.project.sample_rate as f64
        };
        let position =
            (drag.start + (x / drag.width.max(1.)).clamp(0., 1.) as f64 * drag.span).clamp(0., end);
        if let Some((begin, end)) = self.region_editor.ruler_bounds.get() {
            return ((position.clamp(begin, end) * m.project.sample_rate as f64).round()
                / m.project.sample_rate as f64)
                .clamp(begin, end);
        }
        if self.snap.get() {
            self.snap_grid_for(&m.project)
                .position(position)
                .clamp(0., end)
        } else {
            position
        }
    }
    fn ruler_preview(&self, position: f64) {
        self.cursor.set(crate::timeline::seconds_input(position));
        self.animate_playhead(position);
    }
    /// A press on a ruler of `width` showing `span` seconds from `start`.
    pub(super) fn ruler_press(&self, x: f32, start: f64, span: f64, width: f32) -> bool {
        if self.busy() {
            return false;
        }
        let resume = self.model.borrow().audio.is_some();
        let drag = RulerDrag {
            before: self.playhead.get(),
            resume,
            start,
            span,
            width,
        };
        *self.ruler_drag.borrow_mut() = Some(drag);
        self.ruler_preview(self.ruler_position(x, drag));
        true
    }
    pub(super) fn ruler_move(&self, x: f32) -> bool {
        let Some(drag) = *self.ruler_drag.borrow() else {
            return false;
        };
        self.ruler_preview(self.ruler_position(x, drag));
        true
    }
    pub(super) fn ruler_release(&self, x: f32) -> bool {
        let Some(drag) = self.ruler_drag.borrow_mut().take() else {
            return false;
        };
        let was_playing = self.model.borrow().audio.is_some();
        self.seek(self.ruler_position(x, drag));
        if drag.resume && !was_playing {
            self.play();
        }
        true
    }
    pub(super) fn cancel_ruler_drag(&self) -> bool {
        let Some(drag) = self.ruler_drag.borrow_mut().take() else {
            return false;
        };
        self.region_editor.ruler_bounds.set(None);
        if drag.resume {
            // No seek was committed: keep the existing stream at its current position.
            let position = {
                let m = self.model.borrow();
                m.audio.as_ref().map_or(self.playhead.get(), |audio| {
                    audio.controls.position.load(Ordering::Relaxed) as f64
                        / m.project.sample_rate as f64
                })
            };
            self.ruler_preview(position);
        } else {
            self.seek(drag.before);
        }
        true
    }
}
