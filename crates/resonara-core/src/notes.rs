//! Instrument tracks: note regions on the musical grid and their playback form.
//!
//! Note positions are ticks, so regions stay on their bars when the tempo
//! changes. Conversion to project frames happens off the audio thread.
use crate::{ClapInsert, Project, Result};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub const TICKS_PER_QUARTER: u64 = 960;
/// Keeps every position exactly representable once converted to frames.
pub const MAX_TICKS: u64 = 1 << 36;
pub const MAX_REGION_NOTES: usize = 1 << 18;
pub const KEYS: usize = 128;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Note {
    /// From the start of the region's content, before `NoteRegion::offset`.
    pub start: u64,
    pub length: u64,
    /// MIDI key number, 60 is middle C.
    pub key: u8,
    /// 1 to 127.
    pub velocity: u8,
}
impl Note {
    pub fn end(&self) -> u64 {
        self.start + self.length
    }
    fn valid(&self) -> bool {
        self.start <= MAX_TICKS
            && (1..=MAX_TICKS).contains(&self.length)
            && (self.key as usize) < KEYS
            && (1..=127).contains(&self.velocity)
    }
}

/// A window onto notes. Trimming and splitting move the window's edges and keep
/// the notes outside it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NoteRegion {
    /// Position in the project.
    pub start: u64,
    /// First visible tick of the content.
    #[serde(default)]
    pub offset: u64,
    pub length: u64,
    pub notes: Vec<Note>,
}
impl NoteRegion {
    pub fn end(&self) -> u64 {
        self.start + self.length
    }
    pub fn valid(&self) -> bool {
        self.start <= MAX_TICKS
            && self.offset <= MAX_TICKS
            && (1..=MAX_TICKS).contains(&self.length)
            && self.notes.len() <= MAX_REGION_NOTES
            && self.notes.iter().all(Note::valid)
    }
    /// A note sounds when it starts inside the window, and ends with the region.
    pub fn sounds(&self, note: &Note) -> bool {
        (self.offset..self.offset + self.length).contains(&note.start)
    }
    /// Sounding notes at project ticks.
    pub fn sounding(&self) -> impl Iterator<Item = Note> + '_ {
        self.notes
            .iter()
            .filter(|note| self.sounds(note))
            .map(|note| {
                let start = note.start - self.offset;
                Note {
                    start: self.start + start,
                    length: note.length.min(self.length - start),
                    ..*note
                }
            })
    }
    /// Cut at a distance from the start and return the right part.
    pub fn split_relative(&mut self, at: u64) -> Result<Self> {
        if at == 0 || at >= self.length {
            return Err("Split position must be inside a region".into());
        }
        let right = Self {
            start: self.start + at,
            offset: self.offset + at,
            length: self.length - at,
            notes: self.notes.clone(),
        };
        self.length = at;
        Ok(right)
    }
    /// Keep `from..to`, measured from the start.
    pub fn trim_relative(&mut self, from: u64, to: u64) -> Result<()> {
        if from >= to || to > self.length {
            return Err("Trim range must be inside the region".into());
        }
        self.start += from;
        self.offset += from;
        self.length = to - from;
        Ok(())
    }
}

/// What makes a track an instrument track.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Instrument {
    pub plugin: ClapInsert,
    #[serde(default)]
    pub regions: Vec<NoteRegion>,
}
impl Instrument {
    pub fn new(plugin: ClapInsert) -> Self {
        Self {
            plugin,
            regions: Vec::new(),
        }
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.plugin.validate()?;
        if self.regions.iter().all(NoteRegion::valid) {
            Ok(())
        } else {
            Err("Invalid note region".into())
        }
    }
    pub fn end(&self) -> u64 {
        self.regions.iter().map(NoteRegion::end).max().unwrap_or(0)
    }
}

impl Project {
    pub fn frames_per_tick(&self) -> f64 {
        self.sample_rate as f64 * 60. / (self.tempo * TICKS_PER_QUARTER as f64)
    }
    pub fn ticks_to_frames(&self, ticks: u64) -> f64 {
        ticks as f64 * self.frames_per_tick()
    }
    /// The nearest tick.
    pub fn frames_to_ticks(&self, frames: f64) -> u64 {
        ((frames / self.frames_per_tick()).round().max(0.) as u64).min(MAX_TICKS)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScheduledNote {
    pub frame: f64,
    pub key: u8,
    /// Zero ends the note.
    pub velocity: u8,
}
#[derive(Clone, Copy)]
struct Span {
    start: f64,
    end: f64,
    velocity: u8,
}
/// One track's notes in project frames. A key holds one voice: a repeated note
/// ends the previous one.
#[derive(Default)]
pub(crate) struct NoteSchedule {
    events: Vec<ScheduledNote>,
    keys: Vec<Vec<Span>>,
}
impl NoteSchedule {
    pub fn prepare(instrument: &Instrument, frames_per_tick: f64) -> Self {
        let mut keys = vec![Vec::<Note>::new(); KEYS];
        for note in instrument.regions.iter().flat_map(NoteRegion::sounding) {
            keys[note.key as usize].push(note);
        }
        let mut events = Vec::new();
        let keys: Vec<Vec<Span>> = keys
            .into_iter()
            .enumerate()
            .map(|(key, mut notes)| {
                // Of simultaneous notes on one key, the longest remains.
                notes.sort_by_key(|note| (note.start, std::cmp::Reverse(note.length)));
                notes.dedup_by_key(|note| note.start);
                (0..notes.len())
                    .map(|index| {
                        let note = notes[index];
                        let end = notes
                            .get(index + 1)
                            .map_or(note.end(), |next| note.end().min(next.start));
                        let span = Span {
                            start: note.start as f64 * frames_per_tick,
                            end: end as f64 * frames_per_tick,
                            velocity: note.velocity,
                        };
                        for (frame, velocity) in [(span.start, span.velocity), (span.end, 0)] {
                            events.push(ScheduledNote {
                                frame,
                                key: key as u8,
                                velocity,
                            });
                        }
                        span
                    })
                    .collect()
            })
            .collect();
        // Release before striking again at the same frame.
        events.sort_by(|a, b| {
            a.frame
                .total_cmp(&b.frame)
                .then((a.velocity != 0).cmp(&(b.velocity != 0)))
                .then(a.key.cmp(&b.key))
        });
        Self { events, keys }
    }
    /// Events in `from..to`.
    pub fn between(&self, from: f64, to: f64) -> &[ScheduledNote] {
        let begin = self.events.partition_point(|event| event.frame < from);
        let end = self.events.partition_point(|event| event.frame < to);
        &self.events[begin..end.max(begin)]
    }
    /// Velocity of the note that started before `frame` and still sounds there.
    pub fn held(&self, key: u8, frame: f64) -> Option<u8> {
        let spans = self.keys.get(key as usize)?;
        let next = spans.partition_point(|span| span.start < frame);
        let span = &spans[next.checked_sub(1)?];
        (frame < span.end).then_some(span.velocity)
    }
}

/// Keys played by hand, written by any thread and read by the audio thread.
/// They sound on one track, also while the transport is stopped.
pub struct LiveKeys {
    track: AtomicUsize,
    /// Number of presses in the upper bits, velocity (0 when up) in the lowest 7.
    keys: [AtomicU32; KEYS],
}
impl Default for LiveKeys {
    fn default() -> Self {
        Self {
            track: AtomicUsize::new(usize::MAX),
            keys: [const { AtomicU32::new(0) }; KEYS],
        }
    }
}
impl LiveKeys {
    /// The track that sounds. Keys held on the previous one are released there.
    pub fn target(&self, track: Option<usize>) {
        self.track
            .store(track.unwrap_or(usize::MAX), Ordering::Release);
    }
    pub fn targeted(&self) -> Option<usize> {
        Some(self.track.load(Ordering::Acquire)).filter(|&track| track != usize::MAX)
    }
    /// Ignored while no track is targeted.
    pub fn press(&self, key: u8, velocity: u8) {
        if self.targeted().is_none() {
            return;
        }
        if let Some(state) = self.keys.get(key as usize) {
            let _ = state.fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                Some(((state & !127).wrapping_add(128)) | velocity.clamp(1, 127) as u32)
            });
        }
    }
    pub fn release(&self, key: u8) {
        if let Some(state) = self.keys.get(key as usize) {
            state.fetch_and(!127, Ordering::AcqRel);
        }
    }
    pub fn release_all(&self) {
        for state in &self.keys {
            state.fetch_and(!127, Ordering::AcqRel);
        }
    }
    pub(crate) fn state(&self, key: usize) -> LiveKey {
        LiveKey(self.keys[key].load(Ordering::Acquire))
    }
}
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct LiveKey(u32);
impl LiveKey {
    pub fn velocity(self) -> u8 {
        (self.0 & 127) as u8
    }
    /// Pressed since `previous`, even if it has been released again.
    pub fn pressed_since(self, previous: Self) -> bool {
        self.0 >> 7 != previous.0 >> 7
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: u64, length: u64, key: u8) -> Note {
        Note {
            start,
            length,
            key,
            velocity: 100,
        }
    }
    fn region(start: u64, length: u64, notes: Vec<Note>) -> NoteRegion {
        NoteRegion {
            start,
            offset: 0,
            length,
            notes,
        }
    }
    fn schedule(regions: Vec<NoteRegion>) -> NoteSchedule {
        let plugin = ClapInsert {
            library: "a.clap".into(),
            plugin_id: "a".into(),
            name: "A".into(),
            state: vec![],
            parameters: vec![],
        };
        NoteSchedule::prepare(&Instrument { plugin, regions }, 1.)
    }
    fn events(schedule: &NoteSchedule) -> Vec<(f64, u8, bool)> {
        schedule
            .between(0., f64::MAX)
            .iter()
            .map(|event| (event.frame, event.key, event.velocity != 0))
            .collect()
    }

    #[test]
    fn splitting_plays_the_same_notes_and_cuts_only_the_one_across_the_cut() {
        let whole = region(
            100,
            1000,
            vec![note(0, 200, 60), note(400, 300, 62), note(700, 100, 64)],
        );
        let mut left = whole.clone();
        let right = left.split_relative(500).unwrap();
        assert_eq!((left.start, left.length), (100, 500));
        assert_eq!((right.start, right.offset, right.length), (600, 500, 500));
        let left: Vec<_> = left.sounding().collect();
        assert_eq!(left, [note(100, 200, 60), note(500, 100, 62)]);
        assert_eq!(right.sounding().collect::<Vec<_>>(), [note(800, 100, 64)]);
        assert!(whole.clone().split_relative(0).is_err());
        assert!(whole.clone().split_relative(1000).is_err());
    }
    #[test]
    fn trimming_keeps_hidden_notes() {
        let mut trimmed = region(0, 1000, vec![note(0, 100, 60), note(500, 100, 62)]);
        trimmed.trim_relative(200, 550).unwrap();
        assert_eq!(trimmed.notes.len(), 2);
        assert_eq!(trimmed.sounding().collect::<Vec<_>>(), [note(500, 50, 62)]);
        assert!(trimmed.trim_relative(10, 351).is_err());
        assert!(trimmed.trim_relative(10, 10).is_err());
    }
    #[test]
    fn a_repeated_key_is_released_before_it_is_struck_again() {
        let schedule = schedule(vec![
            region(0, 1000, vec![note(0, 500, 60)]),
            region(200, 1000, vec![note(0, 100, 60)]),
        ]);
        assert_eq!(
            events(&schedule),
            [
                (0., 60, true),
                (200., 60, false),
                (200., 60, true),
                (300., 60, false)
            ]
        );
    }
    #[test]
    fn simultaneous_notes_on_one_key_become_the_longest() {
        let schedule = schedule(vec![region(
            0,
            1000,
            vec![note(10, 20, 60), note(10, 90, 60)],
        )]);
        assert_eq!(events(&schedule), [(10., 60, true), (100., 60, false)]);
    }
    #[test]
    fn held_reports_notes_that_began_earlier() {
        let schedule = schedule(vec![region(0, 1000, vec![note(100, 100, 60)])]);
        // The event at its own start strikes the note.
        assert_eq!(schedule.held(60, 100.), None);
        assert_eq!(schedule.held(60, 100.5), Some(100));
        assert_eq!(schedule.held(60, 199.), Some(100));
        assert_eq!(schedule.held(60, 200.), None);
        assert_eq!(schedule.held(61, 150.), None);
        assert_eq!(NoteSchedule::default().held(60, 0.), None);
    }
    #[test]
    fn live_keys_remember_a_press_that_was_released_at_once() {
        let keys = LiveKeys::default();
        keys.press(60, 1);
        assert_eq!(keys.state(60).velocity(), 0);
        keys.target(Some(0));
        let before = keys.state(60);
        keys.press(60, 90);
        assert_eq!(keys.state(60).velocity(), 90);
        keys.release(60);
        let after = keys.state(60);
        assert_eq!(after.velocity(), 0);
        assert!(after.pressed_since(before));
        assert!(!after.pressed_since(after));
        keys.press(200, 1);
    }
    #[test]
    fn invalid_regions_are_rejected() {
        assert!(region(0, 1, vec![]).valid());
        assert!(!region(0, 0, vec![]).valid());
        assert!(!region(u64::MAX, 1, vec![]).valid());
        assert!(!region(0, 1, vec![note(0, 0, 60)]).valid());
        assert!(!region(0, 1, vec![note(0, 1, 128)]).valid());
        assert!(
            !region(
                0,
                1,
                vec![Note {
                    velocity: 0,
                    ..note(0, 1, 60)
                }]
            )
            .valid()
        );
    }
}
