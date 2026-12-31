use resonara_core::*;
use std::sync::Arc;

fn clip(start: u64, frames: usize) -> Clip {
    Clip {
        source_channels: 1,
        start,
        source_offset: 0,
        frames,
        samples: Arc::new((0..frames).map(|i| [i as f32 / 1000.; 2]).collect()),
        edit: Default::default(),
    }
}
fn track(clips: Vec<Clip>) -> Track {
    Track {
        clips,
        ..Default::default()
    }
}
fn instrument(regions: Vec<NoteRegion>) -> Track {
    Track {
        instrument: Some(Instrument {
            plugin: ClapInsert {
                library: "test.clap".into(),
                plugin_id: "test".into(),
                name: "Test".into(),
                state: vec![],
                parameters: vec![],
            },
            regions,
        }),
        ..Default::default()
    }
}
fn project(tracks: Vec<Track>) -> Project {
    Project {
        tracks,
        ..Default::default()
    }
}
/// Start, length and the offset into the source of every region, by time.
fn spans(p: &Project, track: usize) -> Vec<(u64, usize, usize)> {
    let mut spans: Vec<_> = p.tracks[track]
        .clips
        .iter()
        .map(|c| (c.start, c.frames, c.source_offset))
        .collect();
    spans.sort();
    spans
}

#[test]
fn clearing_leaves_a_gap_and_keeps_both_sides() {
    let mut p = project(vec![
        track(vec![clip(0, 100), clip(200, 50)]),
        track(vec![clip(10, 20), clip(40, 5)]),
        track(vec![clip(0, 100)]),
    ]);
    p.clear_range(0..=1, 30, 60);
    assert_eq!(spans(&p, 0), [(0, 30, 0), (60, 40, 60), (200, 50, 0)]);
    assert_eq!(spans(&p, 1), [(10, 20, 0)]);
    assert_eq!(spans(&p, 2), [(0, 100, 0)]);
}
#[test]
fn a_copy_replaces_what_is_at_its_new_place() {
    let mut p = project(vec![track(vec![clip(0, 100)]), track(vec![clip(0, 400)])]);
    let copy = p.copy_range(0..=0, 20, 120);
    assert_eq!((copy.length, copy.tracks()), (100, 1));
    p.paste_range(1, 200, &copy).unwrap();
    assert_eq!(spans(&p, 1), [(0, 200, 0), (200, 80, 20), (300, 100, 300)]);
    assert_eq!(spans(&p, 0), [(0, 100, 0)]);
    p.validate().unwrap();
}
#[test]
fn splitting_a_range_cuts_overlapping_regions_too() {
    let mut p = project(vec![track(vec![clip(0, 100), clip(10, 100)])]);
    p.split_range(0..=0, 20, 50);
    assert_eq!(p.tracks[0].clips.len(), 6);
    assert_eq!(
        p.tracks[0].clips.iter().map(|c| c.frames).sum::<usize>(),
        200
    );
}
#[test]
fn a_copy_that_does_not_fit_changes_nothing() {
    let mut p = project(vec![track(vec![clip(0, 100)]), track(vec![clip(0, 100)])]);
    let copy = p.copy_range(0..=1, 0, 50);
    assert!(p.paste_range(1, 0, &copy).is_err());
    p.sample_rate = 44100;
    assert!(p.paste_range(0, 0, &copy).is_err());
    assert_eq!(spans(&p, 1), [(0, 100, 0)]);
}
#[test]
fn notes_move_in_ticks_and_only_between_instruments() {
    let region = NoteRegion {
        start: 0,
        offset: 0,
        length: 3840,
        notes: vec![Note {
            start: 960,
            length: 960,
            key: 60,
            velocity: 100,
        }],
    };
    // One beat is 24000 frames.
    let mut p = project(vec![instrument(vec![region]), track(vec![])]);
    let copy = p.copy_range(0..=0, 24000, 48000);
    p.clear_range(0..=0, 24000, 48000);
    let regions = |p: &Project| -> Vec<(u64, u64, u64)> {
        let regions = &p.tracks[0].instrument.as_ref().unwrap().regions;
        let mut spans: Vec<_> = regions
            .iter()
            .map(|r| (r.start, r.offset, r.length))
            .collect();
        spans.sort();
        spans
    };
    assert_eq!(regions(&p), [(0, 0, 960), (1920, 1920, 1920)]);
    p.paste_range(0, 96000, &copy).unwrap();
    assert_eq!(regions(&p)[2], (3840, 960, 960));
    assert!(p.paste_range(1, 0, &copy).is_err());
}
