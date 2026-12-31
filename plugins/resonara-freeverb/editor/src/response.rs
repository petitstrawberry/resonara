//! The picture of the reverb: the direct sound and the tail after it, the left
//! channel above the middle and the right one below. Its lengths come from the
//! filters of the DSP. The points on it can be dragged.
use crate::FreeverbEditor;
use scarlet_ui::{
    ComponentElement, Element,
    event::{DragEvent, DragGesture, GesturePhase},
    prelude::*,
};
use std::{any::Any, cell::RefCell, rc::Rc};

pub const HEIGHT: f32 = 216.;

pub const TAIL: Color = Color::rgb_f32(0.55, 0.45, 1.);
pub const HIGHS: Color = Color::rgb_f32(0.25, 0.80, 0.88);
pub const DIRECT: Color = Color::rgb_f32(1., 0.68, 0.32);
const SCREEN: [Color; 2] = [
    Color::rgb_f32(0.105, 0.095, 0.17),
    Color::rgb_f32(0.055, 0.055, 0.09),
];
const INK: Color = Color::WHITE;

const WET: usize = 0;
const DRY: usize = 1;
const ROOM: usize = 2;
const DAMPING: usize = 3;
const WIDTH: usize = 4;

/// The mean delay of the comb filters in seconds.
const LOOP: f64 = 1378. / 44100.;
/// The frequency that stands for the highs, as an angle at 44.1 kHz.
const HIGH: f64 = std::f64::consts::TAU * 8000. / 44100.;

/// The time in seconds until a tail that keeps `gain` in each loop is 60 dB
/// lower.
fn decay(gain: f64) -> f64 {
    -3. * LOOP / gain.log10()
}

fn feedback(room: f64) -> f64 {
    room * 0.28 + 0.7
}

/// How long the low frequencies of the tail last.
pub fn low_decay(room: f64) -> f64 {
    decay(feedback(room))
}

/// How long its high frequencies last.
pub fn high_decay(room: f64, damping: f64) -> f64 {
    let damping = damping * 0.4;
    let passed = (1. - damping) / (1. - 2. * damping * HIGH.cos() + damping * damping).sqrt();
    decay(feedback(room) * passed)
}

/// The value from 0 to 1 for which a rising function comes nearest to `wanted`,
/// in the steps of the editor.
fn solve(wanted: f64, rising: impl Fn(f64) -> f64) -> f64 {
    let (mut low, mut high) = (0., 1.);
    for _ in 0..30 {
        let middle = (low + high) / 2.;
        if rising(middle) < wanted {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low * 100.).round() / 100.
}

/// Where things are in a picture of a certain size.
#[derive(Clone, Copy)]
struct Plan {
    size: Size,
}

impl Plan {
    const LEFT: f32 = 44.;
    const RIGHT: f32 = 34.;
    const TOP: f32 = 22.;
    const BOTTOM: f32 = 30.;
    /// The longest time on the axis in seconds.
    const LONGEST: f64 = 11.;
    /// Times much shorter than this are spread evenly, longer ones by ratio.
    const BEND: f64 = 0.15;

    fn middle(self) -> f32 {
        (Self::TOP + self.size.height - Self::BOTTOM) / 2.
    }

    fn reach(self) -> f32 {
        (self.size.height - Self::TOP - Self::BOTTOM) / 2.
    }

    fn x(self, seconds: f64) -> f32 {
        let along = (seconds / Self::BEND).ln_1p() / (Self::LONGEST / Self::BEND).ln_1p();
        Self::LEFT + along as f32 * (self.size.width - Self::LEFT - Self::RIGHT)
    }

    fn seconds(self, x: f32) -> f64 {
        let along = (x - Self::LEFT) / (self.size.width - Self::LEFT - Self::RIGHT);
        let whole = (Self::LONGEST / Self::BEND).ln_1p();
        (f64::from(along.clamp(0., 1.)) * whole).exp_m1() * Self::BEND
    }

    /// The height of a level. Quiet levels get more room than they would have.
    fn height(self, level: f64) -> f32 {
        self.reach() * level.clamp(0., 1.).sqrt() as f32
    }

    fn level(self, height: f32) -> f64 {
        f64::from((height / self.reach()).clamp(0., 1.)).powi(2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handle {
    Dry,
    Wet,
    Room,
    Damping,
}

impl Handle {
    const ALL: [Self; 4] = [Self::Dry, Self::Wet, Self::Room, Self::Damping];

    fn at(self, plan: Plan, values: &[f64; 5]) -> Point {
        let start = Plan::LEFT;
        let middle = plan.middle();
        match self {
            Self::Dry => Point::new(start, middle - plan.height(values[DRY])),
            Self::Wet => Point::new(start + 24., middle - plan.height(values[WET])),
            Self::Room => Point::new(plan.x(low_decay(values[ROOM])), middle),
            Self::Damping => {
                let highs = high_decay(values[ROOM], values[DAMPING]);
                Point::new(plan.x(highs), middle + 30.)
            }
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Dry => DIRECT,
            Self::Damping => HIGHS,
            _ => TAIL,
        }
    }

    /// The nearest point that a press at `at` can mean.
    fn near(at: Point, plan: Plan, values: &[f64; 5]) -> Option<Self> {
        let distance = |handle: &Self| {
            let point = handle.at(plan, values);
            (point.x - at.x).hypot(point.y - at.y)
        };
        let mut handles = Self::ALL.to_vec();
        handles.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
        handles
            .first()
            .copied()
            .filter(|handle| distance(handle) <= 22.)
    }

    /// Change the value of this point so that it comes to `to`.
    fn drag(self, to: Point, plan: Plan, values: &mut [f64; 5]) {
        let level = || (plan.level(plan.middle() - to.y) * 100.).round() / 100.;
        match self {
            Self::Dry => values[DRY] = level(),
            Self::Wet => values[WET] = level(),
            Self::Room => values[ROOM] = solve(plan.seconds(to.x), low_decay),
            Self::Damping => {
                let room = values[ROOM];
                let open = solve(plan.seconds(to.x), |open| high_decay(room, 1. - open));
                values[DAMPING] = ((1. - open) * 100.).round() / 100.;
            }
        }
    }
}

/// A number from 0 to 1 that looks like chance and is always the same.
fn chance(index: usize, seed: u32) -> f32 {
    let mut bits = (index as u32 + 1).wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B);
    bits ^= bits >> 15;
    bits = bits.wrapping_mul(0x2C1B_3C6D);
    bits ^= bits >> 12;
    (bits % 1000) as f32 / 1000.
}

fn seconds_text(seconds: f64) -> String {
    if seconds < 9.95 {
        format!("{seconds:.1} s")
    } else {
        format!("{seconds:.0} s")
    }
}

fn draw(ctx: &mut PaintContext<'_>, size: Size, values: &[f64; 5]) {
    let plan = Plan { size };
    let (middle, floor) = (plan.middle(), size.height - Plan::BOTTOM + 6.);
    let all = Rect::from_xywh(0., 0., size.width, size.height);
    ctx.fill_vertical_gradient_rounded_rect(all, 12., SCREEN[0], SCREEN[1]);
    for seconds in [0.1, 0.2, 0.5, 1., 2., 5., 10.] {
        let x = plan.x(seconds);
        let line = Rect::from_xywh(x, Plan::TOP - 8., 1., floor - Plan::TOP + 8.);
        ctx.fill_rect(line, INK.with_opacity(0.06));
        let text = format!("{seconds} s");
        let left = x - text.len() as f32 * 2.6;
        ctx.draw_text(
            Point::new(left, floor + 5.),
            &text,
            INK.with_opacity(0.45),
            10.,
        );
    }
    for (name, y) in [("L", -0.55), ("R", 0.55)] {
        let at = Point::new(16., middle + y * plan.reach() - 8.);
        ctx.draw_text(at, name, INK.with_opacity(0.5), 12.);
    }
    let axis = Rect::from_xywh(
        Plan::LEFT,
        middle,
        size.width - Plan::LEFT - Plan::RIGHT,
        1.,
    );
    ctx.fill_rect(axis, INK.with_opacity(0.14));

    let low = low_decay(values[ROOM]);
    let high = high_decay(values[ROOM], values[DAMPING]);
    let start = Plan::LEFT + 12.;
    let wet = plan.height(values[WET]);
    let envelope = |x: f32, decay: f64| wet * (1. - plan.seconds(x) / decay).max(0.) as f32;
    for (decay, color) in [
        (low, TAIL.with_opacity(0.16)),
        (high, HIGHS.with_opacity(0.10)),
    ] {
        let end = plan.x(decay);
        let steps = 48;
        let along = |step: usize| start + (end - start) * step as f32 / steps as f32;
        let above = (0..=steps).map(|step| {
            let x = along(step);
            Point::new(x, middle - envelope(x, decay))
        });
        let below = (0..=steps).rev().map(|step| {
            let x = along(step);
            Point::new(x, middle + envelope(x, decay))
        });
        if end > start && wet > 0.5 {
            ctx.fill_path(above.chain(below).collect::<Vec<_>>(), color);
        }
    }
    // Reflections. The sides differ as much as the width says.
    let bars = ((plan.x(low) - start) / 5.).max(0.) as usize;
    for index in 0..bars {
        let x = start + 4. + index as f32 * 5.;
        let left = 0.35 + 0.65 * chance(index, 1);
        let right = 0.35 + 0.65 * chance(index, 2);
        let right = left + (right - left) * values[WIDTH] as f32;
        for (side, much) in [(-1., left), (1., right)] {
            for (decay, color) in [(low, TAIL), (high, HIGHS)] {
                let height = envelope(x, decay) * much * if decay == high { 0.62 } else { 1. };
                if height >= 1. {
                    let top = if side < 0. { middle - height } else { middle };
                    ctx.fill_rounded_rect(Rect::from_xywh(x, top, 3., height), 1.5, color);
                }
            }
        }
    }
    let direct = plan.height(values[DRY]);
    if direct >= 1. {
        let bar = Rect::from_xywh(Plan::LEFT - 2., middle - direct, 4., direct * 2.);
        ctx.fill_rounded_rect(bar, 2., DIRECT);
    }

    for handle in Handle::ALL {
        let at = handle.at(plan, values);
        ctx.fill_circle(at, 10., handle.color().with_opacity(0.22));
        ctx.fill_circle(at, 6., INK);
        ctx.fill_circle(at, 4., handle.color());
    }
    for (handle, name, seconds) in [
        (Handle::Room, "Tail", low),
        (Handle::Damping, "Highs", high),
    ] {
        let at = handle.at(plan, values);
        let text = format!("{name} {}", seconds_text(seconds));
        let width = text.len() as f32 * 5.;
        // Beside the point, on the side with room.
        let left = if at.x + 16. + width > size.width - 8. {
            at.x - 16. - width
        } else {
            at.x + 16.
        };
        let back = Rect::from_xywh(left - 5., at.y - 10., width + 10., 20.);
        ctx.fill_rounded_rect(back, 6., SCREEN[1].with_opacity(0.85));
        ctx.draw_text(
            Point::new(left, at.y - 7.),
            &text,
            INK.with_opacity(0.92),
            11.,
        );
    }
}

/// What a drag holds: the point, how far beside it the press was, and the
/// values from before.
type Held = Rc<RefCell<Option<(Handle, Offset, [f64; 5])>>>;

/// The picture for the values of an editor.
#[derive(Clone)]
pub struct Response {
    editor: FreeverbEditor,
    held: Held,
}

impl Response {
    pub fn new(editor: FreeverbEditor) -> Self {
        Self {
            editor,
            held: Held::default(),
        }
    }

    fn drag(&self, drag: &DragEvent) {
        let plan = Plan { size: drag.size };
        let mut held = self.held.borrow_mut();
        if drag.phase == GesturePhase::Started {
            let values = self.editor.values();
            *held = Handle::near(drag.start, plan, &values).map(|handle| {
                let at = handle.at(plan, &values);
                let beside = Offset::new(at.x - drag.start.x, at.y - drag.start.y);
                (handle, beside, values)
            });
            return;
        }
        let Some((handle, beside, before)) = *held else {
            return;
        };
        match drag.phase {
            GesturePhase::Moved => {
                let to = Point::new(drag.location.x + beside.dx, drag.location.y + beside.dy);
                let mut values = self.editor.values();
                handle.drag(to, plan, &mut values);
                self.editor.set_values(values);
            }
            GesturePhase::Cancelled => {
                self.editor.set_values(before);
                *held = None;
            }
            _ => *held = None,
        }
    }
}

impl View for Response {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            let dragged = view.clone();
            Box::new(
                Drawing::of(view.editor.values(), draw)
                    .frame(crate::INSIDE, HEIGHT)
                    .on_drag_gesture(DragGesture::new().minimum_distance(0.), move |drag| {
                        dragged.drag(&drag);
                    })
                    .accessibility_label("Response"),
            )
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.editor.values]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The point for the end of a tail in a picture with these bounds.
    pub fn tail_end(bounds: Rect, seconds: f64) -> Point {
        let plan = Plan { size: bounds.size };
        Point::new(
            bounds.left() + plan.x(seconds),
            bounds.top() + plan.middle(),
        )
    }

    const PLAN: Plan = Plan {
        size: Size {
            width: 600.,
            height: HEIGHT,
        },
    };

    #[test]
    fn the_tail_lasts_as_long_as_the_filters_ring() {
        assert!((low_decay(0.) - 0.605).abs() < 0.01);
        assert!((low_decay(1.) - 10.69).abs() < 0.05);
        assert!((high_decay(0.5, 0.) - low_decay(0.5)).abs() < 1e-9);
        assert!(high_decay(0.5, 1.) < high_decay(0.5, 0.5));
        assert!(low_decay(1.) < Plan::LONGEST);
    }

    #[test]
    fn a_point_dragged_to_where_it_is_keeps_its_value() {
        for value in [0., 0.13, 0.5, 0.82, 1.] {
            let values = [value; 5];
            for handle in Handle::ALL {
                let mut dragged = values;
                handle.drag(handle.at(PLAN, &values), PLAN, &mut dragged);
                for (after, before) in dragged.iter().zip(values) {
                    assert!(
                        (after - before).abs() < 0.0051,
                        "{handle:?} {value} {after}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_point_can_be_reached() {
        for value in [0., 0.5, 1.] {
            let values = [value; 5];
            for handle in Handle::ALL {
                let at = handle.at(PLAN, &values);
                assert_eq!(Handle::near(at, PLAN, &values), Some(handle));
                assert!(at.x > 12. && at.x < 588. && at.y > 12. && at.y < HEIGHT - 12.);
            }
        }
        assert_eq!(Handle::near(Point::new(590., 5.), PLAN, &[0.5; 5]), None);
    }
}
