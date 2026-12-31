//! What every embedding has in common: the pipeline of the editor, the values
//! that the host knows and the passing of time. The adapters add the native
//! view, its input and its presentation.
use crate::{FreeverbEditor, HEIGHT, WIDTH};
use scarlet_ui::{
    event::Event, pipeline::RenderingPipeline, platform::WindowDecoration, prelude::*,
};
use std::time::Instant;

pub struct Embedded {
    pub pipeline: RenderingPipeline,
    editor: FreeverbEditor,
    /// The last values from the host.
    observed: [f64; 5],
    /// The last values that both sides have.
    known: [f64; 5],
    change: Box<dyn Fn([f64; 5])>,
    ticked: Instant,
}

impl Embedded {
    pub fn new(values: [f64; 5], change: impl Fn([f64; 5]) + 'static) -> Option<Self> {
        let editor = FreeverbEditor::new(values)?;
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Freeverb", editor.clone())
                .decoration(WindowDecoration::NONE)
                .size(Size::new(WIDTH as f32, HEIGHT as f32))
                .create_element(),
        );
        pipeline.layout_initial();
        Some(Self {
            pipeline,
            editor,
            observed: values,
            known: values,
            change: Box::new(change),
            ticked: Instant::now(),
        })
    }

    pub fn set_scheme(&self, scheme: ColorScheme) {
        self.editor.set_scheme(scheme);
    }

    pub fn event(&mut self, event: &Event) {
        self.pipeline.handle_event(event);
        self.send_changes();
    }

    /// Take over what the host changed, for example by automation or Undo, and
    /// move animations on. The host timer calls this about every 16 ms.
    pub fn sync(&mut self, values: [f64; 5]) {
        if self.observed != values {
            self.observed = values;
            self.known = values;
            self.editor.set_values(values);
        }
        let now = Instant::now();
        self.pipeline
            .advance_animations(now.duration_since(self.ticked));
        self.ticked = now;
        self.send_changes();
    }

    fn send_changes(&mut self) {
        let values = self.editor.values();
        if self.known != values {
            self.known = values;
            (self.change)(values);
        }
    }
}

impl Drop for Embedded {
    fn drop(&mut self) {
        self.pipeline.teardown();
    }
}
