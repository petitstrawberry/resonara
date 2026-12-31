//! Work on several regions at once: audio and notes, on any tracks.
use crate::{Clip, NoteRegion, Project, Result, Track};

/// The track of a region, and its place among the clips or notes there.
pub type RegionId = (usize, usize);

#[derive(Clone, Debug)]
enum Region {
    Audio(Clip),
    Notes(NoteRegion),
}
/// Copied regions with their places relative to the first one.
#[derive(Clone, Debug)]
pub struct RegionCopy {
    /// From the start of the first to the end of the last, in project frames.
    pub length: u64,
    sample_rate: u32,
    /// The number of tracks below the uppermost, and a region whose start is
    /// relative: in frames for audio, in ticks for notes.
    regions: Vec<(usize, Region)>,
}

impl Track {
    fn take_region(&mut self, index: usize) -> Region {
        match &mut self.instrument {
            Some(instrument) => Region::Notes(instrument.regions.remove(index)),
            None => Region::Audio(self.clips.remove(index)),
        }
    }
    /// Whether the region can be on this track.
    fn takes(&self, region: &Region) -> bool {
        matches!(region, Region::Notes(_)) == self.instrument.is_some()
    }
    /// The place it got.
    fn put_region(&mut self, region: Region) -> usize {
        match (region, &mut self.instrument) {
            (Region::Notes(region), Some(instrument)) => {
                instrument.regions.push(region);
                instrument.regions.len() - 1
            }
            (Region::Audio(clip), None) => {
                self.clips.push(clip);
                self.clips.len() - 1
            }
            _ => unreachable!("checked by takes"),
        }
    }
}

impl Project {
    pub fn regions(&self) -> impl Iterator<Item = RegionId> + '_ {
        self.tracks.iter().enumerate().flat_map(|(track, item)| {
            let count = match &item.instrument {
                Some(instrument) => instrument.regions.len(),
                None => item.clips.len(),
            };
            (0..count).map(move |index| (track, index))
        })
    }
    /// Start and end in project frames.
    pub fn region_span(&self, (track, index): RegionId) -> Option<(u64, u64)> {
        let track = self.tracks.get(track)?;
        Some(match &track.instrument {
            Some(instrument) => {
                let region = instrument.regions.get(index)?;
                let frames = |ticks| self.ticks_to_frames(ticks).round() as u64;
                (frames(region.start), frames(region.end()))
            }
            None => {
                let clip = track.clips.get(index)?;
                (clip.start, clip.start + clip.frames as u64)
            }
        })
    }
    /// From the start of the first of these regions to the end of the last.
    pub fn regions_span(&self, regions: &[RegionId]) -> Option<(u64, u64)> {
        regions
            .iter()
            .filter_map(|id| self.region_span(*id))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// None if there are no such regions.
    pub fn copy_regions(&self, regions: &[RegionId]) -> Option<RegionCopy> {
        let (start, end) = self.regions_span(regions)?;
        let ticks = self.frames_to_ticks(start as f64);
        let top = regions.iter().map(|(track, _)| *track).min()?;
        let regions = regions
            .iter()
            .filter_map(|&(track, index)| {
                let region = match &self.tracks.get(track)?.instrument {
                    Some(instrument) => {
                        let mut region = instrument.regions.get(index)?.clone();
                        region.start = region.start.saturating_sub(ticks);
                        Region::Notes(region)
                    }
                    None => {
                        let mut clip = self.tracks[track].clips.get(index)?.clone();
                        clip.start -= start;
                        Region::Audio(clip)
                    }
                };
                Some((track - top, region))
            })
            .collect();
        Some(RegionCopy {
            length: end - start,
            sample_rate: self.sample_rate,
            regions,
        })
    }
    /// Add copied regions from a time and a track on. Nothing changes if one of
    /// them has no track to go to.
    pub fn paste_regions(
        &mut self,
        track: usize,
        at: u64,
        copy: &RegionCopy,
    ) -> Result<Vec<RegionId>> {
        if copy.sample_rate != self.sample_rate {
            return Err("The copy has a different sample rate".into());
        }
        at.checked_add(copy.length)
            .ok_or("The position is too late")?;
        for (row, region) in &copy.regions {
            let target = self
                .tracks
                .get(track + row)
                .ok_or("There are not enough tracks below the selected one")?;
            if !target.takes(region) {
                return Err("Audio and notes need tracks of their kind".into());
            }
        }
        let ticks = self.frames_to_ticks(at as f64);
        Ok(copy
            .regions
            .iter()
            .cloned()
            .map(|(row, mut region)| {
                match &mut region {
                    Region::Audio(clip) => clip.start += at,
                    Region::Notes(notes) => notes.start += ticks,
                }
                (track + row, self.tracks[track + row].put_region(region))
            })
            .collect())
    }
    pub fn remove_regions(&mut self, regions: &[RegionId]) {
        for (track, index) in from_last(regions) {
            if self.region_span((track, index)).is_some() {
                self.tracks[track].take_region(index);
            }
        }
    }
    /// Move regions in time, and by a number of tracks. Returns them in the same
    /// order. Nothing changes if one of them has no track to go to.
    pub fn move_regions(
        &mut self,
        regions: &[RegionId],
        frames: i64,
        rows: isize,
    ) -> Result<Vec<RegionId>> {
        let moved = |start: u64| start.saturating_add_signed(frames);
        let mut targets = Vec::with_capacity(regions.len());
        for &(track, index) in regions {
            self.region_span((track, index)).ok_or("No such region")?;
            let target = track.checked_add_signed(rows);
            let target = target.filter(|target| {
                self.tracks.get(*target).is_some_and(|target| {
                    target.instrument.is_some() == self.tracks[track].instrument.is_some()
                })
            });
            targets.push(target.ok_or("Audio and notes need tracks of their kind")?);
        }
        for &(track, index) in regions {
            let ticks = self.tracks[track].instrument.as_ref().map(|instrument| {
                let start = self.ticks_to_frames(instrument.regions[index].start);
                self.frames_to_ticks((start + frames as f64).max(0.))
            });
            let track = &mut self.tracks[track];
            match (&mut track.instrument, ticks) {
                (Some(instrument), Some(ticks)) => instrument.regions[index].start = ticks,
                _ => track.clips[index].start = moved(track.clips[index].start),
            }
        }
        if rows == 0 {
            return Ok(regions.to_vec());
        }
        let mut taken: Vec<_> = from_last(regions)
            .into_iter()
            .map(|(track, index)| ((track, index), Some(self.tracks[track].take_region(index))))
            .collect();
        let mut places = Vec::with_capacity(regions.len());
        for (id, target) in regions.iter().zip(targets) {
            let region = taken
                .iter_mut()
                .find(|(taken, _)| taken == id)
                .and_then(|(_, region)| region.take())
                .ok_or("A region is listed twice")?;
            places.push((target, self.tracks[target].put_region(region)));
        }
        Ok(places)
    }
}

/// Later places first, so that taking one out leaves the others where they are.
fn from_last(regions: &[RegionId]) -> Vec<RegionId> {
    let mut sorted = regions.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    sorted.dedup();
    sorted
}
