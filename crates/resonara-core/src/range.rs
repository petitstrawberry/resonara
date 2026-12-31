//! A stretch of time on some tracks: the loop of the transport, and what can be
//! done to everything inside a selected range.
use crate::{Clip, NoteRegion, Project, Result};
use serde::{Deserialize, Serialize};
use std::{
    ops::RangeInclusive,
    sync::atomic::{AtomicU64, Ordering, fence},
};

/// The part of the project that playback repeats, in project frames.
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Cycle {
    pub start: u64,
    pub end: u64,
    pub enabled: bool,
}
impl Cycle {
    pub(crate) fn valid(self) -> bool {
        self.start < self.end
    }
    pub fn contains(self, frame: u64) -> bool {
        (self.start..self.end).contains(&frame)
    }
}

/// The loop as the audio thread reads it. Written by one thread at a time; both
/// ends always belong together.
#[derive(Default)]
pub struct CycleControl {
    /// Odd while the ends are being written.
    version: AtomicU64,
    start: AtomicU64,
    /// Zero without a loop.
    end: AtomicU64,
}
impl CycleControl {
    pub fn set(&self, cycle: Option<Cycle>) {
        let (start, end) = cycle
            .filter(|cycle| cycle.enabled && cycle.valid())
            .map_or((0, 0), |cycle| (cycle.start, cycle.end));
        let version = self.version.load(Ordering::Relaxed);
        self.version.store(version | 1, Ordering::Relaxed);
        fence(Ordering::Release);
        self.start.store(start, Ordering::Relaxed);
        self.end.store(end, Ordering::Relaxed);
        self.version.store((version | 1) + 1, Ordering::Release);
    }
    /// The ends in force, or `previous` while they are being written.
    pub(crate) fn read(&self, previous: Option<(u64, u64)>) -> Option<(u64, u64)> {
        let version = self.version.load(Ordering::Acquire);
        let ends = (
            self.start.load(Ordering::Relaxed),
            self.end.load(Ordering::Relaxed),
        );
        fence(Ordering::Acquire);
        if version & 1 != 0 || self.version.load(Ordering::Relaxed) != version {
            return previous;
        }
        (ends.1 != 0).then_some(ends)
    }
}

/// What one track holds inside a range, measured from the start of the range.
#[derive(Clone, Debug)]
enum Content {
    /// Positions in project frames.
    Audio(Vec<Clip>),
    /// Positions in ticks.
    Notes(Vec<NoteRegion>),
}
/// A copy of a range, to be put elsewhere.
#[derive(Clone, Debug)]
pub struct RangeCopy {
    /// In project frames.
    pub length: u64,
    sample_rate: u32,
    tracks: Vec<Content>,
}
impl RangeCopy {
    pub fn tracks(&self) -> usize {
        self.tracks.len()
    }
    pub fn is_empty(&self) -> bool {
        self.tracks.iter().all(|content| match content {
            Content::Audio(clips) => clips.is_empty(),
            Content::Notes(regions) => regions.is_empty(),
        })
    }
}

/// The part of a region from `start` to `end` that lies in `from..to`, measured
/// from the start of the region.
fn inside(start: u64, end: u64, from: u64, to: u64) -> Option<(u64, u64)> {
    let (a, b) = (start.max(from), end.min(to));
    (a < b).then(|| (a - start, b - start))
}

impl Project {
    fn ticks(&self, frame: u64) -> u64 {
        self.frames_to_ticks(frame as f64)
    }
    pub fn copy_range(&self, tracks: RangeInclusive<usize>, from: u64, to: u64) -> RangeCopy {
        let (first, last) = (self.ticks(from), self.ticks(to));
        let tracks = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(index, _)| tracks.contains(index))
            .map(|(_, track)| match &track.instrument {
                Some(instrument) => Content::Notes(
                    instrument
                        .regions
                        .iter()
                        .filter_map(|region| {
                            let (a, b) = inside(region.start, region.end(), first, last)?;
                            let mut copy = region.clone();
                            copy.trim_relative(a, b).ok()?;
                            copy.start -= first;
                            Some(copy)
                        })
                        .collect(),
                ),
                None => Content::Audio(
                    track
                        .clips
                        .iter()
                        .filter_map(|clip| {
                            let end = clip.start + clip.frames as u64;
                            let (a, b) = inside(clip.start, end, from, to)?;
                            let mut copy = clip.clone();
                            copy.trim_relative(a as usize, b as usize).ok()?;
                            copy.start -= from;
                            Some(copy)
                        })
                        .collect(),
                ),
            })
            .collect();
        RangeCopy {
            length: to.saturating_sub(from),
            sample_rate: self.sample_rate,
            tracks,
        }
    }

    /// Cut every region at both ends of the range.
    pub fn split_range(&mut self, tracks: RangeInclusive<usize>, from: u64, to: u64) {
        for track in tracks {
            for at in [from, to] {
                // Regions can lie on top of each other; each is cut once.
                while self.split(track, at).is_ok() {}
            }
        }
    }

    /// Leave a gap where the range was. Later regions stay where they are.
    pub fn clear_range(&mut self, tracks: RangeInclusive<usize>, from: u64, to: u64) {
        self.split_range(tracks.clone(), from, to);
        let (first, last) = (self.ticks(from), self.ticks(to));
        for index in tracks {
            let Some(track) = self.tracks.get_mut(index) else {
                break;
            };
            track.clips.retain(|clip| {
                inside(clip.start, clip.start + clip.frames as u64, from, to).is_none()
            });
            if let Some(instrument) = &mut track.instrument {
                instrument
                    .regions
                    .retain(|region| inside(region.start, region.end(), first, last).is_none());
            }
        }
    }

    /// Put a copy at a time on the tracks from `track` on, in place of what is
    /// there. Nothing changes if it does not fit.
    pub fn paste_range(&mut self, track: usize, at: u64, copy: &RangeCopy) -> Result<()> {
        if copy.sample_rate != self.sample_rate {
            return Err("The copy has a different sample rate".into());
        }
        let count = copy.tracks.len();
        let end = at
            .checked_add(copy.length)
            .ok_or("The position is too late")?;
        let targets = track
            .checked_add(count)
            .and_then(|end| self.tracks.get(track..end))
            .ok_or("There are not enough tracks below the selected one")?;
        for (target, content) in targets.iter().zip(&copy.tracks) {
            match content {
                Content::Audio(clips) if !clips.is_empty() && target.instrument.is_some() => {
                    return Err("Audio cannot go on an instrument track".into());
                }
                Content::Notes(regions) if !regions.is_empty() && target.instrument.is_none() => {
                    return Err("Notes need an instrument track".into());
                }
                _ => {}
            }
        }
        if count == 0 || copy.length == 0 {
            return Ok(());
        }
        self.clear_range(track..=track + count - 1, at, end);
        let first = self.ticks(at);
        for (target, content) in self.tracks[track..].iter_mut().zip(&copy.tracks) {
            match content {
                Content::Audio(clips) => target.clips.extend(clips.iter().cloned().map(|mut c| {
                    c.start += at;
                    c
                })),
                Content::Notes(regions) => {
                    if let Some(instrument) = &mut target.instrument {
                        instrument
                            .regions
                            .extend(regions.iter().cloned().map(|mut region| {
                                region.start += first;
                                region
                            }));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loop_is_read_whole_or_not_at_all() {
        let control = CycleControl::default();
        assert_eq!(control.read(None), None);
        let cycle = |start, end, enabled| {
            Some(Cycle {
                start,
                end,
                enabled,
            })
        };
        control.set(cycle(10, 20, true));
        assert_eq!(control.read(None), Some((10, 20)));
        control.version.fetch_add(1, Ordering::Relaxed);
        assert_eq!(control.read(Some((1, 2))), Some((1, 2)));
        control.set(cycle(30, 40, true));
        assert_eq!(control.read(None), Some((30, 40)));
        for off in [cycle(30, 40, false), cycle(40, 40, true), None] {
            control.set(off);
            assert_eq!(control.read(Some((1, 2))), None);
        }
    }
}
