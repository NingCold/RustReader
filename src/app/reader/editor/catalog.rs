use super::parts::text_box;
use super::*;
use crate::editing::catalog::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Outline,
    Labels,
}
pub(super) struct CatalogForm {
    tab: Tab,
    selected: Option<BookmarkId>,
    parent: Option<BookmarkId>,
    title: String,
    page: usize,
    label_selected: Option<usize>,
    range: LabelRange,
    initial_page: usize,
    after_add: bool,
    after_label: Option<usize>,
}
impl CatalogForm {
    fn new(state: &CatalogState, page: usize) -> Self {
        let mut f = Self {
            tab: Tab::Outline,
            selected: None,
            parent: None,
            title: String::new(),
            page: page + 1,
            label_selected: None,
            range: LabelRange::decimal(page),
            initial_page: page,
            after_add: false,
            after_label: None,
        };
        f.select_book(state.bookmarks.first(), None);
        f.select_label(state.labels.iter().rev().find(|r| r.page <= page));
        f
    }
    fn select_book(&mut self, b: Option<&Bookmark>, parent: Option<BookmarkId>) {
        self.selected = b.map(|r| r.id);
        self.parent = b.and_then(|r| r.parent).or(parent);
        self.title = b.map_or_else(String::new, |b| b.title.clone());
        self.page = b.and_then(|b| b.page).unwrap_or(self.initial_page) + 1;
    }
    fn select_label(&mut self, r: Option<&LabelRange>) {
        self.label_selected = r.map(|v| v.page);
        self.range = r
            .cloned()
            .unwrap_or_else(|| LabelRange::decimal(self.initial_page));
    }
    pub(super) fn refresh(&mut self, s: &CatalogState) {
        let b = if self.after_add {
            s.bookmarks.iter().max_by_key(|b| b.id)
        } else {
            s.bookmarks.iter().find(|r| Some(r.id) == self.selected)
        };
        self.select_book(b, None);
        self.after_add = false;
        let target = self.after_label.take().or(self.label_selected);
        self.select_label(s.labels.iter().find(|r| Some(r.page) == target));
    }
    fn outlines(
        &mut self,
        ui: &mut egui::Ui,
        s: &CatalogState,
        count: usize,
    ) -> Option<CatalogEdit> {
        if let Some(error) = &s.outline_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
            return None;
        }
        let mut action = None;
        egui::ScrollArea::vertical()
            .id_salt("bookmark-list")
            .max_height(156.)
            .show(ui, |ui| {
                if s.bookmarks.is_empty() {
                    ui.label("尚无目录项");
                }
                for b in &s.bookmarks {
                    ui.horizontal(|ui| {
                        ui.add_space((b.depth.min(12) * 12) as f32);
                        let caption = match b.page {
                            Some(p) => format!("{}　·　{}", b.title, p + 1),
                            None => b.title.clone(),
                        };
                        if ui
                            .selectable_label(self.selected == Some(b.id), caption)
                            .clicked()
                        {
                            self.select_book(Some(b), None);
                        }
                    });
                }
            });
        ui.horizontal_wrapped(|ui| {
            if ui.button("新增一级目录").clicked() {
                self.select_book(None, None);
            }
            if ui
                .add_enabled(self.selected.is_some(), egui::Button::new("新增子目录"))
                .clicked()
            {
                self.select_book(None, self.selected);
            }
            if let Some(id) = self.selected {
                let siblings = s
                    .bookmarks
                    .iter()
                    .filter(|b| b.parent == self.parent)
                    .collect::<Vec<_>>();
                if let Some(i) = siblings.iter().position(|b| b.id == id) {
                    for (caption, enabled, direction) in [
                        ("上移", i > 0, BookmarkMove::Up),
                        ("下移", i + 1 < siblings.len(), BookmarkMove::Down),
                        ("降级", i > 0, BookmarkMove::Indent),
                        ("升级", self.parent.is_some(), BookmarkMove::Outdent),
                    ] {
                        if ui
                            .add_enabled(enabled, egui::Button::new(caption))
                            .clicked()
                        {
                            action = Some(CatalogEdit::Move { id, direction });
                        }
                    }
                }
            }
        });
        ui.separator();
        if self.selected.is_none() {
            ui.strong(
                self.parent
                    .and_then(|id| s.bookmarks.iter().find(|r| r.id == id))
                    .map_or_else(
                        || "新增一级目录".to_owned(),
                        |r| format!("新增子目录 · {}", r.title),
                    ),
            );
        }
        ui.label("目录标题");
        text_box(ui, &mut self.title, "输入标题", "目录标题");
        let b = s.bookmarks.iter().find(|r| Some(r.id) == self.selected);
        let mut assign_group = false;
        ui.horizontal(|ui| {
            ui.label("目标文件页");
            if b.is_some_and(|b| !b.can_retarget) {
                ui.label("保留原动作");
            } else if b.is_some_and(|b| b.page.is_none()) {
                ui.add(egui::DragValue::new(&mut self.page).range(1..=count));
                assign_group = ui.button("设为目标").clicked();
            } else {
                ui.add(egui::DragValue::new(&mut self.page).range(1..=count));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if let Some(b) = b {
                let new_page = if assign_group
                    || (b.can_retarget && b.page.is_some_and(|p| p + 1 != self.page))
                {
                    Some(self.page - 1)
                } else {
                    None
                };
                let changed = !self.title.trim().is_empty()
                    && (self.title.trim() != b.title || new_page.is_some());
                let submit = ui
                    .add_enabled(changed, egui::Button::new("应用修改"))
                    .clicked();
                if changed && (assign_group || submit) {
                    action = Some(CatalogEdit::Update {
                        id: b.id,
                        title: self.title.clone(),
                        new_page,
                    });
                }
                if ui
                    .button("删除目录项")
                    .on_hover_text("子目录将提升一级，可撤销")
                    .clicked()
                {
                    action = Some(CatalogEdit::Delete(b.id));
                }
            } else if ui
                .add_enabled(
                    !self.title.trim().is_empty(),
                    egui::Button::new("添加目录项"),
                )
                .clicked()
            {
                self.after_add = true;
                action = Some(CatalogEdit::Add {
                    parent: self.parent,
                    title: self.title.clone(),
                    page: self.page - 1,
                });
            }
        });
        action
    }
    fn labels(&mut self, ui: &mut egui::Ui, s: &CatalogState, count: usize) -> Option<CatalogEdit> {
        if let Some(error) = &s.labels_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
            return None;
        }
        let mut action = None;
        egui::ScrollArea::vertical()
            .id_salt("label-list")
            .max_height(138.)
            .show(ui, |ui| {
                if s.labels.is_empty() {
                    ui.label("尚无页码分段");
                }
                for (i, r) in s.labels.iter().enumerate() {
                    let end = s.labels.get(i + 1).map_or(count, |n| n.page);
                    let span = if end == r.page + 1 {
                        format!("{}", end)
                    } else {
                        format!("{}–{}", r.page + 1, end)
                    };
                    let sample = if r.style == LabelStyle::Prefix {
                        r.prefix.clone()
                    } else {
                        format!(
                            "{}{}　起始 {}",
                            if r.prefix.is_empty() {
                                String::new()
                            } else {
                                format!("{} · ", r.prefix)
                            },
                            r.style.caption(),
                            r.start
                        )
                    };
                    if ui
                        .selectable_label(
                            self.label_selected == Some(r.page),
                            format!("文件页 {span}　　{sample}"),
                        )
                        .clicked()
                    {
                        self.select_label(Some(r));
                    }
                }
            });
        if ui.button("新增分段").clicked() {
            self.select_label(None);
        }
        ui.separator();
        let mut start_page = self.range.page + 1;
        egui::Grid::new("label-form")
            .spacing([18., 8.])
            .show(ui, |ui| {
                ui.label("起始文件页");
                ui.add(egui::DragValue::new(&mut start_page).range(1..=count));
                ui.end_row();
                ui.label("编号样式");
                egui::ComboBox::from_id_salt("label-style")
                    .selected_text(self.range.style.caption())
                    .show_ui(ui, |ui| {
                        for style in LabelStyle::ALL {
                            ui.selectable_value(&mut self.range.style, style, style.caption());
                        }
                    });
                ui.end_row();
                ui.label("前缀");
                text_box(ui, &mut self.range.prefix, "可留空", "页码前缀");
                ui.end_row();
                if self.range.style != LabelStyle::Prefix {
                    ui.label("起始编号");
                    ui.add(egui::DragValue::new(&mut self.range.start).range(1..=i32::MAX as u32));
                    ui.end_row();
                }
            });
        self.range.page = start_page - 1;
        let duplicate = s
            .labels
            .iter()
            .any(|r| r.page == self.range.page && Some(r.page) != self.label_selected);
        let needs_prefix = self.range.style == LabelStyle::Prefix && self.range.prefix.is_empty();
        if duplicate {
            ui.label("该文件页已有分段，请修改起始文件页。");
        }
        if needs_prefix {
            ui.label("仅前缀样式需要填写前缀。");
        }
        let same = s
            .labels
            .iter()
            .any(|r| Some(r.page) == self.label_selected && *r == self.range);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !same && !duplicate && !needs_prefix,
                    egui::Button::new(if self.label_selected.is_some() {
                        "应用修改"
                    } else {
                        "添加分段"
                    }),
                )
                .clicked()
            {
                self.after_label = Some(self.range.page);
                action = Some(CatalogEdit::SetLabel {
                    previous: self.label_selected,
                    range: self.range.clone(),
                });
            }
            if let Some(p) = self.label_selected
                && ui
                    .add_enabled(p > 0 || s.labels.len() == 1, egui::Button::new("删除分段"))
                    .on_hover_text("第一段必须从文件首页开始")
                    .clicked()
            {
                action = Some(CatalogEdit::DeleteLabel(p));
            }
        });
        action
    }
}
impl ReaderTab {
    pub(super) fn catalog_toolbar(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(self.editable(), egui::Button::new("目录与页码"))
            .clicked()
            && let Some(s) = &self.edit.snapshot
        {
            let page = self
                .edit
                .selected
                .first()
                .copied()
                .unwrap_or(self.current_page);
            self.edit.catalog = Some(CatalogForm::new(&s.catalog, page));
            self.edit.failure = None;
        }
    }
    pub(super) fn catalog_overlay(&mut self, ctx: &egui::Context) {
        let ready = self.editable();
        let Some(f) = self.edit.catalog.as_mut() else {
            return;
        };
        let Some(s) = self.edit.snapshot.as_ref() else {
            return;
        };
        let mut action = None;
        let mut close = false;
        egui::Modal::new(egui::Id::unique(("catalog-editor", self.id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 72.).clamp(260., 472.));
            ui.heading("目录与页码");
            ui.add_enabled_ui(ready, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut f.tab, Tab::Outline, "目录");
                    ui.selectable_value(&mut f.tab, Tab::Labels, "页码标签");
                });
                ui.separator();
                action = match f.tab {
                    Tab::Outline => f.outlines(ui, &s.catalog, s.pages.len()),
                    Tab::Labels => f.labels(ui, &s.catalog, s.pages.len()),
                }
                .map(EditAction::Catalog);
            });
            if let Some(error) = &self.edit.failure {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(ready && s.can_undo, egui::Button::new("撤销"))
                    .clicked()
                {
                    action = Some(EditAction::Undo);
                }
                if ui
                    .add_enabled(ready && s.can_redo, egui::Button::new("重做"))
                    .clicked()
                {
                    action = Some(EditAction::Redo);
                }
                close = ui.add_enabled(ready, egui::Button::new("完成")).clicked();
            });
        });
        if close {
            self.edit.catalog = None;
        }
        if let Some(action) = action {
            self.submit_edit(action);
        }
    }
}
