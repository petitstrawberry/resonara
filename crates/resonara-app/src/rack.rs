//! The signal path of a channel in the inspector: its output, its inserts and
//! its sends. Choices open as menus beside the control that offers them.
use super::commands::InsertDrag;
use super::*;
use crate::theme;
use crate::widgets::{knob, lit};
use resonara_core::{Destination, InsertKind};

const SLOT: f32 = 28.;
const SEND_KNOB: f32 = 22.;

/// The text of a menu item with the action that it runs.
fn item(label: impl Into<String>, action: impl Fn() + 'static) -> MenuItemContent {
    MenuItemContent::new(label).callback(action)
}

impl Daw {
    /// Whether the dialog state shows `dialog`; closing it clears the state.
    fn shows(&self, dialog: Dialog) -> Binding<bool> {
        let shown = dialog.clone();
        self.dialog.bind_map(
            move |current| *current == shown,
            move |current, open| {
                if open {
                    *current = dialog.clone();
                } else if *current == dialog {
                    *current = Dialog::None;
                }
            },
        )
    }

    fn shows_menu(&self, menu: RoutingMenu) -> Binding<bool> {
        self.routing_menu.bind_map(
            move |current| *current == Some(menu),
            move |current, open| {
                if open {
                    *current = Some(menu);
                } else if *current == Some(menu) {
                    *current = None;
                }
            },
        )
    }

    /// A button that looks like a field with a pull-down menu.
    fn pull_down(text: String, action: impl Fn() + Clone + 'static) -> impl View + Clone {
        let label = row! {
            Text::new(text).font_size(12.),
            Spacer::new(),
            IconView::new(Icon::ChevronDown).size(IconSize::Small).color(SystemColor::TextSecondary)
        }
        .spacing(6.)
        .padding_insets(EdgeInsets::new(8., 0., 6., 0.))
        .frame_height(SLOT)
        .background(SystemColor::Text.with_opacity(0.05))
        .clip_radius(theme::CONTROL_RADIUS)
        .border_rounded(SystemColor::Border, 1., theme::CONTROL_RADIUS);
        label.on_click(action)
    }

    fn output_menu(&self, target: RoutingTarget) -> Menu {
        let m = self.model.borrow();
        let current = target.get(&m.project).map(|r| r.output);
        let master = self.clone();
        let mut items = vec![
            item("Stereo Out", move || {
                master.set_output(target, Destination::Master)
            })
            .checked(current == Some(Destination::Master)),
        ];
        for bus in &m.project.buses {
            if target == RoutingTarget::Bus(bus.id) {
                continue;
            }
            let id = bus.id;
            let s = self.clone();
            items.push(
                item(
                    routing::destination_name(&m.project, Destination::Bus(id)),
                    move || s.set_output(target, Destination::Bus(id)),
                )
                .checked(current == Some(Destination::Bus(id))),
            );
        }
        let create = self.clone();
        items.push(MenuItemContent::separator());
        items.push(item("New bus → aux", move || {
            create.create_aux_route(Some(RoutingMenu::Output(target)))
        }));
        Menu::new(items).width(220.)
    }

    fn output_row(&self, project: &Project, target: RoutingTarget) -> AnyView {
        let Some(routing) = target.get(project) else {
            return AnyView::new(Spacer::new().frame(0., 0.));
        };
        let name = routing::destination_name(project, routing.output);
        let open = self.clone();
        let menu = self.clone();
        AnyView::new(
            Self::pull_down(theme::elide(&name, 26), move || {
                open.toggle_routing_menu(RoutingMenu::Output(target))
            })
            .popover(self.shows_menu(RoutingMenu::Output(target)), move || {
                menu.output_menu(target)
            })
            .help("The main output of this channel"),
        )
    }

    fn insert_name(kind: &InsertKind) -> String {
        match kind {
            InsertKind::Clap { plugin } => {
                if resonara_core::plugins::is_available(plugin) {
                    plugin.name.clone()
                } else {
                    format!("{} (missing)", plugin.name)
                }
            }
            InsertKind::Gain { .. } => "Gain".into(),
            InsertKind::OnePole { .. } => "Low-pass".into(),
            InsertKind::Delay { .. } => "Delay".into(),
        }
    }

    fn insert_actions_menu(&self, target: RoutingTarget, slot: usize, bypassed: bool) -> Menu {
        let action = |n: usize| {
            let s = self.clone();
            move || s.insert_action(target, slot, n)
        };
        Menu::new(vec![
            item("Edit…", action(0)),
            item(if bypassed { "Enable" } else { "Bypass" }, action(1)),
            item("Move earlier", action(2)),
            item("Move later", action(3)),
            item("Generic parameters…", action(6)),
            MenuItemContent::separator(),
            item("Remove", action(4)),
        ])
        .width(200.)
    }

    fn insert_row(
        &self,
        target: RoutingTarget,
        slot: usize,
        insert: &resonara_core::Insert,
    ) -> AnyView {
        let name = Self::insert_name(&insert.kind);
        let bypassed = insert.bypass;
        let power = self.clone();
        let open = self.clone();
        let actions = self.clone();
        let menu = self.clone();
        let context = self.clone();
        let moved = self.clone();
        AnyView::new(
            row! {
                theme::digits(format!("{}", slot + 1), 10.)
                    .tone(TextTone::Tertiary)
                    .frame_width(12.),
                lit::switch(
                    Button::icon_only(Icon::Power)
                        .icon_size(IconSize::Small)
                        .on_click(move || power.toggle_insert(target, slot)),
                    !bypassed,
                )
                .frame(26., 22.)
                .help(if bypassed { "Bypassed · click to enable" } else { "Active · click to bypass" })
                .accessibility_label(format!("Enable insert {}", slot + 1))
                .accessibility_selected(!bypassed),
                Button::new(theme::elide(&name, 18))
                    .font_size(12.)
                    .header_style()
                    .on_click(move || open.open_insert_editor(target, slot))
                    .help("Open the editor of this insert"),
                Spacer::new(),
                Button::icon_only(Icon::Dots)
                    .icon_size(IconSize::Small)
                    .header_style()
                    .on_click(move || actions.open_insert_actions(target, slot))
                    .popover(self.shows(Dialog::InsertActions(target, slot)), move || {
                        menu.insert_actions_menu(target, slot, bypassed)
                    })
                    .help("Insert options")
                    .accessibility_label(format!("Options of insert {}", slot + 1))
            }
            .spacing(4.)
            .padding_insets(EdgeInsets::new(6., 0., 2., 0.))
            .frame_height(SLOT)
            .context_menu(context.insert_actions_menu(target, slot, bypassed))
            .draggable(InsertDrag(target, slot))
            .drop_destination(move |insert: InsertDrag, _| {
                moved.move_insert_to(target, insert.1, slot)
            })
            .accepts(move |insert| insert.0 == target && insert.1 != slot),
        )
    }

    fn insert_picker_menu(&self, target: RoutingTarget) -> Menu {
        let choose = |kind: usize| {
            let s = self.clone();
            move || s.choose_insert_kind(target, kind)
        };
        Menu::new(vec![
            MenuItemContent::new("Built-in").enabled(false),
            item("Gain", choose(0)),
            item("Low-pass", choose(1)),
            item("Delay", choose(2)),
            MenuItemContent::separator(),
            MenuItemContent::new("CLAP · native effect").enabled(false),
            item("Resonara Gain", choose(3)),
            item("Resonara Freeverb", choose(4)),
            item("Installed CLAP effects…", choose(5)),
        ])
        .width(230.)
    }

    /// Add an insert of a kind from the menu; a failure is told on the status line.
    fn choose_insert_kind(&self, target: RoutingTarget, kind: usize) {
        self.dialog_error.set(String::new());
        self.select_insert_kind(target, kind);
        let error = self.dialog_error.get();
        if !error.is_empty() {
            self.fail(error);
            if matches!(self.dialog.get(), Dialog::InsertPicker(_)) {
                self.dialog.set(Dialog::None);
            }
        }
    }

    fn add_row(
        &self,
        text: &str,
        help: &'static str,
        open: impl Fn() + 'static,
        shown: Binding<bool>,
        menu: impl Fn() -> Menu + 'static,
    ) -> AnyView {
        AnyView::new(
            Button::new(text)
                .font_size(12.)
                .header_style()
                .enabled(!self.busy())
                .on_click(open)
                .popover(shown, menu)
                .help(help),
        )
    }

    fn send_actions_menu(
        &self,
        target: RoutingTarget,
        slot: usize,
        send: &resonara_core::Send,
    ) -> Menu {
        let action = |n: usize| {
            let s = self.clone();
            move || s.send_action(target, slot, n)
        };
        Menu::new(vec![
            item("Set level…", action(0)),
            item("Show receiver", action(1)),
            item("Change destination…", action(2)),
            item(
                if send.enabled {
                    "Bypass send"
                } else {
                    "Enable send"
                },
                action(3),
            ),
            item(
                if send.pre_fader {
                    "Switch to post pan"
                } else {
                    "Switch to pre fader"
                },
                action(4),
            ),
            MenuItemContent::separator(),
            item("Remove send", action(5)),
        ])
        .width(210.)
    }

    pub(super) fn send_picker_menu(&self, target: RoutingTarget, slot: Option<usize>) -> Menu {
        let choices = self.send_choices(target, slot);
        let count = choices.len();
        let mut items: Vec<MenuItemContent> = choices
            .into_iter()
            .enumerate()
            .map(|(index, (_, name))| {
                let s = self.clone();
                item(theme::elide(&name, 30), move || {
                    s.choose_send_destination(target, slot, index)
                })
            })
            .collect();
        if !items.is_empty() {
            items.push(MenuItemContent::separator());
        }
        let create = self.clone();
        items.push(item("New bus → aux", move || {
            create.choose_send_destination(target, slot, count)
        }));
        Menu::new(items).width(230.)
    }

    fn send_row(
        &self,
        project: &Project,
        target: RoutingTarget,
        slot: usize,
        send: &resonara_core::Send,
    ) -> AnyView {
        let name = routing::destination_name(project, Destination::Bus(send.target));
        let control = self.send_control(target, slot, send.gain);
        let enable = self.clone();
        let open = self.clone();
        let change = self.clone();
        let actions = self.clone();
        let picker = self.clone();
        let send_copy = send.clone();
        let context = self.send_actions_menu(target, slot, send);
        AnyView::new(
            row! {
                lit::switch(
                    Button::icon_only(Icon::Power)
                        .icon_size(IconSize::Small)
                        .on_click(move || enable.edit_send(target, slot, routing::SendEdit::Enable)),
                    send.enabled,
                )
                .frame(26., 22.)
                .help(if send.enabled { "Active · click to bypass" } else { "Bypassed · click to enable" })
                .accessibility_label(format!("Enable send to {name}"))
                .accessibility_selected(send.enabled),
                Button::new(theme::elide(&name, 14))
                    .font_size(12.)
                    .header_style()
                    .on_click(move || open.open_send_actions(target, slot))
                    .popover(self.shows(Dialog::SendActions(target, slot)), move || {
                        actions.send_actions_menu(target, slot, &send_copy)
                    })
                    .popover(self.shows(Dialog::SendPicker(target, Some(slot))), move || {
                        picker.send_picker_menu(target, Some(slot))
                    })
                    .help(if send.pre_fader { "Pre fader · send options" } else { "Post pan · send options" }),
                Spacer::new(),
                knob::send_knob(
                    format!("Send to {name}"),
                    control.gain.clone(),
                    SEND_KNOB,
                    move |value| change.send_gain(target, slot, value),
                    self.gesture_flag(control.dragging.clone()),
                )
                .frame(SEND_KNOB, SEND_KNOB),
                theme::digits(routing::send_level_text(send.gain), 10.)
                    .tone(TextTone::Secondary)
                    .alignment(Alignment::Trailing)
                    .frame(40., SLOT - 6.)
            }
            .spacing(4.)
            .padding_insets(EdgeInsets::new(0., 0., 2., 0.))
            .frame_height(SLOT)
            .context_menu(context),
        )
    }

    /// The output, the inserts and the sends of `target`.
    pub(super) fn routing_rack(&self, project: &Project, target: RoutingTarget) -> AnyView {
        let Some(routing) = target.get(project) else {
            return AnyView::new(Spacer::new().frame(0., 0.));
        };
        let mut rows: Vec<Box<dyn View>> = vec![
            Box::new(theme::section_title("Output")),
            Box::new(self.output_row(project, target)),
            Box::new(Spacer::new().frame_height(4.)),
            Box::new(
                row! {
                    theme::section_title("Inserts"),
                    Spacer::new(),
                    theme::caption("Pre fader").font_size(10.)
                }
                .spacing(4.),
            ),
        ];
        for (slot, insert) in routing.inserts.iter().enumerate() {
            rows.push(Box::new(self.insert_row(target, slot, insert)));
        }
        let add = self.clone();
        let menu = self.clone();
        rows.push(Box::new(self.add_row(
            "+ Add insert",
            "Add an effect after the others",
            move || add.open_insert_picker(target),
            self.shows(Dialog::InsertPicker(target)),
            move || menu.insert_picker_menu(target),
        )));
        rows.push(Box::new(Spacer::new().frame_height(4.)));
        rows.push(Box::new(theme::section_title("Sends")));
        for (slot, send) in routing.sends.iter().enumerate() {
            rows.push(Box::new(self.send_row(project, target, slot, send)));
        }
        let add = self.clone();
        let menu = self.clone();
        rows.push(Box::new(self.add_row(
            "+ Add send",
            "Send a part of this channel to an aux",
            move || add.open_send_picker(target, None),
            self.shows(Dialog::SendPicker(target, None)),
            move || menu.send_picker_menu(target, None),
        )));
        AnyView::new(VStack::new(rows).spacing(4.).alignment(Alignment::Leading))
    }
}
