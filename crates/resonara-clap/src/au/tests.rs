//! With units that are part of macOS.
use super::*;

const LOW_PASS: &str = "aufx.lpas.appl";
const DELAY: &str = "aufx.dely.appl";

/// The loudest sample of the second half of a tone after the plug-in.
fn tone(plugin: &mut RealtimePlugin, hz: f64) -> f32 {
    let mut peak = 0f32;
    for block in 0..40 {
        let mut audio: Vec<_> = (0..512)
            .map(|i| {
                let at = f64::from(block * 512 + i) / 48000.;
                [(at * hz * std::f64::consts::TAU).sin() as f32 * 0.5; 2]
            })
            .collect();
        plugin.process(&mut audio).unwrap();
        if block >= 20 {
            peak = audio
                .iter()
                .flatten()
                .fold(peak, |peak, v| peak.max(v.abs()));
        }
    }
    peak
}

#[test]
fn names_keep_every_code_and_refuse_everything_else() {
    let description = Description {
        kind: EFFECT,
        subtype: u32::from_be_bytes(*b"a. %"),
        manufacturer: u32::from_be_bytes([0, 255, b'x', b'9']),
        ..Default::default()
    };
    let id = identity(&description);
    assert_eq!(id, "aufx.a%2E%20%25.%00%FFx9");
    let parsed = parse(&id).unwrap();
    assert_eq!(parsed.subtype, description.subtype);
    assert_eq!(parsed.manufacturer, description.manufacturer);
    for wrong in [
        "",
        "aufx",
        "aufx.lpas",
        "aufx.lpas.appl.more",
        "aufx.lpass.appl",
        "aufx.lp%2.appl",
        "aufx.lp%ZZs.appl",
        "auou.def%20.appl",
        "../x.lpas.appl",
    ] {
        assert!(parse(wrong).is_none(), "{wrong}");
    }
}
#[test]
fn installed_effects_are_listed_with_their_vendor() {
    let units = discover();
    let unit = units.iter().find(|unit| unit.id == LOW_PASS).unwrap();
    assert_eq!(unit.vendor, "Apple");
    assert!(!unit.name.contains(':') && !unit.name.is_empty());
    assert!(is_installed(LOW_PASS) && !is_installed("aufx.none.none"));
    assert!(HostPlugin::load_audio_unit("aufx.none.none").is_err());
}
#[test]
fn a_unit_changes_sound_and_keeps_its_state() {
    let mut host = HostPlugin::load_audio_unit(LOW_PASS).unwrap();
    let cutoff = host.parameters()[0].clone();
    assert!(!cutoff.name.is_empty() && cutoff.max_value > 1000.);
    host.set_parameter(cutoff.id, 500.).unwrap();
    let state = host.save_state().unwrap();
    drop(host);
    let mut restored = HostPlugin::load_audio_unit(LOW_PASS).unwrap();
    assert_ne!(restored.parameter_value(cutoff.id).unwrap(), 500.);
    restored.load_state(&state).unwrap();
    assert_eq!(restored.parameter_value(cutoff.id).unwrap(), 500.);
    let (_owner, mut plugin) = restored.activate(48000., 512).unwrap();
    assert!(tone(&mut plugin, 100.) > 0.4);
    assert!(tone(&mut plugin, 8000.) < 0.02);
    drop(plugin);
}
#[test]
fn a_reset_forgets_the_echo() {
    let host = HostPlugin::load_audio_unit(DELAY).unwrap();
    let (_owner, mut plugin) = host.activate(48000., 512).unwrap();
    let render = |plugin: &mut RealtimePlugin, first: f32| {
        let mut energy = 0f32;
        for block in 0..150 {
            let mut audio = [[if block == 0 { first } else { 0. }; 2]; 512];
            plugin.process(&mut audio).unwrap();
            if block > 0 {
                energy += audio.iter().flatten().map(|v| v * v).sum::<f32>();
            }
        }
        energy
    };
    assert!(render(&mut plugin, 0.5) > 0.1);
    let mut audio = [[0.5; 2]; 512];
    plugin.process(&mut audio).unwrap();
    plugin.reset_transport();
    assert!(render(&mut plugin, 0.) < 1e-6);
    drop(plugin);
}
#[test]
fn a_damaged_state_is_refused() {
    let mut host = HostPlugin::load_audio_unit(LOW_PASS).unwrap();
    assert!(host.load_state(b"not a property list").is_err());
    assert!(host.load_state(&[]).is_err());
}
