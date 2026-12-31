//! Buttons that light up while what they stand for is on: mute, solo, the
//! power of a plugin, and the switches of the tool bars.
//!
//! They act as buttons, so the keys, the focus and screen readers work as for
//! any other. The style carries whether it is on, which the model decides.
use crate::theme;
use scarlet_ui::prelude::*;
use std::time::Duration;

#[derive(Clone, PartialEq)]
pub struct Lit {
    pub on: bool,
    /// The color while on, for a state such as mute.
    /// None for a plain switch, which has a neutral tone.
    pub color: Option<SystemColor>,
    /// Only tint the button with the color, and keep the usual text.
    pub tinted: bool,
    /// Room at the left and the right of the label.
    pub sides: f32,
}

impl ButtonStyle for Lit {
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
        // Only adaptive colors: a style can be described where no palette is
        // current yet, such as in the rows of a lazy list.
        let (fill, text, border): (AdaptiveColor, AdaptiveColor, AdaptiveColor) =
            if let (true, true, Some(color)) = (self.on, self.tinted, self.color) {
                let opacity = match (button.pressed, button.hovered) {
                    (true, _) => 0.34,
                    (_, true) => 0.28,
                    _ => 0.2,
                };
                (
                    color.with_opacity(opacity),
                    SystemColor::Text.into(),
                    color.with_opacity(0.75),
                )
            } else if let (true, Some(color)) = (self.on, self.color) {
                let opacity = match (button.pressed, button.hovered) {
                    (true, _) => 0.8,
                    (_, true) => 0.9,
                    _ => 1.,
                };
                (
                    color.with_opacity(opacity),
                    readable_on(color).into(),
                    Color::TRANSPARENT.into(),
                )
            } else if self.color.is_none() {
                let lift = match (self.on, button.pressed, button.hovered) {
                    (true, true, _) => 0.24,
                    (true, _, true) => 0.20,
                    (true, ..) => 0.15,
                    (_, true, _) => 0.12,
                    (_, _, true) => 0.07,
                    _ => 0.,
                };
                let text = if self.on {
                    SystemColor::Text
                } else {
                    SystemColor::TextSecondary
                };
                (
                    SystemColor::Text.with_opacity(lift),
                    text.into(),
                    Color::TRANSPARENT.into(),
                )
            } else {
                let lift = match (button.pressed, button.hovered) {
                    (true, _) => 0.14,
                    (_, true) => 0.09,
                    _ => 0.05,
                };
                (
                    SystemColor::Text.with_opacity(lift),
                    SystemColor::Text.into(),
                    SystemColor::Border.into(),
                )
            };
        let text = if button.enabled {
            text
        } else {
            text.with_opacity(0.4)
        };
        let ring = if button.focus_ring { 2. } else { 0. };
        let ring_color: AdaptiveColor = if self.on && self.color.is_some() && !self.tinted {
            Color::WHITE.into()
        } else {
            SystemColor::Primary.into()
        };
        Box::new(
            button
                .label
                .color(text)
                .padding_insets(EdgeInsets::new(self.sides, 3., self.sides, 3.))
                .background(fill)
                .clip_radius(theme::CONTROL_RADIUS)
                .border_rounded(border, 1., theme::CONTROL_RADIUS)
                .border_rounded(ring_color, ring, theme::CONTROL_RADIUS)
                .scale_effect(if button.pressed { 0.96 } else { 1. })
                .animation(
                    Animation::spring(Duration::from_millis(220), 0.8),
                    (self.on, button.pressed),
                ),
        )
    }
}

/// White or dark text, whichever reads better on `fill`.
fn readable_on(fill: SystemColor) -> Color {
    match fill {
        SystemColor::Yellow | SystemColor::Orange | SystemColor::Warning => Color::rgb(28, 28, 30),
        _ => Color::WHITE,
    }
}

/// Give `button` the look of a switch that is lit in `color` while `on`.
pub fn lit(button: Button, on: bool, color: SystemColor) -> impl View + Clone {
    button.button_style(Lit {
        on,
        color: Some(color),
        tinted: false,
        sides: 7.,
    })
}

/// Give `button` the look of a plain switch.
pub fn switch(button: Button, on: bool) -> impl View + Clone {
    button.button_style(Lit {
        on,
        color: None,
        tinted: false,
        sides: 7.,
    })
}

/// A switch with a short text, such as Snap.
pub fn switch_text(text: &str, on: bool, action: impl Fn() + 'static) -> impl View + Clone {
    switch(Button::new(text).font_size(11.).on_click(action), on).accessibility_selected(on)
}

/// A short text button, such as M or S, that lights up in `color` while `on`.
pub fn lit_text(
    text: &str,
    on: bool,
    color: SystemColor,
    action: impl Fn() + 'static,
) -> impl View + Clone {
    lit(Button::new(text).font_size(11.).on_click(action), on, color).accessibility_selected(on)
}

/// A switch with a short text that is tinted in `color` while `on`, for a mode
/// that stays on for long.
pub fn tinted_text(
    text: &str,
    on: bool,
    color: SystemColor,
    action: impl Fn() + 'static,
) -> impl View + Clone {
    Button::new(text)
        .font_size(11.)
        .on_click(action)
        .button_style(Lit {
            on,
            color: Some(color),
            tinted: true,
            sides: 7.,
        })
        .accessibility_selected(on)
}

/// The switch of an insert or a send, 18 by 18: a small icon and its room fill
/// that exactly, which keeps the icon in the middle.
pub fn power(on: bool, action: impl Fn() + 'static) -> impl View + Clone {
    Button::icon_only(Icon::Power)
        .icon_size(IconSize::Pixels(12))
        .on_click(action)
        .button_style(Lit {
            on,
            color: None,
            tinted: false,
            sides: 3.,
        })
        .frame(18., 18.)
        .accessibility_selected(on)
}

/// A tool bar switch with an icon that is filled while on.
pub fn lit_icon(icon: Icon, on: bool, action: impl Fn() + 'static) -> impl View + Clone {
    switch(
        Button::icon_only(icon)
            .icon_size(IconSize::Small)
            .on_click(action),
        on,
    )
    .accessibility_selected(on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_a_lit_button_stays_readable() {
        assert_eq!(readable_on(SystemColor::Yellow), Color::rgb(28, 28, 30));
        assert_eq!(readable_on(SystemColor::Primary), Color::WHITE);
    }
}
