//! Load installed Audio Units and report what they do: `au_probe [text…]` with a
//! part of the names. Without one it only lists them.
#[cfg(target_os = "macos")]
fn main() {
    use resonara_clap::{HostPlugin, au};
    use std::time::Instant;
    let wanted: Vec<_> = std::env::args().skip(1).map(|a| a.to_lowercase()).collect();
    let units = au::discover();
    println!("{} effects", units.len());
    for unit in units {
        let full = format!("{} {}", unit.vendor, unit.name).to_lowercase();
        if wanted.is_empty() {
            println!("{}  {} · {}", unit.id, unit.vendor, unit.name);
            continue;
        }
        if !wanted.iter().any(|w| full.contains(w)) {
            continue;
        }
        print!("{} · {}: ", unit.vendor, unit.name);
        let start = Instant::now();
        let result = (|| -> Result<String, Box<dyn std::error::Error>> {
            let mut host = HostPlugin::load_audio_unit(&unit.id)?;
            let loaded = start.elapsed();
            let parameters = host.parameters().len();
            let state = host.save_state()?;
            host.load_state(&state)?;
            let view = host.gui_support(c"cocoa")?.embedded;
            let (owner, mut plugin) = host.activate(48000., 512)?;
            let mut peak = 0f32;
            for block in 0..100 {
                let mut audio: Vec<_> = (0..512)
                    .map(|i| [((block * 512 + i) as f32 * 0.05).sin() * 0.25; 2])
                    .collect();
                plugin.process(&mut audio)?;
                peak = audio.iter().flatten().fold(peak, |p, v| p.max(v.abs()));
            }
            Ok(format!(
                "ok, latency {}, {} ms, {parameters} parameters, state {} bytes, view {view}, peak {peak:.3}",
                owner.latency()?,
                loaded.as_millis(),
                state.len()
            ))
        })();
        match result {
            Ok(text) => println!("{text}"),
            Err(error) => println!("FAILED {error}"),
        }
    }
}
#[cfg(not(target_os = "macos"))]
fn main() {}
