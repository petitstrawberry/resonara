//! Audio Units of macOS in projects, and the compensation of their latency.
#![cfg(target_os = "macos")]
use resonara_core::{
    live::Playback,
    plugins::{self, AUDIO_UNIT_LIBRARY, ClapChoice},
    *,
};
use std::sync::{Arc, atomic::Ordering};

/// Looks ahead, so its output is late.
const LIMITER: &str = "aufx.lmtr.appl";
const LOW_PASS: &str = "aufx.lpas.appl";
const AT: usize = 1000;

fn unit(id: &str) -> Insert {
    let plugin = plugins::load_installed(&ClapChoice {
        library: AUDIO_UNIT_LIBRARY.into(),
        plugin_id: id.into(),
        name: String::new(),
        vendor: String::new(),
    })
    .unwrap();
    Insert {
        kind: InsertKind::Clap { plugin },
        bypass: false,
        sidechain: None,
        automation: Default::default(),
        bypass_automation: Default::default(),
    }
}
/// One frame of sound at `AT`.
fn impulse(name: &str, value: f32, inserts: Vec<Insert>) -> Track {
    let mut samples = vec![[0.; 2]; 4800];
    samples[AT] = [value; 2];
    let mut track = Project::demo().tracks.remove(0);
    let clip = &mut track.clips[0];
    clip.start = 0;
    clip.source_offset = 0;
    clip.frames = samples.len();
    clip.samples = Arc::new(samples);
    clip.edit = Default::default();
    track.name = name.into();
    track.gain = 1.;
    track.pan = 0.;
    track.routing.inserts = inserts;
    track
}
fn project(tracks: Vec<Track>) -> Project {
    Project {
        tracks,
        master: 1.,
        ..Default::default()
    }
}
fn latency(project: &Project) -> usize {
    let controls = Arc::new(Controls::new(project));
    let engine = Engine::try_new(project, controls, project.sample_rate, 0).unwrap();
    assert_eq!(engine.graph_info().unavailable_plugins, 0);
    engine.graph_info().latency
}
fn export(project: &Project, name: &str) -> Vec<f32> {
    let path = std::env::temp_dir().join(format!("resonara-au-{}-{name}.wav", std::process::id()));
    project.export_wav(&path).unwrap();
    let left = hound::WavReader::open(&path)
        .unwrap()
        .into_samples::<f32>()
        .step_by(2)
        .map(|v| v.unwrap())
        .collect();
    std::fs::remove_file(path).unwrap();
    left
}
fn loudest(samples: &[f32]) -> (usize, f32) {
    samples
        .iter()
        .map(|v| v.abs())
        .enumerate()
        .fold((0, 0.), |best, now| if now.1 > best.1 { now } else { best })
}

#[test]
fn a_unit_is_stored_by_its_identity() {
    let insert = unit(LOW_PASS);
    let InsertKind::Clap { plugin } = &insert.kind else {
        unreachable!()
    };
    assert!(plugin.is_audio_unit() && plugins::is_available(plugin));
    let next = plugins::set_parameter(plugin, plugin.parameters[0].id, 500.).unwrap();
    assert_eq!(next.parameters[0].value, 500.);
    assert_eq!(next.plugin_id, LOW_PASS);
    let mut missing = next.clone();
    missing.plugin_id = "aufx.none.none".into();
    assert!(!plugins::is_available(&missing));
    let text = serde_json::to_string(&project(vec![impulse("A", 0.2, vec![insert])])).unwrap();
    let restored: Project = serde_json::from_str(&text).unwrap();
    assert_eq!(latency(&restored), 0);
}
#[test]
fn the_catalog_lists_units_beside_other_effects() {
    let catalog = plugins::scan_installed();
    let choice = catalog
        .effects
        .iter()
        .find(|choice| choice.plugin_id == LIMITER)
        .unwrap();
    assert_eq!((choice.format(), &*choice.vendor), ("Audio Unit", "Apple"));
}
#[test]
fn paths_arrive_together_whatever_they_pass() {
    let alone = project(vec![impulse("Late", 0.2, vec![unit(LIMITER)])]);
    let late = latency(&alone);
    assert!(late > 0);
    let single = export(&alone, "alone");
    assert_eq!(single.len(), 4800);
    let (at, peak) = loudest(&single);
    assert_eq!(at, AT);

    // A dry track, one with two limiters, and a send through a third.
    let mut mix = project(vec![
        impulse("Dry", 0.2, vec![]),
        impulse("Late", 0.2, vec![unit(LIMITER), unit(LIMITER)]),
    ]);
    mix.buses.push(Bus {
        id: BusId(7),
        name: "Return".into(),
        kind: BusKind::Aux,
        gain: 1.,
        pan: 0.,
        mute: false,
        routing: ChannelRouting {
            inserts: vec![unit(LIMITER)],
            ..Default::default()
        },
    });
    mix.tracks[0].routing.sends.push(Send {
        target: BusId(7),
        gain: 1.,
        pre_fader: false,
        enabled: true,
        automation: Default::default(),
    });
    assert_eq!(latency(&mix), late * 2);
    let (at, sum) = loudest(&export(&mix, "mix"));
    assert_eq!(at, AT);
    let expected = 0.2 + peak + peak * peak / 0.2;
    assert!((sum - expected).abs() < 0.01, "{sum} {expected}");

    // A bypassed insert is as late as an active one.
    for track in &mut mix.tracks {
        for insert in &mut track.routing.inserts {
            insert.bypass = true;
        }
    }
    let (at, sum) = loudest(&export(&mix, "bypass"));
    assert_eq!(at, AT);
    assert!((sum - (0.4 + peak)).abs() < 0.01);
}
#[test]
fn the_transport_shows_what_is_heard() {
    let song = project(vec![impulse("Late", 0.2, vec![unit(LIMITER)])]);
    let late = latency(&song) as u64;
    let controls = Arc::new(Controls::new(&song));
    let mut engine = Engine::try_new(&song, controls.clone(), song.sample_rate, 0).unwrap();
    let mut heard = Vec::new();
    let mut block = [0f32; 2 * 100];
    let mut frames = 0u64;
    while controls.playing.load(Ordering::Relaxed) {
        engine.render(&mut block, 2);
        heard.extend(block.iter().step_by(2).copied());
        frames += 100;
        let expected = frames.saturating_sub(late).min(4800);
        assert_eq!(controls.position.load(Ordering::Relaxed), expected);
        assert!(frames < 10_000);
    }
    assert_eq!(loudest(&heard).0, AT + late as usize);
    assert!(frames >= 4800 + late);
}
#[test]
fn a_loop_repeats_without_a_gap() {
    let song = project(vec![
        impulse("Dry", 0.2, vec![]),
        impulse("Late", 0.2, vec![unit(LIMITER)]),
    ]);
    let late = latency(&song);
    let controls = Arc::new(Controls::new(&song));
    controls.cycle.set(Some(Cycle {
        start: 900,
        end: 1100,
        enabled: true,
    }));
    let mut engine = Engine::try_new(&song, controls.clone(), song.sample_rate, 900).unwrap();
    let mut block = vec![0f32; 2 * (late + 1000)];
    engine.render(&mut block, 2);
    let left: Vec<_> = block.iter().step_by(2).copied().collect();
    for turn in 0..5 {
        let from = late + turn * 200;
        assert_eq!(loudest(&left[from..from + 200]).0, 100);
    }
    assert_eq!(controls.position.load(Ordering::Relaxed), 900);
    // Leaving the loop goes on from what enters the graph.
    controls.cycle.set(None);
    let mut block = [0f32; 2 * 500];
    engine.render(&mut block, 2);
    let entered = 900 + (late as u64) % 200;
    assert_eq!(
        controls.position.load(Ordering::Relaxed),
        (entered + 500).saturating_sub(late as u64)
    );
}
#[test]
fn a_new_graph_carries_on_in_time() {
    let mut song = project(vec![impulse("A", 0.2, vec![])]);
    let (mut playback, mut renderer) = Playback::new(&song, song.sample_rate, 0, false).unwrap();
    let mut block = [0f32; 2 * 400];
    renderer.render(&mut block, 2);
    song.tracks[0].routing.inserts.push(unit(LIMITER));
    playback.update(&song).unwrap();
    let mut heard = vec![0.; 400];
    for _ in 0..4 {
        renderer.render(&mut block, 2);
        heard.extend(block.iter().step_by(2).copied());
    }
    assert_eq!(loudest(&heard).0, AT);
    assert_eq!(playback.controls.position.load(Ordering::Relaxed), 2000);
    drop(renderer);
}

#[test]
fn automation_meets_the_sound_behind_a_late_plugin() {
    let mut track = impulse("Tone", 0., vec![unit(LIMITER)]);
    let samples = (0..4800).map(|i| [(i as f32 * 0.8).sin() * 0.1; 2]);
    track.clips[0].samples = Arc::new(samples.collect());
    let steady = export(&project(vec![track.clone()]), "steady");
    assert!(latency(&project(vec![track.clone()])) > 32);
    let step = |at, value| AutomationPoint { at, value };
    track.curve_mut(AutomationTarget::Volume).unwrap().points =
        vec![step(0, 1.), step(2000, 1.), step(2000, 0.)];
    let moved = export(&project(vec![track]), "moved");
    let frames = |samples: &[f32], from: usize, to: usize| samples[from..to].to_vec();
    let before = [&moved, &steady].map(|samples| frames(samples, 0, 1960));
    assert!(
        before[0]
            .iter()
            .zip(&before[1])
            .all(|(a, b)| (a - b).abs() < 1e-4)
    );
    assert!(loudest(&frames(&moved, 1900, 1960)).1 > 0.05);
    assert_eq!(loudest(&frames(&moved, 2040, 4800)).1, 0.);
}

#[test]
fn a_parameter_moves_during_playback_and_returns_without_its_curve() {
    let mut track = impulse("Tone", 0., vec![unit(LOW_PASS)]);
    let samples = (0..48_000).map(|i| [(i as f32 * 0.8).sin() * 0.5; 2]);
    let clip = &mut track.clips[0];
    clip.samples = Arc::new(samples.collect());
    clip.frames = 48_000;
    let cutoff = track.routing.inserts[0].plugin().unwrap().parameters[0].id;
    let target = AutomationTarget::Parameter {
        insert: 0,
        id: cutoff,
    };
    let point = |at, value| AutomationPoint { at, value };
    let mut song = project(vec![track]);
    let plain = export(&song, "plain");
    song.tracks[0].curve_mut(target).unwrap().points = vec![
        point(0, 20_000.),
        point(12_000, 20_000.),
        point(12_000, 50.),
    ];
    let moved = export(&song, "cutoff");
    assert!(loudest(&moved[6000..11_900]).1 > 0.4);
    assert!(loudest(&moved[16_000..40_000]).1 < 0.05);

    let (mut playback, mut renderer) = Playback::new(&song, song.sample_rate, 0, false).unwrap();
    let mut block = vec![0f32; 2 * 16_000];
    renderer.render(&mut block, 2);
    assert!(loudest(&block[2 * 15_000..]).1 < 0.05);
    // The unit is at the end of the curve now, which nobody has edited.
    assert!(playback.poll_plugins(true).unwrap().is_empty());
    song.tracks[0].remove_curve(target);
    playback.update(&song).unwrap();
    renderer.render(&mut block, 2);
    let settled = loudest(&block[2 * 8000..]).1;
    assert!((settled - loudest(&plain[24_000..30_000]).1).abs() < 0.01);
    assert!(playback.poll_plugins(true).unwrap().is_empty());
    drop(renderer);
}

/// `RESONARA_TEST_SIDECHAIN` holds the ID of a unit and the values of parameters
/// that let it react to its side chain, such as `aufx.abcd.wxyz 3=1 7=0.5`.
#[test]
#[ignore = "requires an Audio Unit with a side chain, described by RESONARA_TEST_SIDECHAIN"]
fn a_unit_reacts_to_its_side_chain() {
    let setup = std::env::var("RESONARA_TEST_SIDECHAIN").unwrap();
    let mut words = setup.split_whitespace();
    let mut insert = unit(words.next().unwrap());
    let values: Vec<_> = words
        .map(|word| word.split_once('=').unwrap())
        .map(|(id, value)| (id.parse().unwrap(), value.parse().unwrap()))
        .collect();
    let InsertKind::Clap { plugin } = &mut insert.kind else {
        unreachable!()
    };
    *plugin = plugins::set_parameters(plugin, &values).unwrap();
    assert_eq!(plugins::has_sidechain(plugin), Some(true));
    let tone = |level: f32| {
        let mut track = impulse("Tone", 0., vec![]);
        let clip = &mut track.clips[0];
        clip.frames = 48_000;
        clip.samples = Arc::new(
            (0..48_000)
                .map(|i| [(i as f32 * 0.13).sin() * level; 2])
                .collect(),
        );
        track
    };
    // The key is heard by the unit alone: a bus with no gain takes its output.
    let level = |key: f32, connected: bool| {
        let mut song = project(vec![tone(0.1), tone(key)]);
        let silent = song.add_bus("Silent", BusKind::Aux);
        song.bus_mut(silent).unwrap().gain = 0.;
        song.tracks[1].routing.output = Destination::Bus(silent);
        let mut insert = insert.clone();
        insert.sidechain = connected.then_some(SidechainSource::Track(1));
        song.tracks[0].routing.inserts = vec![insert];
        let name = format!("side-{key}-{connected}");
        loudest(&export(&song, &name)[24_000..]).1
    };
    let (loud, quiet, alone) = (level(0.9, true), level(0., true), level(0.9, false));
    println!("loud {loud} quiet {quiet} unconnected {alone}");
    assert!((loud - quiet).abs() > 0.01);
}
