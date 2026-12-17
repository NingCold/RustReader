use super::*;
use crate::app::reader::interaction_tests::{button, frame, pump_until, write_two_page_fixture};
use crate::pdf::worker::PdfWorker;
use lopdf::Document;

fn fill(ctx: &egui::Context, tab: &mut ReaderTab, events: Vec<egui::Event>) -> egui::FullOutput {
    let mut f = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 650.))),
            events,
            ..Default::default()
        },
        |ui| {
            ui.horizontal(|ui| tab.overlay_toolbar(ui));
            tab.overlay_dialog(ui.ctx());
        },
    );
    f.textures_delta.clear();
    f
}
fn label(f: &egui::FullOutput, text: &str) -> Pos2 {
    f.shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {text}"))
}
fn press_label(ctx: &egui::Context, t: &mut ReaderTab, name: &str) {
    fill(ctx, t, vec![]);
    let pos = label(&fill(ctx, t, vec![]), name);
    fill(ctx, t, vec![egui::Event::PointerMoved(pos)]);
    fill(ctx, t, vec![button(pos, true)]);
    fill(ctx, t, vec![button(pos, false)]);
}
#[test]
fn parked_pinned_signature_survives_cancelled_reload_and_failed_placement() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut t = crate::app::reader::tests::tab();
    t.edit.requested = true;
    t.edit.snapshot = Some(EditSnapshot {
        pages: t.pages.to_vec(),
        page_ids: (1..=t.pages.len() as u32).collect(),
        ..Default::default()
    });
    t.mode(WorkspaceMode::Fill);
    let (ink, aspect) = crop_ink(&[vec![Pos2::new(1., 1.), Pos2::new(5., 7.)]]).unwrap();
    t.stage_overlay(ink, None, aspect, 93.);
    let s = t.edit.overlay.stage.as_mut().unwrap();
    s.pinned = Some((0, [0.3, 0.4]));
    s.pinned_id = Some(1);
    t.command(Command::Find, &ctx);
    t.go(1, true);
    t.command(Command::Escape, &ctx); // closes search, not the parked draft
    assert!(t.has_unconfirmed_input());
    assert!(t.can_start_document_job()); // export/print settings may still be opened
    assert_eq!(t.applied_job_block(), Some("请先应用或放弃当前输入。"));
    t.reload_confirmation();
    let mut f = ctx.run_ui(egui::RawInput::default(), |ui| t.edit_overlays(ui.ctx()));
    f.textures_delta.clear();
    let mut f = ctx.run_ui(egui::RawInput::default(), |ui| t.edit_overlays(ui.ctx()));
    f.textures_delta.clear();
    label(&f, "重新加载将放弃待放置的手写签名和未保存修改。");
    t.command(Command::Escape, &ctx);
    assert!(t.edit.dialog.is_none() && t.has_unconfirmed_input());
    t.reveal_unplaced_overlay(); // same route used when closing the tab or window
    assert!(t.edit.mode == WorkspaceMode::Fill);
    let s = t.edit.overlay.stage.as_ref().unwrap();
    assert_eq!(
        (s.pinned, s.width, s.file_page),
        (Some((0, [0.3, 0.4])), 93., 1)
    );
    press_label(&ctx, &mut t, "放置到第 1 页");
    assert_eq!(t.edit.pending, 1);
    t.command(Command::Escape, &ctx);
    assert!(t.has_unconfirmed_input());
    t.edit_result(Err("test refusal".into()), false);
    assert!(!t.edit.overlay.committing && t.has_unconfirmed_input());
    press_label(&ctx, &mut t, "放置到第 1 页");
    assert_eq!(t.edit.pending, 1);
    t.edit_result(Err("again".into()), false);
    t.command(Command::Escape, &ctx);
    assert!(!t.has_unconfirmed_input() && !t.dirty());
}
#[test]
#[ignore = "real PDFium owner thread; run in an isolated test process"]
fn staged_ink_search_then_place_on_second_page_preserves_both_drawn_strokes() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("source.pdf");
    write_two_page_fixture(&path);
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let w = PdfWorker::start(ctx.clone());
    let mut t = ReaderTab::new(37, path, w.requests());
    pump_until(&w, &mut t, &ctx, |t| t.opened);
    t.mode(WorkspaceMode::Fill);
    pump_until(&w, &mut t, &ctx, |t| t.editable());
    t.edit.overlay.input = Some(Input::Ink(vec![]));
    fill(&ctx, &mut t, vec![]);
    let origin = label(&fill(&ctx, &mut t, vec![]), "在下方签写");
    for line in [
        [(45., 90.), (74., 28.), (65., 87.), (126., 51.)],
        [(48., 104.), (77., 100.), (95., 98.), (151., 87.)],
    ] {
        let points = line.map(|(x, y)| origin + Vec2::new(x, y));
        fill(
            &ctx,
            &mut t,
            vec![
                egui::Event::PointerMoved(points[0]),
                button(points[0], true),
            ],
        );
        for pos in &points[1..] {
            fill(&ctx, &mut t, vec![egui::Event::PointerMoved(*pos)]);
        }
        fill(&ctx, &mut t, vec![button(points[3], false)]);
    }
    press_label(&ctx, &mut t, "使用签名");
    let s = t
        .edit
        .overlay
        .stage
        .as_ref()
        .expect("signature board produced a stage");
    let Content::Ink { aspect, strokes } = &s.content else {
        panic!()
    };
    assert_eq!(strokes.len(), 2);
    assert!(strokes.iter().all(|l| l.len() >= 4));
    let expected: Vec<_> = strokes
        .iter()
        .flat_map(|line| {
            line.iter().enumerate().map(|(i, [x, y])| {
                format!(
                    "{:.4} {:.4} {}",
                    x * (100. * aspect),
                    (1. - y) * 100.,
                    if i == 0 { "m" } else { "l" }
                )
            })
        })
        .collect();
    for command in [
        Command::Outline,
        Command::Sidebar,
        Command::GoTo,
        Command::Find,
    ] {
        t.command(command, &ctx);
        assert!(t.has_unconfirmed_input() && t.edit.mode == WorkspaceMode::Read);
    }
    t.search.query = "SIGNTARGET".into();
    t.command(Command::SearchEnter(false), &ctx);
    pump_until(&w, &mut t, &ctx, |t| {
        t.search.status == SearchStatus::Complete
    });
    assert_eq!(t.current_page, 1);
    t.view.mode = ReadingMode::Paginated;
    t.view.fit = FitMode::Custom;
    t.scale = 1.;
    frame(&ctx, &mut t, vec![], false);
    pump_until(&w, &mut t, &ctx, |t| t.cache.contains_key(&1));
    frame(&ctx, &mut t, vec![], false);
    let position = |t: &ReaderTab| {
        let [l, top, r, b] = t.layout.pages.iter().find(|p| p.page == 1).unwrap().rect;
        Pos2::new((l + r) * 0.5, (top + b) * 0.5) - t.scroll
    };
    let pos = position(&t);
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![button(pos, true)],
        vec![button(pos, false)],
    ] {
        frame(&ctx, &mut t, events, false);
    }
    assert!(
        t.edit.overlay.stage.as_ref().unwrap().pinned.is_none(),
        "reading canvas consumed the hidden stage"
    );
    t.mode(WorkspaceMode::Fill);
    assert_eq!(t.edit.overlay.stage.as_ref().unwrap().file_page, 2);
    frame(&ctx, &mut t, vec![], false);
    let pos = position(&t);
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![button(pos, true)],
        vec![button(pos, false)],
    ] {
        frame(&ctx, &mut t, events, false);
    }
    assert_eq!(t.edit.overlay.stage.as_ref().unwrap().pinned.unwrap().0, 1);
    press_label(&ctx, &mut t, "放置到第 2 页");
    pump_until(&w, &mut t, &ctx, |t| t.dirty() && t.edit.pending == 0);
    assert!(!t.has_unconfirmed_input());
    let output = std::env::var_os("RUSTREADER_QA_INK_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| tmp.path().join("signed.pdf"));
    t.worker.save(
        t.id,
        SaveTarget::As {
            path: output.clone(),
            expected: None,
        },
    );
    pump_until(&w, &mut t, &ctx, |t| t.path == output);
    let d = Document::load(output).unwrap();
    let pages = d.get_pages();
    assert!(!String::from_utf8_lossy(&d.get_page_content(pages[&1])).contains("RRFill"));
    assert!(String::from_utf8_lossy(&d.get_page_content(pages[&2])).contains("RRFill1 Do"));
    let res = d
        .get_dictionary(pages[&2])
        .unwrap()
        .get(b"Resources")
        .unwrap();
    let xobj = d
        .dereference(res)
        .unwrap()
        .1
        .as_dict()
        .unwrap()
        .get(b"XObject")
        .unwrap();
    let form = d
        .dereference(xobj)
        .unwrap()
        .1
        .as_dict()
        .unwrap()
        .get(b"RRFill1")
        .unwrap();
    let bytes = d
        .dereference(form)
        .unwrap()
        .1
        .as_stream()
        .unwrap()
        .get_plain_content()
        .unwrap();
    let ops = String::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .filter(|line| line.ends_with(" m") || line.ends_with(" l"))
        .collect::<Vec<_>>();
    assert_eq!(ops, expected);
}
