//! The signal path in a channel strip: its inserts, its sends and its output. Choices open as menus beside the control that offers them.
use super::commands::InsertDrag;
use super::mixer::Place;
use super::*;
use crate::theme;
use crate::widgets::{knob, lit};
use resonara_core::AutomationTarget;
use resonara_core::{Destination, InsertKind};

/// Height of a slot in a channel strip, and the distance to the next one.
pub(super) const STRIP_SLOT: f32 = 20.;
const STRIP_GAP: f32 = 2.;
/// Distance between the inserts, the sends and the output.
const STRIP_SECTION: f32 = 6.;
/// Width of a slot in a channel strip.
const STRIP_WIDTH: f32 = theme::STRIP - 8.;

/// The text of a menu item with the action that it runs.
fn item(label: impl Into<String>, action: impl Fn() + 'static) -> MenuItemContent {
    MenuItemContent::new(label).callback(action)
}

impl Daw {
    /// Whether the dialog state shows `dialog`; closing it clears the state.
    fn shows(&self, dialog: Dialog) -> Binding<bool> {
        let shown = dialog.clone();
        let (place, open) = (self.place, self.menu_place.clone());
        self.dialog.bind_map(
            move |current| *current == shown && open.lock().is_ok_and(|open| *open == place),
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
        let (place, open) = (self.place, self.menu_place.clone());
        self.routing_menu.bind_map(
            move |current| *current == Some(menu) && open.lock().is_ok_and(|open| *open == place),
            move |current, open| {
                if open {
                    *current = Some(menu);
                } else if *current == Some(menu) {
                    *current = None;
                }
            },
        )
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

    pub(super) fn insert_name(kind: &InsertKind) -> String {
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

    /// What an insert listens to beside its channel.
    fn sidechain_menu(&self, target: RoutingTarget, slot: usize) -> Menu {
        let current = target
            .get(&self.model.borrow().project)
            .and_then(|routing| routing.inserts.get(slot))
            .and_then(|insert| insert.sidechain);
        let choose = |source| {
            let s = self.clone();
            move || s.set_sidechain(target, slot, source)
        };
        let mut items = vec![
            MenuItemContent::new("Side chain").enabled(false),
            item("None", choose(None)).checked(current.is_none()),
            MenuItemContent::separator(),
        ];
        for (source, name) in self.sidechain_choices(target) {
            items.push(item(&name, choose(Some(source))).checked(current == Some(source)));
        }
        Menu::new(items).width(230.)
    }

    fn insert_actions_menu(
        &self,
        target: RoutingTarget,
        slot: usize,
        insert: &resonara_core::Insert,
    ) -> Menu {
        let bypassed = insert.bypass;
        let listens = matches!(&insert.kind, InsertKind::Clap { plugin }
            if resonara_core::plugins::has_sidechain(plugin) != Some(false));
        let action = |n: usize| {
            let s = self.clone();
            move || s.insert_action(target, slot, n)
        };
        Menu::new(vec![
            item("Edit…", action(0)),
            item(if bypassed { "Enable" } else { "Bypass" }, action(1)),
            item("Move earlier", action(2)),
            item("Move later", action(3)),
            item("Side chain…", action(7)).enabled(listens),
            item("Generic parameters…", action(6)),
            MenuItemContent::separator(),
            item("Remove", action(4)),
        ])
        .width(200.)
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
            MenuItemContent::new("Plug-ins").enabled(false),
            item("Resonara Gain", choose(3)),
            item("Resonara Freeverb", choose(4)),
            item("Installed effects…", choose(5)),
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

    /// Height of the inserts, the sends and the output of a channel strip with
    /// this many slots.
    pub(super) fn strip_rack_height(inserts: usize, sends: usize) -> f32 {
        let slots = (inserts + sends) as f32 * (STRIP_SLOT + STRIP_GAP) - 2. * STRIP_GAP;
        slots + STRIP_SLOT + 2. * STRIP_SECTION
    }

    /// The face of the output, or a fainter one for a free slot.
    fn strip_slot(text: &str, used: bool, width: f32) -> AnyView {
        let (lift, tone) = if used {
            (0.14, TextTone::Primary)
        } else {
            (0.03, TextTone::Tertiary)
        };
        let fill = SystemColor::Text.with_opacity(lift);
        AnyView::new(
            Text::new(theme::elide(text, (width / 6.4) as usize))
                .font_size(10.)
                .tone(tone)
                .alignment(Alignment::Center)
                .frame(width, STRIP_SLOT)
                .background(fill)
                .clip_radius(4.),
        )
    }

    /// A slot with the switch of what it holds.
    fn strip_switched(
        text: &str,
        on: bool,
        width: f32,
        label: String,
        switch: impl Fn() + 'static,
        open: impl Fn() + Clone + 'static,
        open_label: String,
    ) -> AnyView {
        let tone = if on {
            TextTone::Primary
        } else {
            TextTone::Tertiary
        };
        let width = width - 22.;
        AnyView::new(
            row! {
                lit::power(on, switch)
                    .help(if on { "On · click to bypass" } else { "Bypassed · click to turn on" })
                    .accessibility_label(label),
                Text::new(theme::elide(text, (width / 6.) as usize))
                    .font_size(10.)
                    .tone(tone)
                    .alignment(Alignment::Leading)
                    .frame(width, STRIP_SLOT)
                    .on_click(open)
                    .accessibility_label(open_label)
            }
            .spacing(3.)
            .padding_insets(EdgeInsets::new(1., 0., 0., 0.))
            .frame(width + 22., STRIP_SLOT)
            .background(SystemColor::Text.with_opacity(if on { 0.14 } else { 0.05 }))
            .clip_radius(4.),
        )
    }

    /// Show the receiver of a send beside its channel in the inspector, or the
    /// output of the channel. In the mixer this selects the channel as well.
    fn follow(&self, target: RoutingTarget, send: Option<BusId>) {
        let selected = {
            let m = self.model.borrow();
            m.selected_bus
                .map_or(RoutingTarget::Track(m.selected), RoutingTarget::Bus)
        };
        if self.place != Place::Inspector && selected != target {
            match target {
                RoutingTarget::Track(index) => self.choose(index, None),
                RoutingTarget::Bus(id) => self.choose_bus(id),
                RoutingTarget::Master => return,
            }
        } else if selected != target {
            return;
        }
        self.followed_send.set(send.map(|id| (target, id)));
    }

    fn strip_insert(
        &self,
        project: &Project,
        target: RoutingTarget,
        channel: &str,
        slot: usize,
        insert: &resonara_core::Insert,
    ) -> AnyView {
        let name = Self::insert_name(&insert.kind);
        let bypassed = match target {
            RoutingTarget::Track(track) => self.is_on(
                &project.tracks[track],
                AutomationTarget::Bypass { insert: slot },
            ),
            _ => insert.bypass,
        };
        let (open, moved, power) = (self.clone(), self.clone(), self.clone());
        let sidechain = self.clone();
        let mut help = format!("{name} · click to open, right-click for more");
        if let Some(source) = insert
            .sidechain
            .and_then(|source| routing::sidechain_name(project, source))
        {
            help.push_str(&format!(" · side chain: {source}"));
        }
        AnyView::new(
            Self::strip_switched(
                &name,
                !bypassed,
                STRIP_WIDTH,
                format!("Enable insert {} of {channel}", slot + 1),
                move || power.toggle_insert(target, slot),
                move || open.open_insert_editor(target, slot),
                format!("Insert {} of {channel}", slot + 1),
            )
            .help(help)
            .context_menu(self.insert_actions_menu(target, slot, insert))
            .popover(
                self.shows(Dialog::SidechainPicker(target, slot)),
                move || sidechain.sidechain_menu(target, slot),
            )
            .draggable(InsertDrag(target, slot))
            .drop_destination(move |insert: InsertDrag, _| {
                moved.move_insert_to(target, insert.1, slot)
            })
            .accepts(move |insert| insert.0 == target && insert.1 != slot),
        )
    }

    fn strip_send(
        &self,
        project: &Project,
        target: RoutingTarget,
        channel: &str,
        slot: usize,
        send: &resonara_core::Send,
    ) -> AnyView {
        let bus = project.bus(send.target).map_or("Missing", |bus| &bus.name);
        let (gain, enabled) = match target {
            RoutingTarget::Track(track) => {
                let track = &project.tracks[track];
                (
                    self.value_now(track, AutomationTarget::SendLevel(send.target)),
                    !self.is_on(track, AutomationTarget::SendMute(send.target)),
                )
            }
            _ => (send.gain, send.enabled),
        };
        let control = self.send_control(target, slot, gain);
        let (open, change) = (self.clone(), self.clone());
        let (actions, picker) = (self.clone(), self.clone());
        let enable = self.clone();
        let (copy, receiver) = (send.clone(), send.target);
        AnyView::new(
            row! {
                Self::strip_switched(
                    bus,
                    enabled,
                    STRIP_WIDTH - 20.,
                    format!("Enable send {} of {channel}", slot + 1),
                    move || enable.edit_send(target, slot, routing::SendEdit::Enable),
                    move || {
                        open.follow(target, Some(receiver));
                        open.open_send_actions(target, slot);
                    },
                    format!("Send {} of {channel}", slot + 1),
                )
                    .popover(self.shows(Dialog::SendActions(target, slot)), move || {
                        actions.send_actions_menu(target, slot, &copy)
                    })
                    .popover(self.shows(Dialog::SendPicker(target, Some(slot))), move || {
                        picker.send_picker_menu(target, Some(slot))
                    })
                    .help(format!("Send to {bus} · {}", routing::send_level_text(send.gain))),
                knob::send_knob(
                    format!("Level of send {} of {channel}", slot + 1),
                    control.gain.clone(),
                    17.,
                    move |value| change.send_gain(target, slot, value),
                    self.gesture_flag(control.dragging.clone()),
                )
                .frame(17., 17.)
            }
            .spacing(3.)
            .frame(STRIP_WIDTH, STRIP_SLOT),
        )
    }

    /// The free slot that takes the next insert or send.
    fn strip_add(
        &self,
        text: &str,
        label: String,
        open: impl Fn() + Clone + 'static,
        shown: Binding<bool>,
        menu: impl Fn() -> Menu + 'static,
    ) -> AnyView {
        AnyView::new(
            Self::strip_slot(text, false, STRIP_WIDTH)
                .on_click(open)
                .popover(shown, menu)
                .help(label.clone())
                .accessibility_label(label),
        )
    }

    /// The inserts, the sends and the output of a channel strip. All strips get
    /// the same number of slots, so that their parts line up.
    pub(super) fn strip_rack(
        &self,
        project: &Project,
        target: RoutingTarget,
        channel: &str,
        inserts: usize,
        sends: usize,
    ) -> AnyView {
        let Some(routing) = target.get(project) else {
            return AnyView::new(Spacer::new().frame(0., 0.));
        };
        let empty = || Box::new(Spacer::new().frame(STRIP_WIDTH, STRIP_SLOT)) as Box<dyn View>;
        // The name of an empty section says what it is for.
        let name = |text, empty| if empty { text } else { "" };
        let mut first: Vec<Box<dyn View>> = vec![];
        for (slot, insert) in routing.inserts.iter().enumerate() {
            first.push(Box::new(
                self.strip_insert(project, target, channel, slot, insert),
            ));
        }
        let (add, menu) = (self.clone(), self.clone());
        first.push(Box::new(self.strip_add(
            name("Inserts", routing.inserts.is_empty()),
            format!("Add an insert to {channel}"),
            move || add.open_insert_picker(target),
            self.shows(Dialog::InsertPicker(target)),
            move || menu.insert_picker_menu(target),
        )));
        first.resize_with(inserts.max(first.len()), empty);
        if target == RoutingTarget::Master {
            // Nothing follows but the fader; the space keeps the inserts in line.
            let below = sends as f32 * (STRIP_SLOT + STRIP_GAP) - STRIP_GAP;
            return AnyView::new(
                vstack! {
                    VStack::new(first).spacing(STRIP_GAP),
                    Spacer::new().frame(STRIP_WIDTH, below.max(0.)),
                    Spacer::new().frame(STRIP_WIDTH, STRIP_SLOT)
                }
                .spacing(STRIP_SECTION),
            );
        }
        let mut second: Vec<Box<dyn View>> = vec![];
        for (slot, send) in routing.sends.iter().enumerate() {
            second.push(Box::new(
                self.strip_send(project, target, channel, slot, send),
            ));
        }
        let (add, menu) = (self.clone(), self.clone());
        second.push(Box::new(self.strip_add(
            name("Sends", routing.sends.is_empty()),
            format!("Add a send to {channel}"),
            move || add.open_send_picker(target, None),
            self.shows(Dialog::SendPicker(target, None)),
            move || menu.send_picker_menu(target, None),
        )));
        second.resize_with(sends.max(second.len()), empty);
        let output = routing::destination_name(project, routing.output);
        let (open, menu) = (self.clone(), self.clone());
        let output = Self::strip_slot(&output, true, STRIP_WIDTH)
            .on_click(move || {
                open.follow(target, None);
                open.toggle_routing_menu(RoutingMenu::Output(target));
            })
            .popover(self.shows_menu(RoutingMenu::Output(target)), move || {
                menu.output_menu(target)
            })
            .help("The main output of this channel")
            .accessibility_label(format!("Output of {channel}"));
        AnyView::new(
            vstack! {
                VStack::new(first).spacing(STRIP_GAP),
                VStack::new(second).spacing(STRIP_GAP),
                output
            }
            .spacing(STRIP_SECTION),
        )
    }
}
