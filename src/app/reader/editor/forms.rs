use super::*;
use crate::editing::forms::{Field, FieldEdit, FieldId, FieldKind, Value};

pub(super) struct FormUi {
    open: bool,
    selected: Option<FieldId>,
    original: Value,
    draft: Value,
}
impl Default for FormUi {
    fn default() -> Self {
        Self {
            open: false,
            selected: None,
            original: Value::None,
            draft: Value::None,
        }
    }
}
impl FormUi {
    pub(super) fn open(&self) -> bool {
        self.open
    }
    pub(super) fn has_unconfirmed(&self) -> bool {
        self.open && self.original != self.draft
    }
    fn select(&mut self, f: &Field) {
        self.selected = Some(f.id);
        self.original = f.value.clone();
        self.draft = f.value.clone()
    }
}
impl ReaderTab {
    pub(super) fn forms_toolbar(&mut self, ui: &mut egui::Ui) {
        let ready = self.edit.snapshot.is_some();
        if ui
            .add_enabled(ready, egui::Button::new("表单字段"))
            .clicked()
        {
            self.edit.forms = FormUi {
                open: true,
                ..Default::default()
            };
            if let Some(s) = &self.edit.snapshot
                && let Some(f) = s
                    .forms
                    .fields
                    .iter()
                    .find(|f| f.pages.contains(&self.current_page))
                    .or(s.forms.fields.first())
            {
                self.edit.forms.select(f);
            }
        }
    }
    pub(super) fn forms_overlay(&mut self, ctx: &egui::Context) {
        let ready = self.editable();
        let state = &mut self.edit.forms;
        if !state.open {
            return;
        }
        let Some(s) = &self.edit.snapshot else { return };
        let mut go = None;
        let mut action = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique(("forms", self.id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 64.).clamp(260., 460.));
            ui.heading("填写表单字段");
            ui.separator();
            if let Some(reason) = s.read_only.as_ref().or(s.forms.restriction.as_ref()) {
                ui.label(reason);
            } else if s.forms.fields.is_empty() {
                ui.label("此文档没有交互表单字段。");
            } else {
                let fields = &s.forms.fields;
                if let Some(f) = fields.iter().find(|f| Some(f.id) == state.selected)
                    && f.value != state.original
                {
                    state.select(f);
                }
                let dirty = state.original != state.draft;
                egui::ScrollArea::vertical()
                    .id_salt("acro-field-list")
                    .max_height((ctx.content_rect().height() * 0.22).clamp(62., 168.))
                    .show(ui, |ui| {
                        for f in fields {
                            let title = format!(
                                "{}    ·    {}",
                                f.name,
                                f.pages.first().map_or_else(
                                    || "无可视页".into(),
                                    |p| format!("第 {} 页", p + 1)
                                )
                            );
                            ui.add_enabled_ui(
                                ready && (!dirty || state.selected == Some(f.id)),
                                |ui| {
                                    if ui
                                        .selectable_label(state.selected == Some(f.id), title)
                                        .clicked()
                                        && !dirty
                                    {
                                        state.select(f);
                                    }
                                },
                            );
                        }
                    });
                ui.separator();
                if let Some(f) = fields.iter().find(|f| Some(f.id) == state.selected) {
                    let title = ui
                        .horizontal_wrapped(|ui| {
                            let label = ui.strong(&f.name);
                            if let Some(&p) = f.pages.first()
                                && ui
                                    .add_enabled(!dirty, egui::Button::new("定位页面"))
                                    .clicked()
                            {
                                go = Some(p);
                                close = true;
                            }
                            label.id
                        })
                        .inner;
                    if let Some(msg) = &f.restriction {
                        ui.label(msg);
                    } else {
                        ui.add_enabled_ui(ready, |ui| match &f.kind {
                            FieldKind::Text { multiline } => {
                                if let Value::Text(v) = &mut state.draft {
                                    let edit = if *multiline {
                                        egui::TextEdit::multiline(v).desired_rows(3)
                                    } else {
                                        egui::TextEdit::singleline(v)
                                    };
                                    ui.add(edit.desired_width(f32::INFINITY)).labelled_by(title);
                                }
                            }
                            FieldKind::Check => {
                                if let Value::Check(b) = &mut state.draft {
                                    ui.checkbox(b, "已勾选");
                                }
                            }
                            FieldKind::Radio(options) => {
                                for (i, label) in options.iter().enumerate() {
                                    ui.radio_value(&mut state.draft, Value::Pick(i), label);
                                }
                            }
                            FieldKind::Combo { labels, editable } => {
                                let current = match &state.draft {
                                    Value::Pick(i) => {
                                        labels.get(*i).map_or("请选择", String::as_str)
                                    }
                                    Value::Text(_) => "自定义",
                                    _ => "请选择",
                                };
                                egui::ComboBox::from_id_salt(("field-choice", f.id))
                                    .selected_text(current)
                                    .width(ui.available_width())
                                    .show_ui(ui, |ui| {
                                        for (i, label) in labels.iter().enumerate() {
                                            ui.selectable_value(
                                                &mut state.draft,
                                                Value::Pick(i),
                                                label,
                                            );
                                        }
                                        if *editable
                                            && ui
                                                .selectable_label(
                                                    matches!(state.draft, Value::Text(_)),
                                                    "自定义",
                                                )
                                                .clicked()
                                        {
                                            state.draft = Value::Text(String::new());
                                        }
                                    });
                                if *editable && let Value::Text(v) = &mut state.draft {
                                    ui.add(
                                        egui::TextEdit::singleline(v).desired_width(f32::INFINITY),
                                    )
                                    .labelled_by(title);
                                }
                            }
                            FieldKind::Other => {}
                        });
                    }
                }
            }
            if let Some(err) = &self.edit.failure {
                ui.colored_label(ui.visuals().error_fg_color, err);
            }
            ui.separator();
            let changed = state.draft != state.original;
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(ready && changed, egui::Button::new("应用字段"))
                    .clicked()
                    && let Some(id) = state.selected
                {
                    action = Some(EditAction::Fill(FieldEdit {
                        field: id,
                        value: state.draft.clone(),
                    }))
                }
                if changed && ui.button("放弃输入").clicked() {
                    state.draft = state.original.clone();
                }
                close |= ui
                    .add_enabled(!changed, egui::Button::new("完成"))
                    .clicked();
            });
        });
        if (modal.should_close() && state.draft == state.original) || close {
            state.open = false;
        }
        if let Some(page) = go {
            self.go(page, true);
        }
        if let Some(action) = action {
            self.submit_edit(action);
        }
    }
}
