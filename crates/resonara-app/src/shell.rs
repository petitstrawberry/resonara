//! The frame of the window: the header with the transport, the panels of the
//! work area and the status line.
use super::*;
use crate::theme::{self, GAP};
use crate::widgets::lit;

/// Height of the header with the transport.
pub(super) const HEADER_BAR: f32 = 52.;
/// Width of the name of the application and its document.
const TITLE: f32 = 116.;
/// Height of the display with the position, tempo and time signature.
const DISPLAY: f32 = 40.;
/// Width of each end of the header. Both ends are equally wide, which keeps
/// the transport in the middle of the window.
const HEADER_END: f32 = 292.;
const HEADER_END_NARROW: f32 = 232.;
/// Below this width the header leaves out the name of the document.
const NARROW: f32 = 1160.;

impl Daw {
    /// Height of the work area between the header and the status line.
    pub(super) fn workspace_height(&self) -> f32 {
        (self.size.get().height - HEADER_BAR - theme::STATUS - 4. * GAP).max(320.)
    }

    /// A flat button with an icon, as in a tool bar.
    pub(super) fn tool(
        &self,
        icon: Icon,
        help: &'static str,
        action: impl Fn(Self) + 'static,
    ) -> AnyView {
        let s = self.clone();
        AnyView::new(
            Button::icon_only(icon)
                .icon_size(IconSize::Small)
                .header_style()
                .enabled(!self.busy())
                .on_click(move || action(s.clone()))
                .help(help)
                .accessibility_label(theme::control_name(help)),
        )
    }

    /// A flat button with a short text, as in a tool bar.
    pub(super) fn tool_text(
        &self,
        text: &str,
        help: &'static str,
        action: impl Fn(Self) + 'static,
    ) -> AnyView {
        let s = self.clone();
        AnyView::new(
            Button::new(text)
                .font_size(12.)
                .header_style()
                .enabled(!self.busy())
                .on_click(move || action(s.clone()))
                .help(help)
                .accessibility_label(theme::control_name(help)),
        )
    }

    /// A tool bar switch that is lit while `on`.
    pub(super) fn switch(
        &self,
        icon: Icon,
        help: &'static str,
        on: bool,
        action: impl Fn(Self) + 'static,
    ) -> AnyView {
        let s = self.clone();
        AnyView::new(
            lit::lit_icon(icon, on, move || action(s.clone()))
                .help(help)
                .accessibility_label(theme::control_name(help)),
        )
    }

    fn document_name(&self) -> String {
        self.model
            .borrow()
            .current_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled session".into())
    }

    fn title_block(&self) -> AnyView {
        let dirty = self.dirty();
        // The window buttons of macOS are in front of the name.
        let buttons = if cfg!(target_os = "macos") { 72. } else { 0. };
        // A narrow window needs the room for the transport.
        if self.size.get().width < NARROW {
            return AnyView::new(Spacer::new().frame(buttons, HEADER_BAR));
        }
        AnyView::new(
            vstack! {
                Text::new("Resonara").font_size(14.).bold(),
                theme::caption(format!(
                    "{}{}",
                    theme::elide(&self.document_name(), if dirty { 12 } else { 20 }),
                    if dirty { " — Edited" } else { "" }
                ))
            }
            .spacing(1.)
            .alignment(Alignment::Leading)
            .frame(TITLE, HEADER_BAR)
            .padding_insets(EdgeInsets::new(buttons, 0., 0., 0.)),
        )
    }

    fn transport_buttons(&self) -> AnyView {
        let playing = self.model.borrow().audio.is_some();
        AnyView::new(
            row! {
                self.tool(Icon::ChevronLeft, "Return to start · Home", |s| s.seek(0.)),
                self.switch(
                    if playing { Icon::PlayerPause } else { Icon::PlayerPlay },
                    "Play / stop · Space",
                    playing,
                    |s| s.play(),
                ),
                self.tool_text("■", "Stop playback", |s| s.stop_audio(true)),
                self.switch(
                    Icon::Music,
                    "Metronome · C · accented bar starts",
                    self.metronome.get(),
                    |s| s.toggle_metronome(),
                )
            }
            .spacing(4.),
        )
    }

    /// A value of the display under its name. Every cell has the same two rows,
    /// so the names and the values line up across the display.
    fn readout(
        name: impl View + Clone + 'static,
        value: impl View + Clone + 'static,
        width: f32,
    ) -> AnyView {
        AnyView::new(
            vstack! {
                name.alignment(Alignment::Leading).frame(width, 13.),
                value.alignment(Alignment::Leading).frame(width, 22.)
            }
            .spacing(0.)
            .frame(width, DISPLAY),
        )
    }

    fn display_field(state: State<String>, submit: impl Fn() + 'static) -> TextField {
        TextField::new(state)
            .font_size(15.)
            .padding(0.)
            .background_color(Color::CLEAR)
            .border_color(Color::CLEAR)
            .on_submit(submit)
            .blur_on_submit(true)
    }

    /// The button that chooses how the position is shown.
    fn format_button(&self) -> AnyView {
        let open = self.format_menu.clone();
        let menu = self.clone();
        AnyView::new(
            Button::icon_only(Icon::ChevronDown)
                .icon_size(IconSize::Small)
                .header_style()
                .on_click(move || open.set(true))
                .popover(self.format_menu.clone(), move || {
                    let item = |format: timeline::Format, title: &str| {
                        let s = menu.clone();
                        MenuItemContent::new(title)
                            .checked(s.time_format.get() == format)
                            .callback(move || {
                                s.format_menu.set(false);
                                s.time_format.set(format);
                                s.refresh(true);
                            })
                    };
                    Menu::new(vec![
                        item(timeline::Format::Bars, "Bars and beats"),
                        item(timeline::Format::Seconds, "Minutes and seconds"),
                        item(timeline::Format::Samples, "Samples"),
                    ])
                    .width(190.)
                })
                .help("Show the position as bars and beats, time or samples")
                .accessibility_label("Position format")
                .frame(24., 24.),
        )
    }

    fn display(&self) -> AnyView {
        let tempo = self.clone();
        let signature = self.clone();
        let name = |text: &str| theme::section_title(text).font_size(9.);
        let line = || Rectangle::new().fill(SystemColor::Divider).frame(1., 24.);
        AnyView::new(theme::well(
            row! {
                Self::readout(
                    name(self.time_format.get().caption()),
                    Text::from_state(self.clock.clone())
                        .font_size(18.)
                        .monospaced_digits()
                        .color(SystemColor::Primary),
                    126.,
                ),
                self.format_button(),
                line(),
                Self::readout(
                    name("Tempo"),
                    Self::display_field(self.tempo_input.clone(), move || tempo.submit_tempo())
                        .frame(52., 22.)
                        .accessibility_label("Tempo")
                        .help("Beats per minute, from 20 to 400"),
                    52.,
                ),
                line(),
                Self::readout(
                    name("Signature"),
                    Self::display_field(self.signature_input.clone(), move || {
                        signature.submit_signature()
                    })
                    .frame(56., 22.)
                    .accessibility_label("Time signature")
                    .help("Time signature, such as 4/4 or 6/8"),
                    56.,
                )
            }
            .spacing(10.)
            .padding_insets(EdgeInsets::new(12., 0., 12., 0.))
            .frame_height(DISPLAY),
        ))
    }

    fn divider() -> Rectangle {
        Rectangle::new().fill(SystemColor::Divider)
    }

    /// The menu of the header with what is done to the whole project. The menu
    /// bar has the same items where the system shows one.
    fn file_tools(&self) -> AnyView {
        let open = self.file_menu.clone();
        let menu = self.clone();
        AnyView::new(
            Button::icon_only(Icon::Dots)
                .icon_size(IconSize::Small)
                .header_style()
                .enabled(!self.busy())
                .on_click(move || open.set(true))
                .popover(self.file_menu.clone(), move || {
                    let item = |command: commands::Command, title: &str, shortcut: &str| {
                        let s = menu.clone();
                        MenuItemContent::new(title)
                            .shortcut(shortcut)
                            .callback(move || {
                                s.file_menu.set(false);
                                s.run_command(command);
                            })
                    };
                    Menu::new(vec![
                        item(commands::Command::Open, "Open project…", "⌘O"),
                        item(commands::Command::SaveAs, "Save as…", "⇧⌘S"),
                        item(commands::Command::Export, "Export mixdown…", "⌘E"),
                        MenuItemContent::separator(),
                        item(commands::Command::Help, "Keyboard and editing", ""),
                    ])
                    .width(230.)
                })
                .help("Open, export and help")
                .accessibility_label("Project menu"),
        )
    }

    pub(super) fn header(&self) -> AnyView {
        let drag = self.move_window.clone();
        let mixer = self.panel_visible.get() && self.panel_mode() == lower_panel::PanelTab::Mixer;
        let editor = self.panel_visible.get() && self.panel_mode() == lower_panel::PanelTab::Editor;
        let end = if self.size.get().width < NARROW {
            HEADER_END_NARROW
        } else {
            HEADER_END
        };
        let leading = row! {
            self.title_block(),
            Self::divider().frame(1., 24.),
            self.tool(Icon::ArrowBackUp, "Undo · Ctrl/Cmd+Z", |s| s.undo(false)),
            self.tool(Icon::ArrowForwardUp, "Redo · Ctrl/Cmd+Shift+Z", |s| s.undo(true)),
            Spacer::new()
        }
        .spacing(4.)
        .frame(end, HEADER_BAR);
        let trailing = row! {
            Spacer::new(),
            self.tool(Icon::FileMusic, "Import mono or stereo audio · Ctrl/Cmd+I", |s| {
                s.open_dialog(FileAction::Import)
            }),
            self.tool(Icon::DeviceFloppy, "Save the project · Ctrl/Cmd+S", |s| s.save()),
            self.file_tools(),
            Self::divider().frame(1., 24.),
            self.switch(Icon::List, "Inspector · I", self.inspector.get(), |s| {
                s.inspector.set(!s.inspector.get())
            }),
            self.switch(Icon::Adjustments, "Mixer · X", mixer, |s| {
                s.toggle_panel(lower_panel::PanelTab::Mixer)
            }),
            self.switch(Icon::Edit, "Region editor · E", editor, |s| {
                s.toggle_panel(lower_panel::PanelTab::Editor)
            })
        }
        .spacing(4.)
        .frame(end, HEADER_BAR);
        AnyView::new(theme::panel(
            row! {
                leading,
                Spacer::new(),
                self.transport_buttons(),
                self.display(),
                Spacer::new(),
                trailing
            }
            .spacing(12.)
            .padding_insets(EdgeInsets::new(12., 0., 12., 0.))
            .frame_height(HEADER_BAR)
            // The header stands in for the title bar: a press beside its
            // controls moves the window.
            .on_event(move |event| {
                let pressed = matches!(
                    event,
                    Event::Mouse(MouseEvent::ButtonPressed {
                        button: MouseButton::Left,
                        ..
                    })
                );
                if pressed {
                    drag.set(true);
                }
                pressed
            }),
        ))
    }

    pub(super) fn status_line(&self) -> AnyView {
        let m = self.model.borrow();
        let format = self.time_format.get();
        let duration = m.project.duration() as f64 / m.project.sample_rate as f64;
        let length = format.duration(
            duration,
            m.project.tempo,
            m.project.sample_rate,
            m.project.time_signature,
        );
        let busy = m.io.is_some() || m.picker.is_some();
        let rate = m.project.sample_rate;
        drop(m);
        let working: AnyView = if busy {
            AnyView::new(row! { Spinner::new().size(12.), theme::caption("Working…") }.spacing(6.))
        } else {
            AnyView::new(Spacer::new().frame(0., 0.))
        };
        AnyView::new(
            row! {
                Text::from_state(self.status.clone())
                    .font_size(11.)
                    .tone(TextTone::Secondary),
                Spacer::new(),
                working,
                theme::caption(format!("Length {length}")),
                theme::caption(format!("{rate} Hz · Stereo"))
            }
            .spacing(14.)
            .padding_insets(EdgeInsets::new(6., 0., 6., 0.))
            .frame_height(theme::STATUS),
        )
    }

    /// The inspector beside the arrangement and the shared lower pane.
    pub(super) fn work_area(&self) -> AnyView {
        let size = self.size.get();
        let width = (size.width - 2. * GAP).max(1.);
        let height = self.workspace_height();
        let mixer = self.panel_mode() == lower_panel::PanelTab::Mixer;
        let right = if self.panel_visible.get() {
            AnyView::new(
                SplitView::new(
                    AnyView::new(theme::panel(self.arrangement())),
                    AnyView::new(theme::panel(self.lower_panel())),
                )
                .axis(SplitAxis::Vertical)
                .fraction(self.panel_fraction.get())
                .min_first(if mixer {
                    (height - GAP - theme::MIXER_MAX_HEIGHT).max(230.)
                } else {
                    160.
                })
                .min_second(if mixer { theme::MIXER_MIN_HEIGHT } else { 260. })
                .divider_thickness(GAP)
                .divider_colors(Color::CLEAR, SystemColor::Divider)
                .frame_height(height),
            )
        } else {
            AnyView::new(theme::panel(self.arrangement()).frame_height(height))
        };
        if self.inspector.get() {
            AnyView::new(
                SplitView::new(AnyView::new(theme::panel(self.inspector_panel())), right)
                    .axis(SplitAxis::Horizontal)
                    .fraction(self.inspector_fraction.get())
                    .min_first(224.)
                    .min_second(560.)
                    .divider_thickness(GAP)
                    .divider_colors(Color::CLEAR, SystemColor::Divider)
                    .frame(width, height),
            )
        } else {
            AnyView::new(right.frame(width, height))
        }
    }

    pub(super) fn workspace(&self) -> AnyView {
        let size = self.size.get();
        AnyView::new(
            vstack! { self.header(), self.work_area(), self.status_line() }
                .spacing(GAP)
                .padding(GAP)
                .frame(size.width, size.height)
                .background(SystemColor::Background),
        )
    }
}
