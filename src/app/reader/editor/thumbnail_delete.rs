//! Page deletion follows an explicit thumbnail selection, not the page merely
//! visible on screen. All changes still go through the undoable Arrange action.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Focused {
    mode: WorkspaceMode,
    page: usize,
    id: egui::Id,
}

impl ReaderTab {
    pub(in crate::app) fn sync_page_sidebar(&mut self, visible: bool) {
        self.edit.page_sidebar_visible = visible;
        if !visible
            || self
                .edit
                .thumbnail_focus
                .is_some_and(|f| f.page != self.current_page)
        {
            self.clear_thumbnail_selection();
        }
    }
    pub(in crate::app::reader) fn clear_thumbnail_selection(&mut self) {
        if self
            .edit
            .thumbnail_focus
            .is_some_and(|f| f.mode == WorkspaceMode::Read)
        {
            self.edit.thumbnail_focus = None;
        }
    }
    pub(in crate::app::reader) fn selected_sidebar_page(&self) -> Option<usize> {
        let f = self.edit.thumbnail_focus?;
        (self.edit.mode == WorkspaceMode::Read
            && f.mode == WorkspaceMode::Read
            && self.edit.page_sidebar_visible
            && self.view.sidebar_open
            && self.view.sidebar == SidebarView::Pages
            && f.page == self.current_page
            && f.page < self.pages.len())
        .then_some(f.page)
    }
    pub(in crate::app::reader) fn sidebar_delete_button(&mut self, ui: &mut egui::Ui) {
        let Some(page) = self.selected_sidebar_page() else {
            return;
        };
        let label = format!("删除第 {} 页", page + 1);
        let restriction = self
            .edit
            .snapshot
            .as_ref()
            .and_then(|s| s.page_restriction.as_deref());
        let reason = self
            .known_document_restriction()
            .or(restriction)
            .or_else(|| (self.pages.len() <= 1).then_some("文档至少需要保留一页。"));
        let enabled = reason.is_none() && self.can_begin_edit() && !self.has_edit_dialog();
        let clicked = ui
            .add_enabled(enabled, egui::Button::new(label).frame_when_inactive(false))
            .on_disabled_hover_text(reason.unwrap_or("请先完成当前操作。"))
            .on_hover_text("删除所选文件页，可撤销")
            .clicked();
        if clicked && self.remove_pages(Some(page)) {
            self.clear_thumbnail_selection();
        }
    }
    pub(in crate::app::reader) fn page_thumbnail_id(tab: u64, page: usize) -> egui::Id {
        egui::Id::unique(("page-thumbnail", tab, page))
    }
    pub(in crate::app::reader) fn focus_page_thumbnail(
        &mut self,
        page: usize,
        response: &egui::Response,
    ) {
        if self.edit.mode == WorkspaceMode::Read && self.edit.selected_annotation.is_some() {
            self.flush_comment();
            // A pending comment still needs its binding if the PDF owner rejects it.
            if self.edit.pending == 0 {
                self.edit.selected_annotation = None;
            }
        }
        response.request_focus();
        self.edit.thumbnail_focus = Some(Focused {
            mode: self.edit.mode,
            page,
            id: response.id,
        });
    }
    pub(in crate::app) fn page_thumbnail_focused(&self, ctx: &egui::Context) -> bool {
        self.edit.thumbnail_focus.is_some_and(|f| {
            f.mode == self.edit.mode
                && f.page < self.pages.len()
                && match f.mode {
                    WorkspaceMode::Read => self.selected_sidebar_page().is_some(),
                    WorkspaceMode::Organize => true,
                    _ => false,
                }
                && ctx.memory(|m| m.has_focus(f.id))
        })
    }
    pub(in crate::app::reader) fn delete_command(&mut self, ctx: &egui::Context) {
        if self.has_edit_dialog()
            || egui::Popup::is_any_open(ctx)
            || self.ime_active
            || ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_click())
        {
            return;
        }
        let thumbnail = self.page_thumbnail_focused(ctx);
        if ctx.egui_wants_keyboard_input() && !thumbnail {
            return;
        }
        let changed = match self.edit.mode {
            WorkspaceMode::Read if thumbnail => self.remove_pages(Some(self.current_page)),
            WorkspaceMode::Organize => self.remove_pages(None),
            WorkspaceMode::Read | WorkspaceMode::Annotate => {
                if self.view.tools_open
                    && self.view.tools == ToolView::Annotations
                    && self.edit.thumbnail_focus.is_none()
                {
                    self.delete_selected_annotation();
                }
                false
            }
            WorkspaceMode::Fill | WorkspaceMode::Original => false,
        };
        if changed && let Some(focus) = self.edit.thumbnail_focus.take() {
            ctx.memory_mut(|m| m.surrender_focus(focus.id));
        }
    }
    pub(super) fn delete_pages(&mut self) {
        self.remove_pages(None);
    }
    /// In reading mode only the explicitly focused thumbnail is selected;
    /// the organizer's independently retained multi-selection never participates.
    fn remove_pages(&mut self, single: Option<usize>) -> bool {
        let count = single.map_or(self.edit.selected.len(), |_| 1);
        if count == 0 || self.has_edit_dialog() || !self.can_begin_edit() {
            return false;
        }
        if count >= self.pages.len() {
            self.error = Some("文档至少需要保留一页。".into());
            return false;
        }
        if let Some(reason) = self
            .edit
            .snapshot
            .as_ref()
            .and_then(|s| s.page_restriction.clone())
        {
            self.error = Some(reason);
            return false;
        }
        let remaining = (0..self.pages.len())
            .filter(|p| single.map_or_else(|| !self.edit.selected.contains(p), |page| *p != page))
            .collect();
        self.submit_edit(EditAction::Arrange(remaining));
        self.edit.pending != 0
    }
}
