//! Per-book TXT contents. Only source coordinates and local edits are saved.
use super::*;
use flow::{Chapter, OutlineRule, TxtOutline};

pub(super) struct Dialog {
    offset: Option<usize>,
    input: String,
    error: Option<&'static str>,
    focus: bool,
}

impl Dialog {
    fn new(offset: Option<usize>, input: String) -> Self {
        Self {
            offset,
            input,
            error: None,
            focus: true,
        }
    }
}

impl TextTab {
    pub(super) fn rebuild(&mut self, ctx: &egui::Context, next: TxtOutline) {
        if next != self.outline && !self.loading() {
            self.reindex = Some(next);
            self.load(ctx);
        }
    }

    pub(super) fn outline_options(&mut self, ui: &mut egui::Ui, doc: &Content) {
        ui.menu_button("目录规则", |ui| {
            for (rule, label) in [
                (OutlineRule::Smart, "智能识别"),
                (OutlineRule::Chapters, "卷章回节"),
                (OutlineRule::Numbered, "数字编号"),
            ] {
                if ui
                    .selectable_label(self.outline.rule == rule, label)
                    .clicked()
                {
                    let mut next = self.outline.clone();
                    next.rule = rule;
                    self.rebuild(ui.ctx(), next);
                    ui.close();
                }
            }
            let custom = match &self.outline.rule {
                OutlineRule::Custom(s) => Some(s),
                _ => None,
            };
            if ui
                .selectable_label(custom.is_some(), "自定义正则…")
                .clicked()
            {
                self.outline_dialog = Some(Dialog::new(None, custom.cloned().unwrap_or_default()));
                ui.close();
            }
        });
        let selection = self.canvas.selection;
        let label = if selection.is_some() {
            "选中段落加入目录…"
        } else {
            "当前段落加入目录…"
        };
        if ui.button(label).clicked() {
            let pos = selection.map_or(self.canvas.top, |(a, b)| a.min(b));
            let line = &doc.book.blocks[pos.block];
            let title = line.text.trim().chars().take(60).collect();
            self.outline_dialog = Some(Dialog::new(Some(line.offset), title));
            ui.close();
        }
        if self.outline != TxtOutline::default() && ui.button("重置本书目录").clicked() {
            self.rebuild(ui.ctx(), TxtOutline::default());
            ui.close();
        }
    }

    pub(super) fn edit_chapter(&mut self, ui: &mut egui::Ui, doc: &Content, chapter: &Chapter) {
        let offset = doc.book.blocks[chapter.pos.block].offset;
        if ui.button("修改目录标题…").clicked() {
            self.outline_dialog = Some(Dialog::new(Some(offset), chapter.title.clone()));
            ui.close();
        }
        if ui.button("从目录移除").clicked() {
            let mut next = self.outline.clone();
            next.edit(doc.revision, offset, None);
            self.rebuild(ui.ctx(), next);
            ui.close();
        }
    }

    pub(super) fn show_outline_dialog(&mut self, ctx: &egui::Context, doc: &Content) {
        let Some(mut dialog) = self.outline_dialog.take() else {
            return;
        };
        let mut close = false;
        egui::Modal::new(egui::Id::unique(("txt-outline", self.id))).show(ctx, |ui| {
            let title = dialog.offset.is_some();
            ui.heading(if title {
                "目录标题"
            } else {
                "自定义目录正则"
            });
            let input = ui.add(
                egui::TextEdit::singleline(&mut dialog.input)
                    .desired_width(320.)
                    .hint_text(if title {
                        "输入标题"
                    } else {
                        r"^札记\s*\d+"
                    }),
            );
            if std::mem::take(&mut dialog.focus) {
                input.request_focus();
            }
            if input.changed() {
                dialog.error = None;
            }
            if let Some(msg) = dialog.error {
                ui.colored_label(ui.visuals().error_fg_color, msg);
            }
            ui.horizontal(|ui| {
                if ui.button("应用").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let mut next = self.outline.clone();
                    if let Some(offset) = dialog.offset {
                        let name = dialog.input.trim();
                        if name.is_empty() || name.chars().count() > 120 {
                            dialog.error = Some("请输入 1 到 120 个字符的标题。");
                            return;
                        }
                        next.edit(doc.revision, offset, Some(name.to_owned()));
                    } else {
                        match OutlineRule::custom(&dialog.input) {
                            Ok(rule) => next.rule = rule,
                            Err(e) => {
                                dialog.error = Some(e);
                                return;
                            }
                        }
                    }
                    self.rebuild(ctx, next);
                    close = true;
                }
                if ui.button("取消").clicked() {
                    close = true;
                }
            });
        });
        if !close {
            self.outline_dialog = Some(dialog);
        }
    }
}
