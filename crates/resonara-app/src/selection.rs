//! Tools of the arrangement, groups of selected regions, and the cycle in the
//! ruler.
use super::*;
use crate::theme::{self, CYCLE};
use resonara_core::{Cycle, RegionCopy, RegionId};
use scarlet_ui::event::KeyModifiers;

/// How far the pointer moves before a press becomes a drag.
pub(super) const SLOP: f32 = 3.;
/// How close to an end of the cycle a press moves that end.
const EDGE: f32 = 6.;

/// What a click on the tracks does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool {
    Pointer,
    Scissors,
    Eraser,
}
impl Tool {
    pub const ALL: [Self; 3] = [Self::Pointer, Self::Scissors, Self::Eraser];
    pub fn name(self) -> &'static str {
        match self {
            Self::Pointer => "Pointer",
            Self::Scissors => "Scissors",
            Self::Eraser => "Eraser",
        }
    }
    /// The key that chooses it while the menu of the tools is open.
    pub fn key(self) -> char {
        match self {
            Self::Pointer => 't',
            Self::Scissors => 'i',
            Self::Eraser => 'e',
        }
    }
}

/// A rectangle drawn around regions: seconds, and pixels from the top of the
/// first track.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Marquee {
    from: f64,
    to: f64,
    top: f32,
    bottom: f32,
}
pub(super) struct MarqueeDrag {
    track: usize,
    start: Point,
    moved: bool,
    /// Selected before, and kept.
    base: Vec<RegionId>,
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

/// The part of the rectangle on one track.
pub(super) fn marquee_shade(
    marquee: State<Option<Marquee>>,
    index: usize,
    start: f64,
    span: f64,
) -> impl View + Clone {
    let shown = marquee.clone();
    Drawing::new(move |ctx, size| {
        let Some(area) = shown.get() else { return };
        let offset = index as f32 * size.height;
        let (top, bottom) = (area.top - offset, area.bottom - offset);
        if bottom < 0. || top > size.height {
            return;
        }
        let x = |at: f64| {
            let x = (at - start) / span * f64::from(size.width);
            x.clamp(-4., f64::from(size.width) + 4.) as f32
        };
        let (left, right) = (x(area.from), x(area.to));
        let ink = ColorPalette::current().text_primary();
        let (from, to) = (top.max(0.), bottom.min(size.height));
        ctx.fill_rect(
            Rect::from_xywh(left, from, right - left, to - from),
            ink.with_opacity(0.08),
        );
        let edge = ink.with_opacity(0.6);
        for x in [left, right - 1.] {
            ctx.fill_rect(Rect::from_xywh(x, from, 1., to - from), edge);
        }
        for y in [top, bottom - 1.] {
            if (0. ..size.height).contains(&y) {
                ctx.fill_rect(Rect::from_xywh(left, y, right - left, 1.), edge);
            }
        }
    })
    .redraw_on(&marquee)
    .accessibility_hidden(true)
}

/// The cycle, in the upper part of the ruler.
pub(super) fn cycle_bar(
    cycle: State<Option<Cycle>>,
    start: f64,
    span: f64,
    rate: u32,
) -> impl View + Clone {
    let shown = cycle.clone();
    Drawing::new(move |ctx, size| {
        let palette = ColorPalette::current();
        ctx.fill_rect(
            Rect::from_xywh(0., 0., size.width, CYCLE),
            palette.text_primary().with_opacity(0.04),
        );
        let Some(cycle) = shown.get() else { return };
        let x = |frame: u64| {
            let at = (frame as f64 / f64::from(rate) - start) / span * f64::from(size.width);
            at.clamp(-8., f64::from(size.width) + 8.) as f32
        };
        let (left, right) = (x(cycle.start), x(cycle.end));
        let color = if cycle.enabled {
            palette.primary().with_opacity(0.75)
        } else {
            palette.text_primary().with_opacity(0.16)
        };
        ctx.fill_rounded_rect(
            Rect::from_xywh(left, 0., (right - left).max(2.), CYCLE),
            3.,
            color,
        );
    })
    .redraw_on(&cycle)
    .accessibility_hidden(true)
}

impl Model {
    /// The selected regions: those of a group, or the one that is shown in the
    /// inspector and the editor, which belongs to every group.
    pub(super) fn chosen(&self) -> Vec<RegionId> {
        let Some(clip) = self.clip else {
            return vec![];
        };
        let first = (self.selected, clip);
        if self.group.contains(&first) {
            self.group.clone()
        } else {
            vec![first]
        }
    }
    fn choose_group(&mut self, group: Vec<RegionId>) {
        if let Some(&(track, clip)) = group.first() {
            self.selected = track;
            self.selected_bus = None;
            self.clip = Some(clip);
        } else {
            self.clip = None;
        }
        self.group = group;
    }
}

impl Daw {
    pub(super) fn time_at(&self, x: f32) -> f64 {
        let width = f64::from(self.timeline_width());
        (self.view_start.get() + f64::from(x) / width * self.view_span.get()).max(0.)
    }
    fn frame(&self, seconds: f64) -> u64 {
        (seconds * f64::from(self.model.borrow().project.sample_rate)).round() as u64
    }
    fn frame_seconds(&self, frame: u64) -> f64 {
        frame as f64 / f64::from(self.model.borrow().project.sample_rate)
    }
    pub(super) fn refresh_cycle(&self, m: &Model) {
        if self.cycle_drag.get().is_none() && self.cycle.get() != m.project.cycle {
            self.cycle.set(m.project.cycle);
        }
    }

    /// The tool of the pointer, which Command changes while it is held.
    pub(super) fn tool_with(&self, modifiers: KeyModifiers) -> Tool {
        if modifiers.super_key || modifiers.control {
            self.command_tool.get()
        } else {
            self.tool.get()
        }
    }
    pub(super) fn use_tool(&self, tool: Tool) {
        if self.tool_menu.get().is_some() {
            self.tool_menu.set(None);
            self.focus.set(true);
        }
        self.tool.set(tool);
        self.preview_cut(None, Tool::Pointer);
    }
    /// The button with a menu for one of the two tools.
    pub(super) fn tool_button(&self, command: bool) -> AnyView {
        let state = if command {
            &self.command_tool
        } else {
            &self.tool
        };
        let (open, menu) = (self.tool_menu.clone(), self.clone());
        let shown = self.tool_menu.bind_map(
            move |current| *current == Some(command),
            move |current, on| {
                if on {
                    *current = Some(command);
                } else if *current == Some(command) {
                    *current = None;
                }
            },
        );
        let name = state.get().name();
        let text = if command {
            format!("⌘ {name}")
        } else {
            name.to_owned()
        };
        AnyView::new(
            row! {
                Text::new(text).font_size(12.),
                IconView::new(Icon::ChevronDown).size(IconSize::Small).color(SystemColor::TextSecondary)
            }
            .spacing(4.)
            .padding_insets(EdgeInsets::new(8., 0., 5., 0.))
            .frame_height(24.)
            .background(SystemColor::Text.with_opacity(0.05))
            .clip_radius(theme::CONTROL_RADIUS)
            .on_click(move || open.set(Some(command)))
            .popover(shown, move || {
                let items = Tool::ALL
                    .into_iter()
                    .map(|tool| {
                        let s = menu.clone();
                        let state = if command { &menu.command_tool } else { &menu.tool };
                        let item = MenuItemContent::new(tool.name()).checked(state.get() == tool);
                        let key = tool.key().to_ascii_uppercase().to_string();
                        item.shortcut(key).callback(move || {
                            if command {
                                s.tool_menu.set(None);
                                s.command_tool.set(tool);
                            } else {
                                s.use_tool(tool);
                            }
                        })
                    })
                    .collect();
                // The menu has the keyboard while it is open.
                let mut content = AnyView::new(Menu::new(items).width(170.));
                for tool in Tool::ALL {
                    let s = menu.clone();
                    let key = Shortcut::key(KeyCode::Char(tool.key()));
                    content = AnyView::new(content.on_shortcut(key, move || {
                        if command {
                            s.tool_menu.set(None);
                            s.command_tool.set(tool);
                        } else {
                            s.use_tool(tool);
                        }
                    }));
                }
                content
            })
            .help(if command { "Tool while Command is held" } else { "Tool of the pointer · T" })
            .accessibility_label(if command { "Command-click tool" } else { "Left-click tool" }),
        )
    }

    /// The region under the pointer.
    fn region_at(&self, track: usize, x: f32) -> Option<RegionId> {
        let frame = self.frame(self.time_at(x));
        let m = self.model.borrow();
        m.project
            .regions()
            .filter(|id| id.0 == track)
            .filter(|id| {
                m.project
                    .region_span(*id)
                    .is_some_and(|(start, end)| (start..=end).contains(&frame))
            })
            .last()
    }
    fn set_group(&self, group: Vec<RegionId>) {
        if self.model.borrow().chosen() != group {
            self.model.borrow_mut().choose_group(group);
            self.refresh(true);
        }
    }

    /// A press on the timeline of a track.
    pub(super) fn lane_press(&self, track: usize, at: Point, clicks: u32, keys: KeyModifiers) {
        if self.busy() || track >= self.model.borrow().project.tracks.len() {
            return;
        }
        let hit = self.region_at(track, at.x);
        match self.tool_with(keys) {
            Tool::Pointer => {}
            Tool::Scissors => {
                self.cut_press(track, at.x);
                self.preview_cut(Some((track, at.x)), Tool::Scissors);
                return;
            }
            Tool::Eraser => {
                self.finish_mix();
                self.focus.set(true);
                if let Some(region) = hit {
                    let chosen = self.model.borrow().chosen();
                    self.set_group(if chosen.contains(&region) {
                        chosen
                    } else {
                        vec![region]
                    });
                    self.delete_selection();
                }
                return;
            }
        }
        if let Some(region) = hit {
            if keys.shift {
                self.finish_mix();
                self.focus.set(true);
                let mut group = self.model.borrow().chosen();
                match group.iter().position(|id| *id == region) {
                    Some(place) => {
                        group.remove(place);
                    }
                    None => group.push(region),
                }
                self.set_group(group);
            } else {
                self.clip_press(track, at.x, clicks);
            }
            return;
        }
        self.finish_mix();
        self.focus.set(true);
        let base = if keys.shift {
            self.model.borrow().chosen()
        } else {
            self.choose(track, None);
            vec![]
        };
        *self.marquee_drag.borrow_mut() = Some(MarqueeDrag {
            track,
            start: at,
            moved: false,
            base,
        });
    }
    /// The pointer moved, relative to the track of the press.
    pub(super) fn lane_move(&self, at: Point, keys: KeyModifiers) -> bool {
        let row = self.row.get();
        let (area, mut group) = {
            let mut drag = self.marquee_drag.borrow_mut();
            let Some(drag) = drag.as_mut() else {
                drop(drag);
                return self.clip_drag(at.x, (at.y / row).floor() as isize, keys.alt);
            };
            let (dx, dy) = (at.x - drag.start.x, at.y - drag.start.y);
            if !drag.moved && dx.abs() < SLOP && dy.abs() < SLOP {
                return true;
            }
            drag.moved = true;
            let times = [drag.start.x, at.x].map(|x| self.time_at(x));
            let top = drag.track as f32 * row;
            let heights = [drag.start.y, at.y].map(|y| top + y);
            let area = Marquee {
                from: times[0].min(times[1]),
                to: times[0].max(times[1]),
                top: heights[0].min(heights[1]),
                bottom: heights[0].max(heights[1]),
            };
            (area, drag.base.clone())
        };
        self.marquee.set(Some(area));
        let [from, to] = [area.from, area.to].map(|at| self.frame(at));
        {
            let m = self.model.borrow();
            for id in m.project.regions() {
                let top = id.0 as f32 * row;
                let touched = top < area.bottom
                    && top + row > area.top
                    && m.project
                        .region_span(id)
                        .is_some_and(|(start, end)| start < to && end > from);
                if touched && !group.contains(&id) {
                    group.push(id);
                }
            }
        }
        self.set_group(group);
        true
    }
    pub(super) fn lane_release(&self) -> bool {
        let Some(drag) = self.marquee_drag.take() else {
            return self.clip_release();
        };
        self.marquee.set(None);
        if !drag.moved && drag.base.is_empty() {
            self.seek(self.snap_position(self.time_at(drag.start.x)));
        }
        true
    }
    /// Whether there was a rectangle to give up.
    pub(super) fn cancel_marquee(&self) -> bool {
        let Some(drag) = self.marquee_drag.take() else {
            return false;
        };
        self.marquee.set(None);
        self.set_group(drag.base);
        true
    }
    /// A right click works on the region under it.
    pub(super) fn menu_press(&self, track: usize, x: f32) {
        if self.busy() {
            return;
        }
        match self.region_at(track, x) {
            Some(region) if !self.model.borrow().chosen().contains(&region) => {
                self.set_group(vec![region])
            }
            Some(_) => {}
            None => self.choose(track, None),
        }
    }

    fn needs_selection(&self) -> Option<Vec<RegionId>> {
        let chosen = self.model.borrow().chosen();
        if chosen.is_empty() {
            self.fail("Select a region first");
            return None;
        }
        Some(chosen)
    }
    fn selected_span(&self) -> Option<(u64, u64)> {
        let m = self.model.borrow();
        m.project.regions_span(&m.chosen())
    }
    pub(super) fn select_everything(&self) {
        let all = self.model.borrow().project.regions().collect();
        self.set_group(all);
    }
    pub(super) fn copy_selection(&self) -> bool {
        let Some(chosen) = self.needs_selection() else {
            return false;
        };
        let copy = self.model.borrow().project.copy_regions(&chosen);
        *self.region_copy.borrow_mut() = copy;
        self.status.set("Copied".into());
        true
    }
    pub(super) fn cut_selection(&self) {
        if !self.busy() && self.copy_selection() {
            self.delete_selection();
        }
    }
    /// Put the copy at the playhead, from the selected track down.
    pub(super) fn paste_selection(&self) {
        let Some(copy) = self.region_copy.borrow().clone() else {
            self.fail("Copy a region before pasting");
            return;
        };
        let start = self.frame(self.playhead.get());
        let track = self.model.borrow().selected;
        self.paste_at("Paste", track, start, &copy);
    }
    fn paste_at(&self, label: &str, track: usize, start: u64, copy: &RegionCopy) {
        self.edit(label, |m| {
            let group = m.project.paste_regions(track, start, copy)?;
            m.choose_group(group);
            Ok(())
        });
    }
    /// The selected regions once more, right behind themselves.
    pub(super) fn repeat_selection(&self) {
        let Some(chosen) = self.needs_selection() else {
            return;
        };
        let (copy, end) = {
            let project = &self.model.borrow().project;
            (project.copy_regions(&chosen), project.regions_span(&chosen))
        };
        let top = chosen.iter().map(|id| id.0).min();
        if let (Some(copy), Some((_, end)), Some(top)) = (copy, end, top) {
            self.paste_at("Repeat", top, end, &copy);
        }
    }
    pub(super) fn delete_selection(&self) {
        let chosen = self.model.borrow().chosen();
        if chosen.len() < 2 {
            self.delete(false);
            return;
        }
        self.edit("Delete regions", |m| {
            m.project.remove_regions(&chosen);
            m.clip = None;
            Ok(())
        });
    }
    /// Show the selected regions, or everything when they are shown already.
    pub(super) fn zoom_selection(&self) {
        let before = (self.view_start.get(), self.view_span.get());
        if let Some((start, end)) = self.selected_span() {
            let [start, end] = [start, end].map(|frame| self.frame_seconds(frame));
            let span = ((end - start) * 1.1).clamp(0.05, 86400.);
            let from = (start - (span - (end - start)) * 0.5).max(0.);
            if before != (from, span) {
                self.suspend_follow();
                self.view_span.set(span);
                self.view_start.set(from);
                self.refresh(true);
                return;
            }
        }
        self.fit();
    }

    fn set_cycle(&self, cycle: Cycle) {
        self.edit("Set cycle", |m| {
            let group = m.chosen();
            m.project.cycle = Some(cycle);
            m.group = group;
            Ok(())
        });
        // Playback behind the cycle would never get into it.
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
    /// Switch the cycle on or off. The first one is the selection, or else
    /// everything.
    pub(super) fn toggle_cycle(&self) {
        let current = self.model.borrow().project.cycle;
        match current {
            Some(cycle) => self.set_cycle(Cycle {
                enabled: !cycle.enabled,
                ..cycle
            }),
            None => self.cycle_selection(),
        }
    }
    /// Repeat the selected regions.
    pub(super) fn cycle_selection(&self) {
        let (start, end) = self.selected_span().unwrap_or_else(|| {
            let project = &self.model.borrow().project;
            let bar = project.time_signature.beat_seconds(project.tempo)
                * f64::from(project.time_signature.numerator);
            let end = match project.duration() {
                0 => (bar * 4. * f64::from(project.sample_rate)).round() as u64,
                end => end,
            };
            (0, end)
        });
        self.set_cycle(Cycle {
            start,
            end,
            enabled: true,
        });
    }

    pub(super) fn cycle_press(&self, x: f32) {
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
    pub(super) fn cycle_move(&self, x: f32) {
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
    pub(super) fn cycle_release(&self) {
        let Some(drag) = self.cycle_drag.take() else {
            return;
        };
        let shown = self.cycle.get();
        let saved = self.model.borrow().project.cycle;
        match shown {
            Some(cycle) if drag.moved && shown != saved => self.set_cycle(cycle),
            Some(_) if !drag.moved && !matches!(drag.mode, CycleMode::New) => {
                if let Some(cycle) = saved {
                    self.set_cycle(Cycle {
                        enabled: !cycle.enabled,
                        ..cycle
                    });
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

    /// What can be done to the selected regions, for a right click on the tracks.
    pub(super) fn region_menu(&self) -> Menu {
        let item = |title: &str, shortcut: &str, action: fn(&Self)| {
            let s = self.clone();
            MenuItemContent::new(title)
                .shortcut(shortcut)
                .callback(move || action(&s))
        };
        Menu::new(vec![
            item("Cut", "⌘X", Self::cut_selection),
            item("Copy", "⌘C", |s| {
                s.copy_selection();
            }),
            item("Paste at playhead", "⌘V", Self::paste_selection),
            item("Repeat", "⌘R", Self::repeat_selection),
            item("Delete", "⌫", Self::delete_selection),
            MenuItemContent::separator(),
            item("Split at playhead", "⌘T", Self::split),
            item("Set cycle to regions", "⌘U", Self::cycle_selection),
            item("Zoom to regions", "Z", Self::zoom_selection),
            MenuItemContent::separator(),
            item("Select all", "⌘A", Self::select_everything),
        ])
        .width(230.)
    }
}
