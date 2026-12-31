//! Values of a channel that change along the arrangement.
use crate::{
    BusId, ClapInsert, Insert, InsertKind, Project, Result, Send, Track, fader, graph::BlockMixer,
};
use resonara_clap::{MAX_PARAMETER_EVENTS, ParameterEvent};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_POINTS: usize = 1 << 16;
/// Frames between two evaluations of a lane; gains are ramped in between.
const STRIDE: usize = 32;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum AutomationTarget {
    Volume,
    Pan,
    /// 1 while the track is muted, otherwise 0.
    Mute,
    /// 1 while the track is soloed, otherwise 0.
    Solo,
    /// The level of the send to a bus. Its curve is part of the send.
    SendLevel(BusId),
    /// 1 while the send to a bus is off, otherwise 0.
    SendMute(BusId),
    /// 1 while one of the inserts is bypassed, otherwise 0. Its curve is part of
    /// the insert.
    Bypass {
        insert: usize,
    },
    /// A parameter of the plug-in in one of the inserts. Its curve is part of
    /// the insert, never of `Track::automation`.
    Parameter {
        insert: usize,
        id: u32,
    },
}

/// How the height of a point, from 0 to 1, relates to its value. Between two
/// points the height changes evenly, so volume follows the scale of the fader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    Fader,
    /// Whole numbers do not glide: each point holds until the next one.
    Even {
        min: f64,
        max: f64,
        stepped: bool,
    },
}

impl Scale {
    pub const PAN: Self = Self::Even {
        min: -1.,
        max: 1.,
        stepped: false,
    };
    /// Off at 0 and on at 1.
    pub const SWITCH: Self = Self::Even {
        min: 0.,
        max: 1.,
        stepped: true,
    };
    pub fn height(self, value: f32) -> f32 {
        match self {
            Self::Fader => fader::gain_to_fraction(value),
            Self::Even { min, max, .. } if max > min => {
                ((f64::from(value) - min) / (max - min)).clamp(0., 1.) as f32
            }
            Self::Even { .. } => 0.,
        }
    }
    pub fn value(self, height: f32) -> f32 {
        self.exact(height) as f32
    }
    fn exact(self, height: f32) -> f64 {
        match self {
            Self::Fader => f64::from(fader::gain_from_fraction(height)),
            Self::Even { min, max, stepped } => {
                let value = min + f64::from(height.clamp(0., 1.)) * (max - min);
                let value = if stepped { value.round() } else { value };
                value.clamp(min, max)
            }
        }
    }
    pub fn stepped(self) -> bool {
        matches!(self, Self::Even { stepped: true, .. })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct AutomationPoint {
    /// Project frame.
    pub at: u64,
    /// A linear gain, a pan from -1 to 1, a switch as 0 or 1, or the value of a
    /// parameter.
    pub value: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Curve {
    /// In the order of time. Two points at one frame make a step.
    pub points: Vec<AutomationPoint>,
    /// Otherwise the points are kept, and the control itself applies.
    #[serde(default = "enabled")]
    pub enabled: bool,
}
fn enabled() -> bool {
    true
}
impl Default for Curve {
    fn default() -> Self {
        Self {
            points: vec![],
            enabled: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AutomationLane {
    pub target: AutomationTarget,
    #[serde(flatten)]
    pub curve: Curve,
}

impl Curve {
    /// Whether the curve sets the value during playback.
    pub fn is_active(&self) -> bool {
        self.enabled && !self.points.is_empty()
    }
    pub(crate) fn is_unused(&self) -> bool {
        *self == Self::default()
    }
    fn validate(&self, valid: impl Fn(f32) -> bool) -> Result<()> {
        if self.points.len() > MAX_POINTS
            || self.points.iter().any(|p| !valid(p.value))
            || self.points.windows(2).any(|pair| pair[0].at > pair[1].at)
        {
            return Err("Invalid automation".into());
        }
        Ok(())
    }
    /// The value at a frame. The first and the last point hold on outwards.
    pub fn value_at(&self, scale: Scale, frame: f64) -> Option<f32> {
        height_at(&self.heights(scale), scale.stepped(), frame).map(|height| scale.value(height))
    }
    fn heights(&self, scale: Scale) -> Vec<(f64, f32)> {
        self.points
            .iter()
            .map(|p| (p.at as f64, scale.height(p.value)))
            .collect()
    }
}

fn height_at(points: &[(f64, f32)], stepped: bool, frame: f64) -> Option<f32> {
    let next = points.partition_point(|(at, _)| *at <= frame);
    let Some(&(from, low)) = next.checked_sub(1).and_then(|i| points.get(i)) else {
        return points.first().map(|(_, height)| *height);
    };
    let Some(&(to, high)) = points.get(next).filter(|_| !stepped) else {
        return Some(low);
    };
    Some(low + (high - low) * ((frame - from) / (to - from)) as f32)
}

impl Insert {
    pub fn plugin(&self) -> Option<&ClapInsert> {
        match &self.kind {
            InsertKind::Clap { plugin } => Some(plugin),
            _ => None,
        }
    }
    /// The scale of a parameter that can be automated.
    pub fn scale(&self, id: u32) -> Option<Scale> {
        let parameter = self.plugin()?.parameters.iter().find(|p| p.id == id)?;
        (!parameter.read_only).then_some(Scale::Even {
            min: parameter.min,
            max: parameter.max,
            stepped: parameter.stepped,
        })
    }
    /// Values out of the range of a parameter are cut in use: another version
    /// of the plug-in may have other limits.
    pub(crate) fn validate_automation(&self) -> Result<()> {
        self.automation
            .values()
            .try_for_each(|curve| curve.validate(f32::is_finite))?;
        self.bypass_automation.validate(is_switch)
    }
    /// Whether the insert stays bypassed for the whole arrangement.
    pub(crate) fn is_always_bypassed(&self) -> bool {
        self.bypass && !self.bypass_automation.is_active()
    }
}

impl Send {
    pub(crate) fn validate_automation(&self) -> Result<()> {
        self.automation.level.validate(is_gain)?;
        self.automation.mute.validate(is_switch)
    }
}

fn is_gain(value: f32) -> bool {
    (0.0..=2.0).contains(&value)
}
fn is_switch(value: f32) -> bool {
    value == 0. || value == 1.
}

impl Track {
    pub fn scale(&self, target: AutomationTarget) -> Option<Scale> {
        match target {
            AutomationTarget::Volume => Some(Scale::Fader),
            AutomationTarget::Pan => Some(Scale::PAN),
            AutomationTarget::Mute | AutomationTarget::Solo => Some(Scale::SWITCH),
            AutomationTarget::SendLevel(bus) => self.send(bus).map(|_| Scale::Fader),
            AutomationTarget::SendMute(bus) => self.send(bus).map(|_| Scale::SWITCH),
            AutomationTarget::Bypass { insert } => {
                self.routing.inserts.get(insert).map(|_| Scale::SWITCH)
            }
            AutomationTarget::Parameter { insert, id } => {
                self.routing.inserts.get(insert)?.scale(id)
            }
        }
    }
    /// The first send to a bus.
    pub fn send(&self, bus: BusId) -> Option<&Send> {
        self.routing.sends.iter().find(|send| send.target == bus)
    }
    fn send_mut(&mut self, bus: BusId) -> Option<&mut Send> {
        let mut sends = self.routing.sends.iter_mut();
        sends.find(|send| send.target == bus)
    }
    /// The curve of a target, also when it is switched off.
    pub fn curve(&self, target: AutomationTarget) -> Option<&Curve> {
        match target {
            AutomationTarget::Parameter { insert, id } => {
                self.routing.inserts.get(insert)?.automation.get(&id)
            }
            AutomationTarget::Bypass { insert } => {
                Some(&self.routing.inserts.get(insert)?.bypass_automation)
            }
            AutomationTarget::SendLevel(bus) => Some(&self.send(bus)?.automation.level),
            AutomationTarget::SendMute(bus) => Some(&self.send(bus)?.automation.mute),
            _ => self
                .automation
                .iter()
                .find(|lane| lane.target == target)
                .map(|lane| &lane.curve),
        }
    }
    /// The curve of a target, made if there is none. None without the insert or
    /// the send.
    pub fn curve_mut(&mut self, target: AutomationTarget) -> Option<&mut Curve> {
        match target {
            AutomationTarget::Parameter { insert, id } => {
                let insert = self.routing.inserts.get_mut(insert)?;
                return Some(insert.automation.entry(id).or_default());
            }
            AutomationTarget::Bypass { insert } => {
                let insert = self.routing.inserts.get_mut(insert)?;
                return Some(&mut insert.bypass_automation);
            }
            AutomationTarget::SendLevel(bus) => {
                return Some(&mut self.send_mut(bus)?.automation.level);
            }
            AutomationTarget::SendMute(bus) => {
                return Some(&mut self.send_mut(bus)?.automation.mute);
            }
            _ => {}
        }
        let index = match self.automation.iter().position(|l| l.target == target) {
            Some(index) => index,
            None => {
                self.automation.push(AutomationLane {
                    target,
                    curve: Curve::default(),
                });
                self.automation.len() - 1
            }
        };
        Some(&mut self.automation[index].curve)
    }
    pub fn remove_curve(&mut self, target: AutomationTarget) {
        match target {
            AutomationTarget::Parameter { insert, id } => {
                if let Some(insert) = self.routing.inserts.get_mut(insert) {
                    insert.automation.remove(&id);
                }
            }
            AutomationTarget::Bypass { .. }
            | AutomationTarget::SendLevel(_)
            | AutomationTarget::SendMute(_) => {
                if let Some(curve) = self.curve_mut(target) {
                    *curve = Curve::default();
                }
            }
            _ => self.automation.retain(|lane| lane.target != target),
        }
    }
    /// The curve that sets the value during playback, if there is one.
    pub fn automation(&self, target: AutomationTarget) -> Option<&Curve> {
        self.curve(target).filter(|curve| curve.is_active())
    }
    pub(crate) fn validate_automation(&self) -> Result<()> {
        for (index, lane) in self.automation.iter().enumerate() {
            lane.curve.validate(|value| match lane.target {
                AutomationTarget::Volume => is_gain(value),
                AutomationTarget::Pan => (-1.0..=1.0).contains(&value),
                AutomationTarget::Mute | AutomationTarget::Solo => is_switch(value),
                _ => false,
            })?;
            let own = matches!(
                lane.target,
                AutomationTarget::Volume
                    | AutomationTarget::Pan
                    | AutomationTarget::Mute
                    | AutomationTarget::Solo
            );
            if !own
                || self.automation[..index]
                    .iter()
                    .any(|other| other.target == lane.target)
            {
                return Err("Invalid automation lane".into());
            }
        }
        Ok(())
    }
}

type Heights = Vec<(f64, f32)>;

/// Whether a switch is on. None without points.
fn switched(points: &[(f64, f32)], frame: f64) -> Option<bool> {
    height_at(points, true, frame).map(|height| height >= 0.5)
}

/// The active lanes of a track, prepared for the audio thread.
struct TrackMoves {
    volume: Heights,
    pan: Heights,
    mute: Heights,
    solo: Heights,
}

struct SendMoves {
    level: Heights,
    mute: Heights,
}

/// The active curves of the mixer, prepared for the audio thread.
pub(crate) struct Moves {
    tracks: Vec<TrackMoves>,
    /// On while automation solos any track.
    solo: Heights,
    /// Counted through all channels, as are the inserts.
    sends: Vec<SendMoves>,
    bypasses: Vec<Heights>,
}

impl Moves {
    pub fn prepare(project: &Project) -> Self {
        let active = |curve: &Curve, scale| {
            if curve.is_active() {
                curve.heights(scale)
            } else {
                vec![]
            }
        };
        let tracks: Vec<_> = project
            .tracks
            .iter()
            .map(|track| {
                let heights = |target, scale| {
                    track
                        .automation(target)
                        .map_or_else(Vec::new, |curve| curve.heights(scale))
                };
                TrackMoves {
                    volume: heights(AutomationTarget::Volume, Scale::Fader),
                    pan: heights(AutomationTarget::Pan, Scale::PAN),
                    mute: heights(AutomationTarget::Mute, Scale::SWITCH),
                    solo: heights(AutomationTarget::Solo, Scale::SWITCH),
                }
            })
            .collect();
        let sends = project.channel_routings().flat_map(|r| &r.sends);
        Self {
            solo: any_on(tracks.iter().map(|track| &track.solo[..])),
            tracks,
            sends: sends
                .map(|send| SendMoves {
                    level: active(&send.automation.level, Scale::Fader),
                    mute: active(&send.automation.mute, Scale::SWITCH),
                })
                .collect(),
            bypasses: inserts(project)
                .map(|(_, insert)| active(&insert.bypass_automation, Scale::SWITCH))
                .collect(),
        }
    }
    /// Whether automation solos a track, in place of its button.
    pub fn solos(&self, track: usize) -> bool {
        !self.tracks[track].solo.is_empty()
    }
    /// Whether automation bypasses an insert, in place of its button.
    pub fn bypasses(&self, insert: usize) -> bool {
        !self.bypasses[insert].is_empty()
    }
}

/// A switch that is on while any of the given ones is.
fn any_on<'a>(switches: impl Iterator<Item = &'a [(f64, f32)]>) -> Heights {
    let mut count = 0i64;
    let mut changes = vec![];
    for points in switches {
        // The first point holds backwards as well.
        let mut on = points.first().is_some_and(|(_, height)| *height >= 0.5);
        count += i64::from(on);
        if let Some((at, _)) = points.first() {
            changes.push((*at, 0));
        }
        for &(at, height) in points {
            let next = height >= 0.5;
            changes.push((at, i64::from(next) - i64::from(on)));
            on = next;
        }
    }
    changes.sort_by(|a, b| a.0.total_cmp(&b.0));
    if changes.is_empty() {
        return vec![];
    }
    let height = |count| if count > 0 { 1. } else { 0. };
    let mut result = vec![(0., height(count))];
    for (at, change) in changes {
        count += change;
        match result.last_mut() {
            Some(last) if last.0 == at => last.1 = height(count),
            Some(last) if last.1 == height(count) => {}
            _ => result.push((at, height(count))),
        }
    }
    result
}

pub(crate) fn sides(gain: f32, pan: f32) -> [f32; 2] {
    [gain * (1.0 - pan.max(0.0)), gain * (1.0 + pan.min(0.0))]
}

/// Moves of one block, and the project frames it covers.
#[derive(Clone, Copy)]
pub(crate) struct MoveInput<'a> {
    pub moves: &'a Moves,
    /// Whether a button solos any track.
    pub solo: bool,
    /// Project frame of the first frame that enters the graph.
    pub from: f64,
    pub step: f64,
    /// The loop, once what enters the graph has gone back to its start while
    /// its end is still on the way.
    pub wrapped: Option<(f64, f64)>,
    pub playing: bool,
}

/// Multiply a block by gains that are ramped between the frames of `at`.
fn ramp(block: &mut [[f32; 2]], at: impl Fn(usize) -> [f32; 2]) {
    let mut from = at(0);
    for (chunk, samples) in block.chunks_mut(STRIDE).enumerate() {
        let length = samples.len();
        let to = at(chunk * STRIDE + length);
        for (index, sample) in samples.iter_mut().enumerate() {
            let share = index as f32 / length as f32;
            for channel in 0..2 {
                sample[channel] *= from[channel] + (to[channel] - from[channel]) * share;
            }
        }
        from = to;
    }
}

/// `late` is how many frames after it entered the graph a block arrives.
impl MoveInput<'_> {
    /// The project frame at `index` in a block.
    fn frame(&self, index: usize, late: usize) -> f64 {
        if !self.playing {
            return self.from;
        }
        let frame = self.from + (index as f64 - late as f64) * self.step;
        match self.wrapped {
            Some((start, end)) if frame < start => end - (start - frame) % (end - start),
            _ => frame,
        }
    }
    /// Whether the mute and solo buttons do not tell if a track is audible.
    pub fn gates(&self, track: usize) -> bool {
        !self.moves.solo.is_empty() || !self.moves.tracks[track].mute.is_empty()
    }
    /// 1 where a track is audible, otherwise 0.
    fn gate(&self, track: usize, mix: &BlockMixer, frame: f64) -> f32 {
        if !self.gates(track) {
            return f32::from(mix.audible);
        }
        let moves = &self.moves.tracks[track];
        let muted = switched(&moves.mute, frame).unwrap_or(mix.mute);
        let solo = switched(&moves.solo, frame).unwrap_or(mix.solo);
        let any = self.solo || switched(&self.moves.solo, frame).unwrap_or(false);
        f32::from(!muted && (solo || !any))
    }
    /// Silence a track where it is not audible.
    pub fn apply_gate(&self, track: usize, late: usize, mix: &BlockMixer, block: &mut [[f32; 2]]) {
        if self.gates(track) {
            ramp(block, |index| {
                [self.gate(track, mix, self.frame(index, late)); 2]
            });
        } else if !mix.audible {
            block.fill([0.; 2]);
        }
    }
    /// Whether the fader of a track moves.
    pub fn fades(&self, track: usize) -> bool {
        let moves = &self.moves.tracks[track];
        self.gates(track) || !moves.volume.is_empty() || !moves.pan.is_empty()
    }
    pub fn apply_fader(&self, track: usize, late: usize, mix: &BlockMixer, block: &mut [[f32; 2]]) {
        let moves = &self.moves.tracks[track];
        ramp(block, |index| {
            let frame = self.frame(index, late);
            let gain = height_at(&moves.volume, false, frame)
                .map_or(mix.gain, |height| Scale::Fader.value(height));
            let pan = height_at(&moves.pan, false, frame)
                .map_or(mix.pan, |height| Scale::PAN.value(height));
            sides(gain * self.gate(track, mix, frame), pan)
        });
    }
    /// `gain` and `enabled` apply without automation.
    pub fn apply_send(
        &self,
        send: usize,
        late: usize,
        gain: f32,
        enabled: bool,
        block: &mut [[f32; 2]],
    ) {
        let moves = &self.moves.sends[send];
        ramp(block, |index| {
            let frame = self.frame(index, late);
            if switched(&moves.mute, frame).unwrap_or(!enabled) {
                return [0.; 2];
            }
            let level = height_at(&moves.level, false, frame);
            [level.map_or(gain, |height| Scale::Fader.value(height)); 2]
        });
    }
    /// Whether an insert is bypassed as a block reaches it.
    pub fn bypassed(&self, insert: usize, late: usize, button: bool) -> bool {
        let moves = &self.moves.bypasses[insert];
        switched(moves, self.frame(0, late)).unwrap_or(button)
    }
}

/// An insert, counted through all channels, and the ID of a parameter.
pub(crate) type Automated = BTreeSet<(usize, u32)>;

fn inserts(project: &Project) -> impl Iterator<Item = (usize, &Insert)> {
    project
        .channel_routings()
        .flat_map(|routing| &routing.inserts)
        .enumerate()
}

/// The parameters that automation sets during playback.
pub(crate) fn automated(project: &Project) -> Automated {
    inserts(project)
        .flat_map(|(slot, insert)| {
            let active = insert.automation.iter().filter(|(_, c)| c.is_active());
            active.map(move |(id, _)| (slot, *id))
        })
        .collect()
}

struct ParameterMove {
    id: u32,
    heights: Vec<(f64, f32)>,
    /// The value without automation, when there are no heights.
    rest: f64,
    scale: Scale,
    /// What the plug-in got last. Only changes are sent.
    sent: Option<f64>,
}

/// The parameters to set in each insert, prepared for the audio thread.
pub(crate) struct ParameterMoves {
    inserts: Vec<Vec<ParameterMove>>,
    /// Of one block of one insert.
    events: Vec<ParameterEvent>,
}

impl ParameterMoves {
    pub fn prepare(project: &Project) -> Self {
        let moves = |insert: &Insert| {
            let active = insert.automation.iter().filter(|(_, c)| c.is_active());
            active
                .filter_map(|(&id, curve)| {
                    let scale = insert.scale(id)?;
                    Some(ParameterMove {
                        id,
                        heights: curve.heights(scale),
                        rest: 0.,
                        scale,
                        sent: None,
                    })
                })
                .collect()
        };
        Self {
            inserts: inserts(project).map(|(_, insert)| moves(insert)).collect(),
            events: Vec::with_capacity(MAX_PARAMETER_EVENTS),
        }
    }
    /// Let the parameters that automation no longer sets return to their own
    /// values. `automated` holds all that it has set, and is brought up to date.
    pub fn rest(&mut self, project: &Project, automated: &mut Automated) {
        let active = self::automated(project);
        for (slot, insert) in inserts(project) {
            for &(_, id) in automated.range((slot, 0)..=(slot, u32::MAX)) {
                let parameters = insert.plugin().map_or(&[][..], |plugin| &plugin.parameters);
                if !active.contains(&(slot, id))
                    && let Some(scale) = insert.scale(id)
                    && let Some(parameter) = parameters.iter().find(|p| p.id == id)
                {
                    self.inserts[slot].push(ParameterMove {
                        id,
                        heights: vec![],
                        rest: parameter.value,
                        scale,
                        sent: None,
                    });
                }
            }
        }
        automated.extend(active);
    }
    /// What changes in an insert during a block that reaches it `late` frames
    /// after it entered the graph.
    pub fn events(
        &mut self,
        insert: usize,
        input: &MoveInput,
        late: usize,
        frames: usize,
    ) -> &[ParameterEvent] {
        self.events.clear();
        let Some(moves) = self.inserts.get_mut(insert).filter(|m| !m.is_empty()) else {
            return &[];
        };
        for time in (0..frames).step_by(STRIDE) {
            let frame = input.frame(time, late);
            for item in &mut *moves {
                let value = height_at(&item.heights, item.scale.stepped(), frame)
                    .map_or(item.rest, |height| item.scale.exact(height));
                // What does not fit is sent with the next block.
                if item.sent != Some(value) && self.events.len() < MAX_PARAMETER_EVENTS {
                    item.sent = Some(value);
                    self.events.push(ParameterEvent {
                        time: time as u32,
                        id: item.id,
                        value,
                    });
                }
            }
        }
        &self.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_solo_of_any_track_is_found_everywhere() {
        let first = [(10., 1.), (20., 0.), (40., 1.), (50., 0.)];
        let second = [(5., 0.), (15., 1.), (30., 0.)];
        let any = any_on([&first[..], &[], &second].into_iter());
        for frame in 0..60 {
            let frame = f64::from(frame);
            let on = |points| switched(points, frame).unwrap();
            assert_eq!(on(&any), on(&first) || on(&second), "at {frame}");
        }
        assert!(any_on([&[][..]].into_iter()).is_empty());
    }
}
