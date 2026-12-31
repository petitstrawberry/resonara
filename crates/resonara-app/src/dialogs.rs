//! Sheets and alerts over the window: files, help, unsaved changes, the
//! values of inserts and sends, and the parameters of plugins. Also the
//! keyboard shortcuts of the window.
use super::*;
use crate::theme;
use crate::widgets::knob::{self, ParameterRange};
use resonara_core::{InsertKind, plugins};
use scarlet_ui::event::KeyModifiers;

const SHEET: f32 = 520.;

/// A sheet with a title, a line that explains it, its content and buttons.
pub(super) fn sheet(
    title: &str,
    detail: &str,
    content: Vec<Box<dyn View>>,
    buttons: Vec<Box<dyn View>>,
    width: f32,
) -> impl View + Clone {
    let mut rows: Vec<Box<dyn View>> = vec![
        Box::new(Text::new(title).font_size(17.).bold()),
        Box::new(
            row! { theme::caption(detail).line_limit(None), Spacer::new() }
                .frame_width(width - 48.),
        ),
    ];
    rows.extend(content);
    rows.push(Box::new(
        row! { Spacer::new(), HStack::new(buttons).spacing(8.) }.frame_width(width - 48.),
    ));
    VStack::new(rows)
        .spacing(12.)
        .alignment(Alignment::Leading)
        .padding(24.)
        .frame_width(width)
}

fn error_text(error: State<String>, width: f32) -> impl View + Clone {
    Text::from_state(error)
        .font_size(11.)
        .color(SystemColor::Error)
        .frame_width(width)
}

impl Daw {
    fn close_dialog(&self) {
        self.dialog.set(Dialog::None);
        self.close_after_save.set(false);
        self.open_after_save.set(false);
    }

    fn dialog_matches(&self, test: fn(&Dialog) -> bool) -> Binding<bool> {
        let close = self.clone();
        let binding = self.dialog.bind_map(
            move |d| test(d),
            move |d, open| {
                if !open && test(d) {
                    *d = Dialog::None;
                }
            },
        );
        let _ = close;
        binding
    }

    pub(super) fn dialog_button(
        &self,
        text: &str,
        action: impl Fn(Self) + 'static,
        default: bool,
    ) -> Box<dyn View> {
        let s = self.clone();
        let button = Button::new(text).on_click(move || action(s.clone()));
        if default {
            Box::new(button.keyboard_shortcut(Shortcut::DEFAULT_ACTION))
        } else {
            Box::new(button)
        }
    }

    fn file_sheet(&self) -> AnyView {
        let Dialog::File(action) = self.dialog.get() else {
            return AnyView::new(Spacer::new().frame(1., 1.));
        };
        let (title, submit, detail) = match action {
            FileAction::Import => (
                "Import audio",
                "Import",
                "WAV, MP3, FLAC, AIFF, OGG, M4A, AAC or CAF · mono or stereo",
            ),
            FileAction::Open => ("Open project", "Open", "Resonara project files (.resonara)"),
            FileAction::Save => (
                "Save project",
                "Save",
                "The file holds the project and its audio, so it can be moved on its own",
            ),
            FileAction::Export => (
                "Export mixdown",
                "Export",
                "A stereo WAV at the project rate, with mute, solo and master",
            ),
        };
        let width = 640.;
        let folder = self.clone();
        let path_row = row! {
            self.tool(Icon::ArrowUp, "Open the parent folder", |s| {
                let path = PathBuf::from(s.path.get());
                if let Some(parent) = path.parent() {
                    s.path.set(parent.to_string_lossy().into());
                    s.read_directory();
                }
            }),
            TextField::new(self.path.clone())
                .font_size(12.)
                .on_submit(move || folder.read_directory())
                .frame_width(width - 48. - 76.)
                .accessibility_label("Folder"),
            self.tool(Icon::Refresh, "Read the folder again", |s| s.read_directory())
        }
        .spacing(6.);
        let s = self.clone();
        let list = ListView::new(
            self.files.clone(),
            self.file_selected.clone(),
            28.,
            move |index, entry, selected| {
                let s = s.clone();
                let fill: AdaptiveColor = if selected == Some(index) {
                    SystemColor::Primary.with_opacity(0.14)
                } else {
                    Color::CLEAR.into()
                };
                row! {
                    IconView::new(if entry.directory { Icon::Folder } else { Icon::File })
                        .size(IconSize::Small)
                        .color(SystemColor::TextSecondary),
                    Text::new(entry.name.clone()).font_size(12.),
                    Spacer::new()
                }
                .spacing(8.)
                .padding_insets(EdgeInsets::new(8., 0., 8., 0.))
                .frame_height(28.)
                .background(fill)
                .clip_radius(4.)
                .on_click(move || {
                    if entry.directory {
                        s.path.set(entry.path.to_string_lossy().into());
                        s.filename.set(String::new());
                        s.read_directory();
                    } else {
                        s.file_selected.set(Some(index));
                        s.filename.set(entry.name.clone());
                    }
                })
            },
        )
        .frame(width - 48., 260.);
        let submitter = self.clone();
        let filename = row! {
            theme::label("Name"),
            TextField::new(self.filename.clone())
                .placeholder("Name or absolute path")
                .font_size(12.)
                .on_submit(move || submitter.submit_file(false))
                .autofocus(true)
                .frame_width(width - 48. - 52.)
                .accessibility_label("File name")
        }
        .spacing(10.);
        let replace = self
            .dialog_error
            .get()
            .starts_with("This file already exists");
        AnyView::new(sheet(
            title,
            detail,
            vec![
                Box::new(path_row),
                Box::new(theme::well(list)),
                Box::new(filename),
                Box::new(error_text(self.dialog_error.clone(), width - 48.)),
            ],
            vec![
                self.dialog_button("Cancel", |s| s.close_dialog(), false),
                self.dialog_button(
                    if replace { "Replace" } else { submit },
                    move |s| s.submit_file(replace),
                    true,
                ),
            ],
            width,
        ))
    }

    pub(super) fn export_format(&self) -> ExportFormat {
        ExportFormat {
            depth: self.export_depth.get(),
            dither: self.export_dither.get(),
        }
    }

    /// Choose the samples of the file, then its place.
    pub(super) fn dialog_for_export(&self) {
        if !self.busy() {
            self.dialog.set(Dialog::ExportFormat);
        }
    }

    fn export_format_sheet(&self) -> AnyView {
        let refresh = self.clone();
        let mut depth = Picker::new(self.export_depth.clone()).style(PickerStyle::Segmented);
        for option in [SampleDepth::Int16, SampleDepth::Int24, SampleDepth::Float32] {
            depth = depth.option(option, depth_name(option));
        }
        let float = self.export_depth.get() == SampleDepth::Float32;
        fn row(name: &str, control: impl View + Clone + 'static) -> Box<dyn View> {
            Box::new(row! { theme::label(name), Spacer::new(), control }.frame_width(SHEET - 48.))
        }
        let mut content = vec![row("Samples", depth.on_change(move |_| refresh.changed()))];
        if !float {
            content.push(row(
                "Dither",
                Toggle::new(self.export_dither.clone())
                    .help("Add noise of one step, so quiet sounds fade instead of breaking up")
                    .accessibility_label("Dither"),
            ));
        }
        AnyView::new(sheet(
            "Export mixdown",
            if float {
                "Keeps every level, also above 0 dBFS. For more work on the mix"
            } else {
                "Levels above 0 dBFS are clipped. Dither once, in the last export"
            },
            content,
            vec![
                self.dialog_button("Cancel", |s| s.close_dialog(), false),
                self.dialog_button("Choose file…", |s| s.open_dialog(FileAction::Export), true),
            ],
            SHEET,
        ))
    }

    fn help_sheet(&self) -> AnyView {
        let rows: Vec<(&str, &str)> = vec![
            ("Space", "Play or stop"),
            ("Return", "Return to the start"),
            (", · .", "One bar back · on"),
            ("C · ⌘U", "Cycle · set it to the regions"),
            (
                "A",
                "Automation: click adds a point, a double click deletes it",
            ),
            ("K", "Metronome"),
            ("T", "Tools: T pointer · I scissors · E eraser"),
            ("⌘ Click", "Use the other tool while ⌘ is held"),
            ("⇧ Click", "Add a region to the selection"),
            ("⌥ Drag", "Copy regions"),
            ("⌘T", "Split at the playhead"),
            ("⌘R", "Repeat the regions"),
            ("⌘X · ⌘C · ⌘V", "Cut · copy · paste at the playhead"),
            ("Delete", "Delete the regions"),
            ("Z", "Zoom to the regions, or to everything"),
            ("⌘ Arrows", "Zoom · height of the tracks"),
            ("Pinch · ⌥ Pinch", "The same with the trackpad"),
            ("I · X · E", "Inspector · mixer · region editor"),
            ("⌘2", "Mixer in a window"),
            ("↑ ↓", "Select a track"),
            ("M · S", "Mute · solo the selected channel"),
            ("⌘Z · ⇧⌘Z", "Undo · redo"),
            ("⌘D", "Duplicate the track"),
            ("⌘I · ⌘B", "Import audio · export a mixdown"),
            ("⌘O · ⌘S", "Open · save"),
        ];
        let keys: Vec<Box<dyn View>> = rows
            .into_iter()
            .map(|(key, what)| {
                Box::new(
                    row! {
                        row! { theme::digits(key, 12.).bold(), Spacer::new() }.frame_width(110.),
                        theme::label(what)
                    }
                    .spacing(8.),
                ) as Box<dyn View>
            })
            .collect();
        AnyView::new(sheet(
            "Keyboard and editing",
            "Drag a region to move it and either edge to trim it. Snap follows the display: notes and bars, 100 ms or one sample. Track edits and mixer changes can be undone, and the original audio stays intact.",
            vec![
                Box::new(VStack::new(keys).spacing(6.).alignment(Alignment::Leading)),
                Box::new(theme::caption(
                    "Built-in inserts, CLAP effects and, on macOS, Audio Units are supported. Recording and MIDI are not.",
                )),
            ],
            vec![self.dialog_button("Done", |s| s.close_dialog(), true)],
            SHEET,
        ))
    }

    fn native_sheet(&self) -> AnyView {
        AnyView::new(sheet(
            "Choose a file",
            "The file dialog of the system is open.",
            vec![],
            vec![self.dialog_button("Cancel", |s| s.cancel_picker(), false)],
            360.,
        ))
    }

    fn working_sheet(&self) -> AnyView {
        AnyView::new(
            vstack! {
                Spinner::new().size(28.),
                Text::new("Working on your audio…").font_size(15.).bold(),
                Text::from_state(self.status.clone()).font_size(12.).tone(TextTone::Secondary)
            }
            .spacing(12.)
            .padding(28.)
            .frame_width(360.),
        )
    }

    fn confirm_alert(&self) -> Alert {
        let close = self.dialog.get() == Dialog::ConfirmClose;
        let discard = self.clone();
        let save = self.clone();
        Alert::new("Save your changes?")
            .message("This session has unsaved edits.")
            .button(AlertButton::cancel("Cancel"))
            .button(AlertButton::destructive("Don't save", move || {
                if close {
                    scarlet_ui::dismiss_window("resonara");
                } else {
                    discard.open_dialog(FileAction::Open);
                }
            }))
            .button(
                AlertButton::new("Save…", move || {
                    save.close_after_save.set(close);
                    save.open_after_save.set(!close);
                    save.save();
                })
                .default_action(),
            )
    }

    fn value_sheet(&self, title: &str, detail: &str, submit: impl Fn(Self) + 'static) -> AnyView {
        let submit = Rc::new(submit);
        let enter = self.clone();
        let on_enter = submit.clone();
        AnyView::new(sheet(
            title,
            detail,
            vec![
                Box::new(
                    TextField::new(self.routing_value.clone())
                        .font_size(13.)
                        .on_submit(move || on_enter(enter.clone()))
                        .autofocus(true)
                        .frame_width(220.)
                        .accessibility_label(title),
                ),
                Box::new(error_text(self.dialog_error.clone(), 320.)),
            ],
            vec![
                self.dialog_button("Cancel", |s| s.dialog.set(Dialog::None), false),
                self.dialog_button("Apply", move |s| submit(s), true),
            ],
            380.,
        ))
    }

    fn insert_value_sheet(&self) -> AnyView {
        let Dialog::InsertValue(target, slot) = self.dialog.get() else {
            return AnyView::new(Spacer::new().frame(1., 1.));
        };
        let kind = target
            .get(&self.model.borrow().project)
            .and_then(|r| r.inserts.get(slot))
            .map(|i| i.kind.clone());
        let (title, detail) = match kind {
            Some(InsertKind::Gain { .. }) => ("Gain · dB", "From −120 (silence) to +12 dB"),
            Some(InsertKind::OnePole { .. }) => (
                "Low-pass · coefficient",
                "From 0 to 0.9999. Higher values smooth more.",
            ),
            Some(InsertKind::Delay { .. }) => (
                "Delay · samples",
                "From 1 to 1,000,000 samples at the device rate. Feed-forward, fully wet.",
            ),
            Some(InsertKind::Clap { .. }) => ("CLAP", "Use the parameters of the plugin"),
            None => ("Insert unavailable", "The insert no longer exists."),
        };
        self.value_sheet(title, detail, move |s| s.submit_insert_value(target, slot))
    }

    fn send_level_sheet(&self) -> AnyView {
        let Dialog::SendLevel(target, slot) = self.dialog.get() else {
            return AnyView::new(Spacer::new().frame(1., 1.));
        };
        self.value_sheet(
            "Send level · dB",
            "From −120 (silence) to +6.02 dB",
            move |s| s.submit_send_level(target, slot),
        )
    }

    pub(super) fn clap_picker_sheet(&self) -> AnyView {
        let Dialog::ClapPicker(target) = self.dialog.get() else {
            return AnyView::new(Spacer::new().frame(1., 1.));
        };
        let width = 500.;
        let query = self.plugin_query.get().trim().to_lowercase();
        let catalog = self.plugin_catalog.borrow();
        let installed = catalog.effects.len();
        let effects: Vec<Box<dyn View>> = catalog
            .effects
            .iter()
            .enumerate()
            .filter(|(_, choice)| {
                query.is_empty()
                    || choice.name.to_lowercase().contains(&query)
                    || choice.vendor.to_lowercase().contains(&query)
            })
            .map(|(index, choice)| {
                let s = self.clone();
                Box::new(
                    row! {
                        vstack! {
                            Text::new(choice.name.clone()).font_size(13.),
                            theme::caption(format!("{} · {}", choice.vendor, choice.format()))
                                .font_size(10.)
                        }
                        .spacing(2.)
                        .alignment(Alignment::Leading),
                        Spacer::new()
                    }
                    .padding_insets(EdgeInsets::new(10., 6., 10., 6.))
                    .frame_width(width - 60.)
                    .on_click(move || s.select_clap(target, index)),
                ) as Box<dyn View>
            })
            .collect();
        let count = effects.len();
        let warnings = catalog.warnings.join("\n");
        drop(catalog);
        let list: AnyView = if count == 0 {
            AnyView::new(
                theme::caption(if installed == 0 {
                    "No effects found. Install CLAP plug-ins or, on macOS, Audio Units."
                } else {
                    "No effect has this name or vendor."
                })
                .padding(12.)
                .frame(width - 48., 240.),
            )
        } else {
            AnyView::new(
                ScrollView::new(
                    VStack::new(effects)
                        .spacing(2.)
                        .alignment(Alignment::Leading),
                )
                .frame(width - 48., 240.),
            )
        };
        let mut content: Vec<Box<dyn View>> = vec![
            Box::new(
                SearchField::new(self.plugin_query.clone())
                    .placeholder("Name or vendor")
                    .autofocus(true)
                    .frame_width(width - 48.),
            ),
            Box::new(theme::well(list)),
        ];
        if !warnings.is_empty() {
            content.push(Box::new(
                ScrollView::new(
                    Text::new(warnings)
                        .font_size(11.)
                        .color(SystemColor::Warning)
                        .frame_width(width - 48.),
                )
                .frame(width - 48., 60.),
            ));
        }
        content.push(Box::new(error_text(self.dialog_error.clone(), width - 48.)));
        AnyView::new(sheet(
            "Installed effects",
            "Stereo audio effects for this system. Choose one to add it to the channel.",
            content,
            vec![
                self.dialog_button("Scan again", move |s| s.open_clap_picker(target), false),
                self.dialog_button("Cancel", |s| s.dialog.set(Dialog::None), false),
            ],
            width,
        ))
    }

    pub(super) fn clap_editor_sheet(&self) -> AnyView {
        let Dialog::ClapEditor(target, slot) = self.dialog.get() else {
            return AnyView::new(Spacer::new().frame(1., 1.));
        };
        let plugin = target
            .get(&self.model.borrow().project)
            .and_then(|r| r.inserts.get(slot))
            .and_then(|i| match &i.kind {
                InsertKind::Clap { plugin } => Some(plugin.clone()),
                _ => None,
            });
        let Some(plugin) = plugin else {
            return AnyView::new(sheet(
                "Plugin unavailable",
                "The insert no longer exists.",
                vec![],
                vec![self.dialog_button("Close", |s| s.dialog.set(Dialog::None), true)],
                360.,
            ));
        };
        let width = 500.;
        let mut rows: Vec<Box<dyn View>> = vec![];
        for parameter in plugin.parameters.iter().filter(|p| !p.hidden) {
            if parameter.read_only {
                rows.push(Box::new(
                    row! {
                        theme::label(parameter.name.clone()).frame_width(140.),
                        theme::caption(format!("{} (read only)", parameter.value))
                    }
                    .spacing(8.),
                ));
                continue;
            }
            let Some((_, value)) = self
                .plugin_fields
                .borrow()
                .iter()
                .find(|(id, _)| *id == parameter.id)
                .cloned()
            else {
                continue;
            };
            let range = self
                .plugin_knobs
                .borrow()
                .iter()
                .find(|(id, _)| *id == parameter.id)
                .map(|(_, range)| range.clone());
            let dial: AnyView = match range {
                Some(range) => AnyView::new(
                    knob::parameter_knob(parameter.name.clone(), value.clone(), range, 36.)
                        .frame(36., 36.),
                ),
                None => AnyView::new(Spacer::new().frame(36., 36.)),
            };
            let submit = self.clone();
            rows.push(Box::new(
                row! {
                    theme::label(parameter.name.clone()).frame_width(130.),
                    dial,
                    TextField::new(value)
                        .font_size(12.)
                        .on_submit(move || submit.submit_clap_parameters(target, slot))
                        .frame_width(110.)
                        .accessibility_label(format!("Value of {}", parameter.name)),
                    theme::caption(format!("{} … {}", parameter.min, parameter.max)).font_size(10.)
                }
                .spacing(10.)
                .alignment(Alignment::Center),
            ));
        }
        let count = rows.len();
        let mut content: Vec<Box<dyn View>> = vec![];
        if !plugins::is_available(&plugin) {
            content.push(Box::new(
                Text::new(
                    "The plugin is missing. Its saved state is kept, and playback bypasses it.",
                )
                .font_size(11.)
                .color(SystemColor::Warning)
                .frame_width(width - 48.),
            ));
        }
        content.push(Box::new(
            ScrollView::new(VStack::new(rows).spacing(10.).alignment(Alignment::Leading))
                .frame(width - 48., (count as f32 * 46.).clamp(40., 320.)),
        ));
        content.push(Box::new(error_text(self.dialog_error.clone(), width - 48.)));
        AnyView::new(sheet(
            &plugin.name,
            if plugin.is_audio_unit() {
                "Audio Unit · parameters"
            } else {
                "CLAP · parameters"
            },
            content,
            vec![
                self.dialog_button("Cancel", |s| s.dialog.set(Dialog::None), false),
                self.dialog_button(
                    "Apply",
                    move |s| s.submit_clap_parameters(target, slot),
                    true,
                ),
            ],
            width,
        ))
    }

    /// A click leaves the focus on the control it was made on, which would take
    /// the next Space as another press. Space plays instead, unless the control
    /// was chosen with Tab or uses the key itself, as `keeps_space` says.
    fn with_space(&self, content: AnyView) -> AnyView {
        let (capture, unfocused) = (self.clone(), self.clone());
        AnyView::new(
            content
                .on_event_capture(move |event| match event {
                    Event::Mouse(MouseEvent::ButtonPressed { .. }) => {
                        capture.space_plays.set(true);
                        false
                    }
                    Event::Keyboard(key) => capture.space_key(*key),
                    _ => false,
                })
                // While nothing has the focus, the window offers keys to every
                // view in turn. Here they stop, and the shortcuts are next.
                .on_key(move |key| unfocused.space_key(key)),
        )
    }
    fn space_key(&self, key: KeyEvent) -> bool {
        match key {
            // Tab moved the focus before its release arrives.
            KeyEvent::Released {
                keycode: KeyCode::Tab,
                ..
            } => {
                self.space_plays.set(false);
                false
            }
            KeyEvent::Pressed {
                keycode: KeyCode::Space,
                modifiers,
            } if modifiers == KeyModifiers::default() && self.space_plays.get() => {
                // A key that is held repeats its press.
                if !self.space_held.replace(true) {
                    self.handle_key(key);
                }
                true
            }
            KeyEvent::Released {
                keycode: KeyCode::Space,
                ..
            } => self.space_held.replace(false),
            _ => false,
        }
    }
    /// A field to write in, or a view with its own use for Space.
    pub(super) fn keeps_space(&self, view: impl View + Clone + 'static) -> AnyView {
        let plays = self.space_plays.clone();
        AnyView::new(view.on_event_capture(move |event| {
            if matches!(event, Event::Mouse(MouseEvent::ButtonPressed { .. })) {
                plays.set(false);
            }
            false
        }))
    }

    /// The keys of the window, which rest while text is being edited.
    pub(super) fn with_shortcuts(&self, content: AnyView) -> AnyView {
        let plain = |key: KeyCode| (Shortcut::key(key), key, KeyModifiers::default());
        let shifted = |key: KeyCode| {
            (
                Shortcut::key(key).shift(),
                key,
                KeyModifiers {
                    shift: true,
                    ..Default::default()
                },
            )
        };
        let primary = |c: char, shift: bool| {
            let shortcut = Shortcut::primary(c);
            (
                if shift { shortcut.shift() } else { shortcut },
                KeyCode::Char(c),
                KeyModifiers {
                    shift,
                    control: true,
                    ..Default::default()
                },
            )
        };
        let keys = vec![
            primary('v', false),
            primary('s', false),
            primary('s', true),
            primary('o', false),
            primary('i', false),
            primary('b', false),
            primary('r', false),
            primary('t', false),
            primary('u', false),
            primary('z', false),
            primary('z', true),
            primary('y', false),
            primary('d', false),
            primary('a', false),
            primary('c', false),
            primary('x', false),
            plain(KeyCode::Space),
            plain(KeyCode::Home),
            plain(KeyCode::Escape),
            plain(KeyCode::Delete),
            plain(KeyCode::Backspace),
            plain(KeyCode::Up),
            plain(KeyCode::Down),
            plain(KeyCode::Left),
            plain(KeyCode::Right),
            plain(KeyCode::Char('a')),
            plain(KeyCode::Char('s')),
            plain(KeyCode::Char('c')),
            plain(KeyCode::Char('m')),
            plain(KeyCode::Char('x')),
            plain(KeyCode::Char('e')),
            plain(KeyCode::Char('i')),
            plain(KeyCode::Char('k')),
            plain(KeyCode::Char('t')),
            plain(KeyCode::Char(',')),
            plain(KeyCode::Char('.')),
            plain(KeyCode::Enter),
            plain(KeyCode::Char('z')),
            plain(KeyCode::Char('=')),
            plain(KeyCode::Char('+')),
            shifted(KeyCode::Char('+')),
            shifted(KeyCode::Char('=')),
            plain(KeyCode::Char('-')),
            plain(KeyCode::Char('f')),
            plain(KeyCode::F(9)),
        ];
        let mut view = self.with_space(content);
        for (shortcut, keycode, modifiers) in keys {
            let s = self.clone();
            view = AnyView::new(view.on_shortcut(shortcut, move || {
                s.handle_key(KeyEvent::Pressed { keycode, modifiers });
            }));
        }
        view
    }

    pub(super) fn body(&self) -> AnyView {
        if self.profiler.borrow().active() {
            self.profiler.borrow_mut().body_builds += 1;
        }
        let colors = wave::WaveColors::new(&ColorPalette::current());
        if self.wave_colors.get() != colors {
            self.wave_colors.set(colors);
            self.wave_colors_changed.set(true);
        }
        let busy = self.model.borrow().io.is_some();
        let content = self.workspace();
        let content = self.with_shortcuts(content);
        let (file, help, native, confirm) =
            (self.clone(), self.clone(), self.clone(), self.clone());
        let (value, level, picker, editor) =
            (self.clone(), self.clone(), self.clone(), self.clone());
        let working = self.clone();
        let parameters = self.clone();
        let export = self.clone();
        let close = self.clone();
        AnyView::new(
            content
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::File(_))),
                    move || file.file_sheet(),
                )
                .on_dismiss(move || {
                    close.close_after_save.set(false);
                    close.open_after_save.set(false);
                })
                .presentation_label("File")
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::Help)),
                    move || help.help_sheet(),
                )
                .presentation_label("Keyboard and editing")
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::ExportFormat)),
                    move || export.export_format_sheet(),
                )
                .presentation_label("Export mixdown")
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::Native(_))),
                    move || native.native_sheet(),
                )
                .interactive_dismiss_disabled(true)
                .alert(
                    self.dialog_matches(|d| {
                        matches!(d, Dialog::ConfirmOpen | Dialog::ConfirmClose)
                    }),
                    confirm.confirm_alert(),
                )
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::InsertValue(..))),
                    move || value.insert_value_sheet(),
                )
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::SendLevel(..))),
                    move || level.send_level_sheet(),
                )
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::ClapPicker(_))),
                    move || picker.clap_picker_sheet(),
                )
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::ParameterPicker(..))),
                    move || parameters.parameter_picker_sheet(),
                )
                .sheet(
                    self.dialog_matches(|d| matches!(d, Dialog::ClapEditor(..))),
                    move || editor.clap_editor_sheet(),
                )
                .presentation_label("Plugin parameters")
                .sheet(Binding::constant(busy), move || working.working_sheet())
                .interactive_dismiss_disabled(true)
                .presentation_label("Working")
                .toasts(self.toasts.clone()),
        )
    }
}

pub(super) fn depth_name(depth: SampleDepth) -> &'static str {
    match depth {
        SampleDepth::Int16 => "16-bit",
        SampleDepth::Int24 => "24-bit",
        SampleDepth::Float32 => "32-bit float",
    }
}

/// The range of the knob of a plugin parameter, if it has one.
pub(super) fn parameter_range(
    parameter: &resonara_core::plugins::ClapParameter,
) -> Option<ParameterRange> {
    ParameterRange::new(
        parameter.min,
        parameter.max,
        parameter.value,
        parameter.stepped,
    )
}
