//! The gain fader of a channel strip, with its stereo meter.
//!
//! The fader is a `ValueControl`: the pointer sets the gain where it is on the
//! track, Shift is finer, a double click returns to 0 dB, Escape during a drag
//! brings the old gain back, and the keys move by decibels. A click on a mark
//! of the scale sets that gain.
use super::meter::{StereoMeterView, meter_width};
use crate::{meter::StereoMeter, scale, theme};
use scarlet_ui::prelude::*;
use std::rc::Rc;

/// Space above the top and below the bottom of the fader track.
pub const INSET: f32 = 7.;
const MARKS: f32 = 26.;
const TRACK: f32 = 30.;
const PEAK_MARKS: f32 = 22.;
/// How far from a mark a click still chooses it.
const MARK_REACH: f32 = 8.;

/// The vertical place of a fraction in a fader or meter of this height.
pub fn y(fraction: f32, height: f32) -> f32 {
    let bottom = (height - INSET).max(INSET + 1.);
    bottom - fraction.clamp(0., 1.) * (bottom - INSET)
}

/// The gain of the mark nearest to `at`, if it is close enough.
pub fn mark_at(at: f32, height: f32) -> Option<f32> {
    scale::GAIN_MARKS
        .iter()
        .map(|(db, _)| (*db, (at - y(scale::gain_fraction(*db), height)).abs()))
        .filter(|(_, distance)| *distance <= MARK_REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(db, _)| scale::mark_gain(db))
}

/// A decibel step of the keys, at least down to silence.
fn step_db(gain: f32, db: f32) -> f32 {
    let current = if gain > 0. { 20. * gain.log10() } else { -100. };
    let next = current + db;
    if next <= -100. {
        0.
    } else {
        10f32.powf(next.min(6.) / 20.).min(scale::MAX_GAIN)
    }
}

#[derive(Clone)]
pub struct GainFader {
    gain: State<f32>,
    meter: State<StereoMeter>,
    set: Rc<dyn Fn(f32)>,
    edit: Rc<dyn Fn(EditPhase)>,
    name: String,
    height: f32,
}

impl GainFader {
    /// A fader for `gain`. `set` receives each new gain and `edit` the
    /// beginning and end of changes that are undone as one.
    pub fn new(
        name: impl Into<String>,
        gain: State<f32>,
        meter: State<StereoMeter>,
        set: impl Fn(f32) + 'static,
        edit: impl Fn(EditPhase) + 'static,
    ) -> Self {
        Self {
            gain,
            meter,
            set: Rc::new(set),
            edit: Rc::new(edit),
            name: name.into(),
            height: theme::FADER_MIN_HEIGHT,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(4. * INSET);
        self
    }

    fn control(&self) -> impl View + Clone {
        let set = self.set.clone();
        let edit = self.edit.clone();
        ValueControl::new(self.gain.clone(), 0.0..=scale::MAX_GAIN)
            .scale(
                |gain: f32| f64::from(scale::gain_to_fraction(gain)),
                |fraction| scale::gain_from_fraction(fraction as f32),
            )
            .drag(DragMapping::vertical_track(INSET, INSET))
            .hit_area(|at, size| (at.x - size.width / 2.).abs() <= 13.)
            .reset_to(1.)
            .map_key(|key, modifiers, gain| {
                let db = if modifiers.shift { 0.1 } else { 1. };
                match key {
                    KeyCode::Up | KeyCode::Right => Some(ValueKey::Set(step_db(gain, db))),
                    KeyCode::Down | KeyCode::Left => Some(ValueKey::Set(step_db(gain, -db))),
                    KeyCode::Home => Some(ValueKey::Set(1.)),
                    KeyCode::End => Some(ValueKey::Set(0.)),
                    _ => None,
                }
            })
            .set_with(move |gain| set(gain))
            .on_edit(move |phase| edit(phase))
            .value_text(theme::db)
            .content(|state| {
                let face = (
                    state.fraction as f32,
                    state.dragging,
                    state.hovered,
                    state.focus_ring,
                    state.enabled,
                );
                Drawing::of(
                    face,
                    |ctx, size, &(fraction, dragging, hovered, ring, enabled)| {
                        let palette = ColorPalette::current();
                        let axis = size.width / 2.;
                        let track = Rect::from_xywh(
                            axis - 2.,
                            INSET - 2.,
                            4.,
                            size.height - 2. * INSET + 4.,
                        );
                        ctx.fill_rounded_rect(track, 2., palette.text_primary().with_opacity(0.13));
                        let unity = y(scale::gain_fraction(0.), size.height);
                        ctx.draw_line(
                            Point::new(axis - 9., unity),
                            Point::new(axis + 9., unity),
                            1.,
                            palette.text_secondary(),
                        );
                        let at = y(fraction, size.height);
                        let filled = Rect::from_xywh(axis - 2., at, 4., size.height - INSET - at);
                        let accent = crate::theme::level_fill(&palette, enabled);
                        ctx.fill_rounded_rect(filled, 2., accent);
                        let cap = Rect::from_xywh(axis - 12., at - 6., 24., 12.);
                        let lift = if dragging {
                            0.18
                        } else if hovered {
                            0.12
                        } else {
                            0.08
                        };
                        ctx.draw_rounded_rect_shadow(
                            cap,
                            4.,
                            Offset::new(0., 1.),
                            3.,
                            0.,
                            palette.shadow(),
                        );
                        ctx.fill_rounded_rect(cap, 4., palette.surface());
                        ctx.fill_rounded_rect(cap, 4., palette.text_primary().with_opacity(lift));
                        ctx.stroke_rounded_rect(cap, 4., 1., palette.border());
                        ctx.draw_line(
                            Point::new(axis - 7., at),
                            Point::new(axis + 7., at),
                            1.5,
                            palette.text_primary(),
                        );
                        if ring {
                            ctx.stroke_rounded_rect(
                                cap.inset(EdgeInsets::all(-3.)),
                                6.,
                                2.,
                                palette.primary(),
                            );
                        }
                    },
                )
                .paint_outsets(EdgeInsets::all(6.))
            })
            .accessibility_label(self.name.clone())
    }

    fn marks(&self) -> impl View + Clone {
        let height = self.height;
        let labels: Vec<Box<dyn View>> = scale::GAIN_MARKS
            .iter()
            .map(|(db, text)| {
                let at = y(scale::gain_fraction(*db), height);
                Box::new(
                    digits(*text, 9.)
                        .tone(if *db == 0. {
                            TextTone::Primary
                        } else {
                            TextTone::Secondary
                        })
                        .alignment(Alignment::Trailing)
                        .frame(MARKS - 4., 12.)
                        .offset(0., at - 6.),
                ) as Box<dyn View>
            })
            .collect();
        let set = self.set.clone();
        let edit = self.edit.clone();
        ZStack::new(labels)
            .alignment(Alignment::TopLeading)
            .frame(MARKS, height)
            .content_alignment(Alignment::TopLeading)
            .on_tap_gesture(1, move |tap| {
                if let Some(gain) = mark_at(tap.location.y, tap.size.height) {
                    edit(EditPhase::Started);
                    set(gain);
                    edit(EditPhase::Ended);
                }
            })
            .help("Click a mark to set that gain")
    }

    fn peak_marks(&self) -> impl View + Clone {
        let height = self.height;
        let labels: Vec<Box<dyn View>> = scale::PEAK_MARKS
            .iter()
            .map(|(db, text)| {
                let at = y(scale::peak_fraction(*db), height);
                Box::new(
                    digits(*text, 9.)
                        .tone(TextTone::Tertiary)
                        .alignment(Alignment::Leading)
                        .frame(PEAK_MARKS - 2., 12.)
                        .offset(2., at - 6.),
                ) as Box<dyn View>
            })
            .collect();
        ZStack::new(labels)
            .alignment(Alignment::TopLeading)
            .frame(PEAK_MARKS, height)
            .content_alignment(Alignment::TopLeading)
            .accessibility_hidden(true)
    }
}

fn digits(text: &str, size: f32) -> Text {
    theme::digits(text, size)
}

impl View for GainFader {
    // The component keeps the control over updates. Handing out the element of
    // the stack would replace it, and end a drag at its first change.
    fn create_element(&self) -> Box<dyn scarlet_ui::Element> {
        Box::new(scarlet_ui::ComponentElement::new_with_builder(
            self.clone(),
            |fader| {
                Box::new(
                    HStack::new((
                        fader.marks(),
                        fader.control().frame(TRACK, fader.height),
                        StereoMeterView::new(fader.meter.clone())
                            .frame(meter_width(), fader.height),
                        fader.peak_marks(),
                    ))
                    .spacing(0.)
                    .alignment(Alignment::Top),
                )
            },
        ))
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![]
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_follow_the_track_insets() {
        assert_eq!(y(0., 200.), 200. - INSET);
        assert_eq!(y(1., 200.), INSET);
        assert_eq!(y(2., 200.), INSET);
    }

    #[test]
    fn marks_are_chosen_within_reach() {
        let height = 200.;
        let unity = y(scale::gain_fraction(0.), height);
        assert_eq!(mark_at(unity + 3., height), Some(1.));
        assert_eq!(mark_at(height - INSET, height), Some(0.));
        assert_eq!(mark_at(unity + MARK_REACH + 1., height), None);
    }

    #[test]
    fn keys_move_by_decibels_down_to_silence() {
        assert!((step_db(1., 1.) - 10f32.powf(1. / 20.)).abs() < 1e-6);
        assert_eq!(step_db(0., -1.), 0.);
        assert_eq!(step_db(10f32.powf(-99.5 / 20.), -1.), 0.);
        assert!(step_db(scale::MAX_GAIN, 1.) <= scale::MAX_GAIN);
        assert!((step_db(0., 1.) - 10f32.powf(-99. / 20.)).abs() < 1e-9);
    }
}
