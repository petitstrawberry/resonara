//! The scales of gain controls and level meters.
//!
//! Gain and signal level have separate piecewise-linear decibel curves taken
//! from Spectrum's mixer (MixerPanel.tsx at 965f8dbf328c3fb0c0bbc465cb84974cd0f6def9).
//! See docs/mixer-scale-reference.md. The bottom of the gain scale is silence.

pub use resonara_core::fader::{
    MAX_GAIN, gain_fraction, gain_from_fraction, gain_to_fraction, interpolate,
};

/// Where each peak level in dBFS is on a meter.
pub const PEAK_SCALE: &[(f32, f32)] = &[
    (-60., 0.),
    (-50., 0.082),
    (-45., 0.157),
    (-40., 0.231),
    (-35., 0.302),
    (-30., 0.377),
    (-24., 0.466),
    (-21., 0.534),
    (-18., 0.601),
    (-15., 0.668),
    (-12., 0.735),
    (-9., 0.799),
    (-6., 0.866),
    (-3., 0.933),
    (0., 1.),
];
/// The labels beside a fader, in decibels. -100 stands for silence.
pub const GAIN_MARKS: &[(f32, &str)] = &[
    (6., "+6"),
    (0., "0"),
    (-6., "−6"),
    (-18., "−18"),
    (-48., "−48"),
    (-100., "−∞"),
];
/// The labels beside a meter, in dBFS.
pub const PEAK_MARKS: &[(f32, &str)] = &[
    (0., "0"),
    (-6., "−6"),
    (-18., "−18"),
    (-48., "−48"),
    (-60., "−60"),
];

/// Where a peak in dBFS is on a meter.
pub fn peak_fraction(db: f32) -> f32 {
    interpolate(db, PEAK_SCALE)
}

/// Where a linear peak is on a meter.
pub fn peak_to_fraction(peak: f32) -> f32 {
    if peak.is_nan() || peak <= 0. {
        0.
    } else {
        peak_fraction(20. * peak.log10())
    }
}

/// The linear gain of a mark in decibels.
pub fn mark_gain(db: f32) -> f32 {
    if db <= -100. {
        0.
    } else {
        10f32.powf(db / 20.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_scale_has_unity_silence_and_a_top() {
        assert_eq!(gain_from_fraction(0.), 0.);
        assert!((gain_from_fraction(gain_fraction(0.)) - 1.).abs() < 1e-4);
        assert!((gain_from_fraction(1.) - MAX_GAIN).abs() < 1e-4);
        assert_eq!(gain_to_fraction(0.), 0.);
        assert_eq!(gain_to_fraction(f32::NAN), 0.);
        assert_eq!(gain_from_fraction(f32::NAN), 0.);
    }

    #[test]
    fn gain_scale_round_trips_and_rises() {
        let mut previous = -1.;
        for step in 0..=1000 {
            let fraction = step as f32 / 1000.;
            let gain = gain_from_fraction(fraction);
            assert!(gain >= previous);
            previous = gain;
            if gain > 0. {
                assert!((gain_to_fraction(gain) - fraction).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn meter_scale_is_separate_from_the_gain_scale() {
        assert_eq!(peak_fraction(-60.), 0.);
        assert_eq!(peak_fraction(0.), 1.);
        assert!((peak_fraction(-18.) - 0.601).abs() < 1e-6);
        assert!((gain_fraction(-18.) - peak_fraction(-18.)).abs() > 0.1);
        assert_eq!(peak_to_fraction(0.), 0.);
    }
}
