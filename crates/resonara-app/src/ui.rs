//! Composition that ScarletUI has no ready-made part for.
use scarlet_ui::{
    Element, ElementId,
    element::{LayoutConstraints, UpdateResult},
    event::{Event, MouseEvent, Phase},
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

/// Takes sideways wheel motion before a vertical scroll view inside does.
#[derive(Clone)]
pub struct HorizontalWheel(pub AnyView, pub Rc<dyn Fn(f32)>);
impl View for HorizontalWheel {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(HorizontalWheelElement {
            inner: self.0.create_element(),
            scroll: self.1.clone(),
        })
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.0.listenables()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
struct HorizontalWheelElement {
    inner: Box<dyn Element>,
    scroll: Rc<dyn Fn(f32)>,
}
impl HorizontalWheelElement {
    /// Follow the wheel if it goes more sideways than up or down.
    fn wheel(&self, event: &Event) -> bool {
        match event {
            Event::Mouse(MouseEvent::Wheel {
                delta_x, delta_y, ..
            }) if delta_x.abs() > delta_y.abs() => {
                (self.scroll)(*delta_x);
                true
            }
            _ => false,
        }
    }
}
impl Element for HorizontalWheelElement {
    fn id(&self) -> ElementId {
        self.inner.id()
    }
    fn type_name(&self) -> &str {
        "HorizontalWheel"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn children(&self) -> &[Box<dyn Element>] {
        self.inner.children()
    }
    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        self.inner.children_mut()
    }
    fn update(&mut self, view: &dyn View) -> UpdateResult {
        let Some(view) = view.as_any().downcast_ref::<HorizontalWheel>() else {
            return UpdateResult::Replaced;
        };
        self.scroll = view.1.clone();
        self.inner.update(&view.0)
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
        if matches!(phase, Phase::Capture | Phase::Target) && self.wheel(event) {
            return true;
        }
        phase != Phase::Capture && self.inner.handle_event(event, phase)
    }
}
