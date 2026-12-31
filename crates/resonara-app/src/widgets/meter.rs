//! A stereo peak meter that draws again on each level without a new layout.
use super::fader::{INSET, y};
use crate::{meter::StereoMeter, scale, theme};
use scarlet_ui::prelude::*;

const BAR: f32 = 4.;
const GAP: f32 = 2.;

/// The width of a stereo meter with its side margins.
pub fn meter_width() -> f32 {
    2. * BAR + GAP + 4.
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
                    let color = theme::meter_color(peak).resolve(&palette);
                    ctx.fill_rounded_rect(Rect::from_xywh(x, at, BAR, bottom - at), 1., color);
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
