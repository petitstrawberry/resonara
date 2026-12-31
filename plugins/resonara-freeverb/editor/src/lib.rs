//! Plugin-owned ScarletUI controls and CLAP embedding adapters.
//! The host owns the containing window, transport, state and Undo.
//! This crate creates no event loop and never runs on the audio thread.
use scarlet_ui::{ComponentElement, Element, prelude::*};
use std::any::Any;

#[cfg(target_os = "macos")]
pub mod cocoa;
#[cfg(any(target_os = "macos", target_os = "scarlet", test))]
mod embedded;
mod knob;
#[cfg(target_os = "scarlet")]
pub mod sws;
#[cfg(test)]
mod tests;

pub const PLUGIN_ID: &str = "org.resonara.freeverb";
pub const PARAMETER_IDS: [u32; 5] = [0, 1, 2, 3, 4];
pub const DEFAULTS: [f64; 5] = [0.3, 1., 0.5, 0.5, 1.];
/// The size of the editor in logical pixels.
pub const WIDTH: u32 = 548;
pub const HEIGHT: u32 = 476;

const PADDING: f32 = 20.;
const INSIDE: f32 = WIDTH as f32 - 2. * PADDING;

fn format_value(value: f64) -> String {
    // Adding zero turns -0 into 0.
    format!("{:.2}", (value * 100.).round() / 100. + 0.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Default,
    Room,
    Hall,
    AuxSend,
}

impl Preset {
    const ALL: [(Self, &str); 4] = [
        (Self::Default, "Default"),
        (Self::Room, "Room"),
        (Self::Hall, "Hall"),
        (Self::AuxSend, "Aux send"),
    ];

    /// Wet, dry, room size, damping and width.
    pub fn values(self) -> [f64; 5] {
        match self {
            Self::Default => DEFAULTS,
            Self::Room => [0.22, 1., 0.3, 0.7, 0.65],
            Self::Hall => [0.35, 1., 0.82, 0.45, 1.],
            Self::AuxSend => [1., 0., 0.75, 0.45, 1.],
        }
    }

    /// The preset with these values, as far as the editor shows them.
    pub fn of(values: &[f64; 5]) -> Option<Self> {
        let shown = values.map(format_value);
        let mut presets = Self::ALL.into_iter().map(|(preset, _)| preset);
        presets.find(|preset| preset.values().map(format_value) == shown)
    }
}

#[derive(Clone)]
pub struct FreeverbEditor {
    values: State<[f64; 5]>,
    parameters: [Binding<f64>; 5],
    preset: Binding<Option<Preset>>,
    opened: [f64; 5],
    scheme: State<ColorScheme>,
}

impl FreeverbEditor {
    /// An editor for wet, dry, room size, damping and width, each from 0 to 1.
    pub fn new(values: [f64; 5]) -> Option<Self> {
        if !values.iter().all(|value| (0. ..=1.).contains(value)) {
            return None;
        }
        let state = State::new(scarlet_ui::state::generate_state_id(), values);
        Some(Self {
            parameters: std::array::from_fn(|index| {
                state.bind_map(
                    move |values| values[index],
                    move |values, value| values[index] = value,
                )
            }),
            preset: state.bind_map(Preset::of, |values, preset: Option<Preset>| {
                if let Some(preset) = preset {
                    *values = preset.values();
                }
            }),
            values: state,
            opened: values,
            scheme: State::new(
                scarlet_ui::state::generate_state_id(),
                ColorScheme::default(),
            ),
        })
    }

    pub fn values(&self) -> [f64; 5] {
        self.values.get()
    }

    pub fn set_values(&self, values: [f64; 5]) {
        self.values.set(values);
    }

    /// Show the editor in light or dark colors.
    pub fn set_scheme(&self, scheme: ColorScheme) {
        if self.scheme.get() != scheme {
            self.scheme.set(scheme);
        }
    }

    fn parameter(
        &self,
        index: usize,
        name: &str,
        hint: &str,
        diameter: f32,
    ) -> impl View + Clone + use<> {
        let value = self.parameters[index].clone();
        VStack::new((
            Text::new(name).font_size(12.).bold(),
            knob::knob(name, value.clone(), self.opened[index], diameter),
            NumberField::new(value)
                .range(0.0..=1.0)
                .step(0.01)
                .decimals(2)
                .frame_width(72.)
                .accessibility_label(format!("Value of {name}")),
            Text::new(hint).font_size(11.).tone(TextTone::Secondary),
        ))
        .alignment(Alignment::Center)
        .spacing(8.)
        .frame_width(144.)
    }

    fn body(&self) -> impl View + Clone + use<> {
        let header = HStack::new((
            VStack::new((
                Text::new("Freeverb").font_size(20.).bold(),
                Text::new("Stereo reverb")
                    .font_size(12.)
                    .tone(TextTone::Secondary),
            ))
            .alignment(Alignment::TopLeading)
            .spacing(2.),
            Spacer::new(),
            Picker::new(self.preset.clone())
                .options(Preset::ALL.map(|(preset, name)| (Some(preset), name)))
                .style(PickerStyle::Segmented)
                .label("Preset"),
        ))
        .alignment(Alignment::Center)
        .frame_width(INSIDE);
        let space = section(
            "SPACE",
            HStack::new((
                self.parameter(2, "Room size", "Small to spacious", 72.),
                self.parameter(3, "Damping", "Bright to soft", 72.),
                self.parameter(4, "Width", "Mono to stereo", 72.),
            )),
        );
        let output = section(
            "OUTPUT",
            HStack::new((
                self.parameter(0, "Wet", "Reverb level", 48.),
                self.parameter(1, "Dry", "Original level", 48.),
            )),
        );
        VStack::new((header, space, output))
            .alignment(Alignment::TopLeading)
            .spacing(14.)
            .padding(PADDING)
            .alignment(Alignment::TopLeading)
            .frame(WIDTH as f32, HEIGHT as f32)
            .background(SystemColor::Background)
            .color_scheme(self.scheme.get())
    }
}

fn section<V: View + Clone + 'static>(title: &str, content: V) -> impl View + Clone + use<V> {
    let title = Text::new(title)
        .font_size(10.)
        .bold()
        .tone(TextTone::Secondary);
    Surface::section(
        VStack::new((title, content.frame_width(INSIDE - 24.)))
            .alignment(Alignment::TopLeading)
            .spacing(6.)
            .padding(12.),
    )
    .fill(SystemColor::BackgroundSecondary)
    .bordered(true)
    .border_color(SystemColor::Border)
    .corner_radius(10.)
}

impl View for FreeverbEditor {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |editor| {
            Box::new(editor.body())
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.scheme]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
