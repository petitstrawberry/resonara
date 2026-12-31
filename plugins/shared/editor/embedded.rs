//! What every embedding of a bundled plug-in's editor has in common: the pipeline of the editor, the values
//! that the host knows and the passing of time. The adapters add the native
//! view, its input and its presentation.
//!
//! An editor crate includes these files as modules. Its root provides `Editor`,
//! `TITLE`, `PARAMETERS`, `WIDTH` and `HEIGHT`.
use crate::{Editor, HEIGHT, PARAMETERS, TITLE, WIDTH};
use scarlet_ui::{
    event::Event, pipeline::RenderingPipeline, platform::WindowDecoration, prelude::*,
};
use std::time::Instant;

pub struct Embedded {
    pub pipeline: RenderingPipeline,
    editor: Editor,
    /// The last values from the host.
    observed: [f64; PARAMETERS],
    /// The last values that both sides have.
    known: [f64; PARAMETERS],
    change: Box<dyn Fn([f64; PARAMETERS])>,
    ticked: Instant,
}

impl Embedded {
    pub fn new(
        values: [f64; PARAMETERS],
        change: impl Fn([f64; PARAMETERS]) + 'static,
    ) -> Option<Self> {
        let editor = Editor::new(values)?;
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new(TITLE, editor.clone())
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
    pub fn sync(&mut self, values: [f64; PARAMETERS]) {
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
