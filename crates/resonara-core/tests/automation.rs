use resonara_core::{
    AutomationLane, AutomationPoint, AutomationTarget, ClapInsert, Clip, ClipEdit, Controls, Curve,
    Cycle, Engine, Insert, InsertKind, Project, Scale, Track, fader, live::Playback,
};
use std::sync::Arc;

fn lane(target: AutomationTarget, points: &[(u64, f32)]) -> AutomationLane {
    let points = points
        .iter()
        .map(|&(at, value)| AutomationPoint { at, value });
    AutomationLane {
        target,
        curve: Curve {
            points: points.collect(),
            enabled: true,
        },
    }
}

/// One track of ones, 9600 frames long.
fn project(automation: Vec<AutomationLane>) -> Project {
    Project {
        tracks: vec![Track {
            name: "Track".into(),
            gain: 0.5,
            clips: vec![Clip {
                source_channels: 1,
                start: 0,
                source_offset: 0,
                frames: 9600,
                samples: Arc::new(vec![[1.; 2]; 9600]),
                edit: ClipEdit::default(),
            }],
            automation,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn render(project: &Project, block: usize) -> Vec<[f32; 2]> {
    project.validate().unwrap();
    let mut engine = Engine::new(project, Arc::new(Controls::new(project)), 48000, 0);
    let mut out = vec![0f32; 9600 * 2];
    for chunk in out.chunks_mut(block * 2) {
        engine.render(chunk, 2);
    }
    out.chunks(2).map(|frame| [frame[0], frame[1]]).collect()
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-3, "{a} is not {b}");
}

#[test]
fn volume_moves_along_the_fader_and_replaces_its_gain() {
    let volume = lane(AutomationTarget::Volume, &[(1000, 1.), (5000, 0.25)]);
    let p = project(vec![volume.clone()]);
    let out = render(&p, 512);
    near(out[0][0], 1.);
    near(out[900][0], 1.);
    let half = (fader::gain_to_fraction(1.) + fader::gain_to_fraction(0.25)) / 2.;
    near(out[3000][0], fader::gain_from_fraction(half));
    near(out[9000][1], 0.25);
    // Corners are rounded off within the ramp of some samples.
    for frame in (0..9600).step_by(77) {
        let value = volume.curve.value_at(Scale::Fader, frame as f64).unwrap();
        assert!((out[frame][0] - value).abs() < 4e-3);
    }
    let mut off = p.clone();
    off.tracks[0].automation[0].curve.enabled = false;
    assert!(render(&off, 512).iter().all(|frame| *frame == [0.5; 2]));
}

#[test]
fn pan_moves_on_its_own_and_steps_are_kept() {
    let pan = lane(
        AutomationTarget::Pan,
        &[(0, -1.), (4800, -1.), (4800, 1.), (9600, 1.)],
    );
    let out = render(&project(vec![pan]), 480);
    assert_eq!(out[4000], [0.5, 0.]);
    assert_eq!(out[6000], [0., 0.5]);
}

#[test]
fn a_loop_and_an_edit_during_playback_follow_the_lane() {
    let mut p = project(vec![lane(AutomationTarget::Volume, &[(0, 0.), (4800, 1.)])]);
    p.cycle = Some(Cycle {
        start: 0,
        end: 4800,
        enabled: true,
    });
    let (mut playback, mut renderer) = Playback::new(&p, 48000, 0, false).unwrap();
    let mut out = vec![0f32; 4800 * 2];
    renderer.render(&mut out, 2);
    let first = out.clone();
    renderer.render(&mut out, 2);
    for frame in (64..4700).step_by(50) {
        near(out[frame * 2], first[frame * 2]);
    }
    p.tracks[0].automation = vec![lane(AutomationTarget::Volume, &[(0, 0.75)])];
    playback.update(&p).unwrap();
    renderer.render(&mut out, 2);
    near(out[2000], 0.75);
}

#[test]
fn automation_is_saved_and_checked() {
    let p = project(vec![lane(AutomationTarget::Volume, &[(10, 1.), (20, 0.5)])]);
    let text = serde_json::to_string(&p).unwrap();
    let back: Project = serde_json::from_str(&text).unwrap();
    assert_eq!(back.tracks[0].automation, p.tracks[0].automation);
    for bad in [
        vec![lane(AutomationTarget::Volume, &[(20, 1.), (10, 1.)])],
        vec![lane(AutomationTarget::Volume, &[(0, f32::NAN)])],
        vec![lane(AutomationTarget::Pan, &[(0, 1.5)])],
        vec![
            lane(AutomationTarget::Pan, &[]),
            lane(AutomationTarget::Pan, &[]),
        ],
    ] {
        assert!(project(bad).validate().is_err());
    }
}

#[test]
fn a_parameter_curve_belongs_to_its_insert() {
    let mut p = project(vec![]);
    let plugin = ClapInsert {
        library: "missing.clap".into(),
        plugin_id: "missing".into(),
        name: "Missing".into(),
        state: vec![],
        parameters: serde_json::from_str(
            r#"[{"id":3,"name":"Mode","min":0,"max":4,"value":1,"stepped":true},
                {"id":4,"name":"Level","min":-10,"max":10,"value":0},
                {"id":5,"name":"Meter","min":0,"max":1,"value":0,"read_only":true}]"#,
        )
        .unwrap(),
    };
    let insert = |kind| Insert {
        kind,
        bypass: false,
        sidechain: None,
        automation: Default::default(),
    };
    p.tracks[0].routing.inserts = vec![
        insert(InsertKind::Clap { plugin }),
        insert(InsertKind::Gain { gain: 1. }),
    ];
    let track = &mut p.tracks[0];
    let target = |insert, id| AutomationTarget::Parameter { insert, id };
    for (insert, id) in [(0, 5), (0, 9), (1, 3), (2, 3)] {
        assert_eq!(track.scale(target(insert, id)), None);
    }
    let points = [(100, 1.), (200, 3.)].map(|(at, value)| AutomationPoint { at, value });
    for id in [3, 4] {
        track.curve_mut(target(0, id)).unwrap().points = points.to_vec();
    }
    assert!(track.curve_mut(target(2, 3)).is_none());
    let value = |track: &Track, insert, id, frame| {
        let scale = track.scale(target(insert, id)).unwrap();
        track.automation(target(insert, id))?.value_at(scale, frame)
    };
    // Whole numbers hold, others glide.
    assert_eq!(value(track, 0, 3, 199.), Some(1.));
    assert_eq!(value(track, 0, 3, 200.), Some(3.));
    near(value(track, 0, 4, 150.).unwrap(), 2.);
    // The curve moves with the insert, and is saved with it.
    track.routing.inserts.swap(0, 1);
    p.validate().unwrap();
    let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    near(value(&back.tracks[0], 1, 4, 150.).unwrap(), 2.);
    let mut bad = p.clone();
    bad.tracks[0].curve_mut(target(1, 4)).unwrap().points[0].at = 300;
    assert!(bad.validate().is_err());
    p.tracks[0].automation = vec![lane(target(1, 4), &[(0, 1.)])];
    assert!(p.validate().is_err());
}
