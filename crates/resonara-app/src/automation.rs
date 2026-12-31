//! Automation in the arrangement: a line over the regions of each track, whose
//! points are set with the pointer.
use super::*;
use crate::theme;
use crate::widgets::lit;
use resonara_core::{AutomationLane, AutomationPoint, AutomationTarget, Track};

/// The line moves below the names of the regions.
const TOP: f32 = 30.;
const BOTTOM: f32 = 10.;
/// Where the names end, and how far the regions stay above the end of the row.
const NAMES: f32 = 24.;
const BASE: f32 = 6.;
/// Points this far from the next one show their value.
const LABEL: f32 = 52.;
/// What the controls of the automation add to the height of a track.
pub(super) const CONTROLS: f32 = 28.;
/// How near the pointer has to be to a point, or to the line.
const NEAR: f32 = 7.;
/// Levels this near to 0 dB, and pans this near to the center, become exact.
const CATCH: f32 = 2.5;

/// A point that is being moved.
pub(super) struct PointDrag {
    track: usize,
    target: AutomationTarget,
    index: usize,
    start: Point,
    moved: bool,
    before: Snapshot,
}

pub(super) fn target_name(target: AutomationTarget) -> &'static str {
    match target {
        AutomationTarget::Volume => "Volume",
        AutomationTarget::Pan => "Pan",
    }
}

fn value_text(target: AutomationTarget, value: f32) -> String {
    match target {
        AutomationTarget::Volume => theme::db(value),
        AutomationTarget::Pan => theme::pan(value),
    }
}

fn mixer_value(track: &Track, target: AutomationTarget) -> f32 {
    match target {
        AutomationTarget::Volume => track.gain,
        AutomationTarget::Pan => track.pan,
    }
}

/// The gain and the pan of a track at a frame: of its automation, or else of the
/// mixer.
pub(super) fn track_level(track: &Track, frame: f64) -> (f32, f32) {
    let value = |target| {
        track
            .automation(target)
            .and_then(|lane| lane.value_at(frame))
            .unwrap_or_else(|| mixer_value(track, target))
    };
    (
        value(AutomationTarget::Volume),
        value(AutomationTarget::Pan),
    )
}

fn find(track: &Track, target: AutomationTarget) -> Option<&AutomationLane> {
    track.automation.iter().find(|lane| lane.target == target)
}

/// The lane of a target, made if there is none.
fn lane_mut(track: &mut Track, target: AutomationTarget) -> &mut AutomationLane {
    let index = match track.automation.iter().position(|l| l.target == target) {
        Some(index) => index,
        None => {
            track.automation.push(AutomationLane::new(target));
            track.automation.len() - 1
        }
    };
    &mut track.automation[index]
}

fn y_of(height: f32, row: f32) -> f32 {
    TOP + (1. - height) * (row - TOP - BOTTOM)
}

fn height_of(target: AutomationTarget, y: f32, row: f32) -> f32 {
    let rest = match target {
        AutomationTarget::Volume => target.height(1.),
        AutomationTarget::Pan => 0.5,
    };
    if (y - y_of(rest, row)).abs() < CATCH {
        return rest;
    }
    (1. - (y - TOP) / (row - TOP - BOTTOM)).clamp(0., 1.)
}

impl Channel {
    /// Show a level in every control and text of the channel.
    pub(super) fn show_level(&self, gain: f32, pan: f32) {
        if self.gain.get() != gain {
            self.gain.set(gain);
        }
        let normalized = scale::gain_to_fraction(gain);
        if self.gain_normalized.get() != normalized {
            self.gain_normalized.set(normalized);
        }
        if self.pan.get() != pan {
            self.pan.set(pan);
        }
        for (state, text) in [
            (&self.gain_text, theme::db(gain)),
            (&self.pan_text, theme::pan(pan)),
        ] {
            if state.get() != text {
                state.set(text);
            }
        }
    }
}

impl Daw {
    /// Let the controls of automated tracks follow the playhead.
    pub(super) fn follow_automation(&self, m: &Model, seconds: f64) {
        let frame = seconds * f64::from(m.project.sample_rate);
        for (track, channel) in m.project.tracks.iter().zip(&m.channels) {
            if track.automation.iter().any(|lane| lane.enabled) {
                let (gain, pan) = track_level(track, frame);
                channel.show_level(gain, pan);
            }
        }
    }

    pub(super) fn toggle_automation(&self) {
        self.cancel_point_drag();
        let shown = !self.automation_shown.get();
        self.automation_shown.set(shown);
        let row = self.row.get() + if shown { CONTROLS } else { -CONTROLS };
        self.row.set(row.clamp(theme::ROW_MIN, theme::ROW_MAX));
        self.hover_lane(None, Default::default());
        self.refresh(true);
    }

    /// Whether automation sets a value of the mixer, which a control then cannot
    /// change. Tells so.
    pub(super) fn automated(&self, track: usize, target: AutomationTarget) -> bool {
        let automated = self
            .model
            .borrow()
            .project
            .tracks
            .get(track)
            .is_some_and(|t| t.automation(target).is_some());
        if automated && self.toasts.get().is_empty() {
            self.warn(format!(
                "{} follows the automation of the track · A shows it",
                target_name(target)
            ));
        }
        automated
    }

    fn lane_target(&self, track: usize) -> AutomationTarget {
        self.model.borrow().channels[track].automation.get()
    }

    fn lane_x(&self, frame: u64) -> f32 {
        let rate = f64::from(self.model.borrow().project.sample_rate);
        ((frame as f64 / rate - self.view_start.get()) / self.view_span.get()
            * f64::from(self.timeline_width())) as f32
    }

    pub(super) fn point_press(&self, track: usize, at: Point, clicks: u32, keys: KeyModifiers) {
        if self.busy() || track >= self.model.borrow().project.tracks.len() {
            return;
        }
        self.finish_mix();
        self.focus.set(true);
        self.choose(track, None);
        let target = self.lane_target(track);
        let row = self.row.get();
        let points = {
            let m = self.model.borrow();
            find(&m.project.tracks[track], target).map_or_else(Vec::new, |lane| lane.points.clone())
        };
        let distance = |point: &AutomationPoint| {
            let y = y_of(target.height(point.value), row);
            (self.lane_x(point.at) - at.x).hypot(y - at.y)
        };
        let hit = (0..points.len())
            .filter(|&index| distance(&points[index]) <= NEAR)
            .min_by(|&a, &b| distance(&points[a]).total_cmp(&distance(&points[b])));
        let erasing = self.tool_with(keys) == selection::Tool::Eraser;
        if let Some(index) = hit
            && (erasing || clicks >= 2 && !self.point_made.get())
        {
            self.edit("Delete automation point", |m| {
                lane_mut(&mut m.project.tracks[track], target)
                    .points
                    .remove(index);
                Ok(())
            });
            return;
        }
        if erasing {
            return;
        }
        if clicks < 2 {
            self.point_made.set(hit.is_none());
        }
        let frame = {
            let rate = f64::from(self.model.borrow().project.sample_rate);
            (self.time_at(at.x) * rate).round() as u64
        };
        let mut m = self.model.borrow_mut();
        let before = Self::snapshot(&m);
        let item = &mut m.project.tracks[track];
        let resting = mixer_value(item, target);
        let index = hit.unwrap_or_else(|| {
            let lane = lane_mut(item, target);
            // On the line, a new point changes nothing until it is moved.
            let current = lane.value_at(frame as f64).unwrap_or(resting);
            let near = (y_of(target.height(current), row) - at.y).abs() <= NEAR;
            let value = if near {
                current
            } else {
                target.value(height_of(target, at.y, row))
            };
            let index = lane.points.partition_point(|point| point.at <= frame);
            lane.enabled = true;
            lane.points
                .insert(index, AutomationPoint { at: frame, value });
            index
        });
        drop(m);
        *self.point_drag.borrow_mut() = Some(PointDrag {
            track,
            target,
            index,
            start: at,
            moved: false,
            before,
        });
        self.refresh(false);
    }

    pub(super) fn point_move(&self, at: Point) -> bool {
        let mut drag = self.point_drag.borrow_mut();
        let Some(drag) = drag.as_mut() else {
            return false;
        };
        if !drag.moved && (at.x - drag.start.x).abs() < 2. && (at.y - drag.start.y).abs() < 2. {
            return true;
        }
        drag.moved = true;
        let row = self.row.get();
        let rate = f64::from(self.model.borrow().project.sample_rate);
        let frame = (self.time_at(at.x) * rate).round() as u64;
        {
            let mut m = self.model.borrow_mut();
            let points = &mut lane_mut(&mut m.project.tracks[drag.track], drag.target).points;
            // A point stays between its neighbours.
            let from = drag.index.checked_sub(1).map_or(0, |i| points[i].at);
            let to = points.get(drag.index + 1).map_or(u64::MAX, |next| next.at);
            points[drag.index] = AutomationPoint {
                at: frame.clamp(from, to),
                value: drag.target.value(height_of(drag.target, at.y, row)),
            };
        }
        self.refresh(false);
        true
    }

    pub(super) fn point_release(&self) -> bool {
        let Some(drag) = self.point_drag.take() else {
            return false;
        };
        let mut m = self.model.borrow_mut();
        let changed = m.project.tracks[drag.track].automation
            != drag.before.project.tracks[drag.track].automation;
        let mut failed = None;
        if changed {
            match Self::sync_audio(&mut m) {
                Ok(()) => Self::history(&mut m, drag.before, "Edit automation"),
                Err(error) => {
                    Self::restore(&mut m, drag.before);
                    failed = Some(error);
                }
            }
        }
        drop(m);
        self.refresh(false);
        if let Some(error) = failed {
            self.fail(format!("Could not edit automation: {error}"));
        }
        true
    }

    /// Whether there was a point to put back.
    pub(super) fn cancel_point_drag(&self) -> bool {
        let Some(drag) = self.point_drag.take() else {
            return false;
        };
        Self::restore(&mut self.model.borrow_mut(), drag.before);
        self.refresh(false);
        true
    }

    /// The part of a track header that sets what is automated.
    pub(super) fn automation_controls(&self, index: usize) -> AnyView {
        let m = self.model.borrow();
        let track = &m.project.tracks[index];
        let channel = &m.channels[index];
        let target = channel.automation.get();
        let lane = find(track, target);
        let drawn = lane.is_some_and(|lane| !lane.points.is_empty());
        let on = drawn && lane.is_some_and(|lane| lane.enabled);
        let (read, open, menu) = (self.clone(), self.clone(), self.clone());
        let choice = channel.automation.clone();
        let shown = self.automation_choice.bind_map(
            move |current| *current == Some(index),
            move |current, on| *current = on.then_some(index),
        );
        AnyView::new(
            row! {
                lit::lit_text("Read", on, SystemColor::Green, move || {
                    if drawn {
                        read.edit("Switch automation", |m| {
                            let lane = lane_mut(&mut m.project.tracks[index], target);
                            lane.enabled = !lane.enabled;
                            Ok(())
                        });
                    }
                })
                .frame(42., 22.)
                .help("Read the automation. Otherwise the mixer sets the value")
                .accessibility_label(format!("Automation of {}", track.name)),
                row! {
                    Text::new(target_name(target)).font_size(11.),
                    Spacer::new(),
                    IconView::new(Icon::ChevronDown)
                        .size(IconSize::Small)
                        .color(SystemColor::TextSecondary)
                }
                .padding_insets(EdgeInsets::new(8., 0., 5., 0.))
                .frame(86., 22.)
                .background(SystemColor::Text.with_opacity(0.05))
                .clip_radius(theme::CONTROL_RADIUS)
                .on_click(move || open.automation_choice.set(Some(index)))
                .accessibility_label(format!("Automated value of {}", track.name))
                .popover(shown, move || {
                    let items = [AutomationTarget::Volume, AutomationTarget::Pan]
                        .into_iter()
                        .map(|target| {
                            let (s, choice) = (menu.clone(), choice.clone());
                            MenuItemContent::new(target_name(target))
                                .checked(choice.get() == target)
                                .callback(move || {
                                    choice.set(target);
                                    s.automation_choice.set(None);
                                    s.changed();
                                })
                        });
                    Menu::new(items.collect())
                }),
                Text::from_state(match target {
                    AutomationTarget::Volume => channel.gain_text.clone(),
                    AutomationTarget::Pan => channel.pan_text.clone(),
                })
                .font_size(10.)
                .monospaced_digits()
                .tone(TextTone::Secondary)
                .alignment(Alignment::Trailing)
                .frame(50., 22.)
            }
            .spacing(5.),
        )
    }

    /// The line and the points of a track, over its regions.
    pub(super) fn automation_layers(&self, index: usize, width: f32) -> Vec<Box<dyn View>> {
        let row = self.row.get();
        let m = self.model.borrow();
        let track = &m.project.tracks[index];
        let target = m.channels[index].automation.get();
        let lane = find(track, target).filter(|lane| !lane.points.is_empty());
        let active = lane.is_some_and(|lane| lane.enabled);
        let points: Vec<Point> = lane.map_or_else(Vec::new, |lane| {
            let place = |p: &AutomationPoint| {
                Point::new(self.lane_x(p.at), y_of(target.height(p.value), row))
            };
            lane.points.iter().map(place).collect()
        });
        let resting = y_of(target.height(mixer_value(track, target)), row);
        let held = self
            .point_drag
            .borrow()
            .as_ref()
            .filter(|drag| drag.track == index)
            .map(|drag| drag.index);
        let label = held.and_then(|held| {
            let value = lane?.points.get(held)?.value;
            Some((points[held], value_text(target, value)))
        });
        let texts: Vec<String> = lane.map_or_else(Vec::new, |lane| {
            let text = |p: &AutomationPoint| value_text(target, p.value);
            lane.points.iter().map(text).collect()
        });
        let color = theme::track_color(index);
        let line = Drawing::new(move |ctx, size| {
            let palette = ColorPalette::current();
            // The waveform steps back behind the line.
            ctx.fill_rect(
                Rect::from_xywh(0., NAMES, size.width, size.height - NAMES),
                palette.background().with_opacity(0.6),
            );
            let color = color.resolve(&palette);
            // Without points this is only where the control of the mixer is.
            let ink = if active {
                palette.text_primary().with_opacity(0.25).blend_over(color)
            } else {
                palette.text_primary().with_opacity(0.22)
            };
            let base = size.height - BASE;
            // The visible part of the line. Far ends would lose precision.
            let mut shown: Vec<Point> = Vec::new();
            let mut from = Point::new(0., points.first().map_or(resting, |p| p.y));
            let end = Point::new(size.width, points.last().map_or(resting, |p| p.y));
            for to in points.iter().copied().chain([end]) {
                if to.x >= 0. && from.x <= size.width && to.x >= from.x {
                    let cut = |x: f32| {
                        let share = (x - from.x) / (to.x - from.x).max(f32::EPSILON);
                        Point::new(x, from.y + (to.y - from.y) * share)
                    };
                    let a = if from.x < 0. { cut(0.) } else { from };
                    let b = if to.x > size.width {
                        cut(size.width)
                    } else {
                        to
                    };
                    shown.extend([a, b]);
                }
                from = to;
            }
            shown.dedup();
            if let (true, [first, .., last]) = (active, &shown[..]) {
                let mut area = shown.clone();
                area.extend([Point::new(last.x, base), Point::new(first.x, base)]);
                ctx.fill_path(area, color.with_opacity(0.2));
            }
            for pair in shown.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if a.y == b.y {
                    ctx.fill_rect(Rect::from_xywh(a.x, a.y - 0.75, b.x - a.x, 1.5), ink);
                } else {
                    ctx.draw_line(a, b, 1.5, ink);
                }
            }
            for (place, point) in points.iter().enumerate() {
                if point.x < -NEAR || point.x > size.width + NEAR {
                    continue;
                }
                let radius = if held == Some(place) { 4.5 } else { 3. };
                ctx.fill_circle(*point, radius + 1., palette.background());
                ctx.fill_circle(*point, radius, ink);
                let next = points.get(place + 1).map_or(f32::MAX, |next| next.x);
                if next - point.x > LABEL && held != Some(place) {
                    let above = point.y - 15.;
                    let y = if above > NAMES { above } else { point.y + 5. };
                    ctx.draw_text(Point::new(point.x + 6., y), &*texts[place], ink, 9.);
                }
            }
        })
        .accessibility_hidden(true)
        .frame(width, row);
        let mut layers: Vec<Box<dyn View>> = vec![Box::new(line)];
        if let Some((at, text)) = label {
            let x = if at.x > width - 80. {
                at.x - 66.
            } else {
                at.x + 10.
            };
            layers.push(Box::new(
                theme::digits(text, 10.)
                    .bold()
                    .alignment(Alignment::Center)
                    .frame(56., 16.)
                    .background(SystemColor::Background)
                    .clip_radius(4.)
                    .offset(x, (at.y - 22.).max(4.)),
            ));
        }
        layers
    }

    pub(super) fn automation_menu(&self, index: usize) -> Menu {
        let target = self.lane_target(index);
        let drawn = find(&self.model.borrow().project.tracks[index], target)
            .is_some_and(|lane| !lane.points.is_empty());
        let (clear, hide) = (self.clone(), self.clone());
        Menu::new(vec![
            MenuItemContent::new(format!("Delete {} automation", target_name(target)))
                .enabled(drawn)
                .callback(move || {
                    clear.edit("Delete automation", |m| {
                        m.project.tracks[index]
                            .automation
                            .retain(|lane| lane.target != target);
                        Ok(())
                    })
                }),
            MenuItemContent::separator(),
            MenuItemContent::new("Hide automation")
                .shortcut("A")
                .callback(move || hide.toggle_automation()),
        ])
    }
}
