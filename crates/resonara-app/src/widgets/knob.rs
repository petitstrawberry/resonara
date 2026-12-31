//! Rotary controls: the pan of a channel, the level of a send and the value of
//! a plugin parameter. All are `ValueControl`s with one face: dragging up turns
//! them up, Shift is finer, a double click resets and Escape cancels a drag.
use crate::{scale, theme};
use scarlet_ui::{StepValue, prelude::*};
use std::rc::Rc;

const START: f32 = 135.;
const SWEEP: f32 = 270.;
/// How far a drag goes for the whole range.
const TRAVEL: f32 = 120.;

#[derive(Clone, Copy, PartialEq)]
struct Face {
    fraction: f32,
    /// Where the filled arc begins: 0 from the left end, 0.5 from the middle.
    origin: f32,
    dragging: bool,
    hovered: bool,
    focus_ring: bool,
    enabled: bool,
}

fn face<T: StepValue>(
    state: &ValueControlState<T>,
    origin: f32,
    diameter: f32,
) -> impl View + Clone + use<T> {
    let face = Face {
        fraction: state.fraction as f32,
        origin,
        dragging: state.dragging,
        hovered: state.hovered,
        focus_ring: state.focus_ring,
        enabled: state.enabled,
    };
    Drawing::of(face, |ctx, size, face| draw(ctx, size, face))
        .paint_outsets(EdgeInsets::all(4.))
        .frame(diameter, diameter)
}

fn draw(ctx: &mut PaintContext<'_>, size: Size, face: &Face) {
    let palette = ColorPalette::current();
    let center = Point::new(size.width / 2., size.height / 2.);
    let outside = size.width.min(size.height) / 2.;
    let ring_width = (outside * 0.16).clamp(2., 3.5);
    let ring = outside - ring_width / 2.;
    let (start, sweep) = (START.to_radians(), SWEEP.to_radians());
    ctx.stroke_arc(
        center,
        ring,
        start,
        sweep,
        ring_width,
        palette.text_primary().with_opacity(0.13),
    );
    let accent = crate::theme::level_fill(&palette, face.enabled);
    let from = start + sweep * face.origin;
    let filled = sweep * (face.fraction - face.origin);
    if filled.abs() > 0.001 {
        ctx.stroke_arc(center, ring, from, filled, ring_width, accent);
    }
    let lift = match (face.enabled, face.dragging, face.hovered) {
        (false, ..) => 0.05,
        (_, true, _) => 0.18,
        (_, _, true) => 0.12,
        _ => 0.08,
    };
    let body = outside - ring_width - 2.;
    ctx.fill_circle(center, body, palette.surface());
    ctx.fill_circle(center, body, palette.text_primary().with_opacity(lift));
    let angle = start + sweep * face.fraction;
    let far = body - 3.;
    let near = body * 0.35;
    let pointer = if face.enabled {
        palette.text_primary()
    } else {
        palette.text_tertiary()
    };
    ctx.draw_line(
        Point::new(center.x + angle.cos() * near, center.y + angle.sin() * near),
        Point::new(center.x + angle.cos() * far, center.y + angle.sin() * far),
        2.,
        pointer,
    );
    if face.focus_ring {
        ctx.stroke_arc(
            center,
            outside + 2.5,
            0.,
            std::f32::consts::TAU,
            2.,
            palette.primary(),
        );
    }
}

/// The pan of a channel, from left (-1) to right (1). The arc grows from the
/// center, and a double click returns there.
pub fn pan_knob(
    name: impl Into<String>,
    value: State<f32>,
    diameter: f32,
    set: impl Fn(f32) + 'static,
    edit: impl Fn(EditPhase) + 'static,
) -> impl View + Clone {
    ValueControl::new(value, -1.0_f32..=1.0)
        .drag(DragMapping::vertical(TRAVEL))
        .step(0.01)
        .fine_step(0.001)
        .reset_to(0.)
        .set_with(set)
        .on_edit(edit)
        .value_text(theme::pan)
        .content(move |state| face(&state, 0.5, diameter))
        .accessibility_label(name.into())
}

/// The level of a send. It uses the scale of the faders, and keeps the gain of
/// older sessions that go slightly beyond +6 dB.
pub fn send_knob(
    name: impl Into<String>,
    gain: State<f32>,
    diameter: f32,
    set: impl Fn(f32) + 'static,
    edit: impl Fn(EditPhase) + 'static,
) -> impl View + Clone {
    ValueControl::new(gain, 0.0_f32..=2.0)
        .scale(
            |gain: f32| f64::from(scale::gain_to_fraction(gain)),
            |fraction| scale::gain_from_fraction(fraction as f32),
        )
        .drag(DragMapping::vertical(TRAVEL))
        .reset_to(1.)
        .map_key(|key, modifiers, gain| {
            let step = if modifiers.shift { 0.1 } else { 1. };
            let db = if gain > 0. {
                (20. * gain.log10()).max(-100.)
            } else {
                -100.
            };
            let down = |db: f32| {
                if db <= -100. {
                    0.
                } else {
                    10f32.powf(db / 20.)
                }
            };
            match key {
                // Turning up never lowers a gain beyond the end of the scale.
                KeyCode::Up | KeyCode::Right => Some(ValueKey::Set(
                    gain.max(10f32.powf((db + step).min(6.) / 20.)),
                )),
                KeyCode::Down | KeyCode::Left => Some(ValueKey::Set(down(db - step))),
                KeyCode::Home => Some(ValueKey::Set(1.)),
                KeyCode::End => Some(ValueKey::Set(0.)),
                _ => None,
            }
        })
        .set_with(set)
        .on_edit(edit)
        .value_text(theme::db)
        .content(move |state| face(&state, 0., diameter))
        .accessibility_label(name.into())
}

/// The exact numeric text of a plugin parameter. The knob reads and writes the
/// same text as the field beside it, so that a click alone keeps the typed
/// digits, and a cancelled drag brings them back.
#[derive(Clone)]
pub struct ParameterRange {
    pub min: f64,
    pub max: f64,
    /// The value when the editor was opened. A double click returns to it.
    pub opened: f64,
    pub stepped: bool,
}

impl ParameterRange {
    pub fn new(min: f64, max: f64, opened: f64, stepped: bool) -> Option<Self> {
        let valid = min.is_finite()
            && max.is_finite()
            && opened.is_finite()
            && max > min
            && (max - min).is_finite();
        valid.then(|| Self {
            min,
            max,
            opened: opened.clamp(min, max),
            stepped,
        })
    }

    /// The number in a text, or the opening value for anything else.
    pub fn read(&self, text: &str) -> f64 {
        text.trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .unwrap_or(self.opened)
            .clamp(self.min, self.max)
    }
}

pub fn parameter_knob(
    name: impl Into<String>,
    text: State<String>,
    range: ParameterRange,
    diameter: f32,
) -> impl View + Clone {
    let reading = range.clone();
    let writing = range.clone();
    let number = text.bind_map(
        move |text| reading.read(text),
        move |text, value: f64| {
            let value = if writing.stepped {
                value.round()
            } else {
                value
            };
            *text = value.clamp(writing.min, writing.max).to_string();
        },
    );
    let kept = text.clone();
    let shown = Rc::new(range.clone());
    let control = ValueControl::new(number, range.min..=range.max)
        .drag(DragMapping::vertical(TRAVEL))
        .reset_to(range.opened)
        .restoring(move || {
            let (text, before) = (kept.clone(), kept.get());
            move || text.set(before)
        })
        .value_text(move |value| {
            if shown.stepped {
                format!("{value:.0}")
            } else {
                format!("{value:.2}")
            }
        })
        .content(move |state| face(&state, 0., diameter));
    let control = if range.stepped {
        control.snap(1.)
    } else {
        control
    };
    control.accessibility_label(name.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_ranges_reject_what_cannot_be_turned() {
        assert!(ParameterRange::new(0., 1., 0.5, false).is_some());
        assert!(ParameterRange::new(1., 1., 1., false).is_none());
        assert!(ParameterRange::new(0., f64::INFINITY, 0., false).is_none());
        assert!(ParameterRange::new(f64::MIN, f64::MAX, 0., false).is_none());
        assert!(ParameterRange::new(0., 1., f64::NAN, false).is_none());
    }

    #[test]
    fn parameter_text_that_is_no_number_reads_as_the_opening_value() {
        let range = ParameterRange::new(-1., 1., 0.25, false).unwrap();
        assert_eq!(range.read("0.5"), 0.5);
        assert_eq!(range.read(" nonsense "), 0.25);
        assert_eq!(range.read("NaN"), 0.25);
        assert_eq!(range.read("4"), 1.);
    }
}
