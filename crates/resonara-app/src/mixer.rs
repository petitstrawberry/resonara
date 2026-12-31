//! The mixer: a strip for each track and aux, and the stereo output. The
//! inspector shows the same controls for the selected channel.
use super::*;
use crate::theme::{self, GAP, PANE_BAR, STRIP, STRIP_OVERHEAD};
use crate::widgets::{fader::GainFader, knob, lit};

const KNOB: f32 = 28.;
/// The key and the first size of the window with the mixer alone.
pub(super) const SCENE: &str = "mixer";
pub(super) const WINDOW: Size = Size::new(900., 620.);

/// A part of the application that shows controls of channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Inspector,
    Pane,
    Window,
}

/// The mixer in a window of its own.
#[derive(Clone)]
pub(super) struct MixerWindow(pub Daw);
impl View for MixerWindow {
    fn create_element(&self) -> Box<dyn scarlet_ui::Element> {
        Box::new(scarlet_ui::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                let app = view.0.clone();
                let size = app.mixer_size.clone();
                let content = AnyView::new(
                    vstack! {
                        row! { app.mixer_facts(), Spacer::new() }
                            .padding_insets(EdgeInsets::new(12., 0., 8., 0.))
                            .frame_height(PANE_BAR),
                        app.mixer_strips(size.get().height - PANE_BAR)
                    }
                    .spacing(0.)
                    .alignment(Alignment::TopLeading),
                );
                Box::new(
                    app.with_shortcuts(content)
                        .frame(f32::INFINITY, f32::INFINITY)
                        .on_geometry_change(
                            |geometry| geometry.size(),
                            move |now| {
                                if size.get() != now {
                                    size.set(now);
                                }
                            },
                        ),
                )
            },
        ))
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        let app = &self.0;
        vec![
            &app.revision,
            &app.mixer_size,
            &app.dialog,
            &app.routing_menu,
        ]
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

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

    /// The same application for controls in another place.
    pub(super) fn at(&self, place: Place) -> Self {
        Self {
            place,
            ..self.clone()
        }
    }

    /// The next menu opens beside the controls of this copy.
    pub(super) fn open_menu_here(&self) {
        if let Ok(mut place) = self.menu_place.lock() {
            *place = self.place;
        }
    }

    pub(super) fn open_mixer_window(&self) {
        scarlet_ui::open_window(SCENE);
    }

    /// The share of the arrangement in the height above the lower pane, which is
    /// the same for everything the pane shows.
    pub(super) fn pane_split(&self) -> f32 {
        let available = (self.workspace_height() - GAP).max(1.);
        let share = match self.panel_fraction.get() {
            share if share > 0. => share,
            _ => (available - theme::PANE_START) / available,
        };
        let last = (available - theme::PANE_MIN).max(0.);
        (available * share).clamp(theme::ARRANGE_MIN.min(last), last) / available
    }

    pub(super) fn pane_height(&self) -> f32 {
        (self.workspace_height() - GAP) * (1. - self.pane_split())
    }

    /// The number of insert and send slots of every strip, with one to add.
    fn strip_slots(&self) -> (usize, usize) {
        let m = self.model.borrow();
        let most = |count: fn(&resonara_core::ChannelRouting) -> usize| {
            m.project.channel_routings().map(count).max().unwrap_or(0) + 1
        };
        (
            most(|routing| routing.inserts.len()),
            most(|routing| routing.sends.len()),
        )
    }

    /// Mute, solo, pan and the fader of a channel, with its level readouts.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn channel_controls(
        &self,
        target: RoutingTarget,
        name: &str,
        c: &Channel,
        muted: bool,
        soloed: Option<bool>,
    ) -> AnyView {
        let mute = self.clone();
        let solo = self.clone();
        let gain = self.clone();
        let pan = self.clone();
        let mut switches: Vec<Box<dyn View>> = vec![Box::new(
            lit::lit_text("M", muted, SystemColor::Orange, move || match target {
                RoutingTarget::Track(i) => mute.mix(i, None, None, Some(false)),
                RoutingTarget::Bus(id) => mute.bus_mix(id, None, None, true),
                RoutingTarget::Master => {}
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
                vstack! {
                    knob::pan_knob(
                        format!("Pan of {name}"),
                        c.pan.clone(),
                        KNOB,
                        move |value| match target {
                            RoutingTarget::Track(i) => pan.mix(i, None, Some(value), None),
                            RoutingTarget::Bus(id) => pan.bus_mix(id, None, Some(value), false),
                            RoutingTarget::Master => {}
                        },
                        self.gesture_flag(c.dragging_pan.clone()),
                    )
                    .frame(KNOB, KNOB),
                    Text::from_state(c.pan_text.clone())
                        .font_size(10.)
                        .monospaced_digits()
                        .tone(TextTone::Secondary)
                }
                .spacing(1.),
                Text::from_state(c.gain_text.clone())
                    .font_size(11.)
                    .monospaced_digits()
                    .frame_height(14.),
                PeakReadout {
                    text: c.meter.clone(),
                    peak: c.peak.clone(),
                    master: false,
                }
                .frame_height(12.),
                GainFader::new(
                    format!("Gain of {name}"),
                    c.gain.clone(),
                    c.peak.clone(),
                    move |value| match target {
                        RoutingTarget::Track(i) => gain.mix(i, Some(value), None, None),
                        RoutingTarget::Bus(id) => gain.bus_mix(id, Some(value), None, false),
                        RoutingTarget::Master => {}
                    },
                    self.gesture_flag(c.dragging_gain.clone()),
                )
                .height(theme::FADER_HEIGHT),
                HStack::new(switches).spacing(6.)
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
                .padding_insets(EdgeInsets::new(3., 4., 3., 0.))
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
        AnyView::new(vstack! {
            Button::new(text)
                .font_size(11.)
                .header_style()
                .on_click(select)
                .help(full)
                .frame(STRIP - 8., 21.),
            Rectangle::new().fill(color).frame(STRIP - 12., 3.).clip_radius(1.5)
        })
    }

    fn track_strip(&self, index: usize, slots: (usize, usize), height: f32) -> AnyView {
        let m = self.model.borrow();
        let t = &m.project.tracks[index];
        let c = &m.channels[index];
        let target = RoutingTarget::Track(index);
        let select = self.clone();
        let selected = index == m.selected && m.selected_bus.is_none();
        Self::strip_card(
            vstack! {
                Spacer::new(),
                self.strip_rack(&m.project, target, &t.name, slots.0, slots.1),
                self.channel_controls(
                    target,
                    &t.name,
                    c,
                    self.is_on(t, resonara_core::AutomationTarget::Mute),
                    Some(self.is_on(t, resonara_core::AutomationTarget::Solo)),
                ),
                self.strip_title(
                    format!("{:02} {}", index + 1, theme::elide(&t.name, 9)),
                    t.name.clone(),
                    theme::track_color(index).into(),
                    move || select.choose(index, None),
                )
            }
            .spacing(6.),
            selected,
            height,
        )
    }

    fn aux_strip(&self, index: usize, slots: (usize, usize), height: f32) -> AnyView {
        let m = self.model.borrow();
        let bus = &m.project.buses[index];
        let c = &m.bus_channels[index];
        let id = bus.id;
        let target = RoutingTarget::Bus(id);
        let select = self.clone();
        let selected = m.selected_bus == Some(id);
        Self::strip_card(
            vstack! {
                Spacer::new(),
                self.strip_rack(&m.project, target, &bus.name, slots.0, slots.1),
                self.channel_controls(
                    target,
                    &bus.name,
                    c,
                    bus.mute,
                    None,
                ),
                self.strip_title(
                    theme::elide(&bus.name, 12),
                    bus.name.clone(),
                    SystemColor::Gray.into(),
                    move || select.choose_bus(id),
                )
            }
            .spacing(6.),
            selected,
            height,
        )
    }

    fn master_strip(&self, slots: (usize, usize), height: f32) -> AnyView {
        let master = self.clone();
        let m = self.model.borrow();
        let gain = m.project.master;
        Self::strip_card(
            vstack! {
                Spacer::new(),
                self.strip_rack(&m.project, RoutingTarget::Master, "Stereo Out", slots.0, slots.1),
                vstack! {
                    // In place of the pan knob, so that the inserts are in line.
                    vstack! {
                        Spacer::new().frame(KNOB, KNOB),
                        theme::digits(" ", 10.)
                    }
                    .spacing(1.),
                    theme::digits(theme::db(gain), 11.).frame_height(14.),
                    PeakReadout {
                        text: self.master_meter.clone(),
                        peak: self.master_peak.clone(),
                        master: true,
                    }
                    .frame_height(12.),
                    GainFader::new(
                        "Master gain",
                        self.master.clone(),
                        self.master_peak.clone(),
                        move |value| master.master_change(value),
                        self.gesture_flag(self.master_dragging.clone()),
                    )
                    .height(theme::FADER_HEIGHT),
                    theme::caption("Master").font_size(10.).frame_height(22.)
                }
                .spacing(4.)
                .alignment(Alignment::Center),
                vstack! {
                    Text::new("Stereo Out").font_size(11.).bold().frame_height(21.),
                    Rectangle::new().fill(SystemColor::Text).frame(STRIP - 12., 3.).clip_radius(1.5)
                }
            }
            .spacing(6.)
            .alignment(Alignment::Center),
            false,
            height,
        )
    }

    /// The height of a strip with all of its parts, in `room`.
    fn strip_height(slots: (usize, usize), room: f32) -> f32 {
        let rack = Self::strip_rack_height(slots.0, slots.1) + 12.;
        (STRIP_OVERHEAD + rack + theme::FADER_HEIGHT).max(room - 6.)
    }

    /// Strips in `room`. Their controls keep their size and their distance to the
    /// lower edge: less room hides the upper ones, which are scrolled to.
    fn strips_in(strips: Vec<Box<dyn View>>, height: f32, room: f32) -> AnyView {
        let width = strips.len() as f32 * (STRIP + 4.) + 8.;
        let whole = height + 6.;
        AnyView::new(
            ScrollView::new(
                HStack::new(strips)
                    .spacing(4.)
                    .alignment(Alignment::Top)
                    .padding_insets(EdgeInsets::new(6., 0., 6., 6.)),
            )
            .both_axes()
            .content_size(width, whole)
            .scroll_to_vertical_range(whole - room, whole)
            .frame_height(room),
        )
    }

    /// All channels in `room`.
    pub(super) fn mixer_strips(&self, room: f32) -> AnyView {
        let slots = self.strip_slots();
        let room = room - 2.;
        let height = Self::strip_height(slots, room);
        let (tracks, buses) = {
            let m = self.model.borrow();
            (m.project.tracks.len(), m.project.buses.len())
        };
        let mut strips: Vec<Box<dyn View>> = vec![];
        for index in 0..tracks {
            strips.push(Box::new(self.track_strip(index, slots, height)));
        }
        for index in 0..buses {
            strips.push(Box::new(self.aux_strip(index, slots, height)));
        }
        strips.push(Box::new(self.master_strip(slots, height)));
        Self::strips_in(strips, height, room)
    }

    /// What the inspector shows beside `target`, None for the stereo output, and
    /// the slots that both need.
    fn inspected(&self, target: RoutingTarget) -> (Option<RoutingTarget>, (usize, usize)) {
        let m = self.model.borrow();
        let next = target.get(&m.project).and_then(|routing| {
            let followed = self.followed_send.get().filter(|(from, to)| {
                *from == target && routing.sends.iter().any(|send| send.target == *to)
            });
            match (followed, routing.output) {
                (Some((_, id)), _) | (None, resonara_core::Destination::Bus(id)) => {
                    Some(RoutingTarget::Bus(id))
                }
                _ => None,
            }
        });
        let mut slots = (1, 1);
        for routing in [Some(target), next]
            .into_iter()
            .flatten()
            .filter_map(|target| target.get(&m.project))
        {
            slots.0 = slots.0.max(routing.inserts.len() + 1);
            slots.1 = slots.1.max(routing.sends.len() + 1);
        }
        if next.is_none() {
            slots.0 = slots.0.max(m.project.master_routing.inserts.len() + 1);
        }
        (next, slots)
    }
    /// The height at which the strips of the inspector show everything.
    pub(super) fn inspector_strips_height(&self, target: RoutingTarget) -> f32 {
        Self::strip_height(self.inspected(target).1, 0.) + 6.
    }
    pub(super) fn inspector_strips(&self, target: RoutingTarget, room: f32) -> AnyView {
        let (next, slots) = self.inspected(target);
        let height = Self::strip_height(slots, room);
        let strip = |target| {
            let index = match target {
                RoutingTarget::Track(index) => Some(index),
                RoutingTarget::Bus(id) => {
                    let m = self.model.borrow();
                    let place = m.project.buses.iter().position(|bus| bus.id == id);
                    drop(m);
                    return place.map(|index| self.aux_strip(index, slots, height));
                }
                RoutingTarget::Master => return Some(self.master_strip(slots, height)),
            };
            index.map(|index| self.track_strip(index, slots, height))
        };
        let mut strips: Vec<Box<dyn View>> = vec![];
        if let Some(first) = strip(target) {
            strips.push(Box::new(first));
        }
        strips.push(Box::new(
            next.and_then(strip)
                .unwrap_or_else(|| self.master_strip(slots, height)),
        ));
        Self::strips_in(strips, height, room)
    }

    pub(super) fn mixer(&self) -> AnyView {
        let app = self.at(Place::Pane);
        AnyView::new(
            vstack! {
                self.lower_panel_header(),
                app.mixer_strips(self.pane_height() - PANE_BAR)
            }
            .spacing(0.)
            .alignment(Alignment::TopLeading),
        )
    }

    /// How many channels there are, and a button for one more aux.
    fn mixer_facts(&self) -> AnyView {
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

    pub(super) fn lower_panel_header(&self) -> AnyView {
        let detail = match self.panel_mode() {
            lower_panel::PanelTab::Mixer => AnyView::new(
                row! {
                    self.mixer_facts(),
                    self.tool(Icon::ExternalLink, "Mixer in a window of its own · Cmd+2", |s| {
                        s.open_mixer_window()
                    })
                }
                .spacing(4.),
            ),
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
