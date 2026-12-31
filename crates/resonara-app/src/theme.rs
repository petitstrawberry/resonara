//! Resonara's look on top of the ScarletUI visual language.
//!
//! Colors come from the window's palette so that the application follows the
//! light or dark scheme of the system. Only the audio-specific roles that the
//! palette has no name for are defined here.
use scarlet_ui::prelude::*;

/// Height of one track row in the arrangement, unless it is changed.
pub const ROW: f32 = 76.;
/// The lowest row still has room for the controls of the track.
pub const ROW_MIN: f32 = 52.;
pub const ROW_MAX: f32 = 320.;
/// Width of the track header column beside the timeline.
pub const HEADER: f32 = 216.;
/// Height of the ruler above the timeline: the cycle, the positions and the ticks.
pub const RULER: f32 = 42.;
/// Height of the upper part of the ruler, which is for the cycle.
pub const CYCLE: f32 = 14.;
/// Width of one channel strip in the mixer.
pub const STRIP: f32 = 100.;
/// Height of the parts of a channel strip that are not its fader.
pub const STRIP_OVERHEAD: f32 = 150.;
/// Length of every gain fader.
pub const FADER_HEIGHT: f32 = 180.;
/// Height of the tab bar above the mixer and the editor.
pub const PANE_BAR: f32 = 36.;
/// Height of the lower pane, whatever it shows: at least, and to begin with.
pub const PANE_MIN: f32 = 220.;
pub const PANE_START: f32 = 430.;
/// What the arrangement keeps above the lower pane.
pub const ARRANGE_MIN: f32 = 130.;
/// Gap around the floating panels of the window.
pub const GAP: f32 = 8.;
/// Radius of a floating panel, the role of a surface that holds a pane.
pub const PANEL_RADIUS: f32 = 10.;
/// Radius of a control, such as a field or a slot.
pub const CONTROL_RADIUS: f32 = 6.;
/// Height of the compact controls of the tool bars.
pub const CONTROL_HEIGHT: f32 = 28.;

/// The color of a track, by its position.
pub fn track_color(index: usize) -> SystemColor {
    [
        SystemColor::Blue,
        SystemColor::Purple,
        SystemColor::Orange,
        SystemColor::Green,
        SystemColor::Pink,
        SystemColor::Yellow,
    ][index % 6]
}

/// The mark of a selected track or channel. The primary color is kept for the
/// transport and the main action, so a selection is a neutral tone.
pub fn selection() -> AdaptiveColor {
    SystemColor::Text.with_opacity(0.08)
}

/// The filled part of a level, from the palette in use.
pub fn level_fill(palette: &ColorPalette, enabled: bool) -> Color {
    palette
        .text_primary()
        .with_opacity(if enabled { 0.5 } else { 0.2 })
}

/// The colours along a meter, from the top down, at their levels in decibels.
/// They belong to the place, not to the level that is reached; an overload is
/// told by the mark above the meter alone.
pub const METER_SCALE: [(f32, SystemColor); 3] = [
    (0., SystemColor::Orange),
    (-6., SystemColor::Yellow),
    (-18., SystemColor::Green),
];

/// Text for a label beside a control.
pub fn label(text: impl Into<String>) -> Text {
    Text::new(text).font_size(12.)
}

/// Supporting text, such as a unit or a hint.
pub fn caption(text: impl Into<String>) -> Text {
    Text::new(text).font_size(11.).tone(TextTone::Secondary)
}

/// The title of a group of controls, in small capitals.
pub fn section_title(text: impl Into<String>) -> Text {
    Text::new(text.into().to_uppercase())
        .font_size(10.)
        .bold()
        .tone(TextTone::Secondary)
}

/// Digits that do not move while they change.
pub fn digits(text: impl Into<String>, size: f32) -> Text {
    Text::new(text).font_size(size).monospaced_digits()
}

/// A floating panel that holds a pane of the window.
pub fn panel<V: View + Clone + 'static>(content: V) -> impl View + Clone {
    Surface::section(content)
        .fill(SystemColor::BackgroundSecondary)
        .bordered(true)
        .border_color(SystemColor::Border)
        .corner_radius(PANEL_RADIUS)
        .clip_content(true)
}

/// A recessed area inside a panel, such as the display of the transport.
pub fn well<V: View + Clone + 'static>(content: V) -> impl View + Clone {
    Surface::section(content)
        .fill(SystemColor::Background)
        .bordered(true)
        .border_color(SystemColor::Border)
        .corner_radius(CONTROL_RADIUS)
}

/// The decibel text of a linear gain.
pub fn db(gain: f32) -> String {
    if gain <= 0.00001 {
        "−∞ dB".into()
    } else {
        format!("{:+.1} dB", 20. * gain.log10())
    }
}

/// The text of a pan position, C for the center.
pub fn pan(value: f32) -> String {
    if value.abs() < 0.0005 {
        "C".into()
    } else {
        let amount = value.abs() * 100.;
        let number = if (amount - amount.round()).abs() < 0.05 {
            format!("{amount:.0}")
        } else {
            format!("{amount:.1}")
        };
        format!("{} {number}", if value < 0. { "L" } else { "R" })
    }
}

/// Minutes, seconds and milliseconds.
pub fn time(seconds: f64) -> String {
    format!("{:02}:{:06.3}", (seconds / 60.) as u64, seconds % 60.)
}

/// The name of a control for assistive technology, from its help: the part
/// before the shortcut or the remark.
pub fn control_name(help: &str) -> &str {
    help.split(" · ").next().unwrap_or(help)
}

/// Shorten a text to `max` characters with an ellipsis.
pub fn elide(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.into()
    } else {
        format!(
            "{}…",
            text.chars().take(max.saturating_sub(1)).collect::<String>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_positions_read_as_before() {
        assert_eq!(db(0.), "−∞ dB");
        assert_eq!(db(1.), "+0.0 dB");
        assert_eq!(pan(0.), "C");
        assert_eq!(pan(-0.5), "L 50");
        assert_eq!(pan(0.255), "R 25.5");
        assert_eq!(time(61.5), "01:01.500");
        assert_eq!(elide("Resonara", 5), "Reso…");
        assert_eq!(control_name("Mixer · X"), "Mixer");
        assert_eq!(control_name("Stop playback"), "Stop playback");
    }

    #[test]
    fn meter_colors_run_down_from_full_scale_and_never_claim_an_overload() {
        assert_eq!(METER_SCALE[0].0, 0.);
        assert!(METER_SCALE.windows(2).all(|pair| pair[0].0 > pair[1].0));
        assert!(
            METER_SCALE
                .iter()
                .all(|(_, color)| *color != SystemColor::Error)
        );
    }
}
