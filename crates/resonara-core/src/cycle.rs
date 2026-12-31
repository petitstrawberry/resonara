//! The loop of the transport.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering, fence};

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
