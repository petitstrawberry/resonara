//! Values of a channel that change along the arrangement.
use crate::{ClapInsert, Insert, InsertKind, Project, Result, Track, fader};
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
    /// A linear gain, a pan from -1 to 1, or the value of a parameter.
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
            .try_for_each(|curve| curve.validate(f32::is_finite))
    }
}

impl Track {
    pub fn scale(&self, target: AutomationTarget) -> Option<Scale> {
        match target {
            AutomationTarget::Volume => Some(Scale::Fader),
            AutomationTarget::Pan => Some(Scale::PAN),
            AutomationTarget::Parameter { insert, id } => {
                self.routing.inserts.get(insert)?.scale(id)
            }
        }
    }
    /// The curve of a target, also when it is switched off.
    pub fn curve(&self, target: AutomationTarget) -> Option<&Curve> {
        match target {
            AutomationTarget::Parameter { insert, id } => {
                self.routing.inserts.get(insert)?.automation.get(&id)
            }
            _ => self
                .automation
                .iter()
                .find(|lane| lane.target == target)
                .map(|lane| &lane.curve),
        }
    }
    /// The curve of a target, made if there is none. None without the insert.
    pub fn curve_mut(&mut self, target: AutomationTarget) -> Option<&mut Curve> {
        if let AutomationTarget::Parameter { insert, id } = target {
            let insert = self.routing.inserts.get_mut(insert)?;
            return Some(insert.automation.entry(id).or_default());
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
        if let AutomationTarget::Parameter { insert, id } = target {
            if let Some(insert) = self.routing.inserts.get_mut(insert) {
                insert.automation.remove(&id);
            }
        } else {
            self.automation.retain(|lane| lane.target != target);
        }
    }
    /// The curve that sets the value during playback, if there is one.
    pub fn automation(&self, target: AutomationTarget) -> Option<&Curve> {
        self.curve(target).filter(|curve| curve.is_active())
    }
    pub(crate) fn validate_automation(&self) -> Result<()> {
        for (index, lane) in self.automation.iter().enumerate() {
            lane.curve.validate(|value| match lane.target {
                AutomationTarget::Volume => (0.0..=2.0).contains(&value),
                AutomationTarget::Pan => (-1.0..=1.0).contains(&value),
                AutomationTarget::Parameter { .. } => false,
            })?;
            if matches!(lane.target, AutomationTarget::Parameter { .. })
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

/// The active lanes of a track, prepared for the audio thread.
#[derive(Default)]
pub(crate) struct Moves {
    volume: Vec<(f64, f32)>,
    pan: Vec<(f64, f32)>,
}

impl Moves {
    pub fn prepare(track: &Track) -> Self {
        let heights = |target, scale| {
            track
                .automation(target)
                .map(|curve| curve.heights(scale))
                .unwrap_or_default()
        };
        Self {
            volume: heights(AutomationTarget::Volume, Scale::Fader),
            pan: heights(AutomationTarget::Pan, Scale::PAN),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.volume.is_empty() && self.pan.is_empty()
    }
    /// The gains of both sides at a frame, given the controls of the mixer.
    fn gains(&self, frame: f64, gain: f32, pan: f32) -> [f32; 2] {
        let gain =
            height_at(&self.volume, false, frame).map_or(gain, |height| Scale::Fader.value(height));
        let pan = height_at(&self.pan, false, frame).map_or(pan, |height| Scale::PAN.value(height));
        sides(gain, pan)
    }
}

pub(crate) fn sides(gain: f32, pan: f32) -> [f32; 2] {
    [gain * (1.0 - pan.max(0.0)), gain * (1.0 + pan.min(0.0))]
}

/// Moves of one block, and the project frames it covers.
#[derive(Clone, Copy)]
pub(crate) struct MoveInput<'a> {
    pub tracks: &'a [Moves],
    /// Project frame of the first frame that enters the graph.
    pub from: f64,
    pub step: f64,
    /// The loop, once what enters the graph has gone back to its start while
    /// its end is still on the way.
    pub wrapped: Option<(f64, f64)>,
    pub playing: bool,
}

impl MoveInput<'_> {
    /// The project frame at `index` in a block that arrives `late` frames after
    /// it entered the graph.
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
    /// Multiply a block that reaches the fader `late` frames after it entered
    /// the graph.
    pub fn apply(&self, track: usize, late: usize, gain: f32, pan: f32, block: &mut [[f32; 2]]) {
        let moves = &self.tracks[track];
        let at = |index| moves.gains(self.frame(index, late), gain, pan);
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
