//! The scale of gain faders, a piecewise-linear decibel curve taken from
//! Spectrum's mixer. See docs/mixer-scale-reference.md. The bottom is silence.

/// Where each gain in decibels is on a fader, from 0 at the bottom to 1.
pub const GAIN_SCALE: &[(f32, f32)] = &[
    (-100., 0.),
    (-40., 0.082),
    (-30., 0.123),
    (-20., 0.209),
    (-15., 0.291),
    (-10., 0.399),
    (-6., 0.485),
    (-3., 0.612),
    (0., 0.743),
    (3., 0.869),
    (6., 1.),
];
/// The largest gain of a fader, +6 dB.
pub const MAX_GAIN: f32 = 1.995_262_3;

pub fn interpolate(value: f32, anchors: &[(f32, f32)]) -> f32 {
    if value.is_nan() || value <= anchors[0].0 {
        return anchors[0].1;
    }
    for pair in anchors.windows(2) {
        let [(a, x), (b, y)] = pair else {
            unreachable!()
        };
        if value <= *b {
            return x + (value - a) / (b - a) * (y - x);
        }
    }
    anchors.last().unwrap().1
}

/// Where a gain in decibels is on a fader.
pub fn gain_fraction(db: f32) -> f32 {
    interpolate(db, GAIN_SCALE)
}

/// Where a linear gain is on a fader.
pub fn gain_to_fraction(gain: f32) -> f32 {
    if gain.is_nan() || gain <= 0. {
        0.
    } else {
        gain_fraction(20. * gain.log10())
    }
}

/// The linear gain at a place on a fader. The bottom is silence.
pub fn gain_from_fraction(f: f32) -> f32 {
    let f = if f.is_nan() { 0. } else { f.clamp(0., 1.) };
    if f <= 0. {
        return 0.;
    }
    for pair in GAIN_SCALE.windows(2) {
        let [(a, x), (b, y)] = pair else {
            unreachable!()
        };
        if f <= *y {
            let db = a + (f - x) / (y - x) * (b - a);
            return 10f32.powf(db / 20.);
        }
    }
    MAX_GAIN
}
