//! Ways to reach the actions of the window beside its controls: the menu bar,
//! messages that offer to undo, dropped files, and rows that are dragged to
//! another place.
use super::*;
use resonara_core::audio;
use scarlet_ui::{DroppedFiles, MenuBarModel, MenuEntry, MenuItemModel};
use std::sync::Mutex;

/// A track header that is being dragged.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct TrackDrag(pub usize);
/// An insert that is being dragged within its channel.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct InsertDrag(pub RoutingTarget, pub usize);

/// An item of the menu bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Open,
    Save,
    SaveAs,
    Import,
    Export,
    Undo,
    Redo,
    Split,
    DeleteRegion,
    AddTrack,
    AddAux,
    DuplicateTrack,
    MoveTrackUp,
    MoveTrackDown,
    DeleteTrack,
    Play,
    Start,
    Metronome,
    Follow,
    Automation,
    Inspector,
    Mixer,
    Editor,
    ZoomIn,
    ZoomOut,
    Fit,
    ZoomRange,
    MixerWindow,
    TallerTracks,
    LowerTracks,
    Cycle,
    CycleRegions,
    Repeat,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Help,
}

/// Menu items run on a thread of their own, while the application lives on the
/// UI thread. They wait here until its next cycle.
static CHOSEN: Mutex<Vec<Command>> = Mutex::new(Vec::new());

fn item(command: Command, title: &str, shortcut: Option<&str>) -> MenuEntry {
    let mut item =
        MenuItemModel::new(format!("{command:?}"), title).on_activate(Arc::new(move || {
            CHOSEN
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(command);
        }));
    if let Some(shortcut) = shortcut {
        item = item.shortcut(shortcut);
    }
    MenuEntry::Item(item)
}

/// The menu bar. A native menu takes its shortcuts before the window does, also
/// while text is being edited. So those of text fields, such as undo, and
/// single letters stay with the window, and the menu does not claim them.
pub(super) fn menu_bar() -> MenuBarModel {
    use Command::*;
    let menu = |id: &str, title: &str, items: Vec<MenuEntry>| {
        MenuItemModel::new(id, title).children(items)
    };
    MenuBarModel::new(vec![
        menu(
            "file",
            "File",
            vec![
                item(Open, "Open Project…", Some("Cmd+O")),
                item(Save, "Save", Some("Cmd+S")),
                item(SaveAs, "Save As…", Some("Cmd+Shift+S")),
                MenuEntry::Separator,
                item(Import, "Import Audio…", Some("Cmd+I")),
                item(Export, "Export Mixdown…", Some("Cmd+B")),
            ],
        ),
        menu(
            "edit",
            "Edit",
            vec![
                item(Undo, "Undo", None),
                item(Redo, "Redo", None),
                MenuEntry::Separator,
                item(Cut, "Cut", None),
                item(Copy, "Copy", None),
                item(Paste, "Paste at Playhead", None),
                item(DeleteRegion, "Delete", None),
                item(SelectAll, "Select All", None),
                MenuEntry::Separator,
                item(Split, "Split at Playhead", Some("Cmd+T")),
                item(Repeat, "Repeat Regions", Some("Cmd+R")),
            ],
        ),
        menu(
            "track",
            "Track",
            vec![
                item(AddTrack, "Add Audio Track", None),
                item(AddAux, "Add Aux", None),
                item(DuplicateTrack, "Duplicate Track", Some("Cmd+D")),
                MenuEntry::Separator,
                item(MoveTrackUp, "Move Track Up", Some("Cmd+Option+Up")),
                item(MoveTrackDown, "Move Track Down", Some("Cmd+Option+Down")),
                MenuEntry::Separator,
                item(DeleteTrack, "Delete Track", None),
            ],
        ),
        menu(
            "transport",
            "Transport",
            vec![
                item(Play, "Play or Stop", None),
                item(Start, "Return to Start", None),
                MenuEntry::Separator,
                item(Cycle, "Cycle", None),
                item(CycleRegions, "Set Cycle to Regions", Some("Cmd+U")),
                item(Metronome, "Metronome", None),
                item(Follow, "Follow Playhead", None),
            ],
        ),
        menu(
            "view",
            "View",
            vec![
                item(Inspector, "Inspector", Some("Cmd+Option+I")),
                item(Mixer, "Mixer", Some("Cmd+Option+X")),
                item(MixerWindow, "Mixer in a Window", Some("Cmd+2")),
                item(Editor, "Region Editor", Some("Cmd+Option+E")),
                item(Automation, "Automation", None),
                MenuEntry::Separator,
                item(ZoomIn, "Zoom In", Some("Cmd+=")),
                item(ZoomOut, "Zoom Out", Some("Cmd+-")),
                item(Fit, "Fit Project", Some("Cmd+0")),
                item(ZoomRange, "Zoom to Selection", None),
                MenuEntry::Separator,
                item(TallerTracks, "Taller Tracks", Some("Cmd+Down")),
                item(LowerTracks, "Lower Tracks", Some("Cmd+Up")),
            ],
        ),
        menu(
            "help",
            "Help",
            vec![item(Help, "Keyboard and Editing", None)],
        ),
    ])
}

impl Daw {
    /// Run what was chosen in the menu bar since the last cycle.
    pub(super) fn poll_menu(&self) {
        let chosen = std::mem::take(
            &mut *CHOSEN
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        for command in chosen {
            self.run_command(command);
        }
    }

    /// Commands rest under a sheet or an alert, and while files are worked on.
    pub(super) fn run_command(&self, command: Command) {
        if self.busy() || self.dialog.get() != Dialog::None {
            return;
        }
        let selected = self.model.borrow().selected;
        match command {
            Command::Open => self.request_open(),
            Command::Save => self.save(),
            Command::SaveAs => self.open_dialog(FileAction::Save),
            Command::Import => self.open_dialog(FileAction::Import),
            Command::Export => self.dialog_for_export(),
            Command::Undo => self.undo(false),
            Command::Redo => self.undo(true),
            Command::Split => self.split(),
            Command::Repeat => self.repeat_selection(),
            Command::DeleteRegion => self.delete_selection(),
            Command::Cut => self.cut_selection(),
            Command::Copy => {
                self.copy_selection();
            }
            Command::Paste => self.paste_selection(),
            Command::SelectAll => self.select_everything(),
            Command::Cycle => self.toggle_cycle(),
            Command::CycleRegions => self.cycle_selection(),
            Command::MixerWindow => self.open_mixer_window(),
            Command::ZoomRange => self.zoom_selection(),
            Command::TallerTracks => self.scale_rows(1.25),
            Command::LowerTracks => self.scale_rows(0.8),
            Command::AddTrack => {
                let any = !self.model.borrow().project.tracks.is_empty();
                self.add_track(any.then_some(selected));
            }
            Command::AddAux => self.create_aux_route(None),
            Command::DuplicateTrack => self.duplicate(),
            Command::MoveTrackUp if selected > 0 => self.move_track(selected, selected - 1),
            Command::MoveTrackUp => {}
            Command::MoveTrackDown => self.move_track(selected, selected + 1),
            Command::DeleteTrack => self.delete(true),
            Command::Play => self.play(),
            Command::Start => self.seek(0.),
            Command::Metronome => self.toggle_metronome(),
            Command::Follow => self.toggle_follow(),
            Command::Automation => self.toggle_automation(),
            Command::Inspector => self.inspector.set(!self.inspector.get()),
            Command::Mixer => self.toggle_panel(lower_panel::PanelTab::Mixer),
            Command::Editor => self.toggle_panel(lower_panel::PanelTab::Editor),
            Command::ZoomIn => self.zoom(0.5),
            Command::ZoomOut => self.zoom(2.),
            Command::Fit => self.fit(),
            Command::Help => self.dialog.set(Dialog::Help),
        }
    }

    fn show_toast(&self, toast: Toast) {
        self.toasts.update(|toasts| {
            // The same message again replaces the one that is still there.
            toasts.retain(|old| old.text() != toast.text());
            toasts.push(toast);
        });
    }

    /// Tell that something was done.
    pub(super) fn succeed(&self, message: impl Into<String>) {
        self.show_toast(Toast::success(message));
    }

    /// Tell about something that works, but not as expected.
    pub(super) fn warn(&self, message: impl Into<String>) {
        self.show_toast(Toast::warning(message));
    }

    /// Tell that something went wrong.
    pub(super) fn fail(&self, message: impl Into<String>) {
        let message = message.into();
        self.status.set(message.clone());
        self.show_toast(Toast::error(message));
    }

    /// Tell about the edit that was just made and offer to take it back. The
    /// offer lapses with the next edit, so that it never undoes another one.
    pub(super) fn offer_undo(&self, label: &str) {
        let message = match label {
            "Delete track" => "Track deleted",
            "Delete region" => "Region deleted",
            "Delete regions" => "Regions deleted",
            "Delete bus and repair routes" => "Aux deleted",
            "Remove insert" => "Insert removed",
            "Remove send" => "Send removed",
            other => other,
        };
        let s = self.clone();
        let version = self.model.borrow().version;
        self.show_toast(Toast::new(message).action("Undo", move || {
            if s.model.borrow().version == version {
                s.undo(false);
            }
        }));
    }

    /// Move a track to the place of another one.
    pub(super) fn move_track(&self, from: usize, to: usize) {
        let count = self.model.borrow().project.tracks.len();
        if from == to || from >= count || to >= count || self.busy() {
            return;
        }
        // Plugin windows know their insert by the place of its track.
        self.close_native_editors();
        let lanes = self.take_lanes();
        self.edit("Move track", |m| {
            m.project.move_track(from, to);
            m.selected = place_after_move(m.selected, from, to);
            Ok(())
        });
        self.place_lanes(&lanes, |i| Some(place_after_move(i, to, from)));
    }

    /// Whether files over the window could be imported now.
    pub(super) fn takes_files(&self, files: &DroppedFiles) -> bool {
        !self.busy()
            && self.dialog.get() == Dialog::None
            && files.may_have_extension(audio::EXTENSIONS)
    }

    /// Import files one after the other, each to a track of its own.
    pub(super) fn drop_files(&self, files: &DroppedFiles) {
        let paths = files
            .files()
            .iter()
            .filter_map(|file| file.path())
            .filter(|path| audio::supported_path(path))
            .map(Path::to_path_buf);
        self.imports.borrow_mut().extend(paths);
        self.import_next();
    }

    pub(super) fn import_next(&self) {
        if self.busy() {
            return;
        }
        let next = self.imports.borrow_mut().pop_front();
        if let Some(path) = next {
            self.start_io(FileAction::Import, path);
        }
    }
}

/// Where an item is after another one went from one place to another.
fn place_after_move(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selection_follows_a_moved_track() {
        assert_eq!(place_after_move(0, 0, 2), 2);
        assert_eq!(place_after_move(1, 0, 2), 0);
        assert_eq!(place_after_move(2, 3, 1), 3);
        assert_eq!(place_after_move(4, 0, 2), 4);
    }

    #[test]
    fn the_menu_leaves_typing_and_undo_to_text_fields() {
        fn check(entry: &MenuEntry, seen: &mut Vec<String>) {
            if let MenuEntry::Item(item) = entry {
                assert!(!seen.contains(&item.id().to_owned()), "{}", item.id());
                seen.push(item.id().to_owned());
                if let Some(shortcut) = item.shortcut_value() {
                    assert!(shortcut.starts_with("Cmd+"), "{shortcut}");
                    assert!(!["Cmd+Z", "Cmd+X", "Cmd+C", "Cmd+V", "Cmd+A"].contains(&shortcut));
                }
            }
        }
        let mut seen = vec![];
        for menu in menu_bar().items() {
            for entry in menu.children_value() {
                check(entry, &mut seen);
            }
        }
        assert_eq!(seen.len(), 38);
    }
}
