//! The mixer: a strip for each track and aux, and the stereo output. The
//! inspector shows the same controls for the selected channel.
use super::*;
use crate::theme::{self, PANE_BAR, STRIP, STRIP_OVERHEAD};
use crate::widgets::{fader::GainFader, knob, lit};

const KNOB: f32 = 28.;
const MIN_FADER: f32 = 112.;

/// The peak of a meter as a number, with both sides in its tooltip.
#[derive(Clone)]
struct PeakReadout {
    text: State<String>,
    peak: State<meter::StereoMeter>,
    master: bool,
}

impl View for PeakReadout {
    fn create_element(&self) -> Box<dyn scarlet_ui::Element> {
        Box::new(scarlet_ui::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                Box::new(
                    Text::new(view.text.get())
                        .font_size(9.)
                        .monospaced_digits()
                        .tone(TextTone::Secondary)
                        .help(view.peak.get().detail(view.master)),
                )
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.text]
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Daw {
    /// What a gesture on a mixer control does at its beginning and end: the
    /// changes in between become one step of the history.
    pub(super) fn gesture_flag(&self, dragging: State<bool>) -> impl Fn(EditPhase) + 'static {
        let s = self.clone();
        move |phase| match phase {
            EditPhase::Started => dragging.set(true),
            _ => {
                dragging.set(false);
                s.finish_mix();
            }
        }
    }

    /// The height of the faders, from the room that the lower pane has.
    pub(super) fn mixer_fader_height(&self) -> f32 {
        let available = self.workspace_height() - theme::GAP;
        let max_first = (available - theme::MIXER_MIN_HEIGHT).max(0.);
        let min_first = (available - theme::MIXER_MAX_HEIGHT)
            .max(230.)
            .min(max_first);
        let first = (available * self.panel_fraction.get()).clamp(min_first, max_first);
        (available - first - PANE_BAR - STRIP_OVERHEAD).clamp(MIN_FADER, theme::FADER_MAX_HEIGHT)
    }

    /// Mute, solo, pan and the fader of a channel, with its level readouts.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn channel_controls(
        &self,
        target: RoutingTarget,
        name: &str,
        c: &Channel,
        gain_value: f32,
        pan_value: f32,
        muted: bool,
        soloed: Option<bool>,
        fader_height: f32,
    ) -> AnyView {
        let mute = self.clone();
        let solo = self.clone();
        let gain = self.clone();
        let pan = self.clone();
        let mut switches: Vec<Box<dyn View>> = vec![Box::new(
            lit::lit_text("M", muted, SystemColor::Orange, move || match target {
                RoutingTarget::Track(i) => mute.mix(i, None, None, Some(false)),
                RoutingTarget::Bus(id) => mute.bus_mix(id, None, None, true),
            })
            .frame(28., 22.)
            .help("Mute")
            .accessibility_label(format!("Mute {name}")),
        )];
        if let Some(soloed) = soloed {
            switches.push(Box::new(
                lit::lit_text("S", soloed, SystemColor::Yellow, move || {
                    if let RoutingTarget::Track(i) = target {
                        solo.mix(i, None, None, Some(true));
                    }
                })
                .frame(28., 22.)
                .help("Solo")
                .accessibility_label(format!("Solo {name}")),
            ));
        } else {
            switches.push(Box::new(
                theme::caption("Aux")
                    .font_size(10.)
                    .alignment(Alignment::Center)
                    .frame(28., 22.),
            ));
        }
        AnyView::new(
            vstack! {
                HStack::new(switches).spacing(6.),
                vstack! {
                    knob::pan_knob(
                        format!("Pan of {name}"),
                        c.pan.clone(),
                        KNOB,
                        move |value| match target {
                            RoutingTarget::Track(i) => pan.mix(i, None, Some(value), None),
                            RoutingTarget::Bus(id) => pan.bus_mix(id, None, Some(value), false),
                        },
                        self.gesture_flag(c.dragging_pan.clone()),
                    )
                    .frame(KNOB, KNOB),
                    theme::digits(theme::pan(pan_value), 10.).tone(TextTone::Secondary)
                }
                .spacing(1.),
                GainFader::new(
                    format!("Gain of {name}"),
                    c.gain.clone(),
                    c.peak.clone(),
                    move |value| match target {
                        RoutingTarget::Track(i) => gain.mix(i, Some(value), None, None),
                        RoutingTarget::Bus(id) => gain.bus_mix(id, Some(value), None, false),
                    },
                    self.gesture_flag(c.dragging_gain.clone()),
                )
                .height(fader_height),
                theme::digits(theme::db(gain_value), 11.),
                PeakReadout {
 text: c.meter.clone(),
 peak: c.peak.clone(),
 master: false,
 }
            }
            .spacing(4.)
            .alignment(Alignment::Center),
        )
    }

    fn strip_card(content: impl View + Clone + 'static, selected: bool, height: f32) -> AnyView {
        let fill: AdaptiveColor = if selected {
            theme::selection()
        } else {
            SystemColor::Text.with_opacity(0.03)
        };
        AnyView::new(
            content
                .padding_insets(EdgeInsets::new(3., 0., 3., 6.))
                .frame(STRIP, height)
                .background(fill)
                .clip_radius(theme::CONTROL_RADIUS),
        )
    }

    fn strip_title(
        &self,
        text: String,
        full: String,
        color: AdaptiveColor,
        select: impl Fn() + 'static,
    ) -> AnyView {
        AnyView::new(
            vstack! {
                Rectangle::new().fill(color).frame(STRIP - 12., 3.).clip_radius(1.5),
                Button::new(text)
                    .font_size(11.)
                    .header_style()
                    .on_click(select)
                    .help(full)
                    .frame(STRIP - 8., 24.)
            }
            .spacing(3.),
        )
    }

    fn track_strip(&self, index: usize, fader_height: f32, height: f32) -> AnyView {
        let m = self.model.borrow();
        let t = &m.project.tracks[index];
        let c = &m.channels[index];
        let select = self.clone();
        let selected = index == m.selected && m.selected_bus.is_none();
        Self::strip_card(
            vstack! {
                self.strip_title(
                    format!("{:02} {}", index + 1, theme::elide(&t.name, 9)),
                    t.name.clone(),
                    theme::track_color(index).into(),
                    move || {
                        select.choose(index, None);
                        select.inspector.set(true);
                    },
                ),
                self.channel_controls(
                    RoutingTarget::Track(index),
                    &t.name,
                    c,
                    t.gain,
                    t.pan,
                    t.mute,
                    Some(t.solo),
                    fader_height,
                )
            }
            .spacing(4.),
            selected,
            height,
        )
    }

    fn aux_strip(&self, index: usize, fader_height: f32, height: f32) -> AnyView {
        let m = self.model.borrow();
        let bus = &m.project.buses[index];
        let c = &m.bus_channels[index];
        let id = bus.id;
        let select = self.clone();
        let selected = m.selected_bus == Some(id);
        Self::strip_card(
            vstack! {
                self.strip_title(
                    theme::elide(&bus.name, 12),
                    bus.name.clone(),
                    SystemColor::Gray.into(),
                    move || select.choose_bus(id),
                ),
                self.channel_controls(
                    RoutingTarget::Bus(id),
                    &bus.name,
                    c,
                    bus.gain,
                    bus.pan,
                    bus.mute,
                    None,
                    fader_height,
                )
            }
            .spacing(4.),
            selected,
            height,
        )
    }

    fn master_strip(&self, fader_height: f32, height: f32) -> AnyView {
        let master = self.clone();
        let gain = self.model.borrow().project.master;
        Self::strip_card(
            vstack! {
                vstack! {
                    Rectangle::new().fill(SystemColor::Text).frame(STRIP - 12., 3.).clip_radius(1.5),
                    Text::new("Stereo Out").font_size(11.).bold().frame_height(24.)
                }
                .spacing(3.),
                theme::caption("Master").font_size(10.).frame_height(22.),
                theme::caption("Post gain · pre clip").font_size(9.).frame_height(41.),
                GainFader::new(
                    "Master gain",
                    self.master.clone(),
                    self.master_peak.clone(),
                    move |value| master.master_change(value),
                    self.gesture_flag(self.master_dragging.clone()),
                )
                .height(fader_height),
                theme::digits(theme::db(gain), 11.),
                PeakReadout {
 text: self.master_meter.clone(),
 peak: self.master_peak.clone(),
 master: true,
 }
            }
            .spacing(4.)
            .alignment(Alignment::Center),
            false,
            height,
        )
    }

    pub(super) fn mixer(&self) -> AnyView {
        let fader_height = self.mixer_fader_height();
        let height = STRIP_OVERHEAD + fader_height - 4.;
        let (tracks, buses) = {
            let m = self.model.borrow();
            (m.project.tracks.len(), m.project.buses.len())
        };
        let mut strips: Vec<Box<dyn View>> = vec![];
        for index in 0..tracks {
            strips.push(Box::new(self.track_strip(index, fader_height, height)));
        }
        for index in 0..buses {
            strips.push(Box::new(self.aux_strip(index, fader_height, height)));
        }
        strips.push(Box::new(self.master_strip(fader_height, height)));
        let width = strips.len() as f32 * (STRIP + 4.) + 8.;
        AnyView::new(
            vstack! {
                self.lower_panel_header(),
                ScrollView::new(
                    HStack::new(strips)
                        .spacing(4.)
                        .alignment(Alignment::Top)
                        .padding_insets(EdgeInsets::new(6., 4., 6., 0.)),
                )
                .horizontal()
                .content_size(width, height + 8.)
                .frame_height(height + 8.)
            }
            .spacing(0.)
            .alignment(Alignment::TopLeading),
        )
    }

    pub(super) fn lower_panel_header(&self) -> AnyView {
        let detail = match self.panel_mode() {
            lower_panel::PanelTab::Mixer => {
                let m = self.model.borrow();
                AnyView::new(
                    row! {
                        theme::caption(format!(
                            "{} audio · {} aux",
                            m.project.tracks.len(),
                            m.project.buses.len()
                        )),
                        self.tool_text("+ Aux", "Create an aux channel and its input bus", |s| {
                            s.add_bus()
                        })
                    }
                    .spacing(8.),
                )
            }
            lower_panel::PanelTab::Editor => AnyView::new(theme::caption("Audio region")),
        };
        let refresh = self.clone();
        AnyView::new(
            row! {
                Picker::new(self.panel_tab.clone())
                    .option(lower_panel::PanelTab::Mixer as usize, "Mixer")
                    .option(lower_panel::PanelTab::Editor as usize, "Editor")
                    .style(PickerStyle::Segmented)
                    .on_change(move |tab| {
                        if tab == lower_panel::PanelTab::Editor as usize {
                            refresh.refresh_region_editor();
                        }
                    }),
                Rectangle::new().fill(SystemColor::Divider).frame(1., 16.),
                detail,
                Spacer::new(),
                self.tool(Icon::X, "Close the lower pane", |s| s.panel_visible.set(false))
            }
            .spacing(8.)
            .padding_insets(EdgeInsets::new(8., 0., 6., 0.))
            .frame_height(PANE_BAR),
        )
    }
}
