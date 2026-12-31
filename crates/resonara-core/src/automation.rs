//! Values of a track that change along the arrangement.
use crate::{Result, Track, fader};
use serde::{Deserialize, Serialize};

pub const MAX_POINTS: usize = 1 << 16;
/// Frames between two evaluations of a lane; gains are ramped in between.
const STRIDE: usize = 32;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum AutomationTarget {
    Volume,
    Pan,
}

impl AutomationTarget {
    /// The height of a value in its lane, from 0 to 1. Between two points the
    /// height changes evenly, so volume follows the scale of the fader.
    pub fn height(self, value: f32) -> f32 {
        match self {
            Self::Volume => fader::gain_to_fraction(value),
            Self::Pan => (value + 1.) / 2.,
        }
    }
    pub fn value(self, height: f32) -> f32 {
        match self {
            Self::Volume => fader::gain_from_fraction(height),
            Self::Pan => height.clamp(0., 1.) * 2. - 1.,
        }
    }
    fn valid(self, value: f32) -> bool {
        match self {
            Self::Volume => (0.0..=2.0).contains(&value),
            Self::Pan => (-1.0..=1.0).contains(&value),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct AutomationPoint {
    /// Project frame.
    pub at: u64,
    /// A linear gain, or a pan from -1 to 1.
    pub value: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AutomationLane {
    pub target: AutomationTarget,
    /// In the order of time. Two points at one frame make a step.
    pub points: Vec<AutomationPoint>,
    /// Otherwise the points are kept, and the control of the mixer applies.
    #[serde(default = "enabled")]
    pub enabled: bool,
}
fn enabled() -> bool {
    true
}

impl AutomationLane {
    pub fn new(target: AutomationTarget) -> Self {
        Self {
            target,
            points: vec![],
            enabled: true,
        }
    }
    fn validate(&self) -> Result<()> {
        if self.points.len() > MAX_POINTS
            || self.points.iter().any(|p| !self.target.valid(p.value))
            || self.points.windows(2).any(|pair| pair[0].at > pair[1].at)
        {
            return Err("Invalid automation".into());
        }
        Ok(())
    }
    /// The value at a frame. The first and the last point hold on outwards.
    pub fn value_at(&self, frame: f64) -> Option<f32> {
        let heights: Vec<_> = self.heights().collect();
        height_at(&heights, frame).map(|height| self.target.value(height))
    }
    fn heights(&self) -> impl Iterator<Item = (f64, f32)> {
        self.points
            .iter()
            .map(|p| (p.at as f64, self.target.height(p.value)))
    }
}

fn height_at(points: &[(f64, f32)], frame: f64) -> Option<f32> {
    let next = points.partition_point(|(at, _)| *at <= frame);
    let Some(&(from, low)) = next.checked_sub(1).and_then(|i| points.get(i)) else {
        return points.first().map(|(_, height)| *height);
    };
    let Some(&(to, high)) = points.get(next) else {
        return Some(low);
    };
    Some(low + (high - low) * ((frame - from) / (to - from)) as f32)
}

impl Track {
    /// The lane that sets the value during playback, if there is one.
    pub fn automation(&self, target: AutomationTarget) -> Option<&AutomationLane> {
        self.automation
            .iter()
            .find(|lane| lane.target == target && lane.enabled && !lane.points.is_empty())
    }
    pub(crate) fn validate_automation(&self) -> Result<()> {
        for (index, lane) in self.automation.iter().enumerate() {
            lane.validate()?;
            if self.automation[..index]
                .iter()
                .any(|other| other.target == lane.target)
            {
                return Err("A value has two automation lanes".into());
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
        let heights = |target| {
            track
                .automation(target)
                .map(|lane| lane.heights().collect())
                .unwrap_or_default()
        };
        Self {
            volume: heights(AutomationTarget::Volume),
            pan: heights(AutomationTarget::Pan),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.volume.is_empty() && self.pan.is_empty()
    }
    /// The gains of both sides at a frame, given the controls of the mixer.
    fn gains(&self, frame: f64, gain: f32, pan: f32) -> [f32; 2] {
        let gain = height_at(&self.volume, frame)
            .map_or(gain, |height| AutomationTarget::Volume.value(height));
        let pan =
            height_at(&self.pan, frame).map_or(pan, |height| AutomationTarget::Pan.value(height));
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
    /// Multiply a block that reaches the fader `late` frames after it entered
    /// the graph.
    pub fn apply(&self, track: usize, late: usize, gain: f32, pan: f32, block: &mut [[f32; 2]]) {
        let moves = &self.tracks[track];
        let at = |index: usize| {
            if !self.playing {
                return moves.gains(self.from, gain, pan);
            }
            let mut frame = self.from + (index as f64 - late as f64) * self.step;
            if let Some((start, end)) = self.wrapped
                && frame < start
            {
                frame = end - (start - frame) % (end - start);
            }
            moves.gains(frame, gain, pan)
        };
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
