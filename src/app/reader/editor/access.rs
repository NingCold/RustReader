//! Per-tab coordination. PDF permissions remain specific to the requested operation.
use super::*;

impl ReaderTab {
    /// User input that has no auto-apply path. Closing must return to the editor.
    pub(in crate::app) fn has_unconfirmed_input(&self) -> bool {
        self.edit.rich_comment.as_ref().is_some_and(|r| r.changed())
            || self.edit.forms.has_unconfirmed()
            || self.edit.overlay.has_unconfirmed()
            || self.edit.original.has_unconfirmed()
    }
    pub(in crate::app::reader) fn has_unapplied_input(&self) -> bool {
        self.has_unconfirmed_input() || self.has_unapplied_comment()
    }
    /// These jobs cannot share the working PDF with another edit or save.
    /// The native print preview has its own assets and no longer owns the PDF.
    fn revision_reserved(&self) -> bool {
        (self.opened && self.loading)
            || self.output.locks_revision()
            || self.certificates.busy()
            || self.ocr.busy()
            || self.edit.parts.busy()
            || self.edit.overlay.picking()
            || self.edit.original.picking()
            || self.edit.files.is_some()
    }
    pub(in crate::app) fn edit_busy(&self) -> bool {
        self.revision_reserved() || self.edit.pending > 0 || self.edit.save != SavePhase::Idle
    }
    pub(super) fn can_begin_edit(&self) -> bool {
        self.opened && !self.edit_busy() && self.known_document_restriction().is_none()
    }
    pub(super) fn editable(&self) -> bool {
        self.can_begin_edit() && self.edit.snapshot.is_some()
    }
    pub(in crate::app) fn can_request_save(&self) -> bool {
        // Save may be requested before prepare_edit/flush_comment finishes.
        self.opened
            && !self.revision_reserved()
            && self.edit.save == SavePhase::Idle
            && self.known_document_restriction().is_none()
            && !self.edit.original.dialog_open()
            && self.edit.rich_comment.is_none()
    }
    pub(super) fn can_dispatch_queued_edit(&self) -> bool {
        // A later save waits for this already accepted edit, not the reverse.
        self.opened
            && !self.revision_reserved()
            && self.edit.pending == 0
            && self.edit.snapshot.is_some()
            && self.known_document_restriction().is_none()
    }
    pub(in crate::app) fn history_available(&self) -> (bool, bool) {
        self.edit
            .snapshot
            .as_ref()
            .filter(|_| self.can_begin_edit())
            .map(|s| (s.can_undo, s.can_redo))
            .unwrap_or_default()
    }
    pub(in crate::app) fn can_start_document_job(&self) -> bool {
        self.opened && !self.edit_busy() && !self.has_output_job() && !self.has_edit_dialog()
    }
    pub(in crate::app::reader) fn applied_job_block(&self) -> Option<&'static str> {
        if !self.opened || self.loading {
            Some("请先打开 PDF。")
        } else if self.has_unapplied_input() {
            Some("请先应用或放弃当前输入。")
        } else if !self.can_start_document_job() {
            Some("请先完成当前文档操作。")
        } else {
            None
        }
    }
    pub(in crate::app) fn needs_close_confirmation(&self) -> bool {
        // Unconfirmed input is handled before this: it cannot be discarded
        // by the save/discard prompt. A print preview still needs a close prompt.
        self.dirty() || self.edit_busy() || self.has_output_job()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::reader::tests::tab;
    use std::path::Path;

    fn note() -> EditAction {
        EditAction::Add {
            page: 0,
            kind: AnnotationKind::Note,
            boxes: vec![[0.1, 0.1, 0.2, 0.2]],
            color: [10, 20, 30],
            comment: "first annotation".into(),
        }
    }
    // Use the same path and overwrite precondition as the native file chooser.
    fn choose_destination(tab: &mut ReaderTab, target: &Path) {
        let (send, reply) = mpsc::channel();
        tab.edit.files = Some((FilePurpose::Save, reply));
        let stamp = FileStamp::read(target).unwrap();
        send.send(Ok(Some((target.to_owned(), stamp)))).unwrap();
    }
    fn assert_saved_note(path: &Path) {
        let reopened = lopdf::Document::load(path).unwrap();
        let pages = reopened.get_pages();
        let annotations = reopened.get_page_annotations(pages[&1]).unwrap();
        assert_eq!(annotations.len(), 1);
        let text = lopdf::decode_text_string(annotations[0].get(b"Contents").unwrap()).unwrap();
        assert_eq!(text, "first annotation");
        assert!(reopened.get_page_annotations(pages[&2]).unwrap().is_empty());
    }
    #[test]
    #[ignore = "real PDFium owner thread; run in an isolated test process"]
    fn first_annotation_then_ctrl_s_persists_once_in_a_new_pdf() {
        use crate::app::reader::interaction_tests::{pump_until, write_two_page_fixture};
        use crate::pdf::worker::PdfWorker;
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("source.pdf");
        let output = dir.path().join("saved.pdf");
        write_two_page_fixture(&input);
        let original = std::fs::read(&input).unwrap();
        let ctx = egui::Context::default();
        let w = PdfWorker::start(ctx.clone());
        let mut t = ReaderTab::new(42, input.clone(), w.requests());
        pump_until(&w, &mut t, &ctx, |t| t.opened);
        t.submit_edit(note());
        t.command(Command::Save, &ctx); // before the preparation response is picked up
        pump_until(&w, &mut t, &ctx, |t| t.edit.pending == 0);
        t.poll_editor_with(&ctx, |_| {
            panic!("save picker opened before the edit committed")
        });
        assert!(t.edit.pending == 1 && t.edit.files.is_none() && !output.exists());
        pump_until(&w, &mut t, &ctx, |t| t.edit.pending == 0);
        assert!(t.dirty());
        t.poll_editor_with(&ctx, |tab| choose_destination(tab, &output));
        t.poll_editor_with(&ctx, |_| panic!("save picker opened twice"));
        pump_until(&w, &mut t, &ctx, |t| t.path == output);
        assert!(!t.dirty() && t.edit.save_outcome == Some(true));
        assert_eq!(std::fs::read(input).unwrap(), original);
        assert_saved_note(&output);
    }
    #[test]
    #[ignore = "full egui app, isolated reading records and PDFium 8125"]
    fn unsaved_note_survives_home_tab_switch_close_cancel_and_save_retry() {
        use crate::app::{RustReaderApp, reader::interaction_tests::write_two_page_fixture};
        use eframe::{App, egui::Key};
        use std::{fs, process::Command as Process};

        let Some(root) = std::env::var_os("RR_EDIT_HOME_DIR") else {
            let dir = tempfile::tempdir().unwrap();
            let status = Process::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    thread::current().name().unwrap(),
                    "--ignored",
                    "--nocapture",
                ])
                .env("RR_EDIT_HOME_DIR", dir.path())
                .env("RUSTREADER_STATE_DIR", dir.path())
                .status()
                .unwrap();
            assert!(status.success() && dir.path().join("副本.pdf").is_file());
            return;
        };
        assert_eq!(
            std::env::var_os("RUSTREADER_STATE_DIR").as_ref(),
            Some(&root)
        );
        let root = PathBuf::from(root);
        let input = root.join("原件.pdf");
        let other = root.join("其他.pdf");
        let copy = root.join("副本.pdf");
        write_two_page_fixture(&input);
        let original = fs::read(&input).unwrap();
        fs::write(&other, &original).unwrap();
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut host = eframe::Frame::_new_kittest();
        let mut app = RustReaderApp::with_paths(&cc, [other.clone(), input.clone()]);
        let mut pump = |app: &mut RustReaderApp, key: Option<Key>| {
            let mut events = Vec::new();
            if let Some(key) = key {
                let modifiers = match key {
                    Key::Home => egui::Modifiers::ALT,
                    Key::Enter | Key::Escape => egui::Modifiers::NONE,
                    _ => egui::Modifiers::CTRL,
                };
                events.extend([true, false].map(|pressed| egui::Event::Key {
                    key,
                    modifiers,
                    pressed,
                    repeat: false,
                    physical_key: Some(key),
                }));
            }
            let start = Instant::now();
            loop {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640., 480.))),
                        events: std::mem::take(&mut events),
                        ..Default::default()
                    },
                    |ui| app.ui(ui, &mut host),
                );
                out.textures_delta.clear();
                assert!(app.runtime_error.is_none() && app.storage_error.is_none());
                assert_eq!(app.tabs.len(), 2);
                if app
                    .tabs
                    .iter()
                    .all(|t| t.pdf().is_some_and(|t| t.restored && !t.edit_busy()))
                {
                    return out;
                }
                assert!(start.elapsed() < Duration::from_secs(15), "worker timeout");
                thread::sleep(Duration::from_millis(5));
            }
        };
        pump(&mut app, None);
        let id = app.tabs[1].pdf().unwrap().id;
        app.tabs[1].pdf_mut().unwrap().submit_edit(note());
        pump(&mut app, None);
        assert!(app.tabs[1].pdf().unwrap().dirty());
        pump(&mut app, Some(Key::Home));
        assert!(app.active.is_none());
        pump(&mut app, Some(Key::Enter));
        assert_eq!(app.active, Some(1));
        assert!(app.tabs[1].pdf().unwrap().dirty() && app.tabs[1].pdf().unwrap().id == id);
        pump(&mut app, Some(Key::Home));
        app.close(1);
        pump(&mut app, None);
        assert_eq!(app.pending_close, Some(id));
        let modal = pump(&mut app, None);
        for label in ["保存并关闭", "不保存", "取消"] {
            assert!(
                modal.shapes.iter().any(
                    |shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == label)
                ),
                "missing {label}"
            );
        }
        pump(&mut app, Some(Key::Escape));
        assert!(app.pending_close.is_none() && app.active.is_none());
        pump(&mut app, Some(Key::Tab));
        assert_eq!(app.active, Some(0));
        pump(&mut app, Some(Key::Z));
        assert!(!app.tabs[0].pdf().unwrap().dirty() && app.tabs[1].pdf().unwrap().dirty());
        pump(&mut app, Some(Key::Tab));
        assert_eq!(app.active, Some(1));
        assert_eq!(app.tabs[1].pdf().unwrap().id, id);
        pump(&mut app, Some(Key::Z));
        assert!(
            !app.tabs[1].pdf().unwrap().dirty() && app.tabs[1].pdf().unwrap().history_available().1
        );
        pump(&mut app, Some(Key::Y));
        assert!(app.tabs[1].pdf().unwrap().dirty());

        // Only the native file chooser is substituted. The actual PDF owner
        // must reject another open tab's path, then accept a new destination.
        for target in [&other, &copy] {
            app.dispatch(Command::SaveAs, &ctx);
            app.tabs[1]
                .pdf_mut()
                .unwrap()
                .poll_editor_with(&ctx, |t| choose_destination(t, target));
            pump(&mut app, None);
            let t = app.tabs[1].pdf().unwrap();
            if target == &other {
                assert_eq!(t.path, input);
                assert!(t.dirty() && t.history_available().0);
                assert!(t.edit.failure.as_ref().unwrap().contains("另一个标签"));
            } else {
                assert_eq!(t.path, copy);
                assert!(!t.dirty() && t.edit.failure.is_none() && t.edit.saved_copy);
            }
        }
        assert_eq!(fs::read(input).unwrap(), original);
        assert_eq!(fs::read(other).unwrap(), original);
        assert_saved_note(&copy);
    }
    #[test]
    fn save_waits_for_the_first_accepted_edit_and_never_starts_a_second_write() {
        for reject in [false, true] {
            let ctx = egui::Context::default();
            let mut t = tab();
            let snapshot = EditSnapshot {
                pages: t.pages.to_vec(),
                page_ids: (1..=5).collect(),
                ..Default::default()
            };
            t.submit_edit(note());
            assert!(t.edit.queued.is_some() && t.edit.pending == 1);
            assert!(t.can_request_save());
            t.command(Command::Save, &ctx);
            t.edit_result(Ok(snapshot.clone()), false);
            t.poll_editor_with(&ctx, |_| {
                panic!("save picker opened before the edit committed")
            });
            assert!(t.edit.queued.is_none() && t.edit.pending == 1);
            assert!(matches!(t.edit.save, SavePhase::Queued { as_copy: false }));
            if reject {
                t.edit_result(Err("edit refused".into()), false);
                t.poll_editor_with(&ctx, |_| panic!("save picker opened after a failed edit"));
                assert!(
                    t.edit.save == SavePhase::Idle
                        && t.edit.pending == 0
                        && t.edit.save_outcome == Some(false)
                );
            } else {
                t.edit_result(
                    Ok(EditSnapshot {
                        dirty: true,
                        can_undo: true,
                        ..snapshot
                    }),
                    true,
                );
                // Exercise the write-in-flight state without a native Save As dialog.
                t.edit.saved_copy = true;
                t.poll_editor_with(&ctx, |_| panic!("an established copy should save in place"));
                assert!(t.edit.save == SavePhase::Writing && t.edit.pending == 1);
                assert!(!t.can_request_save());
                t.command(Command::SaveAs, &ctx);
                assert!(t.edit.save == SavePhase::Writing);
                t.save_result(Ok(t.path.clone()));
                assert!(t.edit.save == SavePhase::Idle && !t.dirty() && !t.edit_busy());
            }
        }
    }
    #[test]
    fn history_shortcuts_and_document_jobs_respect_separate_permissions() {
        let ctx = egui::Context::default();
        let mut t = tab();
        t.command(Command::Undo, &ctx);
        assert!(!t.edit.requested && t.edit.queued.is_none());
        t.edit.requested = true;
        t.edit.snapshot = Some(EditSnapshot {
            read_only: Some("只读".into()),
            can_undo: true,
            ..Default::default()
        });
        assert!(!t.can_begin_edit() && !t.can_request_save());
        assert_eq!(t.history_available(), (false, false));
        assert!(t.can_start_document_job() && t.applied_job_block().is_none());
        t.command(Command::Export, &ctx);
        assert!(t.has_output_form());
        t.dismiss_output_form();
        t.command(Command::Undo, &ctx);
        assert_eq!(t.edit.pending, 0);
        t.edit.snapshot.as_mut().unwrap().read_only = None;
        assert!(t.editable() && t.can_request_save());
        assert_eq!(t.history_available(), (true, false));
        t.command(Command::Redo, &ctx);
        assert_eq!(t.edit.pending, 0);
        t.command(Command::Undo, &ctx);
        assert_eq!(t.edit.pending, 1);
        assert!(!t.can_start_document_job() && t.needs_close_confirmation());
        assert_eq!(t.history_available(), (false, false));
    }
    #[test]
    fn an_unapplied_plain_comment_blocks_signing_but_closing_can_flush_it() {
        let mut t = tab();
        t.edit.comment_changed = true;
        t.edit.selected_annotation = Some((0, 0));
        assert!(
            t.has_unapplied_input() && !t.has_unconfirmed_input() && t.needs_close_confirmation()
        );
        assert_eq!(t.applied_job_block(), Some("请先应用或放弃当前输入。"));
        assert!(t.can_start_document_job());
        t.show_output(true);
        assert!(t.has_output_form() && t.edit.pending == 1 && !t.has_unapplied_input());
    }
}
