//! Native channel-strip routing editor. Accepted edits keep the output running.
use super::*;
use resonara_core::{ChannelRouting, Destination, Insert, InsertKind, Send};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum RoutingTarget {
    Track(usize),
    Bus(BusId),
    /// The stereo output.
    Master,
}
impl RoutingTarget {
    pub(super) fn get(self, project: &Project) -> Option<&ChannelRouting> {
        match self {
            Self::Track(index) => project.tracks.get(index).map(|t| &t.routing),
            Self::Bus(id) => project.bus(id).map(|b| &b.routing),
            Self::Master => Some(&project.master_routing),
        }
    }
    /// The place in the order of `Project::channel_routings`.
    pub(super) fn channel(self, project: &Project) -> Option<usize> {
        let tracks = project.tracks.len();
        match self {
            Self::Track(index) => (index < tracks).then_some(index),
            Self::Bus(id) => Some(tracks + project.buses.iter().position(|bus| bus.id == id)?),
            Self::Master => Some(tracks + project.buses.len()),
        }
    }
    pub(super) fn get_mut(self, project: &mut Project) -> Option<&mut ChannelRouting> {
        match self {
            Self::Track(index) => project.tracks.get_mut(index).map(|t| &mut t.routing),
            Self::Bus(id) => project.bus_mut(id).map(|b| &mut b.routing),
            Self::Master => Some(&mut project.master_routing),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RoutingMenu {
    Output(RoutingTarget),
    Send(RoutingTarget),
}
#[derive(Clone)]
pub(super) struct SendControl {
    pub(super) gain: State<f32>,
    pub(super) dragging: State<bool>,
    pub(super) focused: State<bool>,
}
/// How a side-chain source is listed; no two sources have the same name.
pub(super) fn sidechain_name(
    project: &Project,
    source: resonara_core::SidechainSource,
) -> Option<String> {
    Some(match source {
        resonara_core::SidechainSource::Track(index) => {
            format!("{:02} {}", index + 1, project.tracks.get(index)?.name)
        }
        resonara_core::SidechainSource::Bus(id) => {
            format!("Bus {} · {}", id.0, project.bus(id)?.name)
        }
    })
}
impl Channel {
    pub(super) fn new(id: u64) -> Self {
        Self {
            gain: state(id, 1.),
            gain_normalized: state(id + 9, scale::gain_to_fraction(1.)),
            pan: state(id + 1, 0.),
            meter: state(id + 2, "Peak −∞ dBFS".into()),
            peak: state(id + 6, meter::StereoMeter::default()),
            focused: state(id + 7, false),
            pan_focused: state(id + 8, false),
            gain_text: state(id + 10, theme::db(1.)),
            pan_text: state(id + 11, theme::pan(0.)),
            automation: state(id + 12, resonara_core::AutomationTarget::Volume),
            parameter_text: state(id + 13, String::new()),
            dragging_gain: state(id + 3, false),
            dragging_pan: state(id + 4, false),
            canvas: SgfxCanvasHandle::new(),
            playhead_mesh: SgfxMeshHandle::new(),
            frame: state(
                id + 5,
                Arc::new(SgfxCanvasFrame::new(0, Color::TRANSPARENT)),
            ),
            mesh: SgfxMesh::new(vec![]),
        }
    }
}
impl Daw {
    pub(super) fn refresh_bus_channels(m: &mut Model) {
        while m.bus_channels.len() < m.project.buses.len() {
            let id = 1_000_000 + m.bus_channels.len() as u64 * 20;
            m.bus_channels.push(Channel::new(id));
        }
        m.bus_channels.truncate(m.project.buses.len());
        for (channel, bus) in m.bus_channels.iter().zip(&m.project.buses) {
            channel.show_level(bus.gain, bus.pan);
        }
    }
    pub(super) fn choose_bus(&self, id: BusId) {
        if self.busy() {
            return;
        }
        self.finish_mix();
        self.routing_menu.set(None);
        self.followed_send.set(None);
        let mut m = self.model.borrow_mut();
        if m.project.bus(id).is_some() {
            m.selected_bus = Some(id);
            m.clip = None;
        }
        drop(m);
        self.inspector.set(true);
        self.refresh(false);
    }
    pub(super) fn add_bus(&self) {
        self.create_aux_route(None);
    }
    /// Logic-style flow: a chosen new bus creates its receiving Aux strip in
    /// the same transaction. Aux submixes and send returns share the same DSP.
    pub(super) fn create_aux_route(&self, connection: Option<RoutingMenu>) {
        self.create_aux_route_at(connection, None);
    }
    pub(super) fn create_aux_route_at(
        &self,
        connection: Option<RoutingMenu>,
        replace_send: Option<usize>,
    ) {
        if self.busy() {
            return;
        }
        let mut project = self.model.borrow().project.clone();
        let mut number = 1;
        while project
            .buses
            .iter()
            .any(|b| b.name == format!("Aux {number}"))
        {
            number += 1;
        }
        let id = project.add_bus(format!("Aux {number}"), BusKind::Aux);
        if let Some(connection) = connection {
            let (RoutingMenu::Output(target) | RoutingMenu::Send(target)) = connection;
            let Some(routing) = target.get_mut(&mut project) else {
                return;
            };
            match connection {
                RoutingMenu::Output(_) => routing.output = Destination::Bus(id),
                RoutingMenu::Send(_) => {
                    if let Some(index) = replace_send {
                        let Some(send) = routing.sends.get_mut(index) else {
                            return;
                        };
                        send.target = id;
                    } else {
                        routing.sends.push(Send {
                            target: id,
                            gain: 0.25,
                            pre_fader: false,
                            enabled: true,
                            automation: Default::default(),
                        });
                    }
                }
            }
        }
        if let Err(error) = project.validate_routing() {
            self.status
                .set(format!("Could not add aux channel: {error}"));
            return;
        }
        self.edit("Create aux channel and bus", |m| {
            m.project = project;
            if connection.is_none() {
                m.selected_bus = Some(id);
                m.clip = None;
            }
            Ok(())
        });
        self.inspector.set(true);
    }
    pub(super) fn delete_bus(&self, id: BusId) {
        self.edit("Delete bus and repair routes", |m| {
            if !m.project.remove_bus(id) {
                return Err("Bus no longer exists".into());
            }
            m.selected_bus = None;
            m.project.validate_routing()
        });
    }
    pub(super) fn bus_mix(&self, id: BusId, gain: Option<f32>, pan: Option<f32>, toggle: bool) {
        let mut m = self.model.borrow_mut();
        if m.io.is_some() || m.picker.is_some() {
            return;
        }
        let Some(index) = m.project.buses.iter().position(|b| b.id == id) else {
            return;
        };
        if m.mixer_before.is_none() {
            m.mixer_before = Some(Self::snapshot(&m));
        }
        let bus = &mut m.project.buses[index];
        if let Some(value) = gain {
            bus.gain = value.clamp(0., 2.);
        }
        if let Some(value) = pan {
            bus.pan = value.clamp(-1., 1.);
        }
        if toggle {
            bus.mute = !bus.mute;
        }
        if let Some(audio) = &m.audio {
            if let Some(control) = audio.controls.buses.get(index) {
                control.set(&m.project.buses[index]);
            }
        }
        drop(m);
        if toggle {
            self.finish_mix();
        }
        self.refresh(false);
    }
    pub(super) fn routing_edit(
        &self,
        target: RoutingTarget,
        label: &str,
        change: impl FnOnce(&mut ChannelRouting) -> Result<()>,
    ) {
        if self.busy() {
            return;
        }
        // Build and validate a candidate before replacing the graph. No-op and
        // rejected edits leave the live stream, history and effect state alone.
        let mut candidate = self.model.borrow().project.clone();
        let Some(routing) = target.get_mut(&mut candidate) else {
            return;
        };
        let before = routing.clone();
        if let Err(error) = change(routing) {
            self.fail(format!("Could not {label}: {error}"));
            return;
        }
        if *routing == before {
            self.routing_menu.set(None);
            return;
        }
        let next = routing.clone();
        if let Err(error) = candidate.validate_routing() {
            self.fail(format!("Could not {label}: {error}"));
            return;
        }
        self.edit(label, |m| {
            *target
                .get_mut(&mut m.project)
                .ok_or("Channel no longer exists")? = next;
            Ok(())
        });
    }
    pub(super) fn set_output(&self, target: RoutingTarget, output: Destination) {
        self.routing_menu.set(None);
        if target
            .get(&self.model.borrow().project)
            .is_some_and(|r| r.output == output)
        {
            return;
        }
        self.routing_edit(target, "Change output routing", |routing| {
            routing.output = output;
            Ok(())
        });
    }
    pub(super) fn add_send(&self, target: RoutingTarget, bus: BusId) {
        self.routing_edit(target, "Add send", |routing| {
            if routing.sends.iter().any(|s| s.target == bus) {
                return Err("This channel already sends to that bus".into());
            }
            routing.sends.push(Send {
                target: bus,
                gain: 0.25,
                pre_fader: false,
                enabled: true,
                automation: Default::default(),
            });
            Ok(())
        });
    }
    pub(super) fn add_insert(&self, target: RoutingTarget, kind: InsertKind) {
        self.routing_edit(target, "Add insert", |routing| {
            routing.inserts.push(Insert {
                kind,
                bypass: false,
                sidechain: None,
                automation: Default::default(),
                bypass_automation: Default::default(),
            });
            Ok(())
        });
    }
    pub(super) fn move_insert(&self, target: RoutingTarget, index: usize, direction: isize) {
        if let Some(destination) = index.checked_add_signed(direction) {
            self.move_insert_to(target, index, destination);
        }
    }
    /// Move an insert to the place of another one in the same channel.
    pub(super) fn move_insert_to(&self, target: RoutingTarget, from: usize, to: usize) {
        let valid = target
            .get(&self.model.borrow().project)
            .is_some_and(|r| from < r.inserts.len() && to < r.inserts.len());
        if !valid {
            return;
        }
        self.routing_edit(target, "Move insert", |routing| {
            let insert = routing.inserts.remove(from);
            routing.inserts.insert(to, insert);
            Ok(())
        });
        self.follow_automated_insert(target, from, Some(to));
    }
    /// Whether automation sets a control of a channel. Tells so.
    fn channel_automated(
        &self,
        target: RoutingTarget,
        automated: resonara_core::AutomationTarget,
    ) -> bool {
        matches!(target, RoutingTarget::Track(track) if self.automated(track, automated))
    }
    pub(super) fn send_target(&self, target: RoutingTarget, index: usize) -> Option<BusId> {
        let m = self.model.borrow();
        Some(target.get(&m.project)?.sends.get(index)?.target)
    }
    /// Keep the shown automation with a send that went to another bus.
    pub(super) fn follow_automated_send(&self, target: RoutingTarget, index: usize, from: BusId) {
        use resonara_core::AutomationTarget::{SendLevel, SendMute};
        let (RoutingTarget::Track(track), Some(to)) = (target, self.send_target(target, index))
        else {
            return;
        };
        if let Some(channel) = self.model.borrow().channels.get(track) {
            match channel.automation.get() {
                SendLevel(bus) if bus == from => channel.automation.set(SendLevel(to)),
                SendMute(bus) if bus == from => channel.automation.set(SendMute(to)),
                _ => return,
            }
        }
        self.refresh(true);
    }
    pub(super) fn toggle_insert(&self, target: RoutingTarget, index: usize) {
        let bypass = resonara_core::AutomationTarget::Bypass { insert: index };
        if self.channel_automated(target, bypass) {
            return;
        }
        self.routing_edit(target, "Bypass insert", |routing| {
            let insert = routing
                .inserts
                .get_mut(index)
                .ok_or("Insert no longer exists")?;
            insert.bypass = !insert.bypass;
            Ok(())
        });
    }
    pub(super) fn remove_insert(&self, target: RoutingTarget, index: usize) {
        self.routing_edit(target, "Remove insert", |routing| {
            if index >= routing.inserts.len() {
                return Err("Insert no longer exists".into());
            }
            routing.inserts.remove(index);
            Ok(())
        });
        self.follow_automated_insert(target, index, None);
    }
    /// Keep the shown automation with the insert it belongs to.
    fn follow_automated_insert(&self, target: RoutingTarget, from: usize, to: Option<usize>) {
        let RoutingTarget::Track(track) = target else {
            return;
        };
        if let Some(channel) = self.model.borrow().channels.get(track) {
            let shown = channel.automation.get();
            channel
                .automation
                .set(automation::follow_insert(shown, from, to));
        }
        self.refresh(true);
    }
    pub(super) fn edit_insert_value(&self, target: RoutingTarget, index: usize) {
        if self.busy() {
            return;
        }
        let m = self.model.borrow();
        let Some(insert) = target.get(&m.project).and_then(|r| r.inserts.get(index)) else {
            return;
        };
        let value = insert_input(&insert.kind);
        self.routing_value.set(value);
        self.dialog_error.set(String::new());
        self.routing_menu.set(None);
        self.dialog.set(Dialog::InsertValue(target, index));
    }
    pub(super) fn submit_insert_value(&self, target: RoutingTarget, index: usize) {
        let kind = target
            .get(&self.model.borrow().project)
            .and_then(|r| r.inserts.get(index))
            .map(|i| i.kind.clone());
        if kind
            .as_ref()
            .is_some_and(|kind| self.routing_value.get().trim() == insert_input(kind))
        {
            self.dialog.set(Dialog::None);
            return;
        }
        let parsed = parse_insert(kind, &self.routing_value.get());
        match parsed {
            Ok(kind) => {
                self.dialog.set(Dialog::None);
                self.routing_edit(target, "Set insert parameter", |routing| {
                    routing
                        .inserts
                        .get_mut(index)
                        .ok_or("Insert no longer exists")?
                        .kind = kind;
                    Ok(())
                });
            }
            Err(error) => self.dialog_error.set(error.into()),
        }
    }
    pub(super) fn toggle_routing_menu(&self, menu: RoutingMenu) {
        if self.busy() {
            return;
        }
        self.open_menu_here();
        self.routing_menu
            .set(if self.routing_menu.get() == Some(menu) {
                None
            } else {
                Some(menu)
            });
    }
    pub(super) fn send_control(
        &self,
        target: RoutingTarget,
        index: usize,
        gain: f32,
    ) -> SendControl {
        let mut controls = self.send_controls.borrow_mut();
        let control = controls
            .entry((target, index))
            .or_insert_with(|| SendControl {
                gain: State::new(scarlet_ui::state::generate_state_id(), gain),
                dragging: State::new(scarlet_ui::state::generate_state_id(), false),
                focused: State::new(scarlet_ui::state::generate_state_id(), false),
            });
        control.gain.set(gain);
        control.clone()
    }
    pub(super) fn send_gain(&self, target: RoutingTarget, index: usize, value: f32) {
        if !value.is_finite() || self.busy() {
            return;
        }
        if let Some(bus) = self.send_target(target, index)
            && self.channel_automated(target, resonara_core::AutomationTarget::SendLevel(bus))
        {
            return;
        }
        let value = value.clamp(0., 2.);
        let mut m = self.model.borrow_mut();
        let Some(previous) = target
            .get(&m.project)
            .and_then(|r| r.sends.get(index))
            .map(|s| s.gain)
        else {
            return;
        };
        if previous == value {
            return;
        }
        let control_index = match target {
            RoutingTarget::Track(track) => m.project.send_control_index(Some(track), None, index),
            RoutingTarget::Bus(bus) => m.project.send_control_index(None, Some(bus), index),
            RoutingTarget::Master => None,
        };
        if m.mixer_before.is_none() {
            m.mixer_before = Some(Self::snapshot(&m));
        }
        target.get_mut(&mut m.project).unwrap().sends[index].gain = value;
        if let Some(control) = m
            .audio
            .as_ref()
            .and_then(|a| control_index.and_then(|i| a.controls.send_gains.get(i)))
        {
            control.store(value.to_bits(), Ordering::Relaxed);
        }
        drop(m);
        if let Some(control) = self.send_controls.borrow().get(&(target, index)) {
            control.gain.set(value);
        }
        self.changed();
    }
    pub(super) fn edit_send(&self, target: RoutingTarget, index: usize, action: SendEdit) {
        if matches!(action, SendEdit::Enable)
            && let Some(bus) = self.send_target(target, index)
            && self.channel_automated(target, resonara_core::AutomationTarget::SendMute(bus))
        {
            return;
        }
        self.routing_edit(target, "Edit send", |routing| {
            let send = routing
                .sends
                .get_mut(index)
                .ok_or("Send no longer exists")?;
            match action {
                SendEdit::Enable => send.enabled = !send.enabled,
                SendEdit::PrePost => send.pre_fader = !send.pre_fader,
                SendEdit::Remove => {
                    routing.sends.remove(index);
                }
            }
            Ok(())
        });
    }
}
#[derive(Clone, Copy)]
pub(super) enum SendEdit {
    Enable,
    PrePost,
    Remove,
}
pub(super) fn destination_name(project: &Project, destination: Destination) -> String {
    match destination {
        Destination::Master => "Stereo Out".into(),
        Destination::Bus(id) => project.bus(id).map_or_else(
            || "Missing bus".into(),
            |b| format!("Bus {} → {}", id.0, b.name),
        ),
    }
}
fn parse_insert(
    kind: Option<InsertKind>,
    value: &str,
) -> std::result::Result<InsertKind, &'static str> {
    match kind {
        Some(InsertKind::Gain { .. }) => value
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && (-120. ..=12.).contains(v))
            .map(|db| InsertKind::Gain {
                gain: if db <= -120. {
                    0.
                } else {
                    10f32.powf(db / 20.)
                },
            })
            .ok_or("Enter a finite gain between −120 and +12 dB"),
        Some(InsertKind::OnePole { .. }) => value
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && (0. ..=0.9999).contains(v))
            .map(|coefficient| InsertKind::OnePole { coefficient })
            .ok_or("Enter a coefficient between 0 and 0.9999"),
        Some(InsertKind::Delay { .. }) => value
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|v| (1..=1_000_000).contains(v))
            .map(|frames| InsertKind::Delay { frames })
            .ok_or("Enter an integer between 1 and 1,000,000 samples"),
        Some(InsertKind::Clap { .. }) => Err("Use the CLAP parameter editor"),
        None => Err("Insert no longer exists"),
    }
}

fn insert_input(kind: &InsertKind) -> String {
    match *kind {
        InsertKind::Gain { gain } => {
            if gain > 0. {
                format!("{:.2}", 20. * gain.log10())
            } else {
                "-120".into()
            }
        }
        InsertKind::OnePole { coefficient } => format!("{coefficient:.4}"),
        InsertKind::Delay { frames } => frames.to_string(),
        InsertKind::Clap { .. } => String::new(),
    }
}

pub(super) fn send_level_text(gain: f32) -> String {
    if gain <= 0.00001 {
        "−∞".into()
    } else {
        format!("{:.1}", 20. * gain.log10())
    }
}
