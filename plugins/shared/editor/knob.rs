//! The rotary control of a parameter: dragging up turns it up, Shift is finer,
//! a double click brings back the value from when the editor was opened, and
//! Escape cancels a drag.
use scarlet_ui::prelude::*;

const START: f32 = 135.;
const SWEEP: f32 = 270.;
/// How far a drag goes for the whole range.
const TRAVEL: f32 = 120.;

#[derive(Clone, Copy, PartialEq)]
struct Face {
    fraction: f32,
    dragging: bool,
    hovered: bool,
    focus_ring: bool,
    color: Color,
}

fn draw(ctx: &mut PaintContext<'_>, size: Size, face: &Face) {
    let palette = ColorPalette::current();
    let ink = palette.text_primary();
    let center = Point::new(size.width / 2., size.height / 2.);
    let outside = size.width.min(size.height) / 2.;
    let line = (outside * 0.13).clamp(2.5, 5.);
    let ring = outside - line / 2.;
    let (start, sweep) = (START.to_radians(), SWEEP.to_radians());
    ctx.stroke_arc(center, ring, start, sweep, line, ink.with_opacity(0.13));
    let filled = sweep * face.fraction;
    if filled > 0.001 {
        ctx.stroke_arc(center, ring, start, filled, line, face.color);
    }
    let body = outside - line - 3.;
    let lift = match (face.dragging, face.hovered) {
        (true, _) => 0.18,
        (_, true) => 0.12,
        _ => 0.08,
    };
    ctx.fill_circle(center, body, palette.surface());
    ctx.fill_circle(center, body, ink.with_opacity(lift));
    let angle = start + filled;
    let on = |radius: f32| {
        Point::new(
            center.x + angle.cos() * radius,
            center.y + angle.sin() * radius,
        )
    };
    ctx.draw_line(on(body * 0.45), on(body - 4.), 2.5, ink);
    if face.focus_ring {
        let all = core::f32::consts::TAU;
        ctx.stroke_arc(center, outside + 3., 0., all, 2., palette.primary());
    }
}

/// A knob for a parameter from 0 to 1. A turn moves in steps of 0.01, and a
/// value between them stays until then.
pub fn knob(
    name: &str,
    value: Binding<f64>,
    opened: f64,
    text: fn(f64) -> String,
    color: Color,
    diameter: f32,
) -> impl View + Clone + use<> {
    ValueControl::new(value, 0.0..=1.0)
        .drag(DragMapping::vertical(TRAVEL))
        .snap(0.01)
        .step(0.02)
        .fine_step(0.01)
        .reset_to(opened)
        .value_text(text)
        .content(move |state| {
            let face = Face {
                fraction: state.fraction as f32,
                dragging: state.dragging,
                hovered: state.hovered,
                focus_ring: state.focus_ring,
                color,
            };
            Drawing::of(face, draw)
                .paint_outsets(EdgeInsets::all(5.))
                .frame(diameter, diameter)
        })
        .accessibility_label(name)
}
