//! A stereo peak meter that draws again on each level without a new layout.
use super::fader::{INSET, y};
use crate::{meter::StereoMeter, scale, theme};
use scarlet_ui::prelude::*;

const BAR: f32 = 4.;
const GAP: f32 = 2.;
/// Gradients between two colours.
const PARTS: usize = 4;

/// The width of a stereo meter with its side margins.
pub fn meter_width() -> f32 {
    2. * BAR + GAP + 4.
}

/// The filled part of a bar between `at` and `bottom`: gradients that keep their
/// place, of which the level shows more or less.
fn sections(
    x: f32,
    at: f32,
    bottom: f32,
    height: f32,
    palette: &ColorPalette,
) -> Vec<(Rect, Color, Color)> {
    let marks = theme::METER_SCALE.map(|(db, color)| {
        let place = y(scale::peak_to_fraction(scale::mark_gain(db)), height);
        (place, color.resolve(palette))
    });
    let (lowest, last) = marks[marks.len() - 1];
    // A gradient is drawn in a few bands. Several short ones look smooth.
    let steps = |pair: &[(f32, Color)]| {
        let [(above, first), (below, second)] = [pair[0], pair[1]];
        let mark = move |step: usize| {
            let share = step as f32 / PARTS as f32;
            (
                above + (below - above) * share,
                second.with_opacity(share).blend_over(first),
            )
        };
        (0..PARTS).map(move |step| (mark(step), mark(step + 1)))
    };
    marks
        .windows(2)
        .flat_map(steps)
        .chain([((lowest, last), (bottom, last))])
        .filter(|((_, _), (below, _))| *below > at)
        .map(|((above, first), (below, second))| {
            let top = above.max(at);
            let share = (top - above) / (below - above).max(f32::EPSILON);
            let from = second.with_opacity(share).blend_over(first);
            (Rect::from_xywh(x, top, BAR, below - top), from, second)
        })
        .collect()
}

#[derive(Clone)]
pub struct StereoMeterView {
    meter: State<StereoMeter>,
}

impl StereoMeterView {
    pub fn new(meter: State<StereoMeter>) -> Self {
        Self { meter }
    }
}

impl View for StereoMeterView {
    fn create_element(&self) -> Box<dyn scarlet_ui::Element> {
        Box::new(scarlet_ui::ComponentElement::new_with_builder(
            self.clone(),
            |view| Box::new(view.drawing()),
        ))
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl StereoMeterView {
    fn drawing(&self) -> impl View + Clone {
        let meter = self.meter.clone();
        Drawing::new(move |ctx, size| {
            let palette = ColorPalette::current();
            let reading = meter.get();
            let well = palette.text_primary().with_opacity(0.08);
            let left = (size.width - (2. * BAR + GAP)) / 2.;
            for channel in 0..2 {
                let x = left + channel as f32 * (BAR + GAP);
                let top = INSET;
                let bottom = (size.height - INSET).max(top + 1.);
                ctx.fill_rounded_rect(Rect::from_xywh(x, top, BAR, bottom - top), 1., well);
                let peak = reading.display[channel];
                let amount = scale::peak_to_fraction(peak);
                if amount > 0. {
                    let at = y(amount, size.height);
                    for (rect, from, to) in sections(x, at, bottom, size.height, &palette) {
                        ctx.fill_vertical_gradient_rounded_rect(rect, 0., from, to);
                    }
                }
                let held = reading.held[channel];
                if held > 0. {
                    let at = y(scale::peak_to_fraction(held), size.height);
                    ctx.fill_rect(Rect::from_xywh(x, at, BAR, 1.), palette.text_primary());
                }
                let clip = if reading.clip_seconds[channel] > 0. {
                    SystemColor::Error.resolve(&palette)
                } else {
                    palette.text_primary().with_opacity(0.13)
                };
                ctx.fill_rounded_rect(Rect::from_xywh(x, top - 5., BAR, 3.), 1., clip);
            }
        })
        .redraw_on(&self.meter)
        .accessibility_label("Level")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_uncovers_colors_that_keep_their_place() {
        let palette = ColorPalette::current();
        let height = 200.;
        let bottom = height - INSET;
        let bar = |db: f32| {
            let at = y(scale::peak_to_fraction(scale::mark_gain(db)), height);
            sections(0., at, bottom, height, &palette)
        };
        let green = SystemColor::Green.resolve(&palette);
        let quiet = bar(-30.);
        assert_eq!(quiet.len(), 1);
        // Blending rounds, so equal colours differ in the last digits.
        for color in [quiet[0].1, quiet[0].2] {
            assert!((color.r - green.r).abs() < 0.001);
            assert!((color.g - green.g).abs() < 0.001);
            assert!((color.b - green.b).abs() < 0.001);
        }
        let (loud, full) = (bar(-3.), bar(0.));
        assert_eq!(full.len(), 2 * PARTS + 1);
        assert!(loud.len() < full.len());
        // Below the level, both show the same.
        let same = full.len() - loud.len() + 1;
        assert_eq!(loud[1..], full[same..]);
        assert_eq!(full[0].1, SystemColor::Orange.resolve(&palette));
        assert_ne!(loud[0].1, full[0].1);
        // The sections meet and end at the bottom.
        let end = |rect: Rect| rect.origin.y + rect.size.height;
        for pair in full.windows(2) {
            assert!((end(pair[0].0) - pair[1].0.origin.y).abs() < 0.01);
        }
        assert!((end(full[full.len() - 1].0) - bottom).abs() < 0.01);
    }
}
