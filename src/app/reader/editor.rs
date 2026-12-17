use super::*;
use crate::editing::{self, AnnotationKind, EditAction, EditSnapshot, FileStamp, SaveTarget};
use std::{collections::BTreeSet, sync::mpsc, thread};
mod access;
mod catalog;
#[cfg(test)]
mod dock_drag_test;
mod forms;
mod image_input;
mod original;
mod overlay;
mod parts;
mod rich_comment;
mod thumbnail_delete;
#[cfg(test)]
mod tool_tests;
mod tools;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) enum WorkspaceMode {
    #[default]
    Read,
    Annotate,
    Fill,
    Original,
    Organize,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum FilePurpose {
    Save,
    Extract,
    Insert,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SavePhase {
    #[default]
    Idle,
    Queued {
        as_copy: bool,
    },
    Writing,
}
pub(in crate::app) enum EditDialog {
    Move,
    Insert,
    Note { page: usize, point: [f32; 2] },
    Reload,
}
type FileReply = Result<Option<(PathBuf, Option<FileStamp>)>, String>;
#[derive(Default)]
pub(in crate::app) struct EditUi {
    rich_comment: Option<rich_comment::Draft>,
    original: original::OriginalUi,
    catalog: Option<catalog::CatalogForm>,
    parts: parts::PartsUi,
    forms: forms::FormUi,
    overlay: overlay::OverlayUi,
    pub mode: WorkspaceMode,
    pub snapshot: Option<EditSnapshot>,
    pub pending: usize,
    requested: bool,
    pub failure: Option<String>,
    pub tool: Option<AnnotationKind>,
    pub panel: bool,
    color: Option<[u8; 3]>,
    selected_annotation: Option<(usize, usize)>,
    comment: String,
    comment_changed: bool,
    select_new: bool,
    new_page: usize,
    pub selected: BTreeSet<usize>,
    anchor: usize,
    range: String,
    range_error: Option<String>,
    thumbnail_width: f32,
    page_sidebar_visible: bool,
    thumbnail_focus: Option<thumbnail_delete::Focused>,
    pub dragging: bool,
    pub dialog: Option<EditDialog>,
    target: usize,
    at_end: bool,
    donor: Option<PathBuf>,
    insert_pending: bool,
    donor_range: String,
    donor_password: String,
    note: String,
    files: Option<(FilePurpose, mpsc::Receiver<FileReply>)>,
    save: SavePhase,
    pub saved_copy: bool,
    pub save_outcome: Option<bool>,
    pub extracted: Option<PathBuf>,
    pub open_extracted: Option<PathBuf>,
    queued: Option<EditAction>,
}
impl ReaderTab {
    pub(super) fn cancel_overlay_stage(&mut self) -> bool {
        !self.edit.forms.open()
            && !self.edit.overlay.dialog_open()
            && self.edit.overlay.cancel_stage()
    }
    pub fn has_edit_dialog(&self) -> bool {
        self.edit.rich_comment.is_some()
            || self.certificates.open()
            || self.ocr.form_open()
            || self.edit.dialog.is_some()
            || self.output.form_open
            || self.edit.parts.open()
            || self.edit.forms.open()
            || self.edit.overlay.dialog_open()
            || self.edit.catalog.is_some()
            || self.edit.original.dialog_open()
    }
    pub fn reload_confirmation(&mut self) {
        self.edit.dialog = Some(EditDialog::Reload);
    }
    pub fn dirty(&self) -> bool {
        self.edit.comment_changed || self.edit.snapshot.as_ref().is_some_and(|s| s.dirty)
    }
    pub(super) fn has_unapplied_comment(&self) -> bool {
        self.edit.comment_changed
    }
    pub fn ensure_editor(&mut self) {
        if !self.edit.requested && self.opened {
            self.edit.requested = true;
            self.edit.pending += 1;
            self.worker.prepare_edit(self.id);
        }
    }
    pub(super) fn mode(&mut self, mode: WorkspaceMode) {
        if self.edit.original.dialog_open()
            || self.edit.rich_comment.is_some()
            || self.edit.overlay.dialog_open()
        {
            return;
        }
        if self.edit.mode == WorkspaceMode::Original && mode != WorkspaceMode::Original {
            self.edit.original = Default::default();
        }
        self.flush_comment();
        if self.edit.mode != WorkspaceMode::Fill
            && mode == WorkspaceMode::Fill
            && self.edit.overlay.resume(self.current_page)
        {
            self.hand = false;
        }
        self.edit.thumbnail_focus = None;
        self.edit.mode = mode;
        self.edit.tool = None;
        self.edit.dragging = false;
        if mode != WorkspaceMode::Read {
            self.ensure_editor();
        }
        if mode == WorkspaceMode::Annotate {
            self.edit.panel = true;
            self.view.tools_open = true;
            self.view.tools = ToolView::Annotations;
            self.prefer_tools = true;
        }
        if mode == WorkspaceMode::Read {
            self.edit.panel = false;
        }
        if matches!(mode, WorkspaceMode::Fill | WorkspaceMode::Original) {
            self.edit.panel = false;
            self.edit.selected_annotation = None;
        }
        if mode == WorkspaceMode::Original {
            self.hand = false;
            self.selection = None;
            self.select_all = false;
            self.drag_text = Default::default();
        }
        if mode == WorkspaceMode::Organize && self.edit.selected.is_empty() {
            self.edit.selected.insert(self.current_page);
            self.edit.anchor = self.current_page;
        }
        self.reveal_page = true;
    }
    pub fn request_save(&mut self, as_copy: bool) {
        if !self.can_request_save() {
            return;
        }
        self.ensure_editor();
        self.flush_comment();
        self.edit.save_outcome = None;
        self.edit.save = SavePhase::Queued { as_copy };
    }
    fn write_save(&mut self, target: SaveTarget) {
        self.edit.save = SavePhase::Writing;
        self.edit.pending += 1;
        self.worker.save(self.id, target);
    }
    pub fn poll_editor(&mut self, context: &egui::Context) {
        self.poll_editor_with(context, |tab| tab.file_dialog(FilePurpose::Save, context));
    }
    fn poll_editor_with(&mut self, context: &egui::Context, pick_copy: impl FnOnce(&mut Self)) {
        self.poll_original(context);
        self.poll_overlay(context);
        self.poll_parts();
        if let Some((purpose, rx)) = &self.edit.files {
            let purpose = *purpose;
            match rx.try_recv() {
                Ok(reply) => {
                    self.edit.files = None;
                    match reply {
                        Ok(Some((path, stamp))) => match purpose {
                            FilePurpose::Save => {
                                self.write_save(SaveTarget::As {
                                    path,
                                    expected: stamp,
                                });
                            }
                            FilePurpose::Extract => {
                                self.edit.pending += 1;
                                self.worker.extract(
                                    self.id,
                                    self.edit.selected.iter().copied().collect(),
                                    path,
                                );
                            }
                            FilePurpose::Insert => self.edit.donor = Some(path),
                        },
                        Ok(None) => self.edit.save_outcome = Some(false),
                        Err(e) => {
                            self.edit.failure = Some(e);
                            self.edit.save_outcome = Some(false);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.edit.files = None;
                    self.edit.save_outcome = Some(false);
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.edit.pending == 0
            && let Some(action) = self.edit.queued.take()
            && self.can_dispatch_queued_edit()
        {
            if matches!(action, EditAction::Arrange(_))
                && let Some(reason) = self
                    .edit
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.page_restriction.clone())
            {
                self.error = Some(reason);
            } else {
                self.send_prepared_edit(action);
            }
        }
        if self.edit.pending == 0
            && let SavePhase::Queued { as_copy } = self.edit.save
        {
            self.edit.save = SavePhase::Idle;
            if self
                .edit
                .snapshot
                .as_ref()
                .is_none_or(|s| s.read_only.is_some())
            {
                self.edit.save_outcome = Some(false);
                return;
            }
            if as_copy || !self.edit.saved_copy {
                pick_copy(self);
            } else {
                self.write_save(SaveTarget::Current);
            }
        }
    }
    fn file_dialog(&mut self, purpose: FilePurpose, context: &egui::Context) {
        if self.edit.files.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let context = context.clone();
        let path = self.path.clone();
        thread::spawn(move || {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let picker = rfd::FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .set_directory(path.parent().unwrap_or(std::path::Path::new(".")));
            let chosen = match purpose {
                FilePurpose::Insert => picker.set_title("选择要插入的 PDF").pick_file(),
                FilePurpose::Save => picker
                    .set_title("另存 PDF 副本")
                    .set_file_name(format!("{stem}-副本.pdf"))
                    .save_file(),
                FilePurpose::Extract => picker
                    .set_title("提取页面（新文件，不覆盖已有文件）")
                    .set_file_name(format!("{stem}-提取.pdf"))
                    .save_file(),
            };
            let result = chosen
                .map(|p| {
                    FileStamp::read(&p)
                        .map(|stamp| (p, stamp))
                        .map_err(|e| e.to_string())
                })
                .transpose();
            let _ = tx.send(result);
            context.request_repaint();
        });
        self.edit.files = Some((purpose, rx));
    }
    pub fn flush_comment(&mut self) {
        if self.edit.comment_changed
            && let Some((page, index)) = self.edit.selected_annotation
        {
            self.edit.comment_changed = false;
            self.edit.pending += 1;
            self.worker.edit(
                self.id,
                EditAction::Update {
                    page,
                    index,
                    color: None,
                    comment: Some(self.edit.comment.clone()),
                },
            );
        }
    }
    pub fn submit_edit(&mut self, action: EditAction) {
        if self.edit.rich_comment.is_some()
            && !matches!(action, EditAction::ConvertRichComment { .. })
        {
            return;
        }
        if self.edit.original.dialog_open() && !matches!(action, EditAction::Original(_)) {
            return;
        }
        if !self.can_begin_edit() {
            return;
        }
        if !self.edit.requested {
            self.ensure_editor();
            self.edit.queued = Some(action);
            return;
        }
        if self.edit.snapshot.is_some() {
            self.send_prepared_edit(action);
        }
    }
    fn send_prepared_edit(&mut self, action: EditAction) {
        self.flush_comment();
        self.edit.failure = None;
        self.edit.pending += 1;
        self.worker.edit(self.id, action);
    }
    pub(super) fn edit_result(&mut self, result: Result<EditSnapshot, String>, changed: bool) {
        self.rich_comment_result(&result);
        if changed && result.is_ok() {
            self.certificates.invalidate();
            self.ocr = Default::default();
        }
        let original_error = self.edit.original.finished(&result, changed);
        self.edit.overlay.finished(&result, changed);
        self.edit.pending = self.edit.pending.saturating_sub(1);
        self.edit.parts.replace_finished(&result, changed);
        match result {
            Err(e) => {
                if matches!(self.edit.save, SavePhase::Queued { .. }) {
                    self.edit.save = SavePhase::Idle;
                    self.edit.save_outcome = Some(false);
                }
                if self.edit.snapshot.is_none() {
                    self.edit.snapshot = Some(EditSnapshot {
                        read_only: Some(e.clone()),
                        ..Default::default()
                    });
                    self.edit.queued = None;
                    self.edit.failure = None;
                    return;
                }
                self.edit.insert_pending = false;
                self.edit.comment_changed = self.edit.selected_annotation.is_some_and(|(p, i)| {
                    self.edit
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.annotations.iter().find(|a| a.page == p && a.index == i))
                        .is_some_and(|a| a.comment != self.edit.comment)
                });
                if !original_error {
                    self.edit.failure = Some(e);
                }
            }
            Ok(snapshot) => {
                if changed && self.edit.insert_pending {
                    self.edit.dialog = None;
                    self.edit.insert_pending = false;
                }
                if changed {
                    self.edit.thumbnail_focus = None;
                    if let Some(form) = self.edit.catalog.as_mut() {
                        form.refresh(&snapshot.catalog);
                    }
                    let anchor = self.anchor();
                    let old_ids = self
                        .edit
                        .snapshot
                        .as_ref()
                        .map(|s| s.page_ids.clone())
                        .unwrap_or_default();
                    let old_current = old_ids.get(self.current_page);
                    let page = old_current
                        .and_then(|id| snapshot.page_ids.iter().position(|p| p == id))
                        .unwrap_or(
                            self.current_page
                                .min(snapshot.pages.len().saturating_sub(1)),
                        );
                    self.edit.selected_annotation =
                        self.edit.selected_annotation.and_then(|(p, i)| {
                            old_ids
                                .get(p)
                                .and_then(|id| snapshot.page_ids.iter().position(|p| p == id))
                                .map(|p| (p, i))
                        });
                    self.edit.selected = self
                        .edit
                        .selected
                        .iter()
                        .filter_map(|p| {
                            old_ids
                                .get(*p)
                                .and_then(|id| snapshot.page_ids.iter().position(|p| p == id))
                        })
                        .collect();
                    if let Some(start) = self.view.book_start {
                        self.view.book_start = old_ids
                            .get(start)
                            .and_then(|id| snapshot.page_ids.iter().position(|p| p == id));
                    }
                    self.pages = Arc::new(snapshot.pages.clone());
                    self.current_page = page;
                    let labels_changed = self.edit.snapshot.as_ref().is_none_or(|old| {
                        old.page_ids != snapshot.page_ids
                            || old.catalog.labels != snapshot.catalog.labels
                            || old.catalog.labels_error != snapshot.catalog.labels_error
                    });
                    if labels_changed || !self.numbering.indexed {
                        let file_mode = self.numbering.file_mode;
                        self.numbering = Default::default();
                        self.numbering.file_mode = file_mode;
                        if !snapshot.catalog.labels.is_empty()
                            || snapshot.catalog.labels_error.is_some()
                        {
                            self.request_book_pages(false);
                        }
                    }
                    self.refresh_page_input();
                    self.pending_anchor = Some(ReadingAnchor { page, ..anchor }.into());
                    self.cache.clear();
                    self.thumbnails.clear();
                    self.failures.clear();
                    self.thumb_failures.clear();
                    self.last_plan.clear();
                    self.thumb_plan.clear();
                    self.selection = None;
                    self.select_all = false;
                    self.copying = None;
                    self.copy_progress = None;
                    self.drag_text = Default::default();
                    self.search = SearchState::default();
                    self.history = NavigationHistory::default();
                    self.outline.clear();
                    self.outline_loaded = false;
                    self.outline_requested = false;
                    self.outline_nav = Default::default();
                    self.reveal_page = true;
                }
                self.edit.snapshot = Some(snapshot);
                if self.edit.select_new && changed {
                    self.edit.select_new = false;
                    if let Some(a) = self.edit.snapshot.as_ref().and_then(|s| {
                        s.annotations
                            .iter()
                            .rev()
                            .find(|a| a.page == self.edit.new_page)
                    }) {
                        self.select_annotation(a.page, a.index);
                    }
                } else if let Some((page, index)) = self.edit.selected_annotation {
                    if let Some(a) = self.edit.snapshot.as_ref().and_then(|s| {
                        s.annotations
                            .iter()
                            .find(|a| a.page == page && a.index == index)
                    }) {
                        self.edit.comment = a.comment.clone();
                        self.edit.comment_changed = false;
                    }
                    if !self.edit.snapshot.as_ref().is_some_and(|s| {
                        s.annotations
                            .iter()
                            .any(|a| a.page == page && a.index == index)
                    }) {
                        self.flush_comment();
                        self.edit.selected_annotation = None;
                        self.edit.comment.clear();
                        self.edit.comment_changed = false;
                    }
                }
            }
        }
    }
    pub(super) fn save_result(&mut self, result: Result<PathBuf, String>) {
        self.edit.save = SavePhase::Idle;
        if result.is_ok() {
            self.certificates.invalidate();
            self.ocr = Default::default();
        }
        self.edit.pending = self.edit.pending.saturating_sub(1);
        match result {
            Ok(path) => {
                if self.edit.mode == WorkspaceMode::Original {
                    self.edit.original.saved(&path);
                }
                self.path = path;
                self.edit.saved_copy = true;
                self.edit.save_outcome = Some(true);
                self.edit.failure = None;
                if let Some(s) = &mut self.edit.snapshot {
                    s.dirty = false;
                }
            }
            Err(e) => {
                self.edit.failure = Some(format!("保存失败，修改仍保留。{e}"));
                self.edit.save_outcome = Some(false);
            }
        }
    }
    fn select_annotation(&mut self, page: usize, index: usize) {
        self.flush_comment();
        self.edit.thumbnail_focus = None;
        self.edit.selected_annotation = Some((page, index));
        self.edit.panel = true;
        self.view.tools = ToolView::Annotations;
        self.view.tools_open = true;
        self.prefer_tools = true;
        self.selection = None;
        self.select_all = false;
        self.edit.comment = self
            .edit
            .snapshot
            .as_ref()
            .and_then(|s| {
                s.annotations
                    .iter()
                    .find(|a| a.page == page && a.index == index)
            })
            .map(|a| a.comment.clone())
            .unwrap_or_default();
        self.edit.comment_changed = false;
    }
    pub fn delete_selected_annotation(&mut self) {
        if let Some((page, index)) = self.edit.selected_annotation {
            self.submit_edit(EditAction::DeleteAnnotation { page, index });
            self.edit.selected_annotation = None;
        }
    }
    pub(super) fn mark_selection(&mut self, kind: AnnotationKind) {
        let Some(s) = self.selection.and_then(TextRange::single_page) else {
            return;
        };
        if !self.copy_allowed || !self.can_begin_edit() {
            return;
        }
        self.edit.select_new = true;
        self.edit.new_page = s.page;
        self.submit_edit(EditAction::MarkText {
            page: s.page,
            kind,
            anchor: s.anchor,
            focus: s.focus,
            color: self.edit.color.unwrap_or([247, 205, 62]),
            comment: String::new(),
        });
    }
    fn color_choices(&mut self, ui: &mut egui::Ui, selected: bool) {
        ui.label(if selected {
            "所选批注颜色"
        } else {
            "新批注颜色"
        });
        for (color, label) in [
            ([247, 205, 62], "黄色"),
            ([92, 187, 127], "绿色"),
            ([74, 155, 225], "蓝色"),
            ([233, 120, 150], "粉色"),
            ([233, 104, 68], "橙色"),
        ] {
            let chosen = ui
                .horizontal(|ui| {
                    ui.colored_label(Color32::from_rgb(color[0], color[1], color[2]), "■");
                    ui.button(label).clicked()
                })
                .inner;
            if chosen {
                if selected && let Some((page, index)) = self.edit.selected_annotation {
                    self.submit_edit(EditAction::Update {
                        page,
                        index,
                        color: Some(color),
                        comment: None,
                    });
                } else {
                    self.edit.color = Some(color);
                }
                ui.close();
            }
        }
    }
    pub(in crate::app) fn annotation_panel(&mut self, ui: &mut egui::Ui) {
        let annotations = self
            .edit
            .snapshot
            .as_ref()
            .map(|s| s.annotations.clone())
            .unwrap_or_default();
        if annotations.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.36).max(8.));
                if self.edit.snapshot.is_none() && self.edit.pending > 0 {
                    ui.spinner();
                } else {
                    ui.label(
                        appearance::emphasis(ui, "暂无批注", 16.).color(appearance::muted(ui)),
                    );
                }
            });
        } else {
            ui.strong(format!("批注列表 · {}", annotations.len()));
        }
        for a in annotations {
            let selected = self.edit.selected_annotation == Some((a.page, a.index));
            let preview = a
                .comment
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(100)
                .collect::<String>();
            if ui
                .add(
                    egui::Button::new(format!(
                        "第 {} 页 · {}{}{}",
                        a.page + 1,
                        a.kind.label(),
                        if preview.is_empty() { "" } else { "\n" },
                        preview
                    ))
                    .wrap()
                    .min_size(Vec2::new(ui.available_width(), 36.))
                    .frame_when_inactive(selected)
                    .selected(selected),
                )
                .clicked()
            {
                self.go(a.page, true);
                self.select_annotation(a.page, a.index);
            }
            if selected {
                if !a.quote.trim().is_empty() {
                    ui.label(format!(
                        "“{}”",
                        a.quote.chars().take(160).collect::<String>()
                    ));
                }
                if let Some(reason) = &a.read_only {
                    ui.label(reason);
                }
                let enabled = a.read_only.is_none() && self.editable();
                ui.add_enabled_ui(enabled, |ui| {
                    if a.comment_format == editing::CommentFormat::Plain {
                        ui.label("评论");
                        let response = ui.add(
                            egui::TextEdit::multiline(&mut self.edit.comment)
                                .desired_rows(5)
                                .desired_width(f32::INFINITY)
                                .hint_text("补充说明…"),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::TextInput, enabled, "批注评论")
                        });
                        if response.changed() {
                            self.edit.comment_changed = true;
                        }
                        if response.lost_focus() {
                            self.flush_comment();
                        }
                    } else {
                        ui.label(
                            if matches!(a.comment_format, editing::CommentFormat::Rich) {
                                "富文本评论"
                            } else {
                                "评论"
                            },
                        );
                        if a.comment.is_empty() {
                            ui.label("没有纯文本副本。");
                        } else {
                            ui.label(&a.comment);
                        }
                        match a.comment_format {
                            editing::CommentFormat::Rich => {
                                if ui.button("编辑为纯文本…").clicked() {
                                    self.start_rich_comment(&a);
                                }
                            }
                            editing::CommentFormat::Unsupported(reason) => {
                                ui.label(reason);
                            }
                            editing::CommentFormat::Plain => unreachable!(),
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.menu_button("颜色", |ui| self.color_choices(ui, true));
                        if ui.button("删除批注").clicked() {
                            self.delete_selected_annotation();
                        }
                    });
                });
            }
            ui.add_space(4.0);
        }
    }
    pub(in crate::app) fn organize_canvas(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("选择页码");
            ui.add(
                egui::TextEdit::singleline(&mut self.edit.range)
                    .desired_width(110.0)
                    .hint_text("1–3,5"),
            );
            if ui.button("选择").clicked() {
                match editing::parse_pages(&self.edit.range, self.pages.len()) {
                    Ok(p) => {
                        self.edit.selected = p.into_iter().collect();
                        self.edit.range_error = None;
                    }
                    Err(e) => self.edit.range_error = Some(e),
                }
            }
            if ui.button("全选").clicked() {
                self.edit.selected = (0..self.pages.len()).collect();
            }
            if ui.button("取消选择").clicked() {
                self.edit.selected.clear();
            }
            ui.add(
                egui::Label::new(format!(
                    "已选 {} / {} 页",
                    self.edit.selected.len(),
                    self.pages.len()
                ))
                .extend(),
            );
            if self.edit.thumbnail_width == 0.0 {
                self.edit.thumbnail_width = 132.0;
            }
            // Slider opens a nested horizontal UI; tell the wrapping toolbar
            // its full width up front so it cannot widen the scrollable grid.
            let label = "缩略图";
            let label_width = ui
                .painter()
                .layout_no_wrap(
                    label.into(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    appearance::ink(ui),
                )
                .size()
                .x;
            let slider_width =
                ui.spacing().slider_width + ui.spacing().item_spacing.x + label_width;
            ui.add_sized(
                Vec2::new(slider_width, ui.spacing().interact_size.y),
                egui::Slider::new(&mut self.edit.thumbnail_width, 96.0..=220.0)
                    .text(label)
                    .show_value(false),
            );
        });
        if let Some(e) = &self.edit.range_error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        // show_rows needs a column count before egui lays out the ScrollArea.
        // Size against its inner width, including the gutter at the last tile.
        let grid_width = ui.available_width() - ui.spacing().scroll.allocated_width();
        let gap = ui.spacing().item_spacing.x;
        let width = self.edit.thumbnail_width.min((grid_width - 16.).max(1.));
        let columns = ((grid_width + gap) / (width + 16. + gap)).floor().max(1.0) as usize;
        let row_height = width * 1.42 + 64.0;
        let rows = self.pages.len().div_ceil(columns);
        let mut plan = Vec::new();
        let mut drop_gap = None;
        egui::ScrollArea::vertical()
            .id_salt(("organize", self.id))
            .auto_shrink([false, false])
            .show_rows(ui, row_height, rows, |ui, rows| {
                for row in rows {
                    ui.horizontal(|ui| {
                        for page in (row * columns)..((row + 1) * columns).min(self.pages.len()) {
                            let selected = self.edit.selected.contains(&page);
                            let (_, rect) =
                                ui.allocate_space(Vec2::new(width + 16.0, row_height - 12.0));
                            let response = ui.interact(
                                rect,
                                egui::Id::unique(("organizer-page", self.id, page)),
                                Sense::click_and_drag(),
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    true,
                                    format!(
                                        "第 {} 页，{}",
                                        page + 1,
                                        if selected { "已选" } else { "未选" }
                                    ),
                                )
                            });
                            if selected || response.hovered() {
                                let fill = if selected {
                                    appearance::selected(ui)
                                } else {
                                    appearance::chrome(ui)
                                };
                                ui.painter().rect_filled(rect, 8.0, fill);
                            }
                            if response.has_focus() {
                                ui.painter().rect_stroke(
                                    rect,
                                    8.0,
                                    egui::Stroke::new(1.5, appearance::accent(ui)),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let size = self.pages[page];
                            let scale = (width / size.width).min((row_height - 60.0) / size.height);
                            let image = Rect::from_center_size(
                                Pos2::new(
                                    rect.center().x,
                                    rect.top() + 12.0 + (row_height - 60.0) * 0.5,
                                ),
                                Vec2::new(size.width * scale, size.height * scale),
                            );
                            ui.painter().rect_filled(image, 0.0, Color32::WHITE);
                            if let Some(t) = self.thumbnails.get_mut(&page) {
                                t.touched = self.frame;
                                ui.painter().image(
                                    t.texture.id(),
                                    image,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else if !self.thumb_failures.contains_key(&page) {
                                plan.push(RenderKey { page, width: 200 });
                            }
                            ui.painter().text(
                                Pos2::new(rect.center().x, rect.bottom() - 18.0),
                                Align2::CENTER_CENTER,
                                format!("第 {} 页", page + 1),
                                egui::FontId::proportional(14.0),
                                appearance::ink(ui),
                            );
                            if selected {
                                let c = image.right_top() + Vec2::new(-7., 7.);
                                ui.painter().circle_filled(c, 9., appearance::accent(ui));
                                ui.painter().add(egui::Shape::line(
                                    vec![
                                        c + Vec2::new(-4., 0.),
                                        c + Vec2::new(-1., 3.),
                                        c + Vec2::new(4., -3.),
                                    ],
                                    egui::Stroke::new(1.8, appearance::surface(ui)),
                                ));
                            }
                            if response.clicked() {
                                self.focus_page_thumbnail(page, &response);
                                let m = ui.input(|i| click_modifiers(&i.events, i.modifiers));
                                tracing::debug!(
                                    ctrl = m.ctrl,
                                    shift = m.shift,
                                    "Page selection gesture"
                                );
                                editing::select_page(
                                    &mut self.edit.selected,
                                    &mut self.edit.anchor,
                                    page,
                                    m.ctrl,
                                    m.shift,
                                );
                            }
                            if response.double_clicked() {
                                self.current_page = page;
                                self.mode(WorkspaceMode::Read);
                                self.go(page, true);
                            }
                            if response.drag_started() && self.editable() {
                                if !selected {
                                    self.edit.selected = [page].into_iter().collect();
                                }
                                self.edit.dragging = true;
                            }
                            if self.edit.dragging
                                && rect.contains(
                                    ui.input(|i| i.pointer.hover_pos().unwrap_or(Pos2::ZERO)),
                                )
                            {
                                let after = ui.input(|i| {
                                    i.pointer.hover_pos().is_some_and(|p| p.x > rect.center().x)
                                });
                                let gap = page + usize::from(after);
                                drop_gap = Some(gap);
                                let x = if after {
                                    rect.right() + 4.0
                                } else {
                                    rect.left() - 4.0
                                };
                                ui.painter().line_segment(
                                    [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                                    egui::Stroke::new(3.0, appearance::accent(ui)),
                                );
                                response
                                    .clone()
                                    .on_hover_text(format!("移动到第 {} 页之前", gap + 1));
                            }
                        }
                    });
                }
                if self.edit.dragging
                    && let Some(p) = ui.input(|i| i.pointer.hover_pos())
                {
                    let clip = ui.clip_rect();
                    if p.y < clip.top() + 40.0 {
                        ui.scroll_with_delta(Vec2::new(0.0, 16.0));
                        ui.ctx().request_repaint();
                    } else if p.y > clip.bottom() - 40.0 {
                        ui.scroll_with_delta(Vec2::new(0.0, -16.0));
                        ui.ctx().request_repaint();
                    }
                }
            });
        if self.edit.dragging && ui.input(|i| i.pointer.any_released()) {
            self.edit.dragging = false;
            if let Some(gap) = drop_gap
                && let Ok(order) = editing::moved_order(self.pages.len(), &self.edit.selected, gap)
            {
                self.submit_edit(EditAction::Arrange(order));
            }
        }
        if plan != self.thumb_plan {
            self.worker.thumbnails(self.id, &plan);
            self.thumb_plan = plan;
        }
    }
    fn scan_note_hint(&self) -> bool {
        self.edit.mode == WorkspaceMode::Annotate
            && self
                .cache
                .get(&self.current_page)
                .is_some_and(|c| c.text.as_ref().is_ok_and(|t| t.glyphs.is_empty()))
    }
    pub(in crate::app) fn has_edit_feedback(&self) -> bool {
        self.edit.parts.has_feedback()
            || self.scan_note_hint()
            || (self.loading && self.opened)
            || self.edit.pending > 0
            || self.edit.failure.is_some()
            || self.edit.extracted.is_some()
            || self.edit.snapshot.as_ref().is_some_and(|s| {
                s.read_only.is_some()
                    || s.impact.is_some()
                    || self.edit.mode == WorkspaceMode::Organize && s.page_restriction.is_some()
            })
    }
    pub(in crate::app) fn edit_feedback(&mut self, ui: &mut egui::Ui) {
        self.parts_feedback(ui);
        if self.scan_note_hint() {
            ui.label("此页无文字层，不能添加文字标记；可以放置便签。");
        }
        if self.edit.pending > 0 {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在处理文档，仍可阅读…");
            });
        }
        if let Some(reason) = self
            .edit
            .snapshot
            .as_ref()
            .and_then(|s| s.read_only.as_ref())
        {
            ui.label(format!("仅阅读：{reason}"));
        }
        if self.edit.mode == WorkspaceMode::Organize
            && let Some(reason) = self
                .edit
                .snapshot
                .as_ref()
                .and_then(|s| s.page_restriction.as_ref())
        {
            ui.label(reason);
        }
        if let Some(message) = self.edit.failure.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().error_fg_color, message);
                if ui.button("另存副本…").clicked() {
                    self.request_save(true);
                }
                if ui.button("关闭提示").clicked() {
                    self.edit.failure = None;
                }
            });
        }
        if let Some(message) = self.edit.snapshot.as_ref().and_then(|s| s.impact.clone()) {
            ui.horizontal_wrapped(|ui| {
                ui.label(message);
                if ui.button("知道了").clicked()
                    && let Some(s) = &mut self.edit.snapshot
                {
                    s.impact = None;
                }
            });
        }
        if let Some(path) = self.edit.extracted.clone() {
            ui.horizontal(|ui| {
                ui.label(format!("已提取：{}", path.display()));
                if ui.button("打开提取文件").clicked() {
                    self.edit.open_extracted = Some(path.clone());
                }
                if ui.button("关闭提示").clicked() {
                    self.edit.extracted = None;
                }
            });
        }
    }
    pub(in crate::app) fn edit_overlays(&mut self, context: &egui::Context) {
        self.rich_comment_dialog(context);
        self.original_dialog(context);
        self.forms_overlay(context);
        self.overlay_dialog(context);
        self.catalog_overlay(context);
        self.parts_overlay(context);
        let Some(dialog) = self.edit.dialog.take() else {
            return;
        };
        let mut keep = true;
        let title = match dialog {
            EditDialog::Move => "移动页面",
            EditDialog::Insert => "插入 PDF 页面",
            EditDialog::Note { .. } => "添加便签",
            EditDialog::Reload => "重新加载文档？",
        };
        egui::Modal::new(egui::Id::unique(("edit-dialog", self.id))).show(context, |ui| {
            ui.set_width(360.0);
            ui.heading(title);
            ui.add_space(8.0);
            match &dialog {
                EditDialog::Move => {
                    ui.label(format!(
                        "移动所选 {} 页，保持相对顺序",
                        self.edit.selected.len()
                    ));
                    ui.checkbox(&mut self.edit.at_end, "文档末尾");
                    ui.add_enabled_ui(!self.edit.at_end, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("当前第");
                            ui.add(
                                egui::DragValue::new(&mut self.edit.target)
                                    .range(1..=self.pages.len()),
                            );
                            ui.label("页之前");
                        });
                    });
                    if ui.button("移动").clicked() {
                        let gap = if self.edit.at_end {
                            self.pages.len()
                        } else {
                            self.edit.target.saturating_sub(1)
                        };
                        if let Ok(order) =
                            editing::moved_order(self.pages.len(), &self.edit.selected, gap)
                        {
                            self.submit_edit(EditAction::Arrange(order));
                            keep = false;
                        }
                    }
                }
                EditDialog::Insert => {
                    if ui.button("选择来源 PDF…").clicked() {
                        self.file_dialog(FilePurpose::Insert, context);
                    }
                    if let Some(path) = &self.edit.donor {
                        ui.label(path.display().to_string());
                    }
                    ui.label("来源页码（留空表示全部）");
                    ui.text_edit_singleline(&mut self.edit.donor_range);
                    ui.label("密码（如果需要）");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.edit.donor_password).password(true),
                    );
                    ui.label("受密码保护的来源可阅读，但第一版不解除保护后导入。");
                    ui.checkbox(&mut self.edit.at_end, "文档末尾");
                    ui.add_enabled_ui(!self.edit.at_end, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("当前第");
                            ui.add(
                                egui::DragValue::new(&mut self.edit.target)
                                    .range(0..=self.pages.len()),
                            );
                            ui.label("页之后（0 为开头）");
                        });
                    });
                    ui.label("插入页面及页内批注和链接，不合并来源目录、附件和元数据。");
                    if ui
                        .add_enabled(
                            self.edit.donor.is_some() && !self.edit_busy(),
                            egui::Button::new("插入"),
                        )
                        .clicked()
                    {
                        self.edit.insert_pending = true;
                        self.submit_edit(EditAction::InsertRange {
                            path: self.edit.donor.clone().expect("donor chosen"),
                            password: (!self.edit.donor_password.is_empty())
                                .then(|| self.edit.donor_password.clone()),
                            range: self.edit.donor_range.clone(),
                            at: if self.edit.at_end {
                                self.pages.len()
                            } else {
                                self.edit.target
                            },
                        });
                    }
                    if let Some(error) = &self.edit.failure {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                }
                EditDialog::Note { page, point } => {
                    ui.label(format!("第 {} 页", page + 1));
                    ui.add(
                        egui::TextEdit::multiline(&mut self.edit.note)
                            .desired_rows(5)
                            .desired_width(f32::INFINITY)
                            .hint_text("输入评论…"),
                    );
                    if ui
                        .add_enabled(
                            !self.edit.note.trim().is_empty(),
                            egui::Button::new("添加便签"),
                        )
                        .clicked()
                    {
                        let comment = std::mem::take(&mut self.edit.note);
                        self.edit.select_new = true;
                        self.edit.new_page = *page;
                        self.submit_edit(EditAction::Add {
                            page: *page,
                            kind: AnnotationKind::Note,
                            boxes: vec![[
                                point[0],
                                point[1],
                                (point[0] + 0.035).min(1.0),
                                (point[1] + 0.03).min(1.0),
                            ]],
                            color: self.edit.color.unwrap_or([247, 205, 62]),
                            comment,
                        });
                        keep = false;
                    }
                }
                EditDialog::Reload => {
                    if let Some(label) = self.edit.overlay.staged_label() {
                        ui.label(format!("重新加载将放弃待放置的{label}和未保存修改。"));
                    } else {
                        ui.label("放弃当前未保存修改，并从磁盘重新打开。");
                    }
                    if ui
                        .add_enabled(!self.edit_busy(), egui::Button::new("放弃修改并重新加载"))
                        .clicked()
                    {
                        self.worker.open(OpenRequest {
                            id: self.id,
                            path: self.path.clone(),
                            password: None,
                        });
                        self.loading = true;
                        keep = false;
                    }
                }
            }
            if ui.button("取消").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                keep = false;
            }
        });
        if keep {
            self.edit.dialog = Some(dialog);
        }
    }
    pub(super) fn canvas_annotation_click(&mut self, page: usize, point: [f32; 2]) -> bool {
        if self.edit.mode == WorkspaceMode::Fill {
            return false;
        }
        if self.edit.tool == Some(AnnotationKind::Note) && self.can_begin_edit() {
            self.edit.note.clear();
            self.edit.dialog = Some(EditDialog::Note {
                page,
                point: [point[0].clamp(0.0, 0.96), point[1].clamp(0.0, 0.96)],
            });
            return true;
        }
        let hit = self
            .edit
            .snapshot
            .as_ref()
            .and_then(|s| {
                s.annotations.iter().rev().find(|a| {
                    a.page == page
                        && point[0] >= a.bounds[0]
                        && point[0] <= a.bounds[2]
                        && point[1] >= a.bounds[1]
                        && point[1] <= a.bounds[3]
                })
            })
            .map(|a| (a.page, a.index));
        if let Some((page, index)) = hit {
            self.select_annotation(page, index);
            true
        } else {
            false
        }
    }
    pub(super) fn selected_annotation_bounds(&self, page: usize) -> Option<[f32; 4]> {
        let (p, i) = self.edit.selected_annotation?;
        self.edit
            .snapshot
            .as_ref()?
            .annotations
            .iter()
            .find(|a| a.page == p && a.index == i && p == page)
            .map(|a| a.bounds)
    }
    pub(super) fn quick_annotation(&mut self, ui: &mut egui::Ui) {
        if self.selection.is_none()
            || !self.copy_allowed
            || self.edit.mode != WorkspaceMode::Read
            // Hide while dragging the selection, not while pressing a quick action.
            || self.drag_text.active || ui.ctx().dragged_id().is_some()
        {
            return;
        }
        let context = ui.ctx().clone();
        let position = ui.max_rect().left_top() + Vec2::new(12.0, 8.0);
        egui::Area::new(egui::Id::unique(("quick-markup", self.id)))
            .fixed_pos(position)
            .show(&context, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if self.selection.and_then(TextRange::single_page).is_some() {
                            for k in [
                                AnnotationKind::Highlight,
                                AnnotationKind::Underline,
                                AnnotationKind::StrikeOut,
                            ] {
                                if ui
                                    .add_enabled(
                                        self.can_begin_edit(),
                                        egui::Button::new(k.label()),
                                    )
                                    .clicked()
                                {
                                    self.mark_selection(k);
                                }
                            }
                            if ui
                                .add_enabled(self.can_begin_edit(), egui::Button::new("添加评论"))
                                .clicked()
                            {
                                self.edit.panel = true;
                                self.mark_selection(AnnotationKind::Highlight);
                            }
                        }
                        if ui.button("复制").clicked() {
                            self.copy(ui.ctx());
                        }
                    });
                });
            });
    }
}

fn click_modifiers(events: &[egui::Event], fallback: egui::Modifiers) -> egui::Modifiers {
    events
        .iter()
        .rev()
        .find_map(|event| match event {
            egui::Event::PointerButton {
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers,
                ..
            } => Some(*modifiers),
            _ => None,
        })
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ready() -> ReaderTab {
        let mut tab = ReaderTab::new(1, PathBuf::from("fixture.pdf"), PdfRequests::detached());
        tab.opened = true;
        tab.edit.requested = true;
        tab.pages = Arc::new(vec![
            PageSize {
                width: 600.0,
                height: 800.0
            };
            3
        ]);
        tab.edit.snapshot = Some(EditSnapshot {
            page_ids: vec![10, 20, 30],
            pages: tab.pages.as_ref().clone(),
            ..Default::default()
        });
        tab
    }
    #[test]
    fn edits_remap_reading_and_grid_by_page_identity() {
        let mut t = ready();
        t.current_page = 1;
        t.edit.selected = [0, 2].into_iter().collect();
        t.edit_result(
            Ok(EditSnapshot {
                page_ids: vec![30, 10, 20],
                pages: t.pages.as_ref().clone(),
                dirty: true,
                ..Default::default()
            }),
            true,
        );
        assert_eq!(t.current_page, 2);
        assert_eq!(t.edit.selected, [0, 1].into_iter().collect());
        assert!(t.dirty());
        t.edit_result(
            Ok(EditSnapshot {
                page_ids: vec![30, 10],
                pages: vec![
                    PageSize {
                        width: 600.0,
                        height: 800.0
                    };
                    2
                ],
                ..Default::default()
            }),
            true,
        );
        assert_eq!(t.current_page, 1);
    }
    #[test]
    fn save_failure_retains_dirty_state_and_success_tracks_the_copy() {
        let mut t = ready();
        t.edit.snapshot.as_mut().unwrap().dirty = true;
        t.edit.pending = 1;
        t.save_result(Err("file locked".into()));
        assert!(t.dirty());
        assert!(t.edit.failure.as_ref().unwrap().contains("修改仍保留"));
        t.save_result(Ok(PathBuf::from("copy.pdf")));
        assert!(!t.dirty());
        assert!(t.edit.saved_copy);
        assert_eq!(t.path, PathBuf::from("copy.pdf"));
    }
    #[test]
    fn comment_draft_is_dirty_before_blur_and_edits_are_paused_during_save() {
        let mut t = ready();
        t.edit.comment_changed = true;
        assert!(t.dirty());
        t.edit.save = SavePhase::Queued { as_copy: false };
        assert!(!t.editable());
        t.submit_edit(EditAction::Arrange(vec![1, 0, 2]));
        assert_eq!(t.edit.pending, 0);
    }
    #[test]
    fn page_click_uses_gesture_modifiers_even_if_ctrl_is_released_in_the_same_frame() {
        let events = [egui::Event::PointerButton {
            pos: Pos2::ZERO,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::CTRL,
        }];
        assert!(click_modifiers(&events, egui::Modifiers::NONE).ctrl);
    }
    #[test]
    fn insert_completion_closes_only_its_own_successful_dialog() {
        let mut t = ready();
        t.edit.dialog = Some(EditDialog::Insert);
        t.edit.insert_pending = true;
        t.edit_result(Err("bad donor".into()), false);
        assert!(t.edit.dialog.is_some());
        assert!(!t.edit.insert_pending);
        t.edit.insert_pending = true;
        let snapshot = t.edit.snapshot.clone().unwrap();
        t.edit_result(Ok(snapshot), true);
        assert!(t.edit.dialog.is_none());
    }
    #[test]
    fn lazy_prepare_keeps_new_annotation_selection_pending_until_commit() {
        let mut t = ready();
        t.edit.select_new = true;
        t.edit.new_page = 0;
        let snapshot = t.edit.snapshot.clone().unwrap();
        t.edit_result(Ok(snapshot), false);
        assert!(t.edit.select_new);
        assert!(t.edit.selected_annotation.is_none());
    }
    #[test]
    fn mode_switch_keeps_document_changes_and_navigation_anchor() {
        let mut t = ready();
        t.current_page = 2;
        t.edit.snapshot.as_mut().unwrap().dirty = true;
        t.mode(WorkspaceMode::Organize);
        t.mode(WorkspaceMode::Annotate);
        t.mode(WorkspaceMode::Fill);
        t.mode(WorkspaceMode::Read);
        assert_eq!(t.current_page, 2);
        assert!(t.dirty());
    }
}
