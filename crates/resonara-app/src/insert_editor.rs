//! Insert slot popups and a generic CLAP parameter editor. Never used by audio callbacks.
use super::*;
use resonara_core::{InsertKind, plugins};

impl Daw {
    pub(super) fn clear_control_focus(&self) {
        self.focus.set(false);
        self.inspector_fader_focus.set(false);
        self.inspector_pan_focus.set(false);
        for control in self.send_controls.borrow().values() {
            control.focused.set(false);
        }
        let m = self.model.borrow();
        for channel in m.channels.iter().chain(&m.bus_channels) {
            channel.focused.set(false);
            channel.pan_focused.set(false);
        }
    }
    pub(super) fn open_insert_picker(&self, target: RoutingTarget) {
        if self.busy() {
            return;
        }
        self.clear_control_focus();
        self.routing_menu.set(None);
        self.menu_choice.set(0);
        self.dialog_error.set(String::new());
        self.open_menu_here();
        self.dialog.set(Dialog::InsertPicker(target));
    }
    pub(super) fn open_insert_editor(&self, target: RoutingTarget, slot: usize) {
        if self.busy() {
            return;
        }
        self.clear_control_focus();
        if self.open_native_editor(target, slot) {
            self.dialog.set(Dialog::None);
            return;
        }
        self.open_generic_editor(target, slot);
    }
    pub(super) fn open_generic_editor(&self, target: RoutingTarget, slot: usize) {
        let kind = target
            .get(&self.model.borrow().project)
            .and_then(|r| r.inserts.get(slot))
            .map(|i| i.kind.clone());
        if let Some(InsertKind::Clap { plugin }) = kind {
            *self.plugin_fields.borrow_mut() = plugin
                .parameters
                .iter()
                .filter(|p| !p.hidden && !p.read_only)
                .map(|p| {
                    (
                        p.id,
                        State::new(scarlet_ui::state::generate_state_id(), p.value.to_string()),
                    )
                })
                .collect();
            *self.plugin_knobs.borrow_mut() = self
                .plugin_fields
                .borrow()
                .iter()
                .filter_map(|(id, _)| {
                    let p = plugin.parameters.iter().find(|p| p.id == *id)?;
                    dialogs::parameter_range(p).map(|range| (*id, range))
                })
                .collect();
            self.dialog_error.set(String::new());
            self.dialog.set(Dialog::ClapEditor(target, slot));
        } else {
            self.edit_insert_value(target, slot);
        }
    }
    pub(super) fn select_insert_kind(&self, target: RoutingTarget, kind: usize) {
        if self.busy() {
            return;
        }
        if kind == 5 {
            self.open_clap_picker(target);
            return;
        }
        if kind == 6 {
            self.dialog.set(Dialog::None);
            return;
        }
        let selected = match kind {
            0 => InsertKind::Gain { gain: 1. },
            1 => InsertKind::OnePole { coefficient: 0.5 },
            2 => InsertKind::Delay { frames: 4800 },
            3 => match plugins::load_bundled_gain() {
                Ok(plugin) => InsertKind::Clap { plugin },
                Err(error) => {
                    self.dialog_error
                        .set(format!("Plug-in unavailable: {error}"));
                    return;
                }
            },
            4 => match plugins::load_bundled_freeverb() {
                Ok(plugin) => InsertKind::Clap { plugin },
                Err(error) => {
                    self.dialog_error
                        .set(format!("Freeverb unavailable: {error}"));
                    return;
                }
            },
            _ => return,
        };
        self.dialog.set(Dialog::None);
        self.add_insert(target, selected);
    }
    /// The side-chain sources that an insert can take, with their names.
    pub(super) fn sidechain_choices(
        &self,
        target: RoutingTarget,
    ) -> Vec<(resonara_core::SidechainSource, String)> {
        let m = self.model.borrow();
        let Some(channel) = target.channel(&m.project) else {
            return vec![];
        };
        m.project
            .sidechain_choices(channel)
            .into_iter()
            .filter_map(|source| Some((source, routing::sidechain_name(&m.project, source)?)))
            .collect()
    }
    pub(super) fn set_sidechain(
        &self,
        target: RoutingTarget,
        slot: usize,
        source: Option<resonara_core::SidechainSource>,
    ) {
        self.dialog.set(Dialog::None);
        self.routing_edit(target, "Change side chain", |routing| {
            routing
                .inserts
                .get_mut(slot)
                .ok_or("Insert no longer exists")?
                .sidechain = source;
            Ok(())
        });
    }
    pub(super) fn insert_action(&self, target: RoutingTarget, slot: usize, action: usize) {
        self.dialog.set(Dialog::None);
        match action {
            0 => self.open_insert_editor(target, slot),
            1 => self.toggle_insert(target, slot),
            2 => self.move_insert(target, slot, -1),
            3 => self.move_insert(target, slot, 1),
            4 => self.remove_insert(target, slot),
            7 => {
                self.clear_control_focus();
                self.open_menu_here();
                self.dialog.set(Dialog::SidechainPicker(target, slot));
            }
            6 => {
                self.close_native_editors();
                self.open_generic_editor(target, slot);
            }
            _ => {}
        }
    }
    pub(super) fn handle_insert_popup_key(&self, key: KeyCode) -> bool {
        let count = match self.dialog.get() {
            Dialog::InsertPicker(_) => 7,
            Dialog::ClapPicker(_) => self.plugin_catalog.borrow().effects.len() + 2,
            _ => return false,
        };
        match key {
            KeyCode::Down => self.menu_choice.set((self.menu_choice.get() + 1) % count),
            KeyCode::Up => self
                .menu_choice
                .set((self.menu_choice.get() + count - 1) % count),
            KeyCode::Enter => match self.dialog.get() {
                Dialog::InsertPicker(target) => {
                    self.select_insert_kind(target, self.menu_choice.get())
                }
                Dialog::ClapPicker(target) => self.select_clap(target, self.menu_choice.get()),
                _ => {}
            },
            KeyCode::Escape => self.dialog.set(Dialog::None),
            _ => {}
        }
        true
    }
    pub(super) fn open_clap_picker(&self, target: RoutingTarget) {
        if self.busy() {
            return;
        }
        self.clear_control_focus();
        *self.plugin_catalog.borrow_mut() = plugins::scan_installed();
        self.menu_choice.set(0);
        self.plugin_query.set(String::new());
        self.dialog_error.set(String::new());
        self.dialog.set(Dialog::ClapPicker(target));
    }
    pub(super) fn select_clap(&self, target: RoutingTarget, index: usize) {
        if self.busy() {
            return;
        }
        let catalog = self.plugin_catalog.borrow();
        if index == catalog.effects.len() {
            drop(catalog);
            self.open_clap_picker(target);
            return;
        }
        let Some(choice) = catalog.effects.get(index).cloned() else {
            self.dialog.set(Dialog::None);
            return;
        };
        drop(catalog);
        match plugins::load_installed(&choice) {
            Ok(plugin) => {
                self.dialog.set(Dialog::None);
                self.add_insert(target, InsertKind::Clap { plugin });
            }
            Err(error) => self
                .dialog_error
                .set(format!("Could not load {}: {error}", choice.name)),
        }
    }
    pub(super) fn submit_clap_parameters(&self, target: RoutingTarget, slot: usize) {
        let plugin = target
            .get(&self.model.borrow().project)
            .and_then(|r| r.inserts.get(slot))
            .and_then(|i| {
                if let InsertKind::Clap { plugin } = &i.kind {
                    Some(plugin.clone())
                } else {
                    None
                }
            });
        let Some(mut plugin) = plugin else {
            return;
        };
        let values = self
            .plugin_fields
            .borrow()
            .iter()
            .map(|(id, text)| (*id, text.get()))
            .collect::<Vec<_>>();
        let mut edits = Vec::new();
        for (id, text) in values {
            let Some(parameter) = plugin.parameters.iter().find(|p| p.id == id) else {
                continue;
            };
            let Some(value) = text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= parameter.min && *v <= parameter.max)
            else {
                self.dialog_error.set(format!(
                    "{} must be between {} and {}",
                    parameter.name, parameter.min, parameter.max
                ));
                return;
            };
            if value != parameter.value {
                edits.push((id, value));
            }
        }
        if edits.is_empty() {
            self.dialog.set(Dialog::None);
            return;
        }
        // Prepare state on a separate inactive instance on the UI thread.
        // Only a successful routing commit replaces the active graph; transport continues.
        // Failure preserves saved state, history, and ongoing playback.
        match plugins::set_parameters(&plugin, &edits) {
            Ok(updated) => plugin = updated,
            Err(error) => {
                self.dialog_error
                    .set(format!("Could not update the plug-in: {error}"));
                return;
            }
        }
        self.dialog.set(Dialog::None);
        self.routing_edit(target, "Edit plug-in parameters", |routing| {
            routing
                .inserts
                .get_mut(slot)
                .ok_or("Insert no longer exists")?
                .kind = InsertKind::Clap { plugin };
            Ok(())
        });
    }
}
