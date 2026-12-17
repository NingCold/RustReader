use super::*;

pub(super) struct Draft {
    page: usize,
    index: usize,
    revision: u64,
    before: String,
    text: String,
    pending: bool,
    error: Option<String>,
}

impl Draft {
    pub(super) fn changed(&self) -> bool {
        self.before != self.text
    }
}
impl ReaderTab {
    pub(super) fn start_rich_comment(&mut self, a: &editing::Annotation) {
        if !self.editable()
            || a.read_only.is_some()
            || a.comment_format != editing::CommentFormat::Rich
        {
            return;
        }
        self.edit.rich_comment = Some(Draft {
            page: a.page,
            index: a.index,
            revision: self.edit.snapshot.as_ref().unwrap().revision,
            before: a.comment.clone(),
            text: a.comment.clone(),
            pending: false,
            error: None,
        });
    }
    pub(super) fn rich_comment_result(&mut self, result: &Result<EditSnapshot, String>) {
        if let Some(r) = &mut self.edit.rich_comment
            && r.pending
        {
            match result {
                Ok(_) => self.edit.rich_comment = None,
                Err(e) => {
                    r.pending = false;
                    r.error = Some(e.clone());
                }
            }
        }
    }
    pub(super) fn rich_comment_dialog(&mut self, ctx: &egui::Context) {
        let ready = self.editable();
        let Some(r) = &mut self.edit.rich_comment else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique(("rich-comment", self.id))).show(ctx, |ui| {
            ui.set_width(370.);
            ui.heading("将评论转为纯文本？");
            ui.label("应用后将移除原评论的字体和排版。可撤销。");
            let edit = egui::TextEdit::multiline(&mut r.text)
                .desired_rows(5)
                .desired_width(f32::INFINITY);
            let response = ui.add_enabled(!r.pending, edit);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, !r.pending, "新评论")
            });
            if let Some(e) = &r.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.horizontal(|ui| {
                apply = ui
                    .add_enabled(
                        ready && !r.pending && r.changed(),
                        egui::Button::new("转换并应用"),
                    )
                    .clicked();
                cancel = ui
                    .add_enabled(!r.pending, egui::Button::new("取消"))
                    .clicked();
            });
        });
        cancel |= !r.pending
            && !self.ime_active
            && modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if cancel {
            self.edit.rich_comment = None;
        } else if apply {
            let action = EditAction::ConvertRichComment {
                page: r.page,
                index: r.index,
                revision: r.revision,
                comment: r.text.clone(),
            };
            r.pending = true;
            self.submit_edit(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rich_comment_draft_cancels_without_writing_and_failed_edit_retains_text() {
        let mut tab = ReaderTab::new(9, PathBuf::from("input.pdf"), PdfRequests::detached());
        tab.opened = true;
        tab.loading = false;
        tab.edit.snapshot = Some(EditSnapshot::default());
        tab.edit.requested = true;
        let a = editing::Annotation {
            page: 0,
            index: 0,
            kind: AnnotationKind::Note,
            comment: "previous".into(),
            comment_format: editing::CommentFormat::Rich,
            quote: String::new(),
            color: [0; 3],
            bounds: [0.; 4],
            read_only: None,
        };
        tab.start_rich_comment(&a);
        assert!(tab.has_edit_dialog() && !tab.has_unconfirmed_input() && !tab.dirty());
        let r = tab.edit.rich_comment.as_mut().unwrap();
        r.text = "draft".into();
        assert!(tab.has_unconfirmed_input());
        let ctx = egui::Context::default();
        let frame = |t: &mut ReaderTab, events| {
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| t.rich_comment_dialog(ui.ctx()),
            );
            frame.textures_delta.clear();
        };
        frame(&mut tab, vec![]);
        frame(
            &mut tab,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!tab.has_edit_dialog() && !tab.has_unconfirmed_input() && !tab.dirty());
        tab.start_rich_comment(&a);
        let r = tab.edit.rich_comment.as_mut().unwrap();
        r.text = "retry".into();
        r.pending = true;
        tab.rich_comment_result(&Err("file changed".into()));
        let r = tab.edit.rich_comment.as_ref().unwrap();
        assert!(!r.pending && r.changed() && r.text == "retry" && r.error.is_some());
    }
}
