use super::*;
use crate::app::reader::{interaction_tests::button, tests::tab};
use crate::editing::EditSnapshot;
use std::sync::mpsc;

fn draw(ctx: &egui::Context, tab: &mut ReaderTab, events: Vec<egui::Event>) -> egui::FullOutput {
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(850., 650.))),
            events,
            ..Default::default()
        },
        |ui| {
            if tab.view.tools == ToolView::Search {
                egui::Panel::right("test-search")
                    .exact_size(250.)
                    .show(ui, |ui| tab.tools_sidebar(ui, None));
            }
            egui::CentralPanel::default().show(ui, |ui| {
                tab.ocr_menu(ui);
                if tab.has_ocr_feedback() {
                    tab.ocr_feedback(ui);
                }
            });
            tab.ocr_dialog(ui.ctx());
        },
    );
    out.textures_delta.clear();
    out
}
fn label(p: &egui::FullOutput, text: &str) -> Option<Pos2> {
    p.shapes.iter().find_map(|p| match &p.shape {
        egui::Shape::Text(s) if s.galley.text() == text => {
            Some(s.pos + s.galley.rect.center().to_vec2())
        }
        _ => None,
    })
}
fn click(ctx: &egui::Context, tab: &mut ReaderTab, text: &str) {
    draw(ctx, tab, vec![]);
    let point = label(&draw(ctx, tab, vec![]), text).unwrap_or_else(|| panic!("missing {text}"));
    draw(ctx, tab, vec![egui::Event::PointerMoved(point)]);
    draw(ctx, tab, vec![button(point, true)]);
    draw(ctx, tab, vec![button(point, false)]);
}
#[test]
fn only_wholly_textless_search_offers_the_same_permission_gated_ocr_form() {
    let ctx = egui::Context::default();
    let mut t = tab();
    t.view.tools = ToolView::Search;
    t.current_page = 3;
    t.search.status = SearchStatus::Complete;
    t.search.total = 5;
    t.search.scanned = 5;
    t.search.without_text = 2;
    let out = draw(&ctx, &mut t, vec![]);
    assert!(label(&out, "没有匹配结果。").is_some() && label(&out, "识别扫描文字…").is_none());
    t.search.without_text = 5;
    t.search.failed = 1;
    assert!(label(&draw(&ctx, &mut t, vec![]), "识别扫描文字…").is_none());
    t.search.failed = 0;
    t.copy_allowed = false;
    click(&ctx, &mut t, "识别扫描文字…");
    assert!(!t.ocr_form_open());
    t.copy_allowed = true;
    click(&ctx, &mut t, "识别扫描文字…");
    assert!(t.ocr_form_open() && t.ocr.current == 3);
    click(&ctx, &mut t, "取消");
    click(&ctx, &mut t, "识别扫描文字（OCR）…");
    assert!(t.ocr_form_open() && t.ocr.current == 3);
}
#[test]
fn scope_is_physical_current_is_pinned_and_invalid_range_never_opens_picker() {
    let ctx = egui::Context::default();
    let mut t = tab();
    t.current_page = 2;
    click(&ctx, &mut t, "识别扫描文字（OCR）…");
    assert!(t.ocr_form_open());
    assert_eq!(t.ocr.pages(5).unwrap(), [0, 1, 2, 3, 4]);
    t.current_page = 4;
    click(&ctx, &mut t, "当前页（3）");
    assert_eq!(t.ocr.pages(5).unwrap(), [2]);
    click(&ctx, &mut t, "英文");
    assert!(t.ocr.language == OcrLanguage::English);
    click(&ctx, &mut t, "指定页");
    t.ocr.range = "2, 4–5".into();
    assert_eq!(t.ocr.pages(5).unwrap(), [1, 3, 4]);
    t.ocr.range = "6".into();
    click(&ctx, &mut t, "另存可搜索 PDF…");
    assert!(t.ocr_form_open() && !t.ocr.busy());
    click(&ctx, &mut t, "取消");
    assert!(!t.has_ocr_feedback() && !t.ocr_form_open());
}
#[test]
fn picker_cancel_retry_and_permission_denial_do_not_start_recognition() {
    let mut t = tab();
    let (tx, reply) = mpsc::channel();
    t.ocr.phase = Phase::Picking {
        pages: vec![0],
        reply,
    };
    // The revision is reserved even when no edit session has been prepared yet.
    t.submit_edit(crate::editing::EditAction::Undo);
    t.command(Command::Save, &egui::Context::default());
    assert_eq!(t.edit.pending, 0);
    assert!(!t.can_request_save() && !t.can_start_document_job());
    tx.send(Ok(None)).unwrap();
    t.poll_ocr();
    assert!(matches!(t.ocr.phase, Phase::Form(Some(_))));
    let (tx, reply) = mpsc::channel();
    t.ocr.phase = Phase::Picking {
        pages: vec![0],
        reply,
    };
    t.copy_allowed = false;
    tx.send(Ok(Some("unused.pdf".into()))).unwrap();
    t.poll_ocr();
    assert!(matches!(t.ocr.phase, Phase::Stopped(_)));
    assert!(!t.edit_busy());
    t.copy_allowed = true;
    let ctx = egui::Context::default();
    click(&ctx, &mut t, "重新识别…");
    assert!(t.ocr_form_open());
}
#[test]
fn progress_cancels_without_unlocking_the_source_before_worker_finishes() {
    let mut t = tab();
    let ctx = egui::Context::default();
    let (tx, reply) = mpsc::channel();
    t.ocr.phase = Phase::Picking {
        pages: vec![1, 2],
        reply,
    };
    tx.send(Ok(Some("unused.pdf".into()))).unwrap();
    t.poll_ocr();
    assert!(t.edit_busy() && matches!(t.ocr.phase, Phase::Running { total: 2, .. }));
    click(&ctx, &mut t, "取消识别");
    assert!(
        matches!(
            t.ocr.phase,
            Phase::Running {
                cancelling: true,
                ..
            }
        ) && t.edit_busy()
    );
    assert!(t.take_ocr_copy().is_none());
}
#[test]
fn only_a_real_copy_offers_open_and_source_dirty_state_survives() {
    let ctx = egui::Context::default();
    let mut t = tab();
    let source = t.path.clone();
    t.edit.snapshot = Some(EditSnapshot {
        dirty: true,
        ..Default::default()
    });
    t.ocr.phase = Phase::Done(OcrSummary {
        path: None,
        recognized: 0,
        skipped_text: 1,
        empty: 1,
    });
    let out = draw(&ctx, &mut t, vec![]);
    assert!(label(&out, "未生成新副本").is_some() && label(&out, "打开可搜索副本").is_none());
    let path = PathBuf::from("searchable.pdf");
    t.ocr.phase = Phase::Done(OcrSummary {
        path: Some(path.clone()),
        recognized: 2,
        skipped_text: 1,
        empty: 0,
    });
    let out = draw(&ctx, &mut t, vec![]);
    assert!(label(&out, "已识别 2 页 · 已有文字 1 页 · 未识别出文字 0 页").is_some());
    assert!(t.take_ocr_copy().is_none());
    click(&ctx, &mut t, "打开可搜索副本");
    assert_eq!(t.take_ocr_copy(), Some(path));
    assert!(t.take_ocr_copy().is_none() && t.dirty() && !t.edit.saved_copy);
    assert_eq!(t.path, source);
}
