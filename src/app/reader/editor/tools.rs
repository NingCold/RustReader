//! The mode picker stays with the canvas. The inspector is for the current
//! document task, or for a comment explicitly opened while reading.
use super::*;

const MODES: [WorkspaceMode; 5] = [
    WorkspaceMode::Read,
    WorkspaceMode::Annotate,
    WorkspaceMode::Fill,
    WorkspaceMode::Original,
    WorkspaceMode::Organize,
];

impl WorkspaceMode {
    fn label(self) -> &'static str {
        match self {
            Self::Read => "返回阅读",
            Self::Original => "编辑内容",
            Self::Organize => "整理页面",
            Self::Annotate => "批注",
            Self::Fill => "填写与签名",
        }
    }
}
impl ReaderTab {
    fn can_switch_tools(&self) -> bool {
        self.opened && !self.loading && !self.edit.overlay.picking() && !self.has_edit_dialog()
    }
    fn tools_id(&self) -> egui::Id {
        egui::Id::unique(("pdf-tools", self.id))
    }
    pub(in crate::app::reader) fn open_pdf_tools(&self, context: &egui::Context) {
        if self.can_switch_tools() {
            egui::Popup::open_id(context, self.tools_id());
        }
    }
    pub(in crate::app) fn mode_picker(&mut self, ui: &mut egui::Ui) {
        let id = self.tools_id();
        let open = egui::Popup::is_id_open(ui.ctx(), id);
        let current = self.edit.mode;
        let caption = if current == WorkspaceMode::Read {
            "PDF 工具"
        } else {
            current.label()
        };
        let chevron = egui::Atom::paint(Vec2::splat(12.), move |ui, args| {
            let c = args.rect.center();
            let y = if open { -1.8 } else { 1.8 };
            ui.painter().add(egui::Shape::line(
                vec![
                    c + egui::vec2(-4., -y),
                    c + egui::vec2(0., y),
                    c + egui::vec2(4., -y),
                ],
                egui::Stroke::new(1.5, appearance::ink(ui)),
            ));
        });
        let button = ui
            .add_enabled(
                self.can_switch_tools(),
                egui::Button::new((caption, chevron)).selected(open),
            )
            .on_hover_text("PDF 工具 · Alt+T");
        egui::Popup::menu(&button).id(id).width(142.).show(|ui| {
            for mode in MODES {
                if mode == WorkspaceMode::Read && current == mode {
                    continue;
                }
                if ui.selectable_label(current == mode, mode.label()).clicked() {
                    if mode == WorkspaceMode::Read && self.view.tools == ToolView::Annotations {
                        self.hide_tools();
                    } else if current != mode {
                        self.mode(mode);
                    }
                    ui.close();
                }
                if mode == WorkspaceMode::Read {
                    ui.separator();
                }
            }
        });
    }
    /// Returns true when the application should open its multi-source PDF creator.
    pub(in crate::app) fn document_tools(&mut self, ui: &mut egui::Ui) -> bool {
        let mut merge = false;
        egui::ScrollArea::vertical()
            .id_salt(("document-tools", self.id, self.edit.mode as u8))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mode = self.edit.mode;
                if !matches!(mode, WorkspaceMode::Read | WorkspaceMode::Annotate) {
                    ui.add_space(4.);
                    ui.label(egui::RichText::new(mode.label()).size(20.).strong());
                    ui.add_space(6.);
                }
                match mode {
                    WorkspaceMode::Fill => {
                        self.forms_toolbar(ui);
                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui| self.overlay_toolbar(ui));
                    }
                    WorkspaceMode::Original => {
                        ui.horizontal_wrapped(|ui| self.original_toolbar(ui));
                        ui.add_space(6.);
                        self.original_panel(ui);
                    }
                    WorkspaceMode::Read | WorkspaceMode::Annotate => {
                        self.annotation_tools(ui);
                        if mode == WorkspaceMode::Read || self.edit.panel {
                            ui.add_space(8.);
                            self.annotation_panel(ui);
                        }
                    }
                    WorkspaceMode::Organize => {
                        self.organize_tools(ui);
                        ui.add_space(8.);
                        merge = ui
                            .add_enabled(self.can_switch_tools(), egui::Button::new("合并 PDF…"))
                            .clicked();
                    }
                }
            });
        merge
    }

    fn annotation_tools(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            for k in [
                AnnotationKind::Highlight,
                AnnotationKind::Underline,
                AnnotationKind::StrikeOut,
                AnnotationKind::Note,
            ] {
                if ui
                    .add_enabled(
                        self.editable()
                            && (k == AnnotationKind::Note
                                || self.copy_allowed
                                    && self.cache.get(&self.current_page).is_some_and(|c| {
                                        c.text.as_ref().is_ok_and(|t| !t.glyphs.is_empty())
                                    })),
                        egui::Button::new(k.label()).selected(self.edit.tool == Some(k)),
                    )
                    .clicked()
                {
                    if self.edit.mode == WorkspaceMode::Read {
                        self.mode(WorkspaceMode::Annotate);
                    }
                    self.flush_comment();
                    self.edit.selected_annotation = None;
                    if k != AnnotationKind::Note
                        && self.selection.and_then(TextRange::single_page).is_some()
                    {
                        self.mark_selection(k);
                    } else {
                        self.edit.tool = if self.edit.tool == Some(k) {
                            None
                        } else {
                            Some(k)
                        };
                        self.hand = false;
                    }
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if ui
                .selectable_label(self.edit.tool.is_none(), "选择")
                .clicked()
            {
                self.edit.tool = None;
            }
            ui.menu_button("颜色", |ui| self.color_choices(ui, false));
            if self.edit.mode == WorkspaceMode::Annotate
                && ui.selectable_label(self.edit.panel, "批注列表").clicked()
            {
                self.flush_comment();
                self.edit.panel = !self.edit.panel;
            }
        });
    }
    fn organize_tools(&mut self, ui: &mut egui::Ui) {
        let enabled = self.editable()
            && !self.edit.selected.is_empty()
            && self
                .edit
                .snapshot
                .as_ref()
                .is_some_and(|s| s.page_restriction.is_none());
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.menu_button("旋转", |ui| {
                    for (turns, label) in [(1, "顺时针 90°"), (-1, "逆时针 90°"), (2, "180°")]
                    {
                        if ui.button(label).clicked() {
                            self.submit_edit(EditAction::Rotate {
                                pages: self.edit.selected.iter().copied().collect(),
                                turns,
                            });
                            ui.close();
                        }
                    }
                });
                if ui
                    .add_enabled(
                        self.edit.selected.len() < self.pages.len(),
                        egui::Button::new("删除"),
                    )
                    .on_hover_text("Delete · 可撤销")
                    .clicked()
                {
                    self.delete_pages();
                }
                if ui.button("移动").clicked() {
                    self.edit.dialog = Some(EditDialog::Move);
                    self.edit.target = 1;
                    self.edit.at_end = false;
                }
                if ui.button("提取").clicked() {
                    self.file_dialog(FilePurpose::Extract, ui.ctx());
                }
            });
        });
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            self.parts_toolbar(ui);
            if ui
                .add_enabled(
                    self.editable()
                        && self
                            .edit
                            .snapshot
                            .as_ref()
                            .is_some_and(|s| s.page_restriction.is_none()),
                    egui::Button::new("插入 PDF"),
                )
                .clicked()
            {
                self.edit.target = self
                    .edit
                    .selected
                    .last()
                    .map(|p| p + 1)
                    .unwrap_or(self.pages.len());
                self.edit.at_end = self.edit.target == self.pages.len();
                self.edit.dialog = Some(EditDialog::Insert);
                self.edit.donor = None;
                self.edit.donor_range.clear();
                self.edit.donor_password.clear();
            }
            self.catalog_toolbar(ui);
        });
    }
}
