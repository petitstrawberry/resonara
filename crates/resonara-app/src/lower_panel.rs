//! Shared lower workspace. Each editor owns its controls and viewport; tabs
//! select the task, while the editor content follows the selected material.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelTab {
    Mixer = 0,
    Editor = 1,
}

impl Daw {
    pub(super) fn panel_mode(&self) -> PanelTab {
        match self.panel_tab.get() {
            1 => PanelTab::Editor,
            _ => PanelTab::Mixer,
        }
    }

    pub(super) fn toggle_panel(&self, tab: PanelTab) {
        if self.panel_visible.get() && self.panel_mode() == tab {
            self.panel_visible.set(false);
        } else {
            self.show_panel(tab);
        }
    }

    pub(super) fn show_panel(&self, tab: PanelTab) {
        self.finish_mix();
        self.panel_tab.set(tab as usize);
        self.panel_visible.set(true);
        if tab == PanelTab::Editor {
            self.refresh_region_editor();
        }
    }

    pub(super) fn open_editor_panel(&self) {
        self.show_panel(PanelTab::Editor);
    }

    pub(super) fn lower_panel(&self) -> AnyView {
        if self.panel_mode() == PanelTab::Editor {
            self.refresh_region_editor();
        }
        match self.panel_mode() {
            PanelTab::Mixer => self.mixer(),
            // Add editor dispatch here as the project acquires new material
            // types (MIDI notes, drum patterns, etc.). The pane is shared.
            PanelTab::Editor => AnyView::new(
                vstack! {
                    self.lower_panel_header(),
                    self.region_editor_view().frame(f32::INFINITY, f32::INFINITY)
                }
                .spacing(0.)
                .frame(f32::INFINITY, f32::INFINITY),
            ),
        }
    }
}
