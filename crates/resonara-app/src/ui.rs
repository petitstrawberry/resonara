//! Composition that ScarletUI has no ready-made part for.
use scarlet_ui::{
    Element, ElementId,
    element::{LayoutConstraints, UpdateResult},
    event::{Event, KeyModifiers, MouseEvent, Phase},
    pipeline::MountContext,
    prelude::*,
    views::containers::ViewTuple,
};
use std::{any::Any, rc::Rc};

/// Views of different types as the content of a stack.
#[derive(Clone)]
pub struct Children(pub Vec<Box<dyn View>>);
impl ViewTuple for Children {
    fn create_elements(&self) -> Vec<Box<dyn Element>> {
        self.0.iter().map(|v| v.create_element()).collect()
    }
    fn clone_views(&self) -> Vec<Box<dyn View>> {
        self.0.clone()
    }
    fn collect_listenables<'a>(&'a self, c: &mut Vec<&'a dyn Listenable>) {
        for v in &self.0 {
            c.extend(v.listenables());
        }
    }
}

/// Called with the place of the pointer, how far the wheel went up or down, and
/// the modifier keys. Returns whether that was meant for this view.
type Scale = Rc<dyn Fn(Point, f32, KeyModifiers) -> bool>;
/// Called with the place of a right click, before its menu opens.
type Right = Rc<dyn Fn(Point)>;

/// Parts of the window that a gesture can zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Area {
    Timeline,
    Waveform,
}
/// Where the pointer is, within a part of the window.
pub type Pointer = Rc<std::cell::Cell<Option<(Area, Point)>>>;

/// Keep the place of the pointer while it is over a part of the window.
pub fn keep_place(area: Area, pointer: Pointer) -> impl Fn(HoverPhase) {
    move |phase| match phase {
        HoverPhase::Active(hover) => pointer.set(Some((area, hover.position))),
        HoverPhase::Ended if pointer.get().is_some_and(|(over, _)| over == area) => {
            pointer.set(None);
        }
        HoverPhase::Ended => {}
    }
}

/// Sees pointer events on their way to the views inside.
#[derive(Clone)]
pub struct PointerWatch {
    inner: AnyView,
    wheel: Option<Rc<dyn Fn(f32)>>,
    scale: Option<Scale>,
    right: Option<Right>,
}
impl PointerWatch {
    /// Take sideways wheel motion before a vertical scroll view inside does.
    pub fn wheel(inner: AnyView, wheel: impl Fn(f32) + 'static) -> Self {
        Self {
            inner,
            wheel: Some(Rc::new(wheel)),
            scale: None,
            right: None,
        }
    }
    /// An invisible layer for the top of a stack: only what is directly under the
    /// pointer hears about modifier keys.
    pub fn layer(
        size: Size,
        scale: impl Fn(Point, f32, KeyModifiers) -> bool + 'static,
        right: impl Fn(Point) + 'static,
    ) -> Self {
        Self {
            inner: AnyView::new(
                Rectangle::new()
                    .fill(Color::CLEAR)
                    .frame(size.width, size.height),
            ),
            wheel: None,
            scale: Some(Rc::new(scale)),
            right: Some(Rc::new(right)),
        }
    }
}
impl View for PointerWatch {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(PointerWatchElement {
            inner: self.inner.create_element(),
            wheel: self.wheel.clone(),
            scale: self.scale.clone(),
            right: self.right.clone(),
            modifiers: KeyModifiers::default(),
        })
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
struct PointerWatchElement {
    inner: Box<dyn Element>,
    wheel: Option<Rc<dyn Fn(f32)>>,
    scale: Option<Scale>,
    right: Option<Right>,
    modifiers: KeyModifiers,
}
impl PointerWatchElement {
    /// Whether the event ends here.
    fn watch(&mut self, event: &Event) -> bool {
        if let Event::ModifiersChanged(modifiers) = event {
            self.modifiers = *modifiers;
        }
        if let (
            Some(right),
            Event::Mouse(MouseEvent::ButtonPressed {
                button: scarlet_ui::event::MouseButton::Right,
                x,
                y,
                ..
            }),
        ) = (&self.right, event)
        {
            right(Point::new(*x, *y));
        }
        if let (Some(scale), Event::Mouse(MouseEvent::Wheel { delta_y, x, y, .. })) =
            (&self.scale, event)
        {
            return scale(Point::new(*x, *y), *delta_y, self.modifiers);
        }
        // Only if it goes more sideways than up or down.
        if let (
            Some(wheel),
            Event::Mouse(MouseEvent::Wheel {
                delta_x, delta_y, ..
            }),
        ) = (&self.wheel, event)
            && delta_x.abs() > delta_y.abs()
        {
            wheel(*delta_x);
            return true;
        }
        false
    }
}
impl Element for PointerWatchElement {
    fn id(&self) -> ElementId {
        self.inner.id()
    }
    fn type_name(&self) -> &str {
        "PointerWatch"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    // Without children, a layer itself is what is under the pointer. There
    // is nothing to paint in it.
    fn children(&self) -> &[Box<dyn Element>] {
        if self.scale.is_some() {
            return &[];
        }
        self.inner.children()
    }
    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        if self.scale.is_some() {
            return &mut [];
        }
        self.inner.children_mut()
    }
    fn update(&mut self, view: &dyn View) -> UpdateResult {
        let Some(view) = view.as_any().downcast_ref::<PointerWatch>() else {
            return UpdateResult::Replaced;
        };
        self.wheel = view.wheel.clone();
        self.scale = view.scale.clone();
        self.right = view.right.clone();
        self.inner.update(&view.inner)
    }
    fn rebuild(&mut self) -> UpdateResult {
        self.inner.rebuild()
    }
    fn mount(&mut self, c: &MountContext) {
        self.inner.mount(c)
    }
    fn unmount(&mut self) {
        self.inner.unmount()
    }
    fn layout(&mut self, c: LayoutConstraints) -> Size {
        self.inner.layout(c)
    }
    fn last_layout_constraints(&self) -> Option<LayoutConstraints> {
        self.inner.last_layout_constraints()
    }
    fn set_last_layout_constraints(&mut self, c: LayoutConstraints) {
        self.inner.set_last_layout_constraints(c)
    }
    fn position(&self) -> Point {
        self.inner.position()
    }
    fn set_position(&mut self, p: Point) {
        self.inner.set_position(p)
    }
    fn bounds(&self) -> Rect {
        self.inner.bounds()
    }
    fn hit_test(&self, p: Point) -> bool {
        self.inner.hit_test(p)
    }
    fn set_viewport_hint(&mut self, v: Rect) -> bool {
        self.inner.set_viewport_hint(v)
    }
    fn fill_width(&self) -> bool {
        self.inner.fill_width()
    }
    fn fill_height(&self) -> bool {
        self.inner.fill_height()
    }
    fn flex_factor(&self) -> u32 {
        self.inner.flex_factor()
    }
    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        // The first tick arrives while capturing. The dispatcher then sends the
        // rest of the gesture here as the target.
        if matches!(phase, Phase::Capture | Phase::Target) && self.watch(event) {
            return true;
        }
        phase != Phase::Capture && self.inner.handle_event(event, phase)
    }
}
