use super::*;
use crate::app::reader::{interaction_tests::button, tests::tab};

fn draw(c: &egui::Context, t: &mut ReaderTab, events: Vec<egui::Event>) -> egui::FullOutput {
    let mut out = c.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 640.))),
            events,
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                t.output_feedback(ui);
            });
            t.output_overlay(ui.ctx());
        },
    );
    out.textures_delta.clear();
    out
}
fn label(out: &egui::FullOutput, text: &str) -> Option<Pos2> {
    out.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(s) if s.galley.text() == text => {
            Some(s.pos + s.galley.rect.center().to_vec2())
        }
        _ => None,
    })
}
fn pick(c: &egui::Context, t: &mut ReaderTab, text: &str) {
    draw(c, t, vec![]);
    let out = draw(c, t, vec![]);
    let pos = label(&out, text).unwrap_or_else(|| panic!("not visible: {text}"));
    draw(c, t, vec![egui::Event::PointerMoved(pos)]);
    draw(c, t, vec![button(pos, true)]);
    draw(c, t, vec![button(pos, false)]);
}

#[test]
fn dialog_clicks_change_scope_format_annotations_and_submission() {
    let c = egui::Context::default();
    appearance::install(&c);
    let mut t = tab();
    t.command(Command::Export, &c);
    pick(&c, &mut t, "JPEG");
    assert!(t.output.settings.format == Format::Jpeg);
    pick(&c, &mut t, "指定页");
    t.output.settings.range = "3, 1-2".into();
    assert_eq!(t.output.settings.pages(5, 0).unwrap(), [0, 1, 2]);
    pick(&c, &mut t, "包含 PDF 批注");
    assert!(!t.output.settings.annotations);
    pick(&c, &mut t, "300 DPI");
    assert_eq!(t.output.settings.dpi, 300);
    pick(&c, &mut t, "TXT");
    let frame = draw(&c, &mut t, vec![]);
    assert!(label(&frame, "另存 UTF-8 文本…").is_some());
    assert!(label(&frame, "包含 PDF 批注").is_none());
    pick(&c, &mut t, "取消");
    assert!(!t.has_output_form() && !t.has_output_job());
    assert_eq!(
        super::super::super::shortcuts::command(egui::Key::P, egui::Modifiers::CTRL, false, false),
        Some(Command::Print)
    );
    t.command(Command::Print, &c);
    pick(&c, &mut t, "当前页");
    t.current_page = 2;
    pick(&c, &mut t, "打开打印预览");
    assert!(matches!(
        t.output.job,
        Some(Job::Working {
            done: 0,
            total: 1,
            ..
        })
    ));
    assert!(!t.has_output_form() && t.edit_busy());
    pick(&c, &mut t, "取消输出");
    assert!(matches!(
        t.output.job,
        Some(Job::Working {
            cancelling: true,
            ..
        })
    ));
}

#[test]
fn invalid_range_or_restricted_export_never_reaches_the_picker() {
    let c = egui::Context::default();
    appearance::install(&c);
    let mut t = tab();
    t.show_output(false);
    t.output.settings.scope = Scope::Custom;
    t.output.settings.range = "99".into();
    pick(&c, &mut t, "选择上级文件夹…");
    assert!(t.has_output_form() && !t.has_output_job());
    let frame = draw(&c, &mut t, vec![]);
    assert!(label(&frame, "页码必须在 1–5 之间。").is_some());
    t.copy_allowed = false;
    t.output.settings.scope = Scope::All;
    pick(&c, &mut t, "选择上级文件夹…");
    assert!(t.has_output_form() && !t.has_output_job());
    assert!(label(&draw(&c, &mut t, vec![]), "此 PDF 的权限不允许导出内容。").is_some());
}

#[test]
fn picker_and_snapshot_stay_with_their_tab_and_preview_blocks_close_not_edits() {
    let c = egui::Context::default();
    let mut a = tab();
    let mut b = tab();
    a.edit.snapshot = Some(crate::editing::EditSnapshot {
        dirty: true,
        ..Default::default()
    });
    let (send, rx) = mpsc::channel();
    a.output.job = Some(Job::Picking {
        pages: vec![2],
        reply: rx,
    });
    assert!(a.edit_busy() && !b.edit_busy());
    assert!(b.can_start_document_job());
    a.submit_edit(crate::editing::EditAction::Undo);
    assert_eq!(a.edit.pending, 0);
    a.request_save(false);
    assert_eq!(a.edit.pending, 0);
    send.send(Ok(None)).unwrap();
    b.poll_output(&c);
    assert!(b.output.notice.is_none());
    a.poll_output(&c);
    assert!(!a.edit_busy() && a.dirty() && !a.has_output_job());
    let (send, rx) = mpsc::channel();
    a.output.job = Some(Job::Preview(rx));
    assert!(a.has_output_job() && !a.edit_busy());
    assert!(a.needs_close_confirmation() && a.can_request_save());
    assert!(!a.can_start_document_job());
    send.send(Ok(PrintOutcome::Cancelled)).unwrap();
    a.poll_output(&c);
    assert_eq!(a.output.notice.as_ref().unwrap().text, "已取消打印。");
    assert!(a.dirty() && !a.has_output_job());
}

#[test]
fn export_target_stays_in_the_selected_directory_and_print_cap_is_visible() {
    let mut s = Settings {
        folder: "教材-PNG".into(),
        dpi: 300,
        ..Default::default()
    };
    let target = PathBuf::from("C:/exports");
    assert!(
        matches!(s.export_to(target.clone()).unwrap(),OutputKind::Images{format:ImageFormat::Png,directory,..} if directory==target.join("教材-PNG"))
    );
    for invalid in ["..", "C:\\bad", "../outside", "bad/slash", ""] {
        s.folder = invalid.into();
        assert!(s.export_to(target.clone()).is_err());
    }
    s.format = Format::Text;
    assert!(s.export_to(PathBuf::from("source.pdf")).is_err());
    assert!(matches!(
        s.export_to(target.join("第一章.TXT")).unwrap(),
        OutputKind::Text { .. }
    ));
    s.format = Format::Word;
    let new_doc = target.join("整理稿.DOCX");
    assert!(
        matches!(s.export_to(new_doc.clone()).unwrap(),OutputKind::Word{path} if path==new_doc)
    );
    assert!(s.export_to(target.join("已有文字.txt")).is_err());
    assert_eq!(s.preview_title("教材.pdf".into(), 300), "教材.pdf");
    assert!(s.preview_title("教材.pdf".into(), 150).contains("150 DPI"));
}

#[test]
fn word_uses_file_pages_not_image_controls_and_respects_permission() {
    let c = egui::Context::default();
    let mut t = tab();
    t.edit.snapshot = Some(crate::editing::EditSnapshot {
        dirty: true,
        ..Default::default()
    });
    t.command(Command::Export, &c);
    pick(&c, &mut t, "Word（.docx）");
    let out = draw(&c, &mut t, vec![]);
    assert!(label(&out, "另存 Word 文档…").is_some());
    for image_control in ["150 DPI", "300 DPI", "包含 PDF 批注", "新文件夹名称"] {
        assert!(label(&out, image_control).is_none(), "{image_control}");
    }
    assert_eq!(t.output.settings.pages(5, 0).unwrap(), [0, 1, 2, 3, 4]);
    pick(&c, &mut t, "当前页");
    assert_eq!(t.output.settings.pages(5, 3).unwrap(), [3]);
    pick(&c, &mut t, "指定页");
    t.output.settings.range = "2,4–5".into();
    assert_eq!(t.output.settings.pages(5, 3).unwrap(), [1, 3, 4]);
    t.copy_allowed = false;
    pick(&c, &mut t, "另存 Word 文档…");
    assert!(t.has_output_form() && !t.has_output_job());
    assert!(label(&draw(&c, &mut t, vec![]), "此 PDF 的权限不允许导出内容。").is_some());
    pick(&c, &mut t, "取消");
    assert!(t.dirty() && !t.has_output_job());
}
#[test]
fn only_word_scan_error_offers_ocr_and_never_starts_recognition_itself() {
    let c = egui::Context::default();
    let mut t = tab();
    t.output
        .note("所选页面全是空白页，未创建 Word 文档。", true);
    assert!(label(&draw(&c, &mut t, vec![]), "识别扫描文字…").is_none());
    t.output
        .note(format!("文件页 3：{}", engine::NO_WORD_TEXT), true);
    t.copy_allowed = false;
    pick(&c, &mut t, "识别扫描文字…");
    assert!(!t.ocr_form_open() && !t.ocr_busy() && t.has_output_feedback());
    t.copy_allowed = true;
    pick(&c, &mut t, "识别扫描文字…");
    assert!(t.ocr_form_open() && !t.ocr_busy() && !t.has_output_feedback());
}
