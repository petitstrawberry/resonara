//! Automation in the arrangement: a line over the regions of each track, whose
//! points are set with the pointer.
use super::*;
use crate::theme;
use crate::widgets::lit;
use resonara_core::{AutomationPoint, AutomationTarget, ClapInsert, Project, Scale, Track};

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

const GONE: &str = "What was automated no longer exists";

/// A point that is being moved.
pub(super) struct PointDrag {
    track: usize,
    target: AutomationTarget,
    scale: Scale,
    index: usize,
    start: Point,
    moved: bool,
    before: Snapshot,
}

pub(super) fn target_name(track: &Track, target: AutomationTarget) -> String {
    match target {
        AutomationTarget::Volume => "Volume".into(),
        AutomationTarget::Pan => "Pan".into(),
        AutomationTarget::Mute => "Mute".into(),
        AutomationTarget::Solo => "Solo".into(),
        AutomationTarget::SendLevel(_) => "Send level".into(),
        AutomationTarget::SendMute(_) => "Send mute".into(),
        AutomationTarget::Bypass { .. } => "Bypass".into(),
        AutomationTarget::Parameter { id, .. } => plugin_of(track, target)
            .and_then(|plugin| plugin.parameters.iter().find(|p| p.id == id))
            .map_or_else(|| "Parameter".into(), |parameter| parameter.name.clone()),
    }
}

/// The name of a target with the send or the insert it belongs to.
fn full_name(project: &Project, track: &Track, target: AutomationTarget) -> String {
    let name = target_name(track, target);
    let owner = match target {
        AutomationTarget::SendLevel(bus) | AutomationTarget::SendMute(bus) => {
            project.bus(bus).map(|bus| bus.name.clone())
        }
        AutomationTarget::Bypass { insert } | AutomationTarget::Parameter { insert, .. } => {
            let insert = track.routing.inserts.get(insert);
            insert.map(|insert| match insert.plugin() {
                Some(plugin) => plugin.name.clone(),
                None => Daw::insert_name(&insert.kind),
            })
        }
        _ => None,
    };
    owner.map_or(name.clone(), |owner| {
        format!("{} · {name}", theme::elide(&owner, 24))
    })
}

fn plugin_of(track: &Track, target: AutomationTarget) -> Option<&ClapInsert> {
    match target {
        AutomationTarget::Parameter { insert, .. } => track.routing.inserts.get(insert)?.plugin(),
        _ => None,
    }
}

/// Values as they are drawn, given the scale of their target.
fn value_text(target: AutomationTarget, scale: Scale, value: f32) -> String {
    match target {
        AutomationTarget::Volume | AutomationTarget::SendLevel(_) => theme::db(value),
        AutomationTarget::Pan => theme::pan(value),
        AutomationTarget::Mute | AutomationTarget::SendMute(_) => {
            if value >= 0.5 { "Muted" } else { "Unmuted" }.into()
        }
        AutomationTarget::Solo => if value >= 0.5 { "Solo" } else { "No solo" }.into(),
        AutomationTarget::Bypass { .. } => if value >= 0.5 { "Bypassed" } else { "Active" }.into(),
        AutomationTarget::Parameter { .. } if scale.stepped() => format!("{value:.0}"),
        AutomationTarget::Parameter { .. } => {
            let decimals = match value.abs() {
                size if size >= 1000. => 0,
                size if size >= 100. => 1,
                _ => 2,
            };
            format!("{value:.decimals$}")
        }
    }
}

/// What applies without automation.
fn own_value(track: &Track, target: AutomationTarget) -> f32 {
    match target {
        AutomationTarget::Volume => track.gain,
        AutomationTarget::Pan => track.pan,
        AutomationTarget::Mute => f32::from(track.mute),
        AutomationTarget::Solo => f32::from(track.solo),
        AutomationTarget::SendLevel(bus) => track.send(bus).map_or(0., |send| send.gain),
        AutomationTarget::SendMute(bus) => {
            track.send(bus).map_or(0., |send| f32::from(!send.enabled))
        }
        AutomationTarget::Bypass { insert } => {
            let insert = track.routing.inserts.get(insert);
            insert.map_or(0., |insert| f32::from(insert.bypass))
        }
        AutomationTarget::Parameter { id, .. } => plugin_of(track, target)
            .and_then(|plugin| plugin.parameters.iter().find(|p| p.id == id))
            .map_or(0., |parameter| parameter.value as f32),
    }
}

fn value_at(track: &Track, target: AutomationTarget, frame: f64) -> f32 {
    track
        .automation(target)
        .zip(track.scale(target))
        .and_then(|(curve, scale)| curve.value_at(scale, frame))
        .unwrap_or_else(|| own_value(track, target))
}

/// The switches of a track that automation sets.
fn automated_switches(track: &Track) -> impl Iterator<Item = AutomationTarget> {
    let sends = track.routing.sends.iter();
    let inserts = 0..track.routing.inserts.len();
    [AutomationTarget::Mute, AutomationTarget::Solo]
        .into_iter()
        .chain(sends.map(|send| AutomationTarget::SendMute(send.target)))
        .chain(inserts.map(|insert| AutomationTarget::Bypass { insert }))
        .filter(|target| track.automation(*target).is_some())
}

/// What a channel shows, with its scale. Its send or its insert may be gone.
fn shown_target(track: &Track, channel: &Channel) -> (AutomationTarget, Scale) {
    let target = channel.automation.get();
    match track.scale(target) {
        Some(scale) => (target, scale),
        None => (AutomationTarget::Volume, Scale::Fader),
    }
}

/// Where the bypass and the parameters of an insert are after it went from one place to
/// another, or away.
pub(super) fn follow_insert(
    target: AutomationTarget,
    from: usize,
    to: Option<usize>,
) -> AutomationTarget {
    let place = |insert: usize| {
        if insert == from {
            return to;
        }
        let closed = insert - usize::from(insert > from);
        Some(closed + usize::from(to.is_some_and(|to| closed >= to)))
    };
    let moved = match target {
        AutomationTarget::Parameter { insert, id } => {
            place(insert).map(|insert| AutomationTarget::Parameter { insert, id })
        }
        AutomationTarget::Bypass { insert } => {
            place(insert).map(|insert| AutomationTarget::Bypass { insert })
        }
        _ => Some(target),
    };
    moved.unwrap_or(AutomationTarget::Volume)
}

fn y_of(height: f32, row: f32) -> f32 {
    TOP + (1. - height) * (row - TOP - BOTTOM)
}

fn height_of(target: AutomationTarget, y: f32, row: f32) -> f32 {
    let rest = match target {
        AutomationTarget::Volume | AutomationTarget::SendLevel(_) => Some(Scale::Fader.height(1.)),
        AutomationTarget::Pan => Some(0.5),
        _ => None,
    };
    if let Some(rest) = rest.filter(|rest| (y - y_of(*rest, row)).abs() < CATCH) {
        return rest;
    }
    (1. - (y - TOP) / (row - TOP - BOTTOM)).clamp(0., 1.)
}

impl Channel {
    /// Show what the arrangement automates, unless the mixer has a text for it.
    fn show_other(&self, track: &Track, frame: f64) {
        let (target, scale) = shown_target(track, self);
        if !matches!(target, AutomationTarget::Volume | AutomationTarget::Pan) {
            let text = value_text(target, scale, value_at(track, target, frame));
            if self.parameter_text.get() != text {
                self.parameter_text.set(text);
            }
        }
    }
    /// Show the level of a track at a frame.
    pub(super) fn show_track(&self, track: &Track, frame: f64) {
        self.show_level(
            value_at(track, AutomationTarget::Volume, frame),
            value_at(track, AutomationTarget::Pan, frame),
        );
        self.show_other(track, frame);
    }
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
    /// The value of a track at the playhead.
    pub(super) fn value_now(&self, track: &Track, target: AutomationTarget) -> f32 {
        value_at(track, target, self.automation_frame.get())
    }
    pub(super) fn is_on(&self, track: &Track, target: AutomationTarget) -> bool {
        self.value_now(track, target) >= 0.5
    }
    /// Take the playhead for what the controls show. Tells whether a switch has
    /// changed, which is drawn with the view.
    pub(super) fn place_automation(&self, m: &Model, seconds: f64) -> bool {
        self.automation_frame
            .set(seconds * f64::from(m.project.sample_rate));
        let tracks = m.project.tracks.iter();
        let switches: Vec<bool> = tracks
            .flat_map(|track| {
                automated_switches(track).map(move |target| self.is_on(track, target))
            })
            .collect();
        let changed = *self.automation_switches.borrow() != switches;
        if changed {
            *self.automation_switches.borrow_mut() = switches;
        }
        changed
    }
    /// Let the levels of the sends follow the playhead.
    fn follow_sends(&self, index: usize, track: &Track) {
        for (slot, send) in track.routing.sends.iter().enumerate() {
            let target = AutomationTarget::SendLevel(send.target);
            if track.automation(target).is_none() {
                continue;
            }
            let value = self.value_now(track, target);
            let controls = self.send_controls.borrow();
            if let Some(control) = controls.get(&(RoutingTarget::Track(index), slot))
                && control.gain.get() != value
            {
                control.gain.set(value);
            }
        }
    }

    /// Let the controls of automated tracks follow the playhead.
    pub(super) fn follow_automation(&self, m: &Model, seconds: f64) {
        let frame = seconds * f64::from(m.project.sample_rate);
        if self.place_automation(m, seconds) {
            self.changed();
        }
        for (index, (track, channel)) in m.project.tracks.iter().zip(&m.channels).enumerate() {
            self.follow_sends(index, track);
            if self.automation_shown.get() || track.automation.iter().any(|lane| lane.curve.enabled)
            {
                channel.show_track(track, frame);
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
        let name = {
            let m = self.model.borrow();
            let track = m.project.tracks.get(track);
            track
                .filter(|track| track.automation(target).is_some())
                .map(|track| target_name(track, target))
        };
        if let Some(name) = &name
            && self.toasts.get().is_empty()
        {
            self.warn(format!(
                "{name} follows the automation of the track · A shows it"
            ));
        }
        name.is_some()
    }

    fn lane_target(&self, track: usize) -> (AutomationTarget, Scale) {
        let m = self.model.borrow();
        shown_target(&m.project.tracks[track], &m.channels[track])
    }
    /// Let the arrangement show the automation of a target.
    fn show_target(&self, track: usize, target: AutomationTarget) {
        if let Some(channel) = self.model.borrow().channels.get(track) {
            channel.automation.set(target);
        }
        self.automation_choice.set(None);
        self.refresh(true);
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
        let (target, scale) = self.lane_target(track);
        let row = self.row.get();
        let points = {
            let m = self.model.borrow();
            m.project.tracks[track]
                .curve(target)
                .map_or_else(Vec::new, |curve| curve.points.clone())
        };
        let distance = |point: &AutomationPoint| {
            let y = y_of(scale.height(point.value), row);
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
                m.project.tracks[track]
                    .curve_mut(target)
                    .ok_or(GONE)?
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
        let resting = own_value(item, target);
        let Some(curve) = item.curve_mut(target) else {
            return;
        };
        let index = hit.unwrap_or_else(|| {
            // On the line, a new point changes nothing until it is moved.
            let current = curve.value_at(scale, frame as f64).unwrap_or(resting);
            let near = (y_of(scale.height(current), row) - at.y).abs() <= NEAR;
            let value = if near {
                current
            } else {
                scale.value(height_of(target, at.y, row))
            };
            let index = curve.points.partition_point(|point| point.at <= frame);
            curve.enabled = true;
            curve
                .points
                .insert(index, AutomationPoint { at: frame, value });
            index
        });
        drop(m);
        *self.point_drag.borrow_mut() = Some(PointDrag {
            track,
            target,
            scale,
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
            let Some(curve) = m.project.tracks[drag.track].curve_mut(drag.target) else {
                return true;
            };
            let points = &mut curve.points;
            // A point stays between its neighbours.
            let from = drag.index.checked_sub(1).map_or(0, |i| points[i].at);
            let to = points.get(drag.index + 1).map_or(u64::MAX, |next| next.at);
            points[drag.index] = AutomationPoint {
                at: frame.clamp(from, to),
                value: drag.scale.value(height_of(drag.target, at.y, row)),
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
        let changed = m.project.tracks[drag.track].curve(drag.target)
            != drag.before.project.tracks[drag.track].curve(drag.target);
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
        let (target, _) = shown_target(track, channel);
        let name = target_name(track, target);
        let full = full_name(&m.project, track, target);
        let lane = track.curve(target);
        let drawn = lane.is_some_and(|lane| !lane.points.is_empty());
        let on = drawn && lane.is_some_and(|lane| lane.enabled);
        let (read, open, menu) = (self.clone(), self.clone(), self.clone());
        let shown = self.automation_choice.bind_map(
            move |current| *current == Some(index),
            move |current, on| *current = on.then_some(index),
        );
        AnyView::new(
            row! {
                lit::lit_text("Read", on, SystemColor::Green, move || {
                    if drawn {
                        read.edit("Switch automation", |m| {
                            let curve = m.project.tracks[index].curve_mut(target).ok_or(GONE)?;
                            curve.enabled = !curve.enabled;
                            Ok(())
                        });
                    }
                })
                .frame(42., 22.)
                .help("Read the automation. Otherwise the mixer sets the value")
                .accessibility_label(format!("Automation of {}", track.name)),
                row! {
                    Text::new(theme::elide(&name, 11)).font_size(11.),
                    Spacer::new(),
                    IconView::new(Icon::ChevronDown)
                        .size(IconSize::Small)
                        .color(SystemColor::TextSecondary)
                }
                .padding_insets(EdgeInsets::new(8., 0., 5., 0.))
                .frame(86., 22.)
                .background(SystemColor::Text.with_opacity(0.05))
                .clip_radius(theme::CONTROL_RADIUS)
                .help(full)
                .on_click(move || open.automation_choice.set(Some(index)))
                .accessibility_label(format!("Automated value of {}", track.name))
                .popover(shown, move || menu.target_menu(index)),
                Text::from_state(match target {
                    AutomationTarget::Volume => channel.gain_text.clone(),
                    AutomationTarget::Pan => channel.pan_text.clone(),
                    _ => channel.parameter_text.clone(),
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

    /// What can be automated: the mixer, the sends, the bypass and the parameters
    /// that already are, and the way to those of each plug-in.
    fn target_menu(&self, index: usize) -> Menu {
        let m = self.model.borrow();
        let track = &m.project.tracks[index];
        let (current, _) = shown_target(track, &m.channels[index]);
        let choice = |target| {
            let s = self.clone();
            MenuItemContent::new(theme::elide(&full_name(&m.project, track, target), 40))
                .checked(current == target)
                .callback(move || s.show_target(index, target))
        };
        let mut items: Vec<_> = [
            AutomationTarget::Volume,
            AutomationTarget::Pan,
            AutomationTarget::Mute,
            AutomationTarget::Solo,
        ]
        .map(choice)
        .into();
        if !track.routing.sends.is_empty() {
            items.push(MenuItemContent::separator());
        }
        for send in &track.routing.sends {
            items.push(choice(AutomationTarget::SendLevel(send.target)));
            items.push(choice(AutomationTarget::SendMute(send.target)));
        }
        let mut used = vec![];
        for (insert, item) in track.routing.inserts.iter().enumerate() {
            let bypass = AutomationTarget::Bypass { insert };
            // The bypass of a plug-in is listed with its parameters.
            if item.plugin().is_none()
                || bypass == current
                || !item.bypass_automation.points.is_empty()
            {
                used.push(bypass);
            }
            for (&id, curve) in &item.automation {
                let target = AutomationTarget::Parameter { insert, id };
                if item.scale(id).is_some() && !curve.points.is_empty() && target != current {
                    used.push(target);
                }
            }
            if matches!(current, AutomationTarget::Parameter { insert: shown, .. } if shown == insert)
            {
                used.push(current);
            }
        }
        if !used.is_empty() {
            items.push(MenuItemContent::separator());
            items.extend(used.into_iter().map(choice));
        }
        let plugins = track.routing.inserts.iter().enumerate();
        let plugins: Vec<_> = plugins
            .filter_map(|(insert, item)| Some((insert, item.plugin()?)))
            .map(|(insert, plugin)| {
                let s = self.clone();
                MenuItemContent::new(format!("{}…", theme::elide(&plugin.name, 38))).callback(
                    move || {
                        s.automation_choice.set(None);
                        s.clear_control_focus();
                        s.plugin_query.set(String::new());
                        s.dialog.set(Dialog::ParameterPicker(index, insert));
                    },
                )
            })
            .collect();
        if !plugins.is_empty() {
            items.push(MenuItemContent::separator());
            items.extend(plugins);
        }
        Menu::new(items).width(280.)
    }

    /// The parameters of a plug-in, to choose the one to automate.
    pub(super) fn parameter_picker_sheet(&self) -> AnyView {
        let Dialog::ParameterPicker(index, insert) = self.dialog.get() else {
            return AnyView::new(Spacer::new().frame(1., 1.));
        };
        let width = 420.;
        let query = self.plugin_query.get().trim().to_lowercase();
        let m = self.model.borrow();
        let track = m.project.tracks.get(index);
        let item = track.and_then(|track| track.routing.inserts.get(insert));
        let Some((item, plugin)) = item.and_then(|item| Some((item, item.plugin()?))) else {
            return AnyView::new(Spacer::new().frame(1., 1.));
        };
        let bypass = (
            AutomationTarget::Bypass { insert },
            "Bypass",
            !item.bypass_automation.points.is_empty(),
        );
        let parameters = plugin
            .parameters
            .iter()
            .filter(|p| !p.hidden && !p.read_only)
            .map(|p| {
                let curve = item.automation.get(&p.id);
                (
                    AutomationTarget::Parameter { insert, id: p.id },
                    p.name.as_str(),
                    curve.is_some_and(|curve| !curve.points.is_empty()),
                )
            });
        let rows: Vec<Box<dyn View>> = std::iter::once(bypass)
            .chain(parameters)
            .filter(|(_, name, _)| query.is_empty() || name.to_lowercase().contains(&query))
            .map(|(target, name, drawn)| {
                let s = self.clone();
                Box::new(
                    row! {
                        Text::new(theme::elide(name, 44)).font_size(13.),
                        Spacer::new(),
                        theme::caption(if drawn { "Automated" } else { "" })
                    }
                    .padding_insets(EdgeInsets::new(10., 6., 10., 6.))
                    .frame_width(width - 60.)
                    .on_click(move || {
                        s.dialog.set(Dialog::None);
                        s.show_target(index, target);
                    })
                    .accessibility_label(format!("Automate {name}")),
                ) as Box<dyn View>
            })
            .collect();
        let list: AnyView = if rows.is_empty() {
            AnyView::new(
                theme::caption("No parameter has this name.")
                    .padding(12.)
                    .frame(width - 48., 280.),
            )
        } else {
            AnyView::new(
                ScrollView::new(VStack::new(rows).spacing(2.).alignment(Alignment::Leading))
                    .frame(width - 48., 280.),
            )
        };
        AnyView::new(dialogs::sheet(
            &format!("Parameters of {}", theme::elide(&plugin.name, 28)),
            "Choose what the arrangement automates.",
            vec![
                Box::new(
                    SearchField::new(self.plugin_query.clone())
                        .placeholder("Name")
                        .autofocus(true)
                        .frame_width(width - 48.),
                ),
                Box::new(theme::well(list)),
            ],
            vec![self.dialog_button("Cancel", |s| s.dialog.set(Dialog::None), false)],
            width,
        ))
    }

    /// The line and the points of a track, over its regions.
    pub(super) fn automation_layers(&self, index: usize, width: f32) -> Vec<Box<dyn View>> {
        let row = self.row.get();
        let m = self.model.borrow();
        let track = &m.project.tracks[index];
        let (target, scale) = shown_target(track, &m.channels[index]);
        let lane = track.curve(target).filter(|curve| !curve.points.is_empty());
        let active = lane.is_some_and(|lane| lane.enabled);
        let points: Vec<Point> = lane.map_or_else(Vec::new, |lane| {
            let place = |p: &AutomationPoint| {
                Point::new(self.lane_x(p.at), y_of(scale.height(p.value), row))
            };
            lane.points.iter().map(place).collect()
        });
        let resting = y_of(scale.height(own_value(track, target)), row);
        let held = self
            .point_drag
            .borrow()
            .as_ref()
            .filter(|drag| drag.track == index)
            .map(|drag| drag.index);
        let label = held.and_then(|held| {
            let value = lane?.points.get(held)?.value;
            Some((points[held], value_text(target, scale, value)))
        });
        let texts: Vec<String> = lane.map_or_else(Vec::new, |lane| {
            let text = |p: &AutomationPoint| value_text(target, scale, p.value);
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
            // Whole numbers hold until the next point.
            let corners = points.iter().enumerate().flat_map(|(place, &point)| {
                let before = place.checked_sub(1).map(|place| points[place]);
                let corner = before.filter(|_| scale.stepped());
                corner
                    .map(|before| Point::new(point.x, before.y))
                    .into_iter()
                    .chain([point])
            });
            for to in corners.chain([end]) {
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
        let (target, _) = self.lane_target(index);
        let (drawn, name) = {
            let m = self.model.borrow();
            let track = &m.project.tracks[index];
            let curve = track.curve(target);
            (
                curve.is_some_and(|curve| !curve.points.is_empty()),
                full_name(&m.project, track, target),
            )
        };
        let (clear, hide) = (self.clone(), self.clone());
        Menu::new(vec![
            MenuItemContent::new(format!("Delete {} automation", theme::elide(&name, 32)))
                .enabled(drawn)
                .callback(move || {
                    clear.edit("Delete automation", |m| {
                        m.project.tracks[index].remove_curve(target);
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
