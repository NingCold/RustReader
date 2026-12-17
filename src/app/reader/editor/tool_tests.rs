use super::*;
use crate::app::reader::{
    interaction_tests::{button, write_two_page_fixture},
    tests::tab,
};

fn frame(
    ctx: &egui::Context,
    t: &mut ReaderTab,
    events: Vec<egui::Event>,
    draw: impl Fn(&mut ReaderTab, &mut egui::Ui),
) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(720., 640.))),
            events,
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| draw(t, ui));
        },
    );
    output.textures_delta.clear();
    output
}
fn thumbnails(t: &mut ReaderTab, ui: &mut egui::Ui) {
    t.sync_page_sidebar(
        t.edit.mode == WorkspaceMode::Read
            && t.view.sidebar_open
            && t.view.sidebar == SidebarView::Pages,
    );
    if t.edit.mode == WorkspaceMode::Organize {
        t.organize_canvas(ui)
    } else {
        egui::Panel::left("test-pages")
            .exact_size(202.)
            .show(ui, |ui| t.sidebar(ui, None));
    }
}
fn select_thumbnail(ctx: &egui::Context, t: &mut ReaderTab, page: usize) {
    let id = if t.edit.mode == WorkspaceMode::Organize {
        egui::Id::unique(("organizer-page", t.id, page))
    } else {
        ReaderTab::page_thumbnail_id(t.id, page)
    };
    frame(ctx, t, vec![], thumbnails);
    let p = ctx
        .read_response(id)
        .expect("thumbnail rendered")
        .rect
        .center();
    for events in [
        vec![egui::Event::PointerMoved(p)],
        vec![button(p, true)],
        vec![button(p, false)],
        vec![],
    ] {
        frame(ctx, t, events, thumbnails);
    }
    assert!(t.page_thumbnail_focused(ctx));
}
fn open_page_list(t: &mut ReaderTab) {
    t.view.sidebar = SidebarView::Pages;
    t.view.sidebar_open = true;
}

#[test]
fn organizer_wraps_the_slider_without_pushing_tiles_into_the_scrollbar() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut t = tab();
    t.mode(WorkspaceMode::Organize);
    for width in [412., 448., 471., 500., 632.] {
        let output = frame(&ctx, &mut t, vec![], |t, ui| {
            ui.set_width(width);
            let right = ui.max_rect().right();
            t.organize_canvas(ui);
            assert!(
                ui.min_rect().right() <= right + 1.,
                "toolbar overflow at {width}: {:?}",
                ui.min_rect()
            );
            for page in 0..t.pages.len() {
                let id = egui::Id::unique(("organizer-page", t.id, page));
                if let Some(r) = ui.ctx().read_response(id) {
                    assert!(
                        r.rect.right() <= right - ui.spacing().scroll.allocated_width() + 1.,
                        "{width}: {:?}",
                        r.rect
                    );
                }
            }
        });
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text()=="缩略图"))
        );
    }
}
#[test]
fn thumbnail_delete_cannot_target_the_canvas_text_input_modal_or_last_page() {
    let ctx = egui::Context::default();
    let mut t = tab();
    open_page_list(&mut t);
    frame(&ctx, &mut t, vec![], thumbnails);
    t.command(Command::Delete, &ctx);
    assert!(t.edit.queued.is_none());
    select_thumbnail(&ctx, &mut t, 1);
    t.edit.dialog = Some(EditDialog::Reload);
    t.command(Command::Delete, &ctx);
    assert!(t.edit.queued.is_none());
    t.edit.dialog = None;
    let input_id = egui::Id::unique("test-typing");
    frame(&ctx, &mut t, vec![], |t, ui| {
        thumbnails(t, ui);
        ui.add(egui::TextEdit::singleline(&mut t.edit.range).id(input_id))
            .request_focus();
    });
    assert!(!t.page_thumbnail_focused(&ctx));
    t.command(Command::Delete, &ctx);
    assert!(t.edit.queued.is_none());
    select_thumbnail(&ctx, &mut t, 0);
    t.edit.snapshot = Some(EditSnapshot {
        page_restriction: Some("受保护的结构".into()),
        ..Default::default()
    });
    t.command(Command::Delete, &ctx);
    assert_eq!(t.error.as_deref(), Some("受保护的结构"));
    assert!(t.edit.queued.is_none());
    t.edit.snapshot = None;
    t.pages = Arc::new(vec![t.pages[0]]);
    t.command(Command::Delete, &ctx);
    assert_eq!(t.error.as_deref(), Some("文档至少需要保留一页。"));
    assert!(t.edit.queued.is_none());
}

#[test]
fn page_protection_discovered_by_lazy_prepare_stops_the_queued_delete() {
    let ctx = egui::Context::default();
    let mut t = tab();
    open_page_list(&mut t);
    select_thumbnail(&ctx, &mut t, 1);
    t.command(Command::Delete, &ctx);
    assert!(matches!(t.edit.queued, Some(EditAction::Arrange(_))));
    t.edit_result(
        Ok(EditSnapshot {
            pages: t.pages.to_vec(),
            page_ids: (1..=5).collect(),
            page_restriction: Some("此文档含表单。".into()),
            ..Default::default()
        }),
        false,
    );
    t.poll_editor(&ctx);
    assert_eq!(t.edit.pending, 0);
    assert!(t.edit.queued.is_none() && !t.dirty());
    assert_eq!(t.error.as_deref(), Some("此文档含表单。"));
}

#[test]
#[ignore = "headless full app and pinned PDFium; child isolates personal settings"]
fn sidebar_and_organizer_thumbnail_delete_then_undo_on_a_real_pdf() {
    use crate::app::RustReaderApp;
    use eframe::App;
    use std::{
        process::Command as Process,
        time::{Duration, Instant},
    };
    const NAME: &str = concat!(
        module_path!(),
        "::sidebar_and_organizer_thumbnail_delete_then_undo_on_a_real_pdf"
    );
    let Some(root) = std::env::var_os("RR_TEST_APP_THUMBNAIL_DIR") else {
        let dir = tempfile::tempdir().unwrap();
        let test = NAME.split_once("::").unwrap().1;
        assert!(
            Process::new(std::env::current_exe().unwrap())
                .args(["--exact", test, "--ignored", "--nocapture"])
                .env("RR_TEST_APP_THUMBNAIL_DIR", dir.path())
                .env("RUSTREADER_STATE_DIR", dir.path())
                .status()
                .unwrap()
                .success()
        );
        // Explicitly verify that the isolated child ran the named test.
        assert!(dir.path().join("verified").is_file());
        return;
    };
    let dir = PathBuf::from(root);
    assert_eq!(
        Some(dir.as_os_str()),
        std::env::var_os("RUSTREADER_STATE_DIR").as_deref()
    );
    let path = dir.join("pages.pdf");
    write_two_page_fixture(&path);
    let source = std::fs::read(&path).unwrap();
    let ids = lopdf::Document::load_mem(&source)
        .unwrap()
        .get_pages()
        .values()
        .map(|id| id.0)
        .collect::<Vec<_>>();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut host = eframe::Frame::_new_kittest();
    let mut app = RustReaderApp::with_paths(&cc, [path.clone()]);
    let delete_button = std::cell::Cell::new(None);
    let mut draw =
        |app: &mut RustReaderApp, mut events: Vec<egui::Event>, modifiers: egui::Modifiers| {
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000., 720.))),
                    events,
                    ..Default::default()
                },
                |ui| app.ui(ui, &mut host),
            );
            delete_button.set(out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "删除第 2 页" => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                _ => None,
            }));
            out.textures_delta.clear();
            assert!(app.storage_error.is_none() && app.runtime_error.is_none());
        };
    fn wait(
        ctx: &egui::Context,
        app: &mut RustReaderApp,
        draw: &mut impl FnMut(&mut RustReaderApp, Vec<egui::Event>, egui::Modifiers),
        ready: impl Fn(&ReaderTab) -> bool,
    ) {
        let start = Instant::now();
        loop {
            draw(app, vec![], egui::Modifiers::NONE);
            let t = app.tabs[0].pdf().unwrap();
            assert!(
                t.error.is_none() && t.edit.failure.is_none(),
                "{:?} {:?}",
                t.error,
                t.edit.failure
            );
            if ready(t) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "key was not applied: pages={} pending={} focus={:?}",
                t.pages.len(),
                t.edit.pending,
                ctx.memory(|m| m.focused())
            );
            std::thread::sleep(Duration::from_millis(6));
        }
    }
    let key = |key, modifiers, pressed| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        modifiers,
        repeat: false,
    };
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers::CTRL;
    wait(&ctx, &mut app, &mut draw, |t| t.opened && t.restored);
    open_page_list(app.tabs[0].pdf_mut().unwrap());
    for (organizer, sidebar_button) in [(false, false), (false, true), (true, false)] {
        if organizer {
            app.tabs[0].pdf_mut().unwrap().mode(WorkspaceMode::Organize);
        }
        draw(&mut app, vec![], none);
        let id = app.tabs[0].pdf().unwrap().id;
        let page = usize::from(!organizer);
        let thumb = if organizer {
            egui::Id::unique(("organizer-page", id, page))
        } else {
            ReaderTab::page_thumbnail_id(id, page)
        };
        let pt = ctx.read_response(thumb).unwrap().rect.center();
        for e in [
            egui::Event::PointerMoved(pt),
            button(pt, true),
            button(pt, false),
        ] {
            draw(&mut app, vec![e], none);
        }
        assert!(
            app.tabs[0].pdf().unwrap().page_thumbnail_focused(&ctx),
            "clicked page {page} in organizer={organizer}"
        );
        if sidebar_button {
            draw(&mut app, vec![], none);
            let pos = delete_button
                .get()
                .expect("page sidebar offers deletion of selected page 2");
            for e in [
                egui::Event::PointerMoved(pos),
                button(pos, true),
                button(pos, false),
            ] {
                draw(&mut app, vec![e], none);
            }
        } else {
            for down in [true, false] {
                draw(&mut app, vec![key(egui::Key::Delete, none, down)], none);
            }
        }
        wait(&ctx, &mut app, &mut draw, |t| {
            t.pages.len() == 1 && t.edit.pending == 0
        });
        assert_eq!(
            app.tabs[0]
                .pdf()
                .unwrap()
                .edit
                .snapshot
                .as_ref()
                .unwrap()
                .page_ids,
            vec![ids[1 - page]]
        );
        assert!(app.tabs[0].pdf().unwrap().dirty());
        for down in [true, false] {
            draw(&mut app, vec![key(egui::Key::Z, ctrl, down)], ctrl);
        }
        wait(&ctx, &mut app, &mut draw, |t| {
            t.pages.len() == 2 && t.edit.pending == 0
        });
        assert_eq!(
            app.tabs[0]
                .pdf()
                .unwrap()
                .edit
                .snapshot
                .as_ref()
                .unwrap()
                .page_ids,
            ids
        );
        assert!(!app.tabs[0].pdf().unwrap().dirty());
    }
    assert_eq!(std::fs::read(path).unwrap(), source);
    std::fs::write(dir.join("verified"), b"ok").unwrap();
}

#[test]
fn mode_picker_opens_each_inspector_and_organizer_actions_fit() {
    let ctx = egui::Context::default();
    let mut t = tab();
    let merge = std::cell::Cell::new(false);
    let inspector = |t: &mut ReaderTab, ui: &mut egui::Ui| {
        ui.set_width(220.);
        ui.horizontal(|ui| t.mode_picker(ui));
        if t.edit.mode != WorkspaceMode::Read && t.document_tools(ui) {
            merge.set(true);
        }
    };
    fn text(output: &egui::FullOutput, label: &str) -> Rect {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing: {label}"))
    }
    let click = |t: &mut ReaderTab, p| {
        for ev in [
            egui::Event::PointerMoved(p),
            button(p, true),
            button(p, false),
        ] {
            frame(&ctx, t, vec![ev], inspector);
        }
    };
    for (label, mode) in [
        ("编辑内容", WorkspaceMode::Original),
        ("批注", WorkspaceMode::Annotate),
        ("填写与签名", WorkspaceMode::Fill),
        ("整理页面", WorkspaceMode::Organize),
    ] {
        let out = frame(&ctx, &mut t, vec![], inspector);
        click(&mut t, text(&out, "PDF 工具").center());
        let out = frame(&ctx, &mut t, vec![], inspector);
        click(&mut t, text(&out, label).center());
        assert!(t.edit.mode == mode, "picker did not open {label}");
        if mode == WorkspaceMode::Organize {
            let out = frame(&ctx, &mut t, vec![], inspector);
            for label in [
                "删除",
                "旋转",
                "移动",
                "提取",
                "替换",
                "拆分",
                "插入 PDF",
                "目录与页码",
                "合并 PDF…",
            ] {
                assert!(text(&out, label).right() <= 230.0, "{label} overflows");
            }
            click(&mut t, text(&out, "合并 PDF…").center());
            assert!(merge.get());
        }
        let out = frame(&ctx, &mut t, vec![], inspector);
        click(&mut t, text(&out, label).center());
        let out = frame(&ctx, &mut t, vec![], inspector);
        click(&mut t, text(&out, "返回阅读").center());
        assert!(t.edit.mode == WorkspaceMode::Read && !t.view.tools_open);
    }
}
