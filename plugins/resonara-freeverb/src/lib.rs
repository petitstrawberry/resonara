//! Scarlet-native CLAP Freeverb, ported from the MIT-licensed trevyn/freeverb DSP.
#![cfg_attr(not(test), no_std)]
#![deny(unsafe_op_in_unsafe_fn)]

use clap_sys::{plugin::clap_plugin_descriptor, version::CLAP_VERSION};
use core::{ffi::CStr, ptr};

#[path = "../../shared/clap/plugin.rs"]
mod clap;
mod dsp;
#[cfg(test)]
mod tests;
use dsp::Freeverb as Sound;
#[cfg(all(feature = "gui", any(target_os = "macos", target_os = "scarlet")))]
use resonara_freeverb_editor as editor;

const PLUGIN_ID: &CStr = c"org.resonara.freeverb";
const INSTRUMENT: bool = false;
/// Instances at the same time.
const CAPACITY: usize = 8;
const PARAM_COUNT: usize = 5;
const DEFAULTS: [f64; PARAM_COUNT] = [0.3, 1.0, 0.5, 0.5, 1.0];
const PARAM_NAMES: [&[u8]; PARAM_COUNT] = [b"Wet", b"Dry", b"Room size", b"Damping", b"Width"];
const STATE_HEADER: [u8; 8] = *b"SFVB\x01\x00\x00\x00";

static FEATURES: clap::FeatureList = clap::FeatureList([
    c"audio-effect".as_ptr(),
    c"reverb".as_ptr(),
    c"stereo".as_ptr(),
    ptr::null(),
]);
static DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: PLUGIN_ID.as_ptr(),
    name: c"Resonara Freeverb".as_ptr(),
    vendor: c"Resonara / Ian Hobson".as_ptr(),
    url: c"https://github.com/petitstrawberry/resonara".as_ptr(),
    manual_url: c"".as_ptr(),
    support_url: c"".as_ptr(),
    version: c"0.2.0".as_ptr(),
    description: c"MIT Freeverb stereo reverb; freestanding CLAP DSP".as_ptr(),
    features: FEATURES.0.as_ptr(),
};

impl clap::Dsp for Sound {
    fn configure(&mut self, rate: f64) {
        Sound::configure(self, rate as usize);
    }
    fn apply(&mut self, &[wet, dry, room_size, damping, width]: &[f64; PARAM_COUNT]) {
        self.set_wet(wet);
        self.set_dry(dry);
        self.set_room_size(room_size);
        self.set_dampening(damping);
        self.set_width(width);
    }
    fn clear(&mut self) {
        Sound::clear(self);
    }
    fn tick(&mut self, input: (f64, f64)) -> (f64, f64) {
        Sound::tick(self, input)
    }
}
