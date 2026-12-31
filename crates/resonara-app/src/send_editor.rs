//! Compact send-slot destination/context menus. Gain dragging stays in the rack.
use super::*;
use resonara_core::Destination;

impl Daw {
    pub(super) fn open_send_picker(&self, target: RoutingTarget, slot: Option<usize>) {
        if self.busy() {
            return;
        }
        self.clear_control_focus();
        self.routing_menu.set(None);
        self.menu_choice.set(0);
        self.dialog_error.set(String::new());
        self.open_menu_here();
        self.dialog.set(Dialog::SendPicker(target, slot));
    }
    pub(super) fn open_send_actions(&self, target: RoutingTarget, slot: usize) {
        if self.busy() {
            return;
        }
        self.finish_mix();
        self.clear_control_focus();
        self.menu_choice.set(0);
        self.open_menu_here();
        self.dialog.set(Dialog::SendActions(target, slot));
    }
    pub(super) fn send_choices(
        &self,
        target: RoutingTarget,
        slot: Option<usize>,
    ) -> Vec<(BusId, String)> {
        let m = self.model.borrow();
        let Some(routing) = target.get(&m.project) else {
            return vec![];
        };
        m.project
            .buses
            .iter()
            .filter(|bus| {
                target != RoutingTarget::Bus(bus.id)
                    && !routing
                        .sends
                        .iter()
                        .enumerate()
                        .any(|(index, send)| Some(index) != slot && send.target == bus.id)
            })
            .map(|bus| {
                (
                    bus.id,
                    routing::destination_name(&m.project, Destination::Bus(bus.id)),
                )
            })
            .collect()
    }
    pub(super) fn choose_send_destination(
        &self,
        target: RoutingTarget,
        slot: Option<usize>,
        choice: usize,
    ) {
        let choices = self.send_choices(target, slot);
        self.dialog.set(Dialog::None);
        let before = slot.and_then(|index| Some((index, self.send_target(target, index)?)));
        if let Some((destination, _)) = choices.get(choice) {
            let destination = *destination;
            if let Some(index) = slot {
                self.routing_edit(target, "Change send destination", |routing| {
                    routing
                        .sends
                        .get_mut(index)
                        .ok_or("Send no longer exists")?
                        .target = destination;
                    Ok(())
                });
            } else {
                self.add_send(target, destination);
            }
        } else if choice == choices.len() {
            self.create_aux_route_at(Some(RoutingMenu::Send(target)), slot);
        }
        if let Some((index, bus)) = before {
            self.follow_automated_send(target, index, bus);
        }
    }
    pub(super) fn send_action(&self, target: RoutingTarget, slot: usize, action: usize) {
        self.dialog.set(Dialog::None);
        match action {
            0 => {
                let gain = target
                    .get(&self.model.borrow().project)
                    .and_then(|r| r.sends.get(slot))
                    .map(|s| s.gain);
                if let Some(gain) = gain {
                    self.routing_value.set(send_db_input(gain));
                    self.dialog_error.set(String::new());
                    self.dialog.set(Dialog::SendLevel(target, slot));
                }
            }
            1 => {
                let id = target
                    .get(&self.model.borrow().project)
                    .and_then(|r| r.sends.get(slot))
                    .map(|s| s.target);
                if let Some(id) = id {
                    self.choose_bus(id);
                }
            }
            2 => self.open_send_picker(target, Some(slot)),
            3 => self.edit_send(target, slot, routing::SendEdit::Enable),
            4 => self.edit_send(target, slot, routing::SendEdit::PrePost),
            5 => self.edit_send(target, slot, routing::SendEdit::Remove),
            _ => {}
        }
    }
    pub(super) fn handle_send_popup_key(&self, key: KeyCode) -> bool {
        let count = match self.dialog.get() {
            Dialog::SendPicker(target, slot) => self.send_choices(target, slot).len() + 2,
            Dialog::SendActions(..) => 7,
            _ => return false,
        };
        match key {
            KeyCode::Up => self
                .menu_choice
                .set((self.menu_choice.get() + count - 1) % count),
            KeyCode::Down => self.menu_choice.set((self.menu_choice.get() + 1) % count),
            KeyCode::Enter => match self.dialog.get() {
                Dialog::SendPicker(target, slot) => {
                    self.choose_send_destination(target, slot, self.menu_choice.get())
                }
                Dialog::SendActions(target, slot) => {
                    self.send_action(target, slot, self.menu_choice.get())
                }
                _ => {}
            },
            KeyCode::Escape => self.dialog.set(Dialog::None),
            _ => {}
        }
        true
    }
    pub(super) fn submit_send_level(&self, target: RoutingTarget, slot: usize) {
        let Some(gain) = target
            .get(&self.model.borrow().project)
            .and_then(|r| r.sends.get(slot))
            .map(|s| s.gain)
        else {
            return;
        };
        let input = self.routing_value.get();
        if input.trim() == send_db_input(gain) {
            self.dialog.set(Dialog::None);
            return;
        }
        let Some(db) = input
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && (-120. ..=20. * 2f32.log10()).contains(v))
        else {
            self.dialog_error
                .set("Enter a finite level from −120 to +6.02 dB".into());
            return;
        };
        self.dialog.set(Dialog::None);
        self.send_gain(
            target,
            slot,
            if db <= -120. {
                0.
            } else {
                10f32.powf(db / 20.)
            },
        );
        self.finish_mix();
    }
}
fn send_db_input(gain: f32) -> String {
    if gain <= 0. {
        "-120".into()
    } else {
        format!("{:.2}", 20. * gain.log10())
    }
}
