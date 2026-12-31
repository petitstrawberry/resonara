mod animation;
mod meter;
mod native_editor;
mod profiling;
mod scale;
#[cfg(test)]
mod tests;
mod theme;
mod timeline;
#[cfg(target_os = "macos")]
mod title_bar;
#[cfg(target_os = "macos")]
mod trackpad;
mod ui;
#[cfg(test)]
mod ui_tests;
mod wave;
mod widgets;
mod workbench;
use resonara_core::{BusId, BusKind, ExportFormat, SampleDepth};
use routing::{RoutingMenu, RoutingTarget};
use workbench::{RulerDrag, TrackMenu};

use resonara_core::{Clip, Project, Result};
#[cfg(not(test))]
use resonara_platform::Audio;
use scarlet_ui::{
    WindowContext, WindowId,
    event::{Event, KeyCode, KeyEvent, MouseButton, MouseEvent},
    file_dialog::{
        FileDialog, FileDialogError, FileDialogFilter, FileDialogHandle, FileDialogMode,
        FileDialogOutcome, FileDialogResult,
    },
    prelude::*,
    vstack,
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, atomic::Ordering, mpsc},
    time::Instant,
};
#[cfg(test)]
use tests::TestAudio as Audio;
use ui::*;
macro_rules! row { ($($v:expr),* $(,)?) => { HStack::new(Children(vec![$(Box::new($v) as Box<dyn View>),*])) }; }
mod arrange;
mod automation;
mod commands;
mod dialogs;
mod insert_editor;
mod inspector;
mod lower_panel;
mod mixer;
mod rack;
mod region_audio_edits;
mod region_editor;
mod region_editor_menu;
mod region_processing;
mod routing;
mod selection;
mod send_editor;
mod shell;

#[derive(Clone)]
struct Snapshot {
    project: Project,
    selected: usize,
    selected_bus: Option<BusId>,
    clip: Option<usize>,
    version: u64,
    path: Option<PathBuf>,
}
struct History {
    state: Snapshot,
    label: String,
    restore_path: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum FileAction {
    Import,
    Open,
    Save,
    Export,
}
#[derive(Clone, PartialEq)]
enum Dialog {
    None,
    File(FileAction),
    Native(FileAction),
    ExportFormat,
    ConfirmOpen,
    ConfirmClose,
    Help,
    InsertValue(RoutingTarget, usize),
    InsertPicker(RoutingTarget),
    ClapEditor(RoutingTarget, usize),
    ClapPicker(RoutingTarget),
    /// Of an insert of a track, for its automation.
    ParameterPicker(usize, usize, usize),
    SendPicker(RoutingTarget, Option<usize>),
    SidechainPicker(RoutingTarget, usize),
    SendActions(RoutingTarget, usize),
    SendLevel(RoutingTarget, usize),
}
#[derive(Clone)]
struct FileEntry {
    name: String,
    path: PathBuf,
    directory: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum DragMode {
    Move,
    Left,
    Right,
}
struct Drag {
    track: usize,
    clip: usize,
    x: f32,
    original: Clip,
    before: Snapshot,
    mode: DragMode,
    moved: bool,
    /// The regions that move, and which of them is held.
    group: Vec<resonara_core::RegionId>,
    held: usize,
    copied: bool,
}
struct Channel {
    gain: State<f32>,
    gain_normalized: State<f32>,
    pan: State<f32>,
    meter: State<String>,
    peak: State<meter::StereoMeter>,
    focused: State<bool>,
    pan_focused: State<bool>,
    gain_text: State<String>,
    pan_text: State<String>,
    /// The value of the automated parameter that the arrangement shows.
    parameter_text: State<String>,
    /// Which automation the arrangement shows over the regions.
    automation: State<resonara_core::AutomationTarget>,
    /// The lanes under the track.
    lanes: RefCell<Vec<automation::Lane>>,
    dragging_gain: State<bool>,
    dragging_pan: State<bool>,
    canvas: SgfxCanvasHandle,
    playhead_mesh: SgfxMeshHandle,
    frame: State<Arc<SgfxCanvasFrame>>,
    mesh: Arc<SgfxMesh>,
}
struct IoResult {
    action: FileAction,
    path: PathBuf,
    version: u64,
    result: std::result::Result<Option<Project>, String>,
    format: ExportFormat,
    clipped: u64,
}
struct Model {
    project: Project,
    audio: Option<Audio>,
    // Keep stopped native editor/DSP sessions alive for resume, and retain
    // naturally finished outputs for SAS's separately queued hardware tail.
    retired_audio: Option<Audio>,
    selected: usize,
    selected_bus: Option<BusId>,
    clip: Option<usize>,
    /// All selected regions, if they are more than `clip`.
    group: Vec<resonara_core::RegionId>,
    undo: Vec<History>,
    redo: Vec<History>,
    version: u64,
    saved_version: u64,
    next_version: u64,
    drag: Option<Drag>,
    mixer_before: Option<Snapshot>,
    peaks: wave::Peaks,
    channels: Vec<Channel>,
    bus_channels: Vec<Channel>,
    io: Option<mpsc::Receiver<IoResult>>,
    picker: Option<(FileAction, FileDialogHandle)>,
    current_path: Option<PathBuf>,
}
#[derive(Clone)]
struct Daw {
    model: Rc<RefCell<Model>>,
    revision: State<u64>,
    size: State<Size>,
    arrangement_size: State<Size>,
    status: State<String>,
    clock: State<String>,
    time_format: State<timeline::Format>,
    tempo_input: State<String>,
    signature_input: State<String>,
    track_menu: State<Option<TrackMenu>>,
    menu_choice: State<usize>,
    routing_menu: State<Option<RoutingMenu>>,
    /// Where the controls of this copy are, and where the open menu belongs. The
    /// same channel can be in several places.
    place: mixer::Place,
    menu_place: Arc<std::sync::Mutex<mixer::Place>>,
    mixer_size: State<Size>,
    routing_value: State<String>,
    plugin_fields: Rc<RefCell<Vec<(u32, State<String>)>>>,
    plugin_knobs: Rc<RefCell<Vec<(u32, widgets::knob::ParameterRange)>>>,
    plugin_catalog: Rc<RefCell<resonara_core::plugins::ClapCatalog>>,
    native_editor: Rc<RefCell<Option<(RoutingTarget, usize, resonara_core::plugins::ClapEditor)>>>,
    native_edit_group: Rc<Cell<bool>>,
    native_edit_time: Rc<Cell<Instant>>,
    send_controls:
        Rc<RefCell<std::collections::HashMap<(RoutingTarget, usize), routing::SendControl>>>,
    follow_playhead: State<bool>,
    follow_suspended: Rc<Cell<bool>>,
    ruler_drag: Rc<RefCell<Option<RulerDrag>>>,
    metronome: State<bool>,
    cursor: State<String>,
    range_end: State<String>,
    track_name: State<String>,
    master: State<f32>,
    master_dragging: State<bool>,
    master_peak: State<meter::StereoMeter>,
    master_meter: State<String>,
    dialog: State<Dialog>,
    automation_shown: State<bool>,
    /// The track whose automated value is being chosen.
    automation_choice: State<Option<(usize, usize)>>,
    /// The project frame whose automation the controls show, and the switches
    /// that it sets there.
    automation_frame: Rc<Cell<f64>>,
    automation_switches: Rc<RefCell<Vec<bool>>>,
    point_drag: Rc<RefCell<Option<automation::PointDrag>>>,
    /// The last press made a point, which a double click then keeps.
    point_made: Rc<Cell<bool>>,
    export_depth: State<SampleDepth>,
    export_dither: State<bool>,
    path: State<String>,
    filename: State<String>,
    files: State<Vec<FileEntry>>,
    file_selected: State<Option<usize>>,
    dialog_error: State<String>,
    inspector: State<bool>,
    inspector_details: State<bool>,
    inspector_fader_focus: State<bool>,
    inspector_pan_focus: State<bool>,
    inspector_fraction: State<f32>,
    /// The share of the details above the strips of the inspector, 0 at first.
    inspector_split: State<f32>,
    /// The send whose receiver the inspector shows beside its channel. Without
    /// one it shows the output of the channel.
    followed_send: State<Option<(RoutingTarget, BusId)>>,
    panel_fraction: State<f32>,
    /// The height of the work area when the arrangement was measured last.
    panel_basis: Rc<Cell<f32>>,
    panel_visible: State<bool>,
    panel_tab: State<usize>,
    region_editor: Rc<region_editor::RegionEditor>,
    region_job: Rc<RefCell<Option<region_processing::RegionJob>>>,
    snap: State<bool>,
    tool: State<selection::Tool>,
    /// The tool while Command is held.
    command_tool: State<selection::Tool>,
    /// The open menu of the tools: whether it is the one for Command.
    tool_menu: State<Option<bool>>,
    /// Track and time where a click would split, while a click does that.
    cut: State<Option<(usize, f64)>>,
    marquee: State<Option<selection::Marquee>>,
    marquee_drag: Rc<RefCell<Option<selection::MarqueeDrag>>>,
    region_copy: Rc<RefCell<Option<resonara_core::RegionCopy>>>,
    /// The track and the distance at which the pointer is.
    hovered: Rc<Cell<Option<(usize, f32)>>>,
    /// The loop as it is shown; the project has the one that plays.
    cycle: State<Option<resonara_core::Cycle>>,
    cycle_drag: Rc<Cell<Option<selection::CycleDrag>>>,
    /// Height of a track.
    row: State<f32>,
    pointer: ui::Pointer,
    view_start: State<f64>,
    view_span: State<f64>,
    focus: State<bool>,
    /// Whether Space plays, whichever button has the focus.
    space_plays: Rc<Cell<bool>>,
    /// Space is held after it played or stopped.
    space_held: Rc<Cell<bool>>,
    window_id: Rc<Cell<Option<WindowId>>>,
    close_after_save: Rc<Cell<bool>>,
    open_after_save: Rc<Cell<bool>>,
    last_meter: Rc<Cell<Instant>>,
    playhead: State<f64>,
    last_playhead: Rc<Cell<Instant>>,
    last_frame: Rc<Cell<u64>>,
    profiler: Rc<RefCell<profiling::Profiler>>,
    ticker: Rc<RefCell<Option<scarlet_ui::TimerHandle>>>,
    /// The colors of the timeline in the palette of the window, and whether
    /// they changed since the waveforms were drawn.
    wave_colors: Rc<Cell<wave::WaveColors>>,
    wave_colors_changed: Rc<Cell<bool>>,
    toasts: State<Vec<Toast>>,
    /// Dropped files that wait for the one before them.
    imports: Rc<RefCell<std::collections::VecDeque<PathBuf>>>,
    /// Whether files are held over the arrangement.
    files_over: State<bool>,
    /// The track that a dragged one would be moved to.
    track_over: State<Option<usize>>,
    plugin_query: State<String>,
    /// Set by a press on the header, for the window to be moved.
    move_window: Rc<Cell<bool>>,
    file_menu: State<bool>,
    format_menu: State<bool>,
}
fn state<T: 'static>(id: u64, value: T) -> State<T> {
    State::new(StateId::new(id as u32), value)
}
impl Daw {
    fn new(project: Project) -> Self {
        let span = (project.duration() as f64 / project.sample_rate as f64 * 1.20).max(5.);
        let master = project.master;
        let s = Self {
            model: Rc::new(RefCell::new(Model {
                project,
                audio: None,
                retired_audio: None,
                selected: 0,
                selected_bus: None,
                clip: None,
                group: vec![],
                undo: vec![],
                redo: vec![],
                version: 1,
                saved_version: 1,
                next_version: 2,
                drag: None,
                mixer_before: None,
                peaks: wave::Peaks::default(),
                channels: vec![],
                bus_channels: vec![],
                io: None,
                picker: None,
                current_path: None,
            })),
            revision: state(1, 0),
            size: state(2, Size::new(1280., 790.)),
            arrangement_size: state(3, Size::new(1044., 420.)),
            status: state(
                4,
                "Ready · select a region, drag to move, or drag an edge to trim".into(),
            ),
            clock: state(5, "00:00.000".into()),
            time_format: state(30, timeline::Format::Bars),
            tempo_input: state(31, String::new()),
            signature_input: state(35, String::new()),
            track_menu: state(32, None),
            menu_choice: state(33, 0),
            routing_menu: state(37, None),
            place: mixer::Place::Inspector,
            menu_place: Arc::new(std::sync::Mutex::new(mixer::Place::Inspector)),
            mixer_size: state(53, mixer::WINDOW),
            routing_value: state(38, String::new()),
            plugin_fields: Rc::new(RefCell::new(vec![])),
            plugin_knobs: Rc::new(RefCell::new(vec![])),
            plugin_catalog: Rc::new(RefCell::new(Default::default())),
            native_editor: Rc::new(RefCell::new(None)),
            native_edit_group: Rc::new(Cell::new(false)),
            native_edit_time: Rc::new(Cell::new(Instant::now())),
            send_controls: Rc::new(RefCell::new(std::collections::HashMap::new())),
            follow_playhead: state(34, false),
            follow_suspended: Rc::new(Cell::new(false)),
            ruler_drag: Rc::new(RefCell::new(None)),
            metronome: state(36, false),
            cursor: state(6, "0.000".into()),
            range_end: state(7, "1.000".into()),
            track_name: state(8, String::new()),
            master: state(9, master),
            master_dragging: state(10, false),
            master_peak: state(25, meter::StereoMeter::default()),
            master_meter: state(28, meter::StereoMeter::default().summary()),
            dialog: state(11, Dialog::None),
            automation_shown: state(60, false),
            automation_choice: state(61, None),
            automation_frame: Rc::default(),
            automation_switches: Rc::default(),
            point_drag: Rc::default(),
            point_made: Rc::default(),
            export_depth: state(58, ExportFormat::default().depth),
            export_dither: state(59, ExportFormat::default().dither),
            path: state(12, String::new()),
            filename: state(13, String::new()),
            files: state(14, vec![]),
            file_selected: state(15, None),
            dialog_error: state(16, String::new()),
            inspector: state(17, true),
            inspector_details: state(39, false),
            inspector_fader_focus: state(40, false),
            inspector_pan_focus: state(41, false),
            inspector_fraction: state(26, 0.185),
            inspector_split: state(56, 0.),
            followed_send: state(57, None),
            panel_fraction: state(27, 0.),
            panel_basis: Rc::default(),
            panel_visible: state(18, true),
            panel_tab: state(42, lower_panel::PanelTab::Mixer as usize),
            region_editor: Rc::new(region_editor::RegionEditor::new()),
            region_job: Rc::new(RefCell::new(None)),
            snap: state(19, true),
            tool: state(20, selection::Tool::Pointer),
            command_tool: state(54, selection::Tool::Scissors),
            tool_menu: state(55, None),
            cut: state(49, None),
            marquee: state(50, None),
            marquee_drag: Rc::default(),
            region_copy: Rc::default(),
            hovered: Rc::default(),
            cycle: state(51, None),
            cycle_drag: Rc::default(),
            row: state(52, theme::ROW),
            pointer: Rc::default(),
            view_start: state(21, 0.),
            view_span: state(22, span),
            focus: state(23, false),
            space_plays: Rc::new(Cell::new(true)),
            space_held: Rc::default(),
            window_id: Rc::new(Cell::new(None)),
            close_after_save: Rc::new(Cell::new(false)),
            open_after_save: Rc::new(Cell::new(false)),
            last_meter: Rc::new(Cell::new(Instant::now())),
            playhead: state(29, 0.),
            last_playhead: Rc::new(Cell::new(Instant::now())),
            last_frame: Rc::new(Cell::new(0)),
            profiler: Rc::new(RefCell::new(profiling::Profiler::from_env())),
            ticker: Rc::new(RefCell::new(None)),
            wave_colors: Rc::new(Cell::new(wave::WaveColors::default())),
            wave_colors_changed: Rc::new(Cell::new(false)),
            toasts: state(43, vec![]),
            imports: Rc::default(),
            files_over: state(44, false),
            track_over: state(45, None),
            plugin_query: state(46, String::new()),
            move_window: Rc::default(),
            file_menu: state(47, false),
            format_menu: state(48, false),
        };
        s.refresh(true);
        s
    }
    fn snapshot(m: &Model) -> Snapshot {
        Snapshot {
            project: m.project.clone(),
            selected: m.selected,
            selected_bus: m.selected_bus,
            clip: m.clip,
            version: m.version,
            path: m.current_path.clone(),
        }
    }
    fn restore(m: &mut Model, s: Snapshot) {
        m.project = s.project;
        m.selected_bus = s.selected_bus.filter(|id| m.project.bus(*id).is_some());
        m.selected = s.selected.min(m.project.tracks.len().saturating_sub(1));
        m.clip = s.clip.filter(|i| {
            m.project
                .tracks
                .get(m.selected)
                .is_some_and(|t| *i < t.clips.len())
        });
        m.group.clear();
        m.version = s.version;
        m.current_path = s.path;
    }
    fn history(m: &mut Model, before: Snapshot, label: &str) {
        m.undo.push(History {
            state: before,
            label: label.into(),
            restore_path: false,
        });
        if m.undo.len() > 100 {
            m.undo.remove(0);
        }
        m.redo.clear();
        m.version = m.next_version;
        m.next_version += 1;
    }
    fn changed(&self) {
        self.revision.update(|v| *v = v.wrapping_add(1));
    }
    fn dirty(&self) -> bool {
        let m = self.model.borrow();
        m.version != m.saved_version
    }
    fn seconds(&self, s: &str) -> Result<u64> {
        let v: f64 = s.parse()?;
        if !v.is_finite() || !(0.0..=86400.).contains(&v) {
            return Err("Time must be between 0 and 86400 seconds".into());
        }
        Ok((v * self.model.borrow().project.sample_rate as f64).round() as u64)
    }
    fn submit_tempo(&self) {
        let parsed = self
            .tempo_input
            .get()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && (20.0..=400.0).contains(v));
        let Some(tempo) = parsed else {
            self.fail("Enter a BPM between 20 and 400");
            self.tempo_input
                .set(format!("{}", self.model.borrow().project.tempo));
            return;
        };
        if self.model.borrow().project.tempo != tempo {
            self.edit("Set tempo", |m| {
                m.project.tempo = tempo;
                Ok(())
            });
        } else {
            self.tempo_input.set(format!("{tempo}"));
        }
    }
    fn submit_signature(&self) {
        let text = self.signature_input.get();
        let parsed = text
            .trim()
            .split_once('/')
            .and_then(|(n, d)| {
                Some(resonara_core::TimeSignature {
                    numerator: n.trim().parse().ok()?,
                    denominator: d.trim().parse().ok()?,
                })
            })
            .filter(|m| m.valid());
        if let Some(meter) = parsed {
            if self.model.borrow().project.time_signature != meter {
                self.edit("Set time signature", |m| {
                    m.project.time_signature = meter;
                    Ok(())
                });
            } else {
                self.signature_input
                    .set(format!("{}/{}", meter.numerator, meter.denominator));
            }
        } else {
            self.fail("Meter: 1–32 beats, denominator 1, 2, 4, 8, 16 or 32");
            let meter = self.model.borrow().project.time_signature;
            self.signature_input
                .set(format!("{}/{}", meter.numerator, meter.denominator));
        }
    }
    fn refresh(&self, waveforms: bool) {
        let mut m = self.model.borrow_mut();
        self.tempo_input.set(format!("{}", m.project.tempo));
        self.signature_input.set(format!(
            "{}/{}",
            m.project.time_signature.numerator, m.project.time_signature.denominator
        ));
        self.clock.set(self.time_format.get().position(
            self.playhead.get(),
            m.project.tempo,
            m.project.sample_rate,
            m.project.time_signature,
        ));
        m.selected = m.selected.min(m.project.tracks.len().saturating_sub(1));
        m.selected_bus = m.selected_bus.filter(|id| m.project.bus(*id).is_some());
        if let Some(bus) = m.selected_bus.and_then(|id| m.project.bus(id)) {
            self.track_name.set(bus.name.clone());
        } else if let Some(t) = m.project.tracks.get(m.selected) {
            self.track_name.set(t.name.clone());
        } else {
            self.track_name.set(String::new());
        }
        self.master.set(m.project.master);
        let len = m.project.tracks.len();
        while m.channels.len() < len {
            let i = m.channels.len();
            let id = 1000 + i as u64 * 20;
            m.channels.push(Channel::new(id));
        }
        m.channels.truncate(len);
        self.place_automation(&m, self.playhead.get());
        for i in 0..len {
            let frame = self.playhead.get() * f64::from(m.project.sample_rate);
            m.channels[i].show_track(&m.project.tracks[i], frame);
        }
        Self::refresh_bus_channels(&mut m);
        self.refresh_cycle(&m);
        if waveforms {
            if self.profiler.borrow().active() {
                self.profiler.borrow_mut().waveform_refreshes += 1;
            }
            let width = self.timeline_width();
            let start = self.view_start.get();
            let span = self.view_span.get();
            let chosen = m.chosen();
            let Model {
                project,
                peaks,
                channels,
                ..
            } = &mut *m;
            peaks.retain(&project.tracks);
            for (i, t) in project.tracks.iter().enumerate() {
                let selected: Vec<_> = chosen
                    .iter()
                    .filter(|id| id.0 == i)
                    .map(|id| id.1)
                    .collect();
                channels[i].mesh = wave::base(
                    t,
                    i,
                    &selected,
                    width,
                    self.row.get(),
                    start,
                    span,
                    self.time_format.get().step(
                        span,
                        project.tempo,
                        project.sample_rate,
                        project.time_signature,
                    ),
                    project.sample_rate,
                    peaks,
                    channels[i].mesh.handle(),
                    self.last_frame.get().wrapping_add(1),
                    &self.wave_colors.get(),
                );
            }
        }
        drop(m);
        self.update_frames();
        self.refresh_region_editor();
        self.changed();
    }
    fn animate_playhead(&self, position: f64) {
        if self.playhead.get() != position {
            self.playhead.set(position);
        }
        let m = self.model.borrow();
        let clock = self.time_format.get().position(
            position,
            m.project.tempo,
            m.project.sample_rate,
            m.project.time_signature,
        );
        if self.clock.get() != clock {
            self.clock.set(clock);
        }
        self.follow_automation(&m, position);
        drop(m);
        self.follow_position(position);
        if self.profiler.borrow().active() {
            self.profiler.borrow_mut().playhead_updates += 1;
        }
    }
    fn update_frames(&self) {
        let m = self.model.borrow();
        let width = self.timeline_width();
        let rev = self.last_frame.get().wrapping_add(1);
        self.last_frame.set(rev);
        for (i, c) in m.channels.iter().enumerate() {
            c.frame.set(wave::frame(
                c.mesh.clone(),
                width,
                self.row.get(),
                self.view_start.get(),
                self.view_span.get(),
                -1.,
                i == m.selected,
                rev,
                c.playhead_mesh,
                &self.wave_colors.get(),
            ));
        }
    }
    fn finish_mix(&self) {
        let mut m = self.model.borrow_mut();
        if let Some(before) = m.mixer_before.take() {
            let changed = before
                .project
                .buses
                .iter()
                .zip(&m.project.buses)
                .any(|(a, b)| {
                    a.gain != b.gain
                        || a.pan != b.pan
                        || a.mute != b.mute
                        || a.routing.sends != b.routing.sends
                })
                || before.project.master != m.project.master
                || before
                    .project
                    .tracks
                    .iter()
                    .zip(&m.project.tracks)
                    .any(|(a, b)| {
                        a.gain != b.gain
                            || a.pan != b.pan
                            || a.mute != b.mute
                            || a.routing.sends != b.routing.sends
                            || a.solo != b.solo
                    });
            if changed {
                Self::history(&mut m, before, "Mixer change");
            }
        }
        drop(m);
        self.changed();
    }
    fn edit(&self, label: &str, f: impl FnOnce(&mut Model) -> Result<()>) {
        self.region_editor.menu.set(None);
        self.poll_native_editors(true);
        self.native_edit_group.set(false);
        self.track_menu.set(None);
        self.routing_menu.set(None);
        if self.busy() {
            return;
        }
        self.finish_mix();
        let mut m = self.model.borrow_mut();
        // Retain a stopped editor across unrelated edits. Its slot is scoped to
        // this project layout, so invalidate it if the edit replaces that insert.
        let editor_insert = self
            .native_editor
            .borrow()
            .as_ref()
            .map(|(target, slot, _)| {
                (
                    *target,
                    *slot,
                    target
                        .get(&m.project)
                        .and_then(|r| r.inserts.get(*slot))
                        .map(|i| i.kind.clone()),
                )
            });
        let before = Self::snapshot(&m);
        let mut failed = None;
        // A group is made of places, which most edits change.
        let group = std::mem::take(&mut m.group);
        match f(&mut m).and_then(|()| Self::sync_audio(&mut m)) {
            Ok(()) => {
                Self::history(&mut m, before, label);
                self.status.set(Self::edit_status(&m, label.into()));
            }
            Err(e) => {
                Self::restore(&mut m, before);
                m.group = group;
                failed = Some(format!("Could not {label}: {e}"));
            }
        }
        let invalidate_editor = editor_insert.is_some_and(|(target, slot, previous)| {
            previous
                != target
                    .get(&m.project)
                    .and_then(|r| r.inserts.get(slot))
                    .map(|i| i.kind.clone())
        });
        drop(m);
        if invalidate_editor {
            // The old state was captured before the edit. Do not snapshot the
            // retired editor into a slot that now belongs to a different insert.
            self.native_editor.borrow_mut().take();
        }
        self.refresh(true);
        if let Some(message) = failed {
            self.fail(message);
        } else if label.starts_with("Delete") || label.starts_with("Remove") {
            self.offer_undo(label);
        }
    }
    fn sync_audio(m: &mut Model) -> Result<()> {
        if let Some(audio) = m.audio.as_mut().or(m.retired_audio.as_mut()) {
            audio.update(&m.project)?;
        }
        Ok(())
    }
    fn edit_status(m: &Model, label: String) -> String {
        let missing = m.audio.as_ref().map_or(0, |a| {
            a.controls.unavailable_plugins.load(Ordering::Relaxed)
        });
        if missing == 0 {
            label
        } else {
            format!("{label} · {missing} unavailable plug-in(s) bypassed")
        }
    }
    fn undo(&self, redo: bool) {
        self.poll_native_editors(true);
        self.native_edit_group.set(false);
        if self.busy() {
            return;
        }
        self.finish_mix();
        let mut m = self.model.borrow_mut();
        let item = if redo { m.redo.pop() } else { m.undo.pop() };
        if let Some(h) = item {
            let current = Self::snapshot(&m);
            let label = h.label;
            let restore_path = h.restore_path;
            let current_path = m.current_path.clone();
            let rejected = h.state.clone();
            Self::restore(&mut m, h.state);
            if !restore_path {
                m.current_path = current_path;
            }
            if let Err(error) = Self::sync_audio(&mut m) {
                Self::restore(&mut m, current);
                let item = History {
                    state: rejected,
                    label,
                    restore_path,
                };
                if redo {
                    m.redo.push(item);
                } else {
                    m.undo.push(item);
                }
                drop(m);
                self.fail(format!("Could not restore edit: {error}"));
                self.refresh(true);
                return;
            }
            let next = History {
                state: current,
                label: label.clone(),
                restore_path,
            };
            if redo {
                m.undo.push(next);
            } else {
                m.redo.push(next);
            }
            self.status.set(Self::edit_status(
                &m,
                format!("{}: {label}", if redo { "Redid" } else { "Undid" }),
            ));
        }
        drop(m);
        self.refresh(true);
    }
    fn choose(&self, index: usize, clip: Option<usize>) {
        self.routing_menu.set(None);
        self.followed_send.set(None);
        self.finish_mix();
        let mut m = self.model.borrow_mut();
        if index < m.project.tracks.len() {
            m.selected = index;
            m.selected_bus = None;
            m.clip = clip;
            m.group.clear();
        }
        drop(m);
        self.refresh(true);
    }
    fn select(&self, delta: isize) {
        let m = self.model.borrow();
        let n = m.project.tracks.len();
        let i = (m.selected as isize + delta).clamp(0, n.saturating_sub(1) as isize) as usize;
        drop(m);
        self.choose(i, None);
    }
    fn mix_normalized(&self, index: usize, position: f32) {
        self.mix(index, Some(scale::gain_from_fraction(position)), None, None);
    }
    fn mix(&self, index: usize, gain: Option<f32>, pan: Option<f32>, toggle: Option<bool>) {
        use resonara_core::AutomationTarget::{Mute, Pan, Solo, Volume};
        let gain = gain.filter(|_| !self.automated(index, Volume));
        let pan = pan.filter(|_| !self.automated(index, Pan));
        let toggle = toggle.filter(|&solo| !self.automated(index, if solo { Solo } else { Mute }));
        let mut m = self.model.borrow_mut();
        if (m.io.is_some() || m.picker.is_some()) || index >= m.project.tracks.len() {
            return;
        }
        if m.mixer_before.is_none() {
            m.mixer_before = Some(Self::snapshot(&m));
        }
        let t = &mut m.project.tracks[index];
        if let Some(v) = gain {
            t.gain = v;
        }
        if let Some(v) = pan {
            t.pan = v;
        }
        if let Some(solo) = toggle {
            if solo {
                t.solo = !t.solo;
            } else {
                t.mute = !t.mute;
            }
        }
        if let Some(a) = &m.audio {
            if let Some(c) = a.controls.tracks.get(index) {
                c.set(&m.project.tracks[index]);
            }
        }
        drop(m);
        if toggle.is_some() {
            self.finish_mix();
        }
        self.refresh(toggle.is_some());
    }
    fn master_change(&self, value: f32) {
        let mut m = self.model.borrow_mut();
        if m.io.is_some() || m.picker.is_some() {
            return;
        }
        if m.mixer_before.is_none() {
            m.mixer_before = Some(Self::snapshot(&m));
        }
        m.project.master = value;
        if let Some(a) = &m.audio {
            a.controls.master.store(value.to_bits(), Ordering::Relaxed);
        }
        drop(m);
        self.master.set(value);
        self.changed();
    }
    fn play(&self) {
        if self.model.borrow().audio.is_some() {
            self.stop_audio(true);
            return;
        }
        self.poll_native_editors(true);
        self.finish_mix();
        self.reset_meters();
        let result = self.seconds(&self.cursor.get()).and_then(|start| {
            let mut m = self.model.borrow_mut();
            if m.project.duration() == 0 && !self.metronome.get() {
                return Err("Import an audio file first, or enable the metronome".into());
            }
            let duration = m.project.duration();
            let cycle = m.project.cycle.filter(|cycle| cycle.enabled);
            let start = match cycle {
                Some(cycle) if start >= cycle.end => cycle.start,
                Some(cycle) if cycle.contains(start) => start,
                _ if duration > 0 && start >= duration => 0,
                _ => start,
            };
            let a = if let Some(mut audio) = m.retired_audio.take() {
                audio.update(&m.project)?;
                if audio.resume(start, self.metronome.get()) {
                    audio
                } else {
                    drop(audio);
                    Audio::start_with_metronome(&m.project, start, self.metronome.get())?
                }
            } else {
                Audio::start_with_metronome(&m.project, start, self.metronome.get())?
            };
            let missing = a.controls.unavailable_plugins.load(Ordering::Relaxed);
            self.status.set(if missing == 0 {
                format!("Playing · {}", a.device)
            } else {
                format!(
                    "Playing · {} · {missing} unavailable plug-in(s) bypassed",
                    a.device
                )
            });
            if missing > 0 {
                self.warn(format!(
                    "{missing} plug-in(s) are unavailable and are bypassed"
                ));
            }
            m.audio = Some(a);
            self.playhead
                .set(start as f64 / m.project.sample_rate as f64);
            self.follow_suspended.set(false);
            Ok(())
        });
        if let Err(e) = result {
            self.fail(format!("Playback unavailable: {e}"));
        }
        if self.model.borrow().audio.is_some() {
            self.animate_playhead(self.playhead.get());
        }
        self.changed();
    }
    fn toggle_metronome(&self) {
        let enabled = !self.metronome.get();
        self.metronome.set(enabled);
        if let Some(audio) = &self.model.borrow().audio {
            audio.controls.metronome.store(enabled, Ordering::Relaxed);
        }
        self.changed();
    }
    fn snap_grid_for(&self, project: &Project) -> timeline::SnapGrid {
        timeline::snap_grid(
            self.time_format.get(),
            self.view_span.get(),
            self.timeline_width(),
            project.tempo,
            project.sample_rate,
            project.time_signature,
        )
    }
    fn snap_position(&self, seconds: f64) -> f64 {
        if self.snap.get() {
            self.snap_grid_for(&self.model.borrow().project)
                .position(seconds)
        } else {
            seconds
        }
    }
    fn stop_audio(&self, message: bool) {
        self.finish_audio(message, false);
    }
    fn finish_audio(&self, message: bool, preserve_device_tail: bool) {
        self.poll_native_editors(true);
        let mut m = self.model.borrow_mut();
        if m.retired_audio
            .as_ref()
            .is_some_and(|a| !a.has_open_editors())
        {
            m.retired_audio = None;
        }
        if let Some(a) = m.audio.take() {
            let pos =
                a.controls.position.load(Ordering::Relaxed) as f64 / m.project.sample_rate as f64;
            self.playhead.set(pos);
            self.cursor.set(timeline::seconds_input(pos));
            self.clock.set(self.time_format.get().position(
                pos,
                m.project.tempo,
                m.project.sample_rate,
                m.project.time_signature,
            ));
            a.pause();
            if preserve_device_tail
                || (a.has_open_editors() && !a.controls.error.load(Ordering::Relaxed))
            {
                m.retired_audio = Some(a);
            }
        }
        if message {
            self.status.set("Stopped".into());
        }
        drop(m);
        self.update_meters(None, 0.);
        self.update_frames();
        self.changed();
    }
    fn reset_meters(&self) {
        for channel in self
            .model
            .borrow()
            .channels
            .iter()
            .chain(&self.model.borrow().bus_channels)
        {
            channel.peak.set(meter::StereoMeter::default());
            channel.meter.set(meter::StereoMeter::default().summary());
        }
        self.master_peak.set(meter::StereoMeter::default());
        self.master_meter
            .set(meter::StereoMeter::default().summary());
    }
    /// Consume independent L/R interval maxima once and update bars and text
    /// from that same snapshot. No audio callback work or locks occur here.
    fn update_meters(&self, controls: Option<&resonara_core::Controls>, elapsed: f32) {
        if self.profiler.borrow().active() {
            self.profiler.borrow_mut().meter_updates += 1;
        }
        let update = |state: &State<meter::StereoMeter>, text: &State<String>, input: [f32; 2]| {
            let old = state.get();
            let mut next = old;
            next.advance(input, elapsed);
            if next != old {
                let summary = next.summary();
                state.set(next);
                if text.get() != summary {
                    text.set(summary);
                }
            }
        };
        for (index, channel) in self.model.borrow().channels.iter().enumerate() {
            let input = controls
                .and_then(|c| c.tracks.get(index))
                .map_or([0.; 2], |track| {
                    // Retain the legacy mono telemetry field's reset semantics too.
                    track.peak.swap(0, Ordering::Relaxed);
                    [
                        f32::from_bits(track.peak_left.swap(0, Ordering::Relaxed)),
                        f32::from_bits(track.peak_right.swap(0, Ordering::Relaxed)),
                    ]
                });
            update(&channel.peak, &channel.meter, input);
        }
        for (index, channel) in self.model.borrow().bus_channels.iter().enumerate() {
            let input = controls
                .and_then(|c| c.buses.get(index))
                .map_or([0.; 2], |bus| {
                    bus.peak.swap(0, Ordering::Relaxed);
                    [
                        f32::from_bits(bus.peak_left.swap(0, Ordering::Relaxed)),
                        f32::from_bits(bus.peak_right.swap(0, Ordering::Relaxed)),
                    ]
                });
            update(&channel.peak, &channel.meter, input);
        }
        let input = controls.map_or([0.; 2], |c| {
            [
                f32::from_bits(c.master_peak_left.swap(0, Ordering::Relaxed)),
                f32::from_bits(c.master_peak_right.swap(0, Ordering::Relaxed)),
            ]
        });
        update(&self.master_peak, &self.master_meter, input);
    }
    fn seek(&self, seconds: f64) {
        let was_playing = self.model.borrow().audio.is_some();
        let seconds = seconds.max(0.);
        let direct = {
            let m = self.model.borrow();
            let start = (seconds * m.project.sample_rate as f64).round() as u64;
            if let Some(audio) = m.audio.as_ref() {
                audio.resume(start, self.metronome.get())
            } else {
                m.retired_audio
                    .as_ref()
                    .is_some_and(|audio| audio.seek(start))
            }
        };
        if !direct {
            self.stop_audio(false);
        }
        self.playhead.set(seconds);
        self.cursor.set(timeline::seconds_input(seconds));
        self.animate_playhead(seconds);
        self.update_frames();
        if was_playing && !direct {
            self.play();
        }
    }
    fn release_meters(&self, elapsed: f32) {
        let release = |state: &State<meter::StereoMeter>| {
            let old = state.get();
            let mut next = old;
            next.release(elapsed);
            if next != old {
                state.set(next);
            }
        };
        for channel in self
            .model
            .borrow()
            .channels
            .iter()
            .chain(&self.model.borrow().bus_channels)
        {
            release(&channel.peak);
        }
        release(&self.master_peak);
    }
    /// The region under a point of a track, and where a click there cuts it:
    /// on the grid if that is inside the region.
    fn cut_at(&self, index: usize, x: f32) -> Option<f64> {
        let at =
            self.view_start.get() + x as f64 / self.timeline_width() as f64 * self.view_span.get();
        let inside = |seconds: f64| {
            let m = self.model.borrow();
            let frame = (seconds * m.project.sample_rate as f64).round() as u64;
            m.project.tracks.get(index).is_some_and(|track| {
                track
                    .clips
                    .iter()
                    .any(|c| frame > c.start && frame < c.start + c.frames as u64)
            })
        };
        [self.snap_position(at), at]
            .into_iter()
            .find(|seconds| inside(at) && inside(*seconds))
    }
    /// Show where the scissors would cut, with the pointer at a distance from the
    /// left edge of a track.
    fn preview_cut(&self, pointer: Option<(usize, f32)>, tool: selection::Tool) {
        let cut = pointer
            .filter(|_| tool == selection::Tool::Scissors && !self.busy())
            .and_then(|(index, x)| Some((index, self.cut_at(index, x)?)));
        if self.cut.get() != cut {
            self.cut.set(cut);
        }
    }
    /// The pointer is over a track, or modifier keys changed there.
    fn hover_lane(&self, pointer: Option<(usize, f32)>, keys: scarlet_ui::event::KeyModifiers) {
        self.hovered.set(pointer);
        self.preview_cut(pointer, self.tool_with(keys));
    }
    /// A click that splits. The playhead and the transport stay as they are.
    fn cut_press(&self, index: usize, x: f32) {
        if self.busy() || index >= self.model.borrow().project.tracks.len() {
            return;
        }
        self.finish_mix();
        self.focus.set(true);
        let Some(seconds) = self.cut_at(index, x) else {
            self.choose(index, None);
            return;
        };
        {
            let mut m = self.model.borrow_mut();
            m.selected = index;
            m.selected_bus = None;
        }
        let rate = self.model.borrow().project.sample_rate as f64;
        self.split_at((seconds * rate).round() as u64);
    }
    fn split(&self) {
        if self.model.borrow().selected_bus.is_some() {
            return;
        }
        let at = match self.seconds(&self.cursor.get()) {
            Ok(v) => v,
            Err(e) => {
                self.fail(e.to_string());
                return;
            }
        };
        self.split_at(at);
    }
    fn split_at(&self, at: u64) {
        self.edit("Split region", |m| {
            m.project.split(m.selected, at)?;
            m.clip = m.project.tracks[m.selected]
                .clips
                .iter()
                .position(|c| c.start == at);
            Ok(())
        });
    }
    fn duplicate(&self) {
        if self.model.borrow().selected_bus.is_some() {
            self.fail("Select an audio track to duplicate");
            return;
        }
        let (lanes, at) = (self.take_lanes(), self.model.borrow().selected + 1);
        self.edit("Duplicate track", |m| {
            let mut t = m
                .project
                .tracks
                .get(m.selected)
                .ok_or("Select a track")?
                .clone();
            t.name.push_str(" copy");
            m.project.insert_track(m.selected + 1, t);
            m.selected += 1;
            m.clip = None;
            Ok(())
        });
        if self.model.borrow().project.tracks.len() > lanes.len() {
            self.place_lanes(&lanes, |i| Some(i - usize::from(i >= at)));
        }
    }
    fn delete(&self, track: bool) {
        if self.model.borrow().selected_bus.is_some() {
            self.status
                .set("Use Delete bus in the inspector to remove this bus".into());
            return;
        }
        let (lanes, at) = (self.take_lanes(), self.model.borrow().selected);
        self.edit(
            if track {
                "Delete track"
            } else {
                "Delete region"
            },
            |m| {
                let t = m
                    .project
                    .tracks
                    .get_mut(m.selected)
                    .ok_or("Select a track")?;
                if !track {
                    if let Some(i) = m.clip {
                        t.clips.remove(i);
                        m.clip = None;
                    } else {
                        return Err(
                            "Select a region, or right-click its track header to delete the track"
                                .into(),
                        );
                    }
                } else {
                    m.project.remove_track(m.selected);
                    m.selected = m.selected.min(m.project.tracks.len().saturating_sub(1));
                    m.clip = None;
                }
                Ok(())
            },
        );
        if self.model.borrow().project.tracks.len() < lanes.len() {
            self.place_lanes(&lanes, |i| Some(i + usize::from(i >= at)));
        }
    }
    fn trim_range(&self) {
        if self.model.borrow().selected_bus.is_some() {
            return;
        }
        let r = self
            .seconds(&self.cursor.get())
            .and_then(|a| self.seconds(&self.range_end.get()).map(|b| (a, b)));
        match r {
            Ok((a, b)) => self.edit("Trim track to range", |m| {
                m.project.trim(m.selected, a, b)?;
                m.clip = None;
                Ok(())
            }),
            Err(e) => self.fail(e.to_string()),
        }
    }
    /// Go to the start of the next or the previous bar.
    fn step_bar(&self, direction: f64) {
        let bar = {
            let project = &self.model.borrow().project;
            project.time_signature.beat_seconds(project.tempo)
                * f64::from(project.time_signature.numerator)
        };
        let at = self.playhead.get() / bar;
        // Just behind a bar line counts as on it.
        let next = if direction > 0. {
            (at + 1e-6).floor() + 1.
        } else {
            (at - 1e-6).ceil() - 1.
        };
        self.seek((next * bar).max(0.));
    }
    fn zoom(&self, factor: f64) {
        let old = self.view_span.get();
        let span = (old * factor).clamp(0.05, 86400.);
        let center = self
            .playhead
            .get()
            .clamp(self.view_start.get(), self.view_start.get() + old);
        let ratio = (center - self.view_start.get()) / old;
        self.view_span.set(span);
        self.view_start.set((center - ratio * span).max(0.));
        self.refresh(true);
    }
    /// Zoom the timeline around a distance from its left edge.
    fn zoom_at(&self, factor: f64, x: f32) {
        let old = self.view_span.get();
        let span = (old * factor).clamp(0.05, 86400.);
        let ratio = f64::from((x / self.timeline_width()).clamp(0., 1.));
        self.suspend_follow();
        self.view_span.set(span);
        self.view_start
            .set((self.view_start.get() + (old - span) * ratio).max(0.));
        self.refresh(true);
    }
    /// Make all tracks taller or lower.
    fn scale_rows(&self, factor: f32) {
        let lowest = if self.automation_shown.get() {
            theme::ROW_MIN + automation::CONTROLS
        } else {
            theme::ROW_MIN
        };
        let row = (self.row.get() * factor).clamp(lowest, theme::ROW_MAX);
        if row != self.row.get() {
            self.row.set(row);
            self.refresh(true);
        }
    }
    /// The wheel with a modifier key: the time with Command or Control, the
    /// height of the tracks with Option.
    fn wheel_zoom(&self, x: f32, up: f32, modifiers: scarlet_ui::event::KeyModifiers) -> bool {
        if modifiers.control || modifiers.super_key {
            self.zoom_at(2f64.powf(-f64::from(up) / 240.), x);
        } else if modifiers.alt {
            self.scale_rows(2f32.powf(up / 240.));
        } else {
            return false;
        }
        true
    }
    /// Fingers moved apart by `scale` where the pointer is.
    #[cfg(any(target_os = "macos", test))]
    fn pinch(&self, scale: f64, vertical: bool) {
        match self.pointer.get() {
            Some((Area::Timeline, _)) if vertical => self.scale_rows(scale as f32),
            Some((Area::Timeline, at)) => self.zoom_at(1. / scale, at.x - theme::HEADER),
            Some((Area::Waveform, _)) if vertical => self.editor_amplitude(scale as f32),
            Some((Area::Waveform, at)) => self.editor_zoom_at(1. / scale, at.x),
            None => {}
        }
    }
    /// A double tap with two fingers: closer to the selection, then back.
    #[cfg(any(target_os = "macos", test))]
    fn smart_zoom(&self) {
        match self.pointer.get() {
            Some((Area::Timeline, _)) => {
                self.zoom_selection();
            }
            Some((Area::Waveform, _)) => {
                if self.region_editor.selection.get().range().is_empty() {
                    self.editor_fit();
                } else {
                    self.editor_zoom_selection();
                }
            }
            None => {}
        }
    }
    fn fit(&self) {
        let m = self.model.borrow();
        self.view_span
            .set((m.project.duration() as f64 / m.project.sample_rate as f64 * 1.15).max(1.));
        self.view_start.set(0.);
        drop(m);
        self.refresh(true);
    }
    /// The width of the timeline beside the track headers.
    fn timeline_width(&self) -> f32 {
        (self.arrangement_size.get().width - theme::HEADER).max(200.)
    }
    /// Scroll the timeline by a sideways wheel distance in pixels.
    fn scroll_wheel(&self, dx: f32) {
        let width = self.timeline_width();
        self.scroll_timeline(-dx as f64 / width as f64 * self.view_span.get());
    }
    /// A press on the timeline of a track: select, seek or begin a drag.
    fn clip_press(&self, index: usize, x: f32, clicks: u32) -> bool {
        if self.busy() {
            return true;
        }
        let width = self.timeline_width();
        let seconds =
            |x: f32| self.view_start.get() + x as f64 / width as f64 * self.view_span.get();
        self.finish_mix();
        self.focus.set(true);
        let at = seconds(x).max(0.);
        let mut m = self.model.borrow_mut();
        if index >= m.project.tracks.len() {
            return false;
        }
        let rate = m.project.sample_rate;
        let was_playing = m.audio.is_some();
        let frame = (at * rate as f64) as u64;
        let hit = m.project.tracks[index]
            .clips
            .iter()
            .enumerate()
            .rev()
            .find(|(_, c)| frame >= c.start && frame <= c.start + c.frames as u64)
            .map(|(i, _)| i);
        m.selected = index;
        m.selected_bus = None;
        self.routing_menu.set(None);
        m.clip = hit;
        if clicks >= 2 || !hit.is_some_and(|clip| m.group.contains(&(index, clip))) {
            m.group.clear();
        }
        if clicks >= 2 && hit.is_some() {
            m.drag = None;
            drop(m);
            self.open_editor_panel();
            self.refresh(true);
            return true;
        }
        if let Some(ci) = hit {
            let c = m.project.tracks[index].clips[ci].clone();
            let start = (c.start as f64 / rate as f64 - self.view_start.get())
                / self.view_span.get()
                * width as f64;
            let end = ((c.start + c.frames as u64) as f64 / rate as f64 - self.view_start.get())
                / self.view_span.get()
                * width as f64;
            let mode = if (x as f64 - start).abs() < 7. {
                DragMode::Left
            } else if (x as f64 - end).abs() < 7. {
                DragMode::Right
            } else {
                DragMode::Move
            };
            if mode != DragMode::Move {
                m.group.clear();
            }
            let group = m.chosen();
            let held = group.iter().position(|id| *id == (index, ci)).unwrap_or(0);
            let before = Self::snapshot(&m);
            m.drag = Some(Drag {
                group,
                held,
                copied: false,
                track: index,
                clip: ci,
                x,
                original: c,
                before,
                mode,
                moved: false,
            });
        }
        drop(m);
        // Selecting/dragging a region preserves transport. A click in
        // empty space explicitly seeks instead.
        if !was_playing || hit.is_none() {
            self.seek(self.snap_position(at));
        }
        self.refresh(true);
        true
    }
    /// The pointer moved during a press on the timeline.
    /// Regions go `rows` tracks down, and stay where they were as well with `copy`.
    fn clip_drag(&self, x: f32, rows: isize, copy: bool) -> bool {
        let width = self.timeline_width();
        let mut m = self.model.borrow_mut();
        let Some(mut drag) = m.drag.take() else {
            return false;
        };
        let rows = if drag.mode == DragMode::Move { rows } else { 0 };
        if (x - drag.x).abs() < selection::SLOP && rows == 0 && !drag.moved {
            m.drag = Some(drag);
            return true;
        }
        drag.moved = true;
        let rate = m.project.sample_rate;
        let delta = (x - drag.x) as f64 / width as f64 * self.view_span.get();
        let grid = self.snap_grid_for(&m.project);
        let quantize = |s: f64| {
            if self.snap.get() {
                grid.position(s)
            } else {
                (s * rate as f64).round() / rate as f64
            }
        };
        if drag.mode == DragMode::Move {
            let start = drag.original.start;
            let to = quantize(start as f64 / rate as f64 + delta).max(0.) * rate as f64;
            m.project.tracks = drag.before.project.tracks.clone();
            let first = m.project.regions_span(&drag.group).map_or(0, |span| span.0);
            let frames = (to.round() as i64 - start as i64).max(-(first as i64));
            let top = drag.group.iter().map(|id| id.0).min().unwrap_or(0) as isize;
            let bottom = drag.group.iter().map(|id| id.0).max().unwrap_or(0) as isize;
            let last = m.project.tracks.len() as isize - 1;
            let rows = rows.clamp(-top, last - bottom);
            // Tracks of another kind do not take them: they stay on theirs.
            let placed = [rows, 0].into_iter().find_map(|rows| {
                if !copy {
                    return m.project.move_regions(&drag.group, frames, rows).ok();
                }
                let copied = m.project.copy_regions(&drag.group)?;
                let at = first.saturating_add_signed(frames);
                m.project
                    .paste_regions((top + rows) as usize, at, &copied)
                    .ok()
            });
            if let Some(group) = placed {
                let (track, clip) = group[drag.held];
                m.selected = track;
                m.clip = Some(clip);
                m.group = group;
            }
            drag.copied = copy;
            m.drag = Some(drag);
            drop(m);
            self.refresh(true);
            return true;
        }
        let c = &mut m.project.tracks[drag.track].clips[drag.clip];
        *c = drag.original.clone();
        match drag.mode {
            DragMode::Move => {}
            DragMode::Left => {
                let wanted =
                    (quantize(c.start as f64 / rate as f64 + delta) * rate as f64).round() as i64;
                let available = if c.edit.reversed {
                    c.samples.len() - c.source_offset - c.frames
                } else {
                    c.source_offset
                };
                let diff = (wanted - c.start as i64).clamp(
                    -(available as i64).min(c.start as i64),
                    c.frames.saturating_sub(1) as i64,
                );
                if let Err(error) = c.resize_relative(diff, c.frames as i64) {
                    self.fail(format!("Could not trim region: {error}"));
                }
            }
            DragMode::Right => {
                let wanted = (quantize((c.start + c.frames as u64) as f64 / rate as f64 + delta)
                    * rate as f64)
                    .round() as i64;
                let maximum = if c.edit.reversed {
                    c.source_offset + c.frames
                } else {
                    c.samples.len() - c.source_offset
                };
                let length = (wanted - c.start as i64).clamp(1, maximum as i64);
                if let Err(error) = c.resize_relative(0, length) {
                    self.fail(format!("Could not trim region: {error}"));
                }
            }
        }
        self.status.set(format!(
            "{} region · {:.3}s → {:.3}s",
            match drag.mode {
                DragMode::Move => "Move",
                _ => "Trim",
            },
            c.start as f64 / rate as f64,
            (c.start + c.frames as u64) as f64 / rate as f64
        ));
        m.drag = Some(drag);
        drop(m);
        self.refresh(true);
        true
    }
    /// The press on the timeline ended: commit what the drag changed.
    fn clip_release(&self) -> bool {
        let mut m = self.model.borrow_mut();
        if let Some(d) = m.drag.take() {
            if d.moved {
                match Self::sync_audio(&mut m) {
                    Ok(()) => Self::history(
                        &mut m,
                        d.before,
                        if d.copied {
                            "Copy region"
                        } else if d.mode == DragMode::Move {
                            "Move region"
                        } else {
                            "Trim region"
                        },
                    ),
                    Err(error) => {
                        Self::restore(&mut m, d.before);
                        self.fail(format!("Could not edit region: {error}"));
                    }
                }
            } else {
                // A click on one region of a group chooses that one.
                m.group.clear();
            }
        }
        drop(m);
        self.refresh(true);
        true
    }
    fn cancel_drag(&self) {
        let mut m = self.model.borrow_mut();
        if let Some(d) = m.drag.take() {
            Self::restore(&mut m, d.before);
            m.group = d.group;
        }
        drop(m);
        self.refresh(true);
    }
    fn busy(&self) -> bool {
        let m = self.model.borrow();
        m.io.is_some() || m.picker.is_some()
    }
    fn open_dialog(&self, action: FileAction) {
        if self.busy() {
            return;
        }

        self.finish_mix();
        self.dialog_error.set(String::new());
        self.file_selected.set(None);
        let current = self.model.borrow().current_path.clone();
        let (folder, name) = if matches!(action, FileAction::Save) {
            current
                .as_ref()
                .map(|p| {
                    (
                        p.parent().unwrap_or(Path::new(".")).to_path_buf(),
                        p.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )
                })
                .unwrap_or_else(|| {
                    (
                        std::env::current_dir().unwrap_or_default(),
                        "session.resonara".into(),
                    )
                })
        } else {
            (
                std::env::current_dir().unwrap_or_default(),
                if action == FileAction::Export {
                    "mix.wav".into()
                } else {
                    String::new()
                },
            )
        };
        self.path.set(folder.to_string_lossy().into());
        self.filename.set(name.clone());
        if let Some(owner) = self.window_id.get() {
            let mut options =
                FileDialog::new(if matches!(action, FileAction::Save | FileAction::Export) {
                    FileDialogMode::Save
                } else {
                    FileDialogMode::Open
                });
            options.title = match action {
                FileAction::Open => "Open Resonara project",
                FileAction::Save => "Save Resonara project",
                FileAction::Import => "Import audio",
                FileAction::Export => "Export stereo WAV",
            }
            .into();
            options.initial_directory = folder.is_absolute().then(|| folder.into());
            options.default_name = (!name.is_empty()).then_some(name);
            options.filters = vec![FileDialogFilter {
                name: if action == FileAction::Import {
                    "Audio files"
                } else if action == FileAction::Export {
                    "WAV audio"
                } else {
                    "Resonara project"
                }
                .into(),
                extensions: match action {
                    FileAction::Import => resonara_core::audio::EXTENSIONS
                        .iter()
                        .map(|e| (*e).into())
                        .collect(),
                    FileAction::Export => vec!["wav".into()],
                    _ => vec![resonara_core::package::EXTENSION.into()],
                },
            }];
            self.model.borrow_mut().picker = Some((action, options.show(owner)));
            self.dialog.set(Dialog::Native(action));
            self.track_menu.set(None);
            return;
        }
        self.open_fallback(action);
    }
    fn open_fallback(&self, action: FileAction) {
        self.dialog.set(Dialog::File(action));
        self.read_directory();
    }
    fn cancel_picker(&self) {
        if let Some((_, handle)) = &self.model.borrow().picker {
            handle.cancel();
        }
    }
    fn poll_picker(&self) {
        let outcome = {
            let m = self.model.borrow();
            m.picker
                .as_ref()
                .and_then(|(action, handle)| handle.take_result().map(|result| (*action, result)))
        };
        if let Some((action, result)) = outcome {
            self.model.borrow_mut().picker = None;
            self.apply_picker_result(action, result);
        }
    }
    fn apply_picker_result(&self, action: FileAction, result: FileDialogResult) {
        self.dialog.set(Dialog::None);
        self.focus.set(true);
        match result {
            Ok(FileDialogOutcome::Selected(paths)) if paths.len() == 1 => {
                let path: PathBuf = paths.into_iter().next().unwrap().into();
                let (supported, kind) = match action {
                    FileAction::Import => (
                        resonara_core::audio::supported_path(&path),
                        "supported audio",
                    ),
                    FileAction::Export => (
                        path.extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("wav")),
                        ".wav",
                    ),
                    _ => (resonara_core::package::supported_path(&path), ".resonara"),
                };
                if !path.is_absolute() || path.is_dir() || !supported {
                    self.picker_failed(format!("Choose an absolute {kind} file path"));
                } else {
                    self.start_io(action, path);
                }
            }
            Ok(FileDialogOutcome::Cancelled) => {
                self.close_after_save.set(false);
                self.open_after_save.set(false);
                self.status.set("File selection cancelled".into());
            }
            Err(FileDialogError::Unsupported(_)) => self.open_fallback(action),
            Err(error) => self.picker_failed(format!("File selection failed: {error}")),
            _ => self.picker_failed("File picker returned an invalid selection".into()),
        }
    }
    fn picker_failed(&self, message: String) {
        self.close_after_save.set(false);
        self.open_after_save.set(false);
        self.dialog_error.set(message.clone());
        self.fail(message);
    }
    fn read_directory(&self) {
        let folder = PathBuf::from(self.path.get());
        let action = match self.dialog.get() {
            Dialog::File(a) => a,
            _ => return,
        };
        match std::fs::read_dir(&folder) {
            Ok(entries) => {
                let mut files = entries
                    .filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let directory = e.file_type().ok()?.is_dir();
                        let name = e.file_name().to_string_lossy().into_owned();
                        let allowed = directory
                            || match action {
                                FileAction::Import => {
                                    resonara_core::audio::supported_path(&e.path())
                                }
                                FileAction::Open => {
                                    resonara_core::package::supported_path(&e.path())
                                }
                                _ => true,
                            };
                        if !allowed || name.starts_with('.') {
                            None
                        } else {
                            Some(FileEntry {
                                name,
                                path: e.path(),
                                directory,
                            })
                        }
                    })
                    .collect::<Vec<_>>();
                files.sort_by(|a, b| {
                    b.directory
                        .cmp(&a.directory)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                self.files.set(files);
                self.file_selected.set(None);
                self.dialog_error.set(String::new());
            }
            Err(e) => self
                .dialog_error
                .set(format!("Cannot open this folder: {e}")),
        }
    }
    fn submit_file(&self, overwrite: bool) {
        let action = match self.dialog.get() {
            Dialog::File(a) => a,
            _ => return,
        };
        let name = self.filename.get();
        if name.trim().is_empty() {
            self.dialog_error
                .set("Choose a file or enter a filename".into());
            return;
        }
        let path = PathBuf::from(&name);
        let path = if path.is_absolute() {
            path
        } else {
            PathBuf::from(self.path.get()).join(path)
        };
        if path.is_dir() {
            self.path.set(path.to_string_lossy().into());
            self.filename.set(String::new());
            self.read_directory();
            return;
        }
        let path = if action == FileAction::Save && !resonara_core::package::supported_path(&path) {
            let mut name = path.into_os_string();
            name.push(".");
            name.push(resonara_core::package::EXTENSION);
            PathBuf::from(name)
        } else {
            path
        };
        if matches!(action, FileAction::Save | FileAction::Export) && path.exists() && !overwrite {
            self.dialog_error.set("This file already exists. Click Replace file to overwrite it, or choose another name.".into());
            return;
        }
        self.start_io(action, path);
    }
    fn start_io(&self, action: FileAction, path: PathBuf) {
        self.poll_native_editors(true);
        self.native_edit_group.set(false);
        if self.busy() {
            return;
        }
        self.finish_mix();
        if action == FileAction::Open {
            self.close_native_editors();
            self.stop_audio(false);
            self.model.borrow_mut().retired_audio = None;
        }
        let mut m = self.model.borrow_mut();
        if m.io.is_some() || m.picker.is_some() {
            return;
        }
        let project = m.project.clone();
        let version = m.version;
        let format = self.export_format();
        let (tx, rx) = mpsc::channel();
        m.io = Some(rx);
        self.status.set(
            match action {
                FileAction::Import => "Importing audio…",
                FileAction::Open => "Opening project…",
                FileAction::Save => "Saving project…",
                FileAction::Export => "Exporting stereo WAV…",
            }
            .into(),
        );
        self.dialog.set(Dialog::None);
        drop(m);
        self.changed();
        std::thread::spawn(move || {
            let mut clipped = 0;
            let r: Result<Option<Project>> = (|| match action {
                FileAction::Import => {
                    let mut p = project;
                    p.import_audio(&path)?;
                    Ok(Some(p))
                }
                FileAction::Open => Ok(Some(Project::load(&path)?)),
                FileAction::Save => {
                    project.save(&path)?;
                    Ok(None)
                }
                FileAction::Export => {
                    clipped = project.export(&path, format)?;
                    Ok(None)
                }
            })();
            let _ = tx.send(IoResult {
                action,
                path,
                version,
                format,
                clipped,
                result: r.map_err(|e| e.to_string()),
            });
        });
    }
    fn poll_io(&self) {
        let outcome = {
            let m = self.model.borrow();
            m.io.as_ref().and_then(|rx| rx.try_recv().ok())
        };
        let Some(out) = outcome else {
            return;
        };
        let mut m = self.model.borrow_mut();
        m.io = None;
        let succeeded = out.result.is_ok();
        match out.result {
            Ok(project) => {
                if let Some(project) = project {
                    let before = Self::snapshot(&m);
                    m.project = project;
                    if let Err(error) = Self::sync_audio(&mut m) {
                        Self::restore(&mut m, before);
                        self.status
                            .set(format!("Could not apply audio import: {error}"));
                        drop(m);
                        self.refresh(true);
                        return;
                    }
                    m.selected_bus = None;
                    m.selected = if out.action == FileAction::Import {
                        m.project.tracks.len().saturating_sub(1)
                    } else {
                        0
                    };
                    m.clip = None;
                    Self::history(
                        &mut m,
                        before,
                        if out.action == FileAction::Import {
                            "Import audio"
                        } else {
                            "Open project"
                        },
                    );
                    if out.action == FileAction::Open {
                        for channel in &m.channels {
                            channel.retarget(|_| None);
                        }
                        if let Some(history) = m.undo.last_mut() {
                            history.restore_path = true;
                        }
                        m.current_path = Some(out.path.clone());
                        m.saved_version = m.version;
                    }
                }
                if out.action == FileAction::Save {
                    m.current_path = Some(out.path.clone());
                    m.saved_version = out.version;
                }
                let done = match out.action {
                    FileAction::Import => "Audio imported".into(),
                    FileAction::Open => "Project opened".into(),
                    FileAction::Save => "Project saved".into(),
                    FileAction::Export => {
                        format!("{} WAV exported", dialogs::depth_name(out.format.depth))
                    }
                };
                self.status.set(format!("{done} · {}", out.path.display()));
                let name = out.path.file_name().unwrap_or_default();
                self.succeed(format!("{done} · {}", name.to_string_lossy()));
                if out.clipped > 0 {
                    self.warn(format!(
                        "The mix is above 0 dBFS: {} samples were clipped",
                        out.clipped
                    ));
                }
                if out.action == FileAction::Save && self.close_after_save.replace(false) {
                    scarlet_ui::dismiss_window("resonara");
                }
            }
            Err(e) => {
                self.close_after_save.set(false);
                self.open_after_save.set(false);
                self.fail(format!("File operation failed: {e}"));
                self.dialog_error.set(e);
            }
        }
        let open_next = out.action == FileAction::Save
            && m.saved_version == out.version
            && self.open_after_save.replace(false);
        drop(m);
        if succeeded && matches!(out.action, FileAction::Import | FileAction::Open) {
            self.fit();
            if out.action == FileAction::Open {
                self.seek(0.);
            }
        } else {
            self.refresh(false);
        }
        if open_next {
            self.open_dialog(FileAction::Open);
        } else {
            self.import_next();
        }
    }
    fn save(&self) {
        let path = self.model.borrow().current_path.clone();
        if let Some(path) = path {
            self.start_io(FileAction::Save, path);
        } else {
            self.open_dialog(FileAction::Save);
        }
    }
    fn request_open(&self) {
        if self.busy() {
            return;
        }
        self.finish_mix();
        if self.dirty() {
            self.dialog.set(Dialog::ConfirmOpen);
        } else {
            self.open_dialog(FileAction::Open);
        }
    }
    fn handle_key(&self, e: KeyEvent) -> bool {
        if let KeyEvent::Pressed { modifiers, .. } | KeyEvent::Released { modifiers, .. } = e {
            self.region_editor.modifiers.set(modifiers);
        }
        if self.model.borrow().picker.is_some() {
            if matches!(
                e,
                KeyEvent::Pressed {
                    keycode: KeyCode::Escape,
                    ..
                }
            ) {
                self.cancel_picker();
            }
            return true;
        }

        if self.busy() {
            return true;
        }
        let KeyEvent::Pressed { keycode, modifiers } = e else {
            return false;
        };
        if self.dialog.get() != Dialog::None {
            if self.handle_send_popup_key(keycode) {
                return true;
            }
            if self.handle_insert_popup_key(keycode) {
                return true;
            }
            if keycode == KeyCode::Escape {
                self.dialog.set(Dialog::None);
                self.close_after_save.set(false);
                self.open_after_save.set(false);
                return true;
            }
            return false;
        }
        if keycode == KeyCode::F(9) && self.profiler.borrow().enabled() {
            if self.profiler.borrow().active() {
                self.finish_profile();
            } else {
                self.profiler.borrow_mut().begin();
                self.status
                    .set("Recording native submission timings for 15 seconds…".into());
            }
            return true;
        }
        let primary = modifiers.control || modifiers.super_key;
        if primary {
            match keycode {
                KeyCode::Char('s' | 'S') => {
                    if modifiers.shift {
                        self.open_dialog(FileAction::Save)
                    } else {
                        self.save()
                    }
                }
                KeyCode::Char('o' | 'O') => self.request_open(),
                KeyCode::Char('i' | 'I') => self.open_dialog(FileAction::Import),
                KeyCode::Char('b' | 'B') => self.dialog_for_export(),
                KeyCode::Char('z' | 'Z') => self.undo(modifiers.shift),
                KeyCode::Char('y' | 'Y') => self.undo(true),
                KeyCode::Char('d' | 'D') => self.duplicate(),
                KeyCode::Char('r' | 'R') => self.repeat_selection(),
                KeyCode::Char('t' | 'T') => self.split(),
                KeyCode::Char('u' | 'U') => self.cycle_selection(),
                KeyCode::Char('a' | 'A') => self.select_everything(),
                KeyCode::Char('c' | 'C') => {
                    self.copy_selection();
                }
                KeyCode::Char('x' | 'X') => self.cut_selection(),
                KeyCode::Char('v' | 'V') if self.region_copy.borrow().is_some() => {
                    self.paste_selection()
                }
                KeyCode::Left => self.zoom(2.),
                KeyCode::Right => self.zoom(0.5),
                KeyCode::Up => self.scale_rows(0.8),
                KeyCode::Down => self.scale_rows(1.25),
                KeyCode::Char('v' | 'V')
                    if self.panel_visible.get()
                        && self.panel_mode() == lower_panel::PanelTab::Editor =>
                {
                    self.editor_paste()
                }
                _ => return false,
            };
            return true;
        }
        match keycode {
            KeyCode::Space => self.play(),
            KeyCode::Home | KeyCode::Enter => self.seek(0.),
            KeyCode::Escape => {
                self.routing_menu.set(None);
                let dragging = self.model.borrow().drag.is_some();
                let drawing =
                    self.cancel_marquee() || self.cancel_cycle_drag() || self.cancel_point_drag();
                if !self.cancel_ruler_drag() {
                    self.cancel_drag();
                }
                if !dragging && !drawing {
                    self.use_tool(selection::Tool::Pointer);
                }
            }
            // Regions are not edited while automation is.
            KeyCode::Delete | KeyCode::Backspace if self.automation_shown.get() => {}
            KeyCode::Delete | KeyCode::Backspace => self.delete_selection(),
            KeyCode::Up => self.select(-1),
            KeyCode::Down => self.select(1),
            KeyCode::Char('s' | 'S') => {
                let i = self.model.borrow().selected;
                if self.model.borrow().selected_bus.is_none() {
                    self.mix(i, None, None, Some(true));
                }
            }
            KeyCode::Char('t' | 'T') => self.tool_menu.set(Some(false)),
            KeyCode::Char('z' | 'Z') => self.zoom_selection(),
            KeyCode::Char('c' | 'C') => self.toggle_cycle(),
            KeyCode::Char('a' | 'A') => self.toggle_automation(),
            KeyCode::Char('k' | 'K') => self.toggle_metronome(),
            KeyCode::Char('m' | 'M') => {
                let selected_bus = self.model.borrow().selected_bus;
                if let Some(id) = selected_bus {
                    self.bus_mix(id, None, None, true);
                } else {
                    let i = self.model.borrow().selected;
                    self.mix(i, None, None, Some(false));
                }
            }
            KeyCode::Char('x' | 'X') => self.toggle_panel(lower_panel::PanelTab::Mixer),
            KeyCode::Char('e' | 'E') => self.toggle_panel(lower_panel::PanelTab::Editor),
            KeyCode::Char('i' | 'I') => self.inspector.set(!self.inspector.get()),
            KeyCode::Char(',') => self.step_bar(-1.),
            KeyCode::Char('.') => self.step_bar(1.),
            KeyCode::Char('+' | '=') => self.zoom(0.5),
            KeyCode::Char('-') => self.zoom(2.),
            KeyCode::Char('f' | 'F') => self.fit(),
            KeyCode::Left => self.seek((self.playhead.get() - 0.1).max(0.)),
            KeyCode::Right => self.seek(self.playhead.get() + 0.1),
            _ => return false,
        };
        true
    }
    fn sync_content_size(&self, size: Size) {
        if self.size.get() == size {
            return;
        }
        // The lower pane and the strips of the inspector keep their height.
        let before = self.workspace_height();
        self.size.set(size);
        let after = self.workspace_height();
        for (share, taken) in [
            (&self.panel_fraction, theme::GAP),
            (&self.inspector_split, inspector::TITLE + theme::GAP),
        ] {
            let old = share.get();
            if old > 0. && before != after {
                let lower = (before - taken) * (1. - old);
                share.set((1. - lower / (after - taken)).clamp(0.05, 0.95));
            }
        }
    }
    fn finish_profile(&self) {
        let size = self.size.get();
        let result = self.profiler.borrow_mut().finish(
            "paint-only-playhead-30hz-meters-30hz",
            self.model.borrow().project.tracks.len(),
            size.width,
            size.height,
        );
        if let Some(result) = result {
            self.status.set(match result {
                Ok(path) => format!("Native timing saved: {}", path.display()),
                Err(e) => format!("Timing write failed: {e}"),
            });
        }
    }
}
impl View for Daw {
    fn create_element(&self) -> Box<dyn scarlet_ui::Element> {
        Box::new(scarlet_ui::ComponentElement::new_with_builder(
            self.clone(),
            |s| {
                let app = s.clone();
                Box::new(
                    s.body()
                        .frame(f32::INFINITY, f32::INFINITY)
                        .on_geometry_change(
                            |geometry| geometry.size(),
                            move |size| app.sync_content_size(size),
                        ),
                )
            },
        ))
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![
            &self.revision,
            &self.size,
            &self.arrangement_size,
            &self.dialog,
            &self.inspector,
            &self.inspector_details,
            &self.inspector_fraction,
            &self.inspector_split,
            &self.followed_send,
            &self.panel_fraction,
            &self.panel_visible,
            &self.panel_tab,
            &self.snap,
            &self.tool,
            &self.command_tool,
            &self.tool_menu,
            &self.row,
            &self.view_start,
            &self.view_span,
            &self.dialog_error,
            &self.time_format,
            &self.track_menu,
            &self.routing_menu,
            &self.menu_choice,
            &self.follow_playhead,
            &self.signature_input,
            &self.files_over,
            &self.track_over,
            &self.plugin_query,
        ]
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
impl Application for Daw {
    fn scenes(&self) -> impl Scene {
        let window = Window::new("Resonara", self.clone())
            .size(Size::new(1280., 860.))
            .min_size(Size::new(1080., 720.))
            .app_id("org.scarlet-os.resonara")
            .remember_frame("main")
            .follow_system_color_scheme()
            .background_color(SystemColor::Background)
            .menu_bar(commands::menu_bar());
        #[cfg(target_os = "macos")]
        let window = window
            .window_title_bar(scarlet_ui::WindowTitleBar::SystemOverlay)
            .content_safe_area(scarlet_ui::SafeAreaEdges::NONE);
        let mixer = Window::new("Mixer", mixer::MixerWindow(self.at(mixer::Place::Window)))
            .scene_key(mixer::SCENE)
            .open_at_launch(false)
            .size(mixer::WINDOW)
            .min_size(Size::new(420., 360.))
            .app_id("org.scarlet-os.resonara")
            .remember_frame("mixer")
            .follow_system_color_scheme()
            .background_color(SystemColor::Background)
            .menu_bar(commands::menu_bar());
        (WindowGroup::new("resonara", window), mixer)
    }
    // The window descriptor is fixed. Content dependencies are subscribed by
    // the inner Daw component; subscribing here would rebuild it twice.
    fn scene_listenables(&self, _: &scarlet_ui::SceneWindowKey) -> Option<Vec<&dyn Listenable>> {
        Some(vec![])
    }
    fn on_window_created(
        &mut self,
        context: &WindowContext,
        _: &mut dyn scarlet_ui::PlatformWindow,
    ) {
        if context.scene_key.as_str() == mixer::SCENE {
            return;
        }
        self.window_id.set(Some(context.window_id));
        // Playback, meters, workers and plugin timers are polled once per cycle.
        // The runner sleeps between events, so keep a steady wake while open.
        *self.ticker.borrow_mut() = Some(scarlet_ui::every(
            std::time::Duration::from_millis(16),
            scarlet_ui::wake_application,
        ));
    }
    fn on_window_resize(&mut self, _: &WindowContext, _: u32, _: u32) {
        // Native resize events may be queued echoes. Publish the final actual
        // content geometry is published after layout, following the final resize.
    }
    fn on_window_close_requested(&mut self, context: &WindowContext) -> bool {
        if context.scene_key.as_str() == mixer::SCENE {
            self.finish_mix();
            return true;
        }
        if self.busy() {
            return false;
        }
        self.close_native_editors();
        self.finish_mix();
        self.track_menu.set(None);
        if self.dirty() {
            self.dialog.set(Dialog::ConfirmClose);
            false
        } else {
            scarlet_ui::dismiss_window(mixer::SCENE);
            true
        }
    }
    fn on_window_sync(
        &mut self,
        context: &WindowContext,
        window: &mut dyn scarlet_ui::PlatformWindow,
    ) {
        if context.scene_key.as_str() == mixer::SCENE {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            title_bar::place_buttons(window, f64::from(theme::GAP + shell::HEADER_BAR * 0.5));
            trackpad::listen(window);
            for gesture in trackpad::take() {
                match gesture {
                    trackpad::Gesture::Pinch { scale, vertical } => self.pinch(scale, vertical),
                    trackpad::Gesture::Tap => self.smart_zoom(),
                    trackpad::Gesture::Command(held) => self.hover_lane(
                        self.hovered.get(),
                        scarlet_ui::event::KeyModifiers {
                            super_key: held,
                            ..Default::default()
                        },
                    ),
                }
            }
        }
        if self.move_window.take() {
            let _ = window.request_move();
        }
        self.profiler.borrow_mut().sync();
        self.tick();
    }
    fn on_frame_presented(&mut self, _: &WindowContext) {
        self.profiler.borrow_mut().presented();
    }
    fn on_render_error(&mut self, _: &WindowContext, failure: &scarlet_ui::RenderFailure) {
        self.profiler.borrow_mut().failure();
        if failure.kind != scarlet_ui::RenderFailureKind::Busy {
            eprintln!("[ScarletUI] {failure}");
        }
    }
}
impl Daw {
    /// Work that depends on time or on other threads, once per runner cycle.
    fn tick(&self) {
        if self.wave_colors_changed.replace(false) {
            self.refresh(true);
        }
        self.poll_native_editors(false);
        {
            let mut m = self.model.borrow_mut();
            let m = &mut *m;
            if let Some(audio) = m.audio.as_mut().or(m.retired_audio.as_mut()) {
                audio.collect_retired();
            }
        }
        if self.profiler.borrow().expired() {
            self.finish_profile();
        }
        self.poll_menu();
        self.poll_picker();
        self.poll_io();
        self.poll_region_processing();
        let dragging = {
            let m = self.model.borrow();
            self.master_dragging.get()
                || m.channels
                    .iter()
                    .chain(&m.bus_channels)
                    .any(|c| c.dragging_gain.get() || c.dragging_pan.get())
                || self
                    .send_controls
                    .borrow()
                    .values()
                    .any(|c| c.dragging.get())
        };
        if !dragging && self.model.borrow().mixer_before.is_some() {
            self.finish_mix();
        }
        let now = Instant::now();
        let meter_elapsed = now.duration_since(self.last_meter.get());
        let meter_due = meter_elapsed >= animation::METER_INTERVAL;
        let playhead_elapsed = now.duration_since(self.last_playhead.get());
        let playhead_due = playhead_elapsed >= animation::PLAYHEAD_INTERVAL;
        if !meter_due && !playhead_due {
            return;
        }
        if meter_due {
            self.last_meter.set(now);
        }
        if playhead_due {
            self.last_playhead.set(now);
        }
        let mut ended = false;
        let mut failure = false;
        let mut next_position = None;
        {
            let m = self.model.borrow();
            if let Some(a) = &m.audio {
                if playhead_due {
                    let pos = a.controls.position.load(Ordering::Relaxed) as f64
                        / m.project.sample_rate as f64;
                    next_position = Some(pos);
                }
                if meter_due {
                    self.update_meters(Some(&a.controls), meter_elapsed.as_secs_f32());
                }
                ended = a.is_finished();
                failure = a.controls.error.load(Ordering::Relaxed);
            } else if meter_due {
                self.update_meters(None, meter_elapsed.as_secs_f32());
            }
        }
        if meter_due {
            self.release_meters(meter_elapsed.as_secs_f32());
        }
        if let Some(pos) = next_position.filter(|_| self.ruler_drag.borrow().is_none()) {
            self.animate_playhead(pos);
        }
        if (ended && self.ruler_drag.borrow().is_none()) || failure {
            self.finish_audio(false, !failure);
            if failure {
                self.fail("Audio processing or device error. Check inserts and the output device, then press Play to retry.");
            } else {
                self.status.set("Playback complete".into());
            }
        }
    }
}
fn main() -> Result<()> {
    profiling::install_adapter_log();
    if std::env::var_os("RESONARA_INPUT_DEBUG").is_some() {
        scarlet_ui::debug::set_enabled(true);
    }
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--smoke") {
        return smoke();
    }
    let path = args
        .iter()
        .position(|a| a == "--project")
        .map(|i| args.get(i + 1).ok_or("Missing project path"))
        .transpose()?;
    let project = if std::env::var_os("RESONARA_UI_PROFILE").is_some()
        && std::env::var_os("RESONARA_PROFILE_WAV").is_some()
    {
        let mut p = Project::default();
        p.import_audio(Path::new(
            &std::env::var_os("RESONARA_PROFILE_WAV").unwrap(),
        ))?;
        p.tracks[0].gain = 10f32.powf(-18. / 20.);
        for i in 1..8 {
            let mut track = p.tracks[0].clone();
            track.name = format!("Profile track {}", i + 1);
            p.tracks.push(track);
        }
        p
    } else if let Some(p) = path {
        Project::load(Path::new(p))?
    } else {
        Project::default()
    };
    let mut app = Daw::new(project);
    if let Some(p) = path {
        app.model.borrow_mut().current_path = Some(PathBuf::from(p));
    }
    app.run().map_err(|e| format!("UI: {e:?}").into())
}
fn smoke() -> Result<()> {
    let path = std::env::var("RESONARA_ARTIFACTS").unwrap_or_else(|_| "artifacts".into());
    let dir = std::path::Path::new(&path);
    std::fs::create_dir_all(dir)?;
    let mut p = Project::demo();
    let live_edits = std::env::var_os("RESONARA_SMOKE_LIVE_EDITS").is_some();
    if live_edits {
        p.tracks[0].routing.inserts.push(resonara_core::Insert {
            kind: resonara_core::InsertKind::Gain { gain: 0.5 },
            bypass: false,
            sidechain: None,
            automation: Default::default(),
            bypass_automation: Default::default(),
        });
    }
    p.split(0, 48000)?;
    p.trim(1, 24000, 96000)?;
    if std::env::var_os("RESONARA_SMOKE_ROUTING").is_some() {
        use resonara_core::{Destination, Insert, InsertKind, Send};
        let aux = p.add_bus("Smoke delay", BusKind::Aux);
        let group = p.add_bus("Smoke group", BusKind::Group);
        p.tracks[0].routing.inserts.push(Insert {
            kind: InsertKind::OnePole { coefficient: 0.5 },
            bypass: false,
            sidechain: None,
            automation: Default::default(),
            bypass_automation: Default::default(),
        });
        p.tracks[0].routing.sends.push(Send {
            target: aux,
            gain: 0.25,
            pre_fader: true,
            enabled: true,
            automation: Default::default(),
        });
        p.tracks[0].routing.output = Destination::Bus(group);
        p.bus_mut(aux).unwrap().routing.inserts.push(Insert {
            kind: InsertKind::Delay { frames: 4800 },
            bypass: false,
            sidechain: None,
            automation: Default::default(),
            bypass_automation: Default::default(),
        });
        p.bus_mut(aux).unwrap().routing.output = Destination::Bus(group);
        p.bus_mut(group).unwrap().routing.inserts.push(Insert {
            kind: InsertKind::Gain { gain: 0.8 },
            bypass: false,
            sidechain: None,
            automation: Default::default(),
            bypass_automation: Default::default(),
        });
    }
    let clap_id = std::env::var("RESONARA_SMOKE_CLAP_ID").ok();
    if std::env::var_os("RESONARA_SMOKE_CLAP").is_some() || clap_id.is_some() {
        let plugin = if let Some(id) = clap_id {
            let catalog = resonara_core::plugins::scan_installed();
            let choice = catalog
                .effects
                .iter()
                .find(|c| c.plugin_id == id)
                .ok_or_else(|| format!("Smoke CLAP ID not installed: {id}"))?;
            resonara_core::plugins::load_installed(choice)?
        } else {
            let plugin = resonara_core::plugins::load_bundled_gain()?;
            resonara_core::plugins::set_parameter(&plugin, 0, 0.5)?
        };
        println!("Smoke CLAP: {} ({})", plugin.name, plugin.plugin_id);
        p.tracks[0].routing.inserts.push(resonara_core::Insert {
            kind: resonara_core::InsertKind::Clap { plugin },
            bypass: false,
            sidechain: None,
            automation: Default::default(),
            bypass_automation: Default::default(),
        });
    }
    p.save(&dir.join("smoke.resonara"))?;
    let mut p = Project::load(&dir.join("smoke.resonara"))?;
    p.export_wav(&dir.join("smoke.wav"))?;
    let mut a = Audio::start(&p, 0)?;
    let transport = a.controls.position.clone();
    let mut edits = 0;
    let start = Instant::now();
    while start.elapsed().as_secs_f32() < 2. {
        a.collect_retired();
        if live_edits && edits < 7 && start.elapsed().as_millis() >= (edits + 1) * 100 {
            match edits {
                0 => p.tracks[0].name = "Live rename".into(),
                1 | 2 => p.tracks[0].routing.inserts[0].bypass = edits == 1,
                3 | 4 => {
                    for insert in &mut p.tracks[0].routing.inserts {
                        if matches!(insert.kind, resonara_core::InsertKind::Clap { .. }) {
                            insert.bypass = edits == 3;
                        }
                    }
                }
                5 => {
                    let bus = p.add_bus("Live routing", BusKind::Aux);
                    p.tracks[0].routing.output = resonara_core::Destination::Bus(bus);
                }
                _ => p.tracks[0].routing.inserts.push(resonara_core::Insert {
                    kind: resonara_core::InsertKind::Gain { gain: 0.8 },
                    bypass: false,
                    sidechain: None,
                    automation: Default::default(),
                    bypass_automation: Default::default(),
                }),
            }
            let position = transport.load(Ordering::Relaxed);
            a.update(&p)?;
            if !Arc::ptr_eq(&transport, &a.controls.position)
                || transport.load(Ordering::Relaxed) < position
                || !a.controls.playing.load(Ordering::Relaxed)
            {
                return Err("Live edit interrupted or rewound transport".into());
            }
            edits += 1;
        }
        if a.controls.position.load(Ordering::Relaxed) >= p.sample_rate as u64 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if a.controls.error.load(Ordering::Relaxed)
        || a.controls.position.load(Ordering::Relaxed) < p.sample_rate as u64
        || (live_edits && edits != 7)
    {
        return Err("Audio callback did not advance successfully".into());
    }
    println!(
        "Smoke passed: {} tracks, {} buses, save/load/export, {} live edits, audio device {}, callback position {}",
        p.tracks.len(),
        p.buses.len(),
        edits,
        a.device,
        a.controls.position.load(Ordering::Relaxed)
    );
    Ok(())
}
