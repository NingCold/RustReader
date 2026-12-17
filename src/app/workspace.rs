//! The page is the workspace. Panels only take space when their contents are needed.
mod controls;
mod header;
mod pdf_dock;
use super::*;
use crate::reading::{FitMode, SidebarView, ToolView};
pub(super) use controls::{
    ReadingUi, Side, bookmark_button, collapse, expand_navigation, single_panel,
};
use reader::WorkspaceMode;

impl RustReaderApp {
    pub(super) fn document_workspace(&mut self, ui: &mut egui::Ui, i: usize, chrome: bool) {
        let width = ui.available_width();
        let narrow = width < 900.;
        let Tab::Pdf(tab) = &mut self.tabs[i] else {
            return;
        };
        let opened = tab.opened;
        let reading = matches!(tab.edit.mode, WorkspaceMode::Read | WorkspaceMode::Annotate);
        let visible = opened
            && (!self.fullscreen
                || self.fullscreen_navigation
                || (chrome && tab.edit.mode == WorkspaceMode::Annotate));
        let editor = opened && chrome && !reading;
        let panels = self.reading_ui.layout(
            width,
            visible && reading && tab.view.sidebar_open,
            visible && reading && tab.view.tools_open,
            tab.prefer_tools || tab.edit.mode == WorkspaceMode::Annotate,
        );
        let (sidebar, tools) = (panels.left, panels.right);
        let mut marks = (self.storage_loaded
            && (sidebar && tab.view.sidebar == SidebarView::Bookmarks
                || tools && tab.view.tools == ToolView::Notes))
            .then(|| self.library.marks(&tab.path).cloned().unwrap_or_default());
        tab.sync_page_sidebar(sidebar && tab.view.sidebar == SidebarView::Pages);
        if sidebar {
            self.reading_ui.panel(ui, Side::Left, &panels, |ui| {
                tab.sidebar(ui, marks.as_mut())
            });
        }
        if editor {
            egui::Panel::right("task-details")
                .default_size(if narrow { 246. } else { 282. })
                .size_range(232.0..=if narrow { 262. } else { 370. })
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(appearance::surface(ui))
                        .inner_margin(egui::Margin::symmetric(14, 14)),
                )
                .show(ui, |ui| {
                    if tab.document_tools(ui) {
                        self.creation.open();
                    }
                });
        } else if tools {
            self.reading_ui.panel(ui, Side::Right, &panels, |ui| {
                tab.tools_sidebar(ui, marks.as_mut())
            });
        }
        if let Some(after) = marks
            && self
                .history
                .pending
                .update_marks(&mut self.library, &tab.path, after)
        {
            self.dirty_since.get_or_insert_with(Instant::now);
        }
        let rect = egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(appearance::canvas(ui))
                    .inner_margin(0),
            )
            .show(ui, |ui| {
                let rect = ui.max_rect();
                if tab.edit.mode == WorkspaceMode::Organize {
                    let mut content = rect.shrink(12.);
                    // The grid is its own working surface; keep its last controls above the mode switch.
                    if chrome {
                        content.max.y -= 48.;
                    }
                    ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                        tab.organize_canvas(ui)
                    });
                } else {
                    tab.canvas(ui);
                }
                rect
            })
            .inner;
        if opened && chrome && !sidebar && reading && expand_navigation(ui.ctx(), rect) {
            tab.view.sidebar_open = false;
            tab.command(Command::Sidebar, ui.ctx());
            self.fullscreen_navigation = true;
        }
        if opened
            && self.reading_ui.visible(
                ui.ctx(),
                rect,
                tab.id,
                chrome,
                tab.edit.mode != WorkspaceMode::Read || tab.page_control_active(),
            )
        {
            let saved = self
                .library
                .marks(&tab.path)
                .is_some_and(|m| m.bookmarks.contains(&tab.current_page));
            let base = rect.center_bottom() - egui::vec2(0., 12.);
            let mut actions = pdf_dock::PdfDock {
                width: rect.width() - 12.,
                sidebar,
                tools,
                bookmark: self.storage_loaded.then_some(saved),
                reveal: false,
                toggle: false,
            };
            let dock = egui::Area::new(egui::Id::unique(("reading-dock", tab.id)))
                .pivot(Align2::CENTER_BOTTOM)
                .current_pos(base + self.dock_offset)
                .constrain_to(rect.shrink(4.))
                .default_width(0.)
                .movable(true)
                .show(ui.ctx(), |ui| actions.show(ui, tab, &mut self.reading_ui));
            self.fullscreen_navigation |= actions.reveal;
            self.reading_ui.finish(&dock.response);
            if dock.response.dragged() {
                self.dock_offset = dock.response.rect.center_bottom() - base;
            }
            if actions.toggle {
                self.dispatch(Command::Bookmark, ui.ctx());
            }
        }
    }
}

pub(super) fn sidebar_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::new()
        .fill(appearance::surface(ui))
        .inner_margin(egui::Margin::symmetric(12, 6))
}
