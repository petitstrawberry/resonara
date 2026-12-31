//! Context actions for the same range commands used by the toolbar/shortcuts.
use super::*;

const WIDTH: f32 = 224.;
const ACTIONS: [(&str, Action); 10] = [
    ("Cut (copy + delete) · ⌘/Ctrl+X", Action::Cut),
    ("Copy · ⌘/Ctrl+C", Action::Copy),
    ("Paste · ⌘/Ctrl+V", Action::Paste),
    ("Delete (keep time)", Action::Delete),
    ("Silence selected audio", Action::Silence),
    ("Reverse selected audio", Action::Reverse),
    ("Trim to selection · ⌘/Ctrl+T", Action::Trim),
    ("Split · S", Action::Split),
    ("Select all · ⌘/Ctrl+A", Action::All),
    ("Zoom to selection", Action::Zoom),
];
#[derive(Clone, Copy)]
enum Action {
    Cut,
    Copy,
    Paste,
    Delete,
    Silence,
    Reverse,
    Trim,
    Split,
    All,
    Zoom,
}

impl Daw {
    fn editor_action_enabled(&self, action: Action) -> bool {
        let Some((_, _, clip, _, _)) = self.editor_selected() else {
            return false;
        };
        let range = self.region_editor.selection.get().range();
        let available = !self.region_processing_active() && !self.busy();
        match action {
            Action::Copy | Action::Zoom => !range.is_empty(),
            Action::All => true,
            Action::Paste => available && self.region_editor.clipboard.borrow().is_some(),
            Action::Split => {
                available
                    && range.start < clip.frames
                    && self.region_editor.selection.get().head > 0
            }
            _ => available && !range.is_empty(),
        }
    }
    fn run_editor_menu(&self, action: Action) {
        self.region_editor.menu.set(None);
        if !self.editor_action_enabled(action) {
            self.changed();
            return;
        }
        match action {
            Action::Cut => self.editor_cut(),
            Action::Copy => self.editor_copy(),
            Action::Paste => self.editor_paste(),
            Action::Delete => self.editor_delete_range(),
            Action::Silence => self.editor_silence(),
            Action::Reverse => self.editor_reverse_range(),
            Action::Trim => self.editor_trim(),
            Action::Split => self.editor_split(),
            Action::All => {
                if let Some((_, _, clip, _, _)) = self.editor_selected() {
                    self.editor_set_selection(region_editor::Selection {
                        anchor: 0,
                        head: clip.frames,
                    });
                }
            }
            Action::Zoom => self.editor_zoom_selection(),
        }
        self.changed();
    }
    /// The commands of the region editor, for a right click on the waveform.
    pub(super) fn editor_context_menu(&self) -> Menu {
        Menu::new(
            ACTIONS
                .iter()
                .map(|&(text, action)| {
                    let (label, shortcut) = text.split_once(" · ").unwrap_or((text, ""));
                    let s = self.clone();
                    let item = MenuItemContent::new(label)
                        .enabled(self.editor_action_enabled(action))
                        .callback(move || s.run_editor_menu(action));
                    if shortcut.is_empty() {
                        item
                    } else {
                        item.shortcut(shortcut)
                    }
                })
                .collect(),
        )
        .width(WIDTH)
    }

    /// A right click on an empty selection puts the caret where it is, so
    /// that the commands act there.
    pub(super) fn editor_context_press(&self, x: f32) {
        if self.region_editor.selection.get().range().is_empty() {
            if let Some((_, _, clip, _, _)) = self.editor_selected() {
                let at = self.region_editor.frame_at(x, clip.frames);
                self.editor_set_selection(region_editor::Selection {
                    anchor: at,
                    head: at,
                });
            }
        }
    }
}
