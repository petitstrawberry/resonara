//! A selected stretch of time on some tracks, and the loop above the tracks.
use super::*;
use crate::theme::{self, HEADER, LOOP};
use resonara_core::{Cycle, RangeCopy};
use std::ops::RangeInclusive;

/// How far the pointer moves before a press becomes a drag.
const SLOP: f32 = 3.;
/// How close to an end of the loop a press moves that end.
const EDGE: f32 = 6.;

/// Times are project frames.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct TimeRange {
    pub start: u64,
    pub end: u64,
    pub first: usize,
    pub last: usize,
}
impl TimeRange {
    fn tracks(self) -> RangeInclusive<usize> {
        self.first..=self.last
    }
    fn contains(self, track: usize, frame: u64) -> bool {
        self.tracks().contains(&track) && (self.start..self.end).contains(&frame)
    }
}

#[derive(Clone, Copy)]
enum RangeMode {
    /// From here to the pointer.
    Select { track: usize, at: f64 },
    /// What is inside goes with the pointer.
    Move { from: TimeRange },
}
#[derive(Clone, Copy)]
pub(super) struct RangeDrag {
    mode: RangeMode,
    /// The press, on its track.
    track: usize,
    start: Point,
    moved: bool,
}

#[derive(Clone, Copy)]
enum CycleMode {
    New,
    Start(Cycle),
    End(Cycle),
    Move(Cycle),
}
#[derive(Clone, Copy)]
pub(super) struct CycleDrag {
    mode: CycleMode,
    x: f32,
    moved: bool,
}

/// The selected range on one track.
pub(super) fn range_shade(
    range: State<Option<TimeRange>>,
    index: usize,
    start: f64,
    span: f64,
    rate: u32,
) -> impl View + Clone {
    let shown = range.clone();
    Drawing::new(move |ctx, size| {
        let Some(range) = shown.get().filter(|range| range.tracks().contains(&index)) else {
            return;
        };
        let x = |frame: u64| {
            let at = (frame as f64 / f64::from(rate) - start) / span * f64::from(size.width);
            at.clamp(-4., f64::from(size.width) + 4.) as f32
        };
        let (left, right) = (x(range.start), x(range.end));
        let ink = ColorPalette::current().text_primary();
        ctx.fill_rect(
            Rect::from_xywh(left, 0., right - left, size.height),
            ink.with_opacity(0.16),
        );
        let edge = ink.with_opacity(0.7);
        for x in [left, right - 1.] {
            ctx.fill_rect(Rect::from_xywh(x, 0., 1., size.height), edge);
        }
        for (track, y) in [(range.first, 0.), (range.last, size.height - 1.)] {
            if track == index {
                ctx.fill_rect(Rect::from_xywh(left, y, right - left, 1.), edge);
            }
        }
    })
    .redraw_on(&range)
    .accessibility_hidden(true)
}

impl Daw {
    fn time_at(&self, x: f32) -> f64 {
        let width = f64::from(self.timeline_width());
        (self.view_start.get() + f64::from(x) / width * self.view_span.get()).max(0.)
    }
    fn frame(&self, seconds: f64) -> u64 {
        (seconds * f64::from(self.model.borrow().project.sample_rate)).round() as u64
    }
    fn frame_seconds(&self, frame: u64) -> f64 {
        frame as f64 / f64::from(self.model.borrow().project.sample_rate)
    }
    /// The frames between two times, in either order, on the grid.
    fn frames_between(&self, a: f64, b: f64) -> Option<(u64, u64)> {
        let [a, b] = [a, b].map(|at| self.frame(self.snap_position(at)));
        (a != b).then(|| (a.min(b), a.max(b)))
    }

    pub(super) fn set_range(&self, range: Option<TimeRange>) {
        if self.range.get() != range {
            self.range.set(range);
            self.changed();
        }
    }
    /// Forget tracks that are gone, and show the loop of the project.
    pub(super) fn refresh_ranges(&self, m: &Model) {
        let count = m.project.tracks.len();
        let range = self.range.get().and_then(|mut range| {
            range.last = range.last.min(count.checked_sub(1)?);
            (range.first <= range.last).then_some(range)
        });
        if self.range.get() != range {
            self.range.set(range);
        }
        if self.cycle_drag.get().is_none() && self.cycle.get() != m.project.cycle {
            self.cycle.set(m.project.cycle);
        }
    }
    /// The range, or else the selected region.
    pub(super) fn selected_time(&self) -> Option<TimeRange> {
        let m = self.model.borrow();
        self.range.get().or_else(|| {
            let clip = m.project.tracks.get(m.selected)?.clips.get(m.clip?)?;
            Some(TimeRange {
                start: clip.start,
                end: clip.start + clip.frames as u64,
                first: m.selected,
                last: m.selected,
            })
        })
    }

    /// A press on a track that may select or move a range.
    pub(super) fn range_press(&self, track: usize, at: Point, clicks: u32, extend: bool) {
        if self.busy() || track >= self.model.borrow().project.tracks.len() {
            return;
        }
        let time = self.time_at(at.x);
        let old = self.range.get();
        let pointer = self.tool.get() == 0;
        let mut drag = RangeDrag {
            mode: RangeMode::Select { track, at: time },
            track,
            start: at,
            moved: false,
        };
        if extend {
            // Keep the end that is farther away.
            let (track, at) = match old {
                Some(range) => {
                    let ends = [range.start, range.end].map(|frame| self.frame_seconds(frame));
                    let far = if (time - ends[0]).abs() < (time - ends[1]).abs() {
                        ends[1]
                    } else {
                        ends[0]
                    };
                    let row = if track <= range.first {
                        range.last
                    } else {
                        range.first
                    };
                    (row, far)
                }
                None => (self.model.borrow().selected, self.playhead.get()),
            };
            self.focus.set(true);
            drag.mode = RangeMode::Select { track, at };
            drag.moved = true;
            self.range_drag.set(Some(drag));
            self.range_move(drag.start);
            return;
        }
        let inside = old.filter(|range| range.contains(track, self.frame(time)));
        if let Some(from) = inside.filter(|_| pointer && clicks < 2) {
            self.focus.set(true);
            drag.mode = RangeMode::Move { from };
            self.range_drag.set(Some(drag));
            return;
        }
        self.set_range(None);
        if pointer {
            self.clip_press(track, at.x, clicks);
            if self.model.borrow().drag.is_some() || clicks >= 2 {
                return;
            }
        } else {
            self.focus.set(true);
            self.choose(track, None);
        }
        self.range_drag.set(Some(drag));
    }
    /// The pointer moved, relative to the track of the press.
    pub(super) fn range_move(&self, at: Point) -> bool {
        let Some(mut drag) = self.range_drag.get() else {
            return false;
        };
        let (dx, dy) = (at.x - drag.start.x, at.y - drag.start.y);
        if !drag.moved && dx.abs() < SLOP && dy.abs() < SLOP {
            return true;
        }
        drag.moved = true;
        self.range_drag.set(Some(drag));
        let count = self.model.borrow().project.tracks.len();
        let row = (drag.track as f32 + (at.y / self.row.get()).floor()).clamp(0., count as f32 - 1.)
            as usize;
        let time = self.time_at(at.x);
        let range = match drag.mode {
            RangeMode::Select { track, at } => {
                self.frames_between(at, time).map(|(start, end)| TimeRange {
                    start,
                    end,
                    first: track.min(row),
                    last: track.max(row),
                })
            }
            RangeMode::Move { from } => {
                let start = self.frame_seconds(from.start) + time - self.time_at(drag.start.x);
                let start = self.frame(self.snap_position(start.max(0.)));
                let rows = row as isize - drag.track as isize;
                let rows = rows.clamp(-(from.first as isize), (count - 1 - from.last) as isize);
                Some(TimeRange {
                    start,
                    end: start + (from.end - from.start),
                    first: from.first.saturating_add_signed(rows),
                    last: from.last.saturating_add_signed(rows),
                })
            }
        };
        if self.range.get() != range {
            self.range.set(range);
        }
        true
    }
    pub(super) fn range_release(&self) -> bool {
        let Some(drag) = self.range_drag.take() else {
            return false;
        };
        match drag.mode {
            // A click inside the range chooses the region there.
            RangeMode::Move { .. } if !drag.moved => {
                self.set_range(None);
                self.clip_press(drag.track, drag.start.x, 1);
                self.clip_release();
            }
            RangeMode::Move { from } => {
                let to = self.range.get();
                self.range.set(Some(from));
                if let Some(to) = to.filter(|to| *to != from) {
                    self.edit_range("Move range", to, |project| {
                        let copy = project.copy_range(from.tracks(), from.start, from.end);
                        project.clear_range(from.tracks(), from.start, from.end);
                        project.paste_range(to.first, to.start, &copy)
                    });
                }
            }
            // The pointer tool has moved the playhead already.
            RangeMode::Select { .. } if !drag.moved => {
                if self.tool.get() != 0 {
                    self.seek(self.snap_position(self.time_at(drag.start.x)));
                }
            }
            RangeMode::Select { .. } => {
                if let Some(range) = self.range.get() {
                    self.range_end
                        .set(timeline::seconds_input(self.frame_seconds(range.end)));
                    if self.model.borrow().audio.is_none() {
                        self.seek(self.frame_seconds(range.start));
                    }
                }
            }
        }
        self.changed();
        true
    }
    pub(super) fn cancel_range_drag(&self) -> bool {
        let Some(drag) = self.range_drag.take() else {
            return false;
        };
        self.set_range(match drag.mode {
            RangeMode::Move { from } => Some(from),
            RangeMode::Select { .. } => None,
        });
        true
    }

    /// Change the project and select `result`, unless the change fails.
    fn edit_range(
        &self,
        label: &str,
        result: TimeRange,
        change: impl FnOnce(&mut Project) -> Result<()>,
    ) -> bool {
        let version = self.model.borrow().version;
        self.edit(label, |m| {
            change(&mut m.project)?;
            m.clip = None;
            m.selected = result.first;
            m.selected_bus = None;
            Ok(())
        });
        let done = self.model.borrow().version != version;
        if done {
            self.set_range(Some(result));
        }
        done
    }
    fn needs_selection(&self) -> Option<TimeRange> {
        let range = self.selected_time();
        if range.is_none() {
            self.fail("Select a range or a region first");
        }
        range
    }
    pub(super) fn select_everything(&self) {
        let (count, end) = {
            let project = &self.model.borrow().project;
            (project.tracks.len(), project.duration())
        };
        if count > 0 && end > 0 {
            self.set_range(Some(TimeRange {
                start: 0,
                end,
                first: 0,
                last: count - 1,
            }));
        }
    }
    pub(super) fn copy_selection(&self) -> bool {
        let Some(range) = self.needs_selection() else {
            return false;
        };
        let copy = self
            .model
            .borrow()
            .project
            .copy_range(range.tracks(), range.start, range.end);
        if copy.is_empty() {
            self.fail("There is nothing in the range to copy");
            return false;
        }
        *self.range_copy.borrow_mut() = Some(copy);
        self.status.set("Copied".into());
        self.changed();
        true
    }
    pub(super) fn cut_selection(&self) {
        if self.busy() || !self.copy_selection() {
            return;
        }
        if let Some(range) = self.selected_time() {
            self.edit_range("Cut", range, |project| {
                project.clear_range(range.tracks(), range.start, range.end);
                Ok(())
            });
        }
    }
    /// Put the copy at the playhead, from the selected track down.
    pub(super) fn paste_selection(&self) {
        let Some(copy) = self.range_copy.borrow().clone() else {
            self.fail("Copy a range or a region before pasting");
            return;
        };
        let start = self.frame(self.playhead.get());
        let track = self.model.borrow().selected;
        self.paste_at("Paste", track, start, &copy);
    }
    fn paste_at(&self, label: &str, track: usize, start: u64, copy: &RangeCopy) {
        let result = TimeRange {
            start,
            end: start.saturating_add(copy.length),
            first: track,
            last: track + copy.tracks().max(1) - 1,
        };
        self.edit_range(label, result, |project| {
            project.paste_range(track, start, copy)
        });
    }
    /// Repeat the range right behind itself, or else copy the track.
    pub(super) fn duplicate_selection(&self) {
        let Some(range) = self.range.get() else {
            self.duplicate();
            return;
        };
        let copy = self
            .model
            .borrow()
            .project
            .copy_range(range.tracks(), range.start, range.end);
        self.paste_at("Duplicate range", range.first, range.end, &copy);
    }
    pub(super) fn delete_selection(&self) {
        match self.range.get() {
            Some(range) => {
                self.edit_range("Delete range", range, |project| {
                    project.clear_range(range.tracks(), range.start, range.end);
                    Ok(())
                });
            }
            None => self.delete(false),
        }
    }
    pub(super) fn split_selection(&self) {
        match self.range.get() {
            Some(range) => {
                self.edit_range("Split at range", range, |project| {
                    project.split_range(range.tracks(), range.start, range.end);
                    Ok(())
                });
            }
            None => self.split(),
        }
    }
    pub(super) fn zoom_selection(&self) {
        let Some(range) = self.needs_selection() else {
            return;
        };
        let [start, end] = [range.start, range.end].map(|frame| self.frame_seconds(frame));
        let span = ((end - start) * 1.1).clamp(0.05, 86400.);
        self.suspend_follow();
        self.view_span.set(span);
        self.view_start
            .set((start - (span - (end - start)) * 0.5).max(0.));
        self.refresh(true);
    }

    fn set_cycle(&self, label: &str, cycle: Cycle) {
        self.edit(label, |m| {
            m.project.cycle = Some(cycle);
            Ok(())
        });
        // Playback behind the loop would never get into it.
        let behind = self
            .model
            .borrow()
            .audio
            .as_ref()
            .is_some_and(|audio| audio.controls.position.load(Ordering::Relaxed) >= cycle.end);
        if cycle.enabled && behind {
            self.seek(self.frame_seconds(cycle.start));
        }
    }
    /// Loop the selected range. Without a new one, switch the loop on or off.
    pub(super) fn toggle_loop(&self) {
        let (current, whole) = {
            let project = &self.model.borrow().project;
            let bars = project.time_signature.beat_seconds(project.tempo)
                * f64::from(project.time_signature.numerator)
                * 4.
                * f64::from(project.sample_rate);
            let end = match project.duration() {
                0 => bars.round() as u64,
                end => end,
            };
            (project.cycle, (0, end))
        };
        let on = |(start, end)| Cycle {
            start,
            end,
            enabled: true,
        };
        let range = self.range.get().map(|range| (range.start, range.end));
        let next = match (range, current) {
            (Some(ends), Some(cycle)) if ends != (cycle.start, cycle.end) => on(ends),
            (_, Some(cycle)) => Cycle {
                enabled: !cycle.enabled,
                ..cycle
            },
            (_, None) => on(self
                .selected_time()
                .map_or(whole, |range| (range.start, range.end))),
        };
        self.set_cycle(if next.enabled { "Loop" } else { "Loop off" }, next);
    }

    fn cycle_press(&self, x: f32) {
        if self.busy() {
            return;
        }
        let place = |frame| {
            let at = (self.frame_seconds(frame) - self.view_start.get()) / self.view_span.get();
            at as f32 * self.timeline_width()
        };
        let mode = match self.cycle.get() {
            Some(cycle) if (x - place(cycle.start)).abs() < EDGE => CycleMode::Start(cycle),
            Some(cycle) if (x - place(cycle.end)).abs() < EDGE => CycleMode::End(cycle),
            Some(cycle) if cycle.contains(self.frame(self.time_at(x))) => CycleMode::Move(cycle),
            _ => CycleMode::New,
        };
        self.cycle_drag.set(Some(CycleDrag {
            mode,
            x,
            moved: false,
        }));
    }
    fn cycle_move(&self, x: f32) {
        let Some(mut drag) = self.cycle_drag.get() else {
            return;
        };
        if !drag.moved && (x - drag.x).abs() < SLOP {
            return;
        }
        drag.moved = true;
        self.cycle_drag.set(Some(drag));
        let time = self.time_at(x);
        let (fixed, enabled) = match drag.mode {
            CycleMode::New => (self.time_at(drag.x), true),
            CycleMode::Start(cycle) => (self.frame_seconds(cycle.end), cycle.enabled),
            CycleMode::End(cycle) => (self.frame_seconds(cycle.start), cycle.enabled),
            CycleMode::Move(cycle) => {
                let start = self.frame_seconds(cycle.start) + time - self.time_at(drag.x);
                let start = self.frame(self.snap_position(start.max(0.)));
                self.cycle.set(Some(Cycle {
                    start,
                    end: start + (cycle.end - cycle.start),
                    ..cycle
                }));
                return;
            }
        };
        // Only the end that moves goes to the grid.
        let fixed = match drag.mode {
            CycleMode::New => self.snap_position(fixed),
            _ => fixed,
        };
        let [a, b] = [fixed, self.snap_position(time)].map(|at| self.frame(at));
        if a != b {
            self.cycle.set(Some(Cycle {
                start: a.min(b),
                end: a.max(b),
                enabled,
            }));
        }
    }
    fn cycle_release(&self) {
        let Some(drag) = self.cycle_drag.take() else {
            return;
        };
        let shown = self.cycle.get();
        let saved = self.model.borrow().project.cycle;
        match shown {
            Some(cycle) if drag.moved && shown != saved => self.set_cycle("Set loop", cycle),
            Some(_) if !drag.moved && !matches!(drag.mode, CycleMode::New) => {
                if let Some(cycle) = saved {
                    let next = Cycle {
                        enabled: !cycle.enabled,
                        ..cycle
                    };
                    self.set_cycle(if next.enabled { "Loop" } else { "Loop off" }, next);
                }
            }
            _ => {}
        }
    }
    pub(super) fn cancel_cycle_drag(&self) -> bool {
        let dragging = self.cycle_drag.take().is_some();
        if dragging {
            self.cycle.set(self.model.borrow().project.cycle);
        }
        dragging
    }

    /// The strip with the loop, between the ruler and the tracks.
    pub(super) fn loop_row(&self, width: f32) -> AnyView {
        let (start, span) = (self.view_start.get(), self.view_span.get());
        let rate = f64::from(self.model.borrow().project.sample_rate);
        let cycle = self.cycle.clone();
        let bar = Drawing::new(move |ctx, size| {
            let palette = ColorPalette::current();
            ctx.fill_rect(
                Rect::from_xywh(0., 0., size.width, size.height),
                palette.text_primary().with_opacity(0.04),
            );
            let Some(cycle) = cycle.get() else {
                return;
            };
            let x = |frame: u64| {
                let at = (frame as f64 / rate - start) / span * f64::from(size.width);
                at.clamp(-8., f64::from(size.width) + 8.) as f32
            };
            let (left, right) = (x(cycle.start), x(cycle.end));
            let color = if cycle.enabled {
                palette.primary()
            } else {
                palette.text_primary().with_opacity(0.28)
            };
            ctx.fill_rounded_rect(
                Rect::from_xywh(left, 2., (right - left).max(2.), size.height - 4.),
                3.,
                color,
            );
        })
        .redraw_on(&self.cycle)
        .accessibility_hidden(true);
        let s = self.clone();
        let strip = bar
            .frame(width, LOOP)
            .clip()
            .on_drag_gesture(
                DragGesture::new().minimum_distance(0.),
                move |drag| match drag.phase {
                    GesturePhase::Started => {
                        s.cycle_press(drag.start.x);
                        s.cycle_move(drag.location.x);
                    }
                    GesturePhase::Moved => s.cycle_move(drag.location.x),
                    GesturePhase::Ended => s.cycle_release(),
                    _ => {
                        s.cancel_cycle_drag();
                    }
                },
            )
            .accessibility_label("Loop range")
            .help(
                "Drag to set the loop, its ends or its place. Click it to switch it on or off · L",
            );
        AnyView::new(
            row! {
                row! { Spacer::new(), theme::caption("Loop").font_size(10.) }
                    .padding_insets(EdgeInsets::new(0., 0., 8., 0.))
                    .frame(HEADER, LOOP),
                strip
            }
            .spacing(0.)
            .frame_height(LOOP),
        )
    }

    /// What can be done to the range, for a right click on the tracks.
    pub(super) fn range_menu(&self) -> Menu {
        let selected = self.range.get().is_some();
        let item = |title: &str, shortcut: &str, enabled: bool, action: fn(&Self)| {
            let s = self.clone();
            MenuItemContent::new(title)
                .shortcut(shortcut)
                .enabled(enabled)
                .callback(move || action(&s))
        };
        let copied = self.range_copy.borrow().is_some();
        Menu::new(vec![
            item("Cut range", "⌘X", selected, Self::cut_selection),
            item("Copy range", "⌘C", selected, |s| {
                s.copy_selection();
            }),
            item("Paste at playhead", "⌘V", copied, Self::paste_selection),
            item("Duplicate range", "⌘D", selected, Self::duplicate_selection),
            item("Delete range", "⌫", selected, Self::delete_selection),
            MenuItemContent::separator(),
            item("Split at both ends", "S", selected, Self::split_selection),
            item("Loop range", "L", selected, Self::toggle_loop),
            item("Zoom to range", "Z", selected, Self::zoom_selection),
            MenuItemContent::separator(),
            item("Select all", "⌘A", true, Self::select_everything),
        ])
        .width(230.)
    }
}
