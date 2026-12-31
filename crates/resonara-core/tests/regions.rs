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
fn starts(p: &Project, track: usize) -> Vec<u64> {
    p.tracks[track].clips.iter().map(|c| c.start).collect()
}

#[test]
fn copies_keep_their_distances_and_leave_what_is_there() {
    let mut p = project(vec![
        track(vec![clip(100, 50), clip(400, 50)]),
        track(vec![clip(300, 20)]),
        track(vec![]),
    ]);
    let copy = p.copy_regions(&[(0, 0), (1, 0)]).unwrap();
    assert_eq!(copy.length, 220);
    assert_eq!(p.paste_regions(1, 1000, &copy).unwrap(), [(1, 1), (2, 0)]);
    assert_eq!(starts(&p, 1), [300, 1000]);
    assert_eq!(starts(&p, 2), [1200]);
    assert_eq!(starts(&p, 0), [100, 400]);
    // The lower one would have no track.
    assert!(p.paste_regions(2, 0, &copy).is_err());
    assert_eq!(p.regions().count(), 5);
    p.sample_rate = 44100;
    assert!(p.paste_regions(0, 0, &copy).is_err());
    assert!(p.copy_regions(&[(0, 9)]).is_none());
}
#[test]
fn removing_takes_exactly_the_listed_regions() {
    let mut p = project(vec![
        track(vec![clip(0, 10), clip(20, 10), clip(40, 10)]),
        track(vec![clip(5, 10)]),
    ]);
    p.remove_regions(&[(0, 0), (1, 0), (0, 2), (0, 0), (7, 7)]);
    assert_eq!(starts(&p, 0), [20]);
    assert!(p.tracks[1].clips.is_empty());
}
#[test]
fn regions_move_together_in_time_and_across_tracks() {
    let mut p = project(vec![
        track(vec![clip(100, 10), clip(200, 10)]),
        track(vec![clip(300, 10)]),
        track(vec![]),
    ]);
    let ids = [(0, 1), (1, 0)];
    assert_eq!(p.move_regions(&ids, -50, 0).unwrap(), ids);
    assert_eq!((starts(&p, 0), starts(&p, 1)), (vec![100, 150], vec![250]));
    assert_eq!(p.move_regions(&ids, 10, 1).unwrap(), [(1, 0), (2, 0)]);
    assert_eq!(starts(&p, 0), [100]);
    assert_eq!((starts(&p, 1), starts(&p, 2)), (vec![160], vec![260]));
    assert!(p.move_regions(&[(2, 0)], 5, 1).is_err());
    assert!(p.move_regions(&[(0, 0)], 5, -1).is_err());
    assert_eq!((starts(&p, 0), starts(&p, 2)), (vec![100], vec![260]));
}
#[test]
fn notes_go_in_ticks_and_only_between_instruments() {
    // One beat is 24000 frames.
    let region = NoteRegion {
        start: 960,
        offset: 0,
        length: 960,
        notes: vec![],
    };
    let mut p = project(vec![instrument(vec![region]), track(vec![clip(0, 10)])]);
    assert_eq!(p.region_span((0, 0)), Some((24000, 48000)));
    p.move_regions(&[(0, 0)], 24000, 0).unwrap();
    let copy = p.copy_regions(&[(0, 0)]).unwrap();
    p.paste_regions(0, 96000, &copy).unwrap();
    let regions = &p.tracks[0].instrument.as_ref().unwrap().regions;
    assert_eq!((regions[0].start, regions[1].start), (1920, 3840));
    assert!(p.paste_regions(1, 0, &copy).is_err());
    assert!(p.move_regions(&[(0, 0)], 0, 1).is_err());
}
