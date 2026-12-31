use crate::{
    app::{Command, RustReaderApp},
    reading::{FitMode, PageLayout, ReadingMode, SidebarView},
    storage::{Changes, ReadingLibrary, StorageEvent, StorageWorker},
};
use eframe::{App, egui};
use lopdf::{Document, Object, dictionary};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command as Process,
    thread,
    time::{Duration, Instant},
};

fn frame(app: &mut RustReaderApp, ctx: &egui::Context, host: &mut eframe::Frame) {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900., 680.),
            )),
            ..Default::default()
        },
        |ui| app.ui(ui, host),
    );
    output.textures_delta.clear();
}
fn pump(
    app: &mut RustReaderApp,
    ctx: &egui::Context,
    host: &mut eframe::Frame,
    ready: impl Fn(&RustReaderApp) -> bool,
) {
    let start = Instant::now();
    loop {
        frame(app, ctx, host);
        assert!(app.runtime_error.is_none(), "{:?}", app.runtime_error);
        assert!(app.storage_error.is_none(), "{:?}", app.storage_error);
        if ready(app) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(25),
            "PDF or storage worker timed out"
        );
        thread::sleep(Duration::from_millis(10));
    }
}
fn fixture() -> Vec<u8> {
    let mut pdf = Document::with_version("1.7");
    let root = pdf.new_object_id();
    let kids=(0..3).map(|_|Object::Reference(pdf.add_object(dictionary!{"Type"=>"Page","Parent"=>root,"MediaBox"=>vec![0.into(),0.into(),360.into(),480.into()],"Resources"=>dictionary!{}}))).collect::<Vec<_>>();
    pdf.objects.insert(
        root,
        dictionary! {"Type"=>"Pages","Count"=>3,"Kids"=>kids}.into(),
    );
    let catalog = pdf.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    pdf.trailer.set("Root", catalog);
    let mut b = Vec::new();
    pdf.save_to(&mut b).unwrap();
    b
}
fn saved(path: &Path) -> Option<ReadingLibrary> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn history_phase(test: &str) -> Option<(PathBuf, String)> {
    let Ok(phase) = std::env::var("RR_HISTORY_CHILD_PHASE") else {
        let dir = tempfile::tempdir().unwrap();
        for phase in ["write", "reopen"] {
            let status = Process::new(std::env::current_exe().unwrap())
                .args(["--exact", test, "--ignored", "--nocapture"])
                .env("RR_HISTORY_CHILD_PHASE", phase)
                .env("RUSTREADER_STATE_DIR", dir.path())
                .status()
                .unwrap();
            assert!(status.success());
        }
        return None;
    };
    let root = PathBuf::from(
        std::env::var_os("RUSTREADER_STATE_DIR").expect("must isolate real reading records"),
    );
    Some((root, phase))
}

#[test]
#[ignore = "real headless workspace; requires PDFium 8125"]
fn real_app_idle_tabs_do_not_reenter_mru_and_reopen_restores_the_view() {
    const TEST: &str = "app::reading_history::tests::real_app_idle_tabs_do_not_reenter_mru_and_reopen_restores_the_view";
    let Some((root, phase)) = history_phase(TEST) else {
        return;
    };
    let state = root.join("reading-state.json");
    let files = (0..32)
        .map(|i| root.join(format!("page-{i}.pdf")))
        .collect::<Vec<_>>();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut host = eframe::Frame::_new_kittest();
    if phase == "reopen" {
        let mut app = RustReaderApp::with_paths(&cc, [files[0].clone()]);
        pump(&mut app, &ctx, &mut host, |app| {
            app.tabs[0].pdf().unwrap().restored
        });
        let v = app.tabs[0].pdf().unwrap().snapshot();
        assert_eq!(v.sidebar, SidebarView::Bookmarks);
        assert!(!v.sidebar_open && !v.tools_open);
        assert!((v.percentage - 120.0).abs() < 0.01);
        assert_eq!(
            (v.anchor.page, v.mode, v.layout, v.fit, v.rotation),
            (
                2,
                ReadingMode::Paginated,
                PageLayout::Single,
                FitMode::Custom,
                1
            )
        );
        return;
    }
    let bytes = fixture();
    for path in &files {
        fs::write(path, &bytes).unwrap();
    }
    let mut app = RustReaderApp::with_paths(&cc, files.clone());
    pump(&mut app, &ctx, &mut host, |a| {
        a.tabs
            .iter()
            .all(|t| t.pdf().is_some_and(|t| t.opened && t.restored))
            && a.dirty_since.is_none()
            // Opening the books queues one background identity capture.
            // Measure idle writes after that initial work completes.
            && saved(&state).is_some_and(|l| l.recent().len() == 30
                && files.iter().all(|p|l.has_identity(p)))
    });
    let stamp = fs::metadata(&state).unwrap().modified().unwrap();
    let initial = fs::read(&state).unwrap();
    for _ in 0..45 {
        frame(&mut app, &ctx, &mut host);
        assert!(app.dirty_since.is_none() && app.history.pending.is_empty());
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(initial, fs::read(&state).unwrap());
    assert_eq!(stamp, fs::metadata(&state).unwrap().modified().unwrap());
    assert!(app.library.recent().all(|(path, _)| *path != files[0]));
    assert!(app.library.view(&files[0]).is_some());
    app.activate(0);
    assert_eq!(app.library.recent().next().unwrap().0, &files[0]);
    let first = &app.tabs[0].pdf().unwrap().view;
    assert!(first.sidebar_open && !first.tools_open);
    assert_eq!(first.sidebar, SidebarView::Outline);
    app.tabs[0]
        .pdf_mut()
        .unwrap()
        .select_navigation(SidebarView::Bookmarks);
    app.tabs[0].pdf_mut().unwrap().view.mode = ReadingMode::Paginated;
    for cmd in [
        Command::Sidebar,
        Command::ActualSize,
        Command::ZoomIn,
        Command::Rotate(1),
        Command::Last,
    ] {
        app.tabs[0].pdf_mut().unwrap().command(cmd, &ctx);
    }
    pump(&mut app, &ctx, &mut host, |a| {
        a.dirty_since.is_none()
            && saved(&state)
                .and_then(|l| l.view(&files[0]))
                .is_some_and(|v| v.anchor.page == 2 && v.rotation == 1)
    });
    // Home is a workspace, not a document. Its recent list must reactivate
    // the existing reader (including its live view), not open a duplicate.
    let id = app.tabs[0].pdf().unwrap().id;
    let view = app.tabs[0].pdf().unwrap().snapshot();
    app.show_home();
    frame(&mut app, &ctx, &mut host);
    assert_eq!(app.last_title, "RustReader");
    app.remove_recent(&files[0]);
    pump(&mut app, &ctx, &mut host, |_| {
        saved(&state).is_some_and(|l| l.recent().all(|(p, _)| p != &files[0]))
    });
    assert!(app.library.recent().all(|(p, _)| p != &files[0]));
    assert_eq!(app.library.view_ref(&files[0]), Some(&view));
    app.dispatch(Command::Close, &ctx);
    app.dispatch(Command::First, &ctx);
    assert_eq!(app.tabs.len(), 32);
    app.close(31);
    assert_eq!(app.active, None);
    app.dispatch(Command::PreviousTab, &ctx);
    assert_eq!(app.active, Some(30));
    app.show_home();
    app.dispatch(Command::NextTab, &ctx);
    assert_eq!(app.active, Some(0));
    assert_eq!(app.library.recent().next().unwrap().0, &files[0]);
    app.show_home();
    app.open(files[0].clone());
    assert_eq!(app.active, Some(0));
    assert_eq!(app.tabs.len(), 31);
    assert_eq!(app.tabs[0].pdf().unwrap().id, id);
    assert_eq!(app.tabs[0].pdf().unwrap().snapshot(), view);
    // Commit those deliberate activations before simulating a later update
    // by an independent window.
    pump(&mut app, &ctx, &mut host, |app| {
        app.dirty_since.is_none()
            && saved(&state).is_some_and(|l| l.recent().next().unwrap().0 == &files[0])
    });
    // A different window has since opened another file. Closing a background
    // tab must not move our still-visible tab ahead of it on disk.
    let other_path = root.join("other-window.pdf");
    let other = StorageWorker::start(ctx.clone());
    assert!(matches!(
        other.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        StorageEvent::Loaded(Ok(_))
    ));
    let mut change = Changes::default();
    change.record(other_path.clone(), None, Default::default());
    other.save(change);
    assert!(matches!(
        other.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        StorageEvent::Saved
    ));
    drop(other);
    pump(&mut app, &ctx, &mut host, |a| {
        a.library
            .recent()
            .next()
            .is_some_and(|(p, _)| p == &other_path)
    });
    assert_eq!(app.active, Some(0));
    assert_eq!(app.tabs[0].pdf().unwrap().snapshot(), view);
    assert!(app.dirty_since.is_none() && app.history.pending.is_empty());
    app.history.pending.theme("dark");
    app.close_immediately(15);
    pump(&mut app, &ctx, &mut host, |_| {
        saved(&state).is_some_and(|l| l.theme == "dark")
    });
    assert_eq!(
        saved(&state).unwrap().recent().next().unwrap().0,
        &other_path
    );
    assert_eq!(
        app.library.recent().next().unwrap().0,
        &other_path,
        "closing a background tab must not promote a different tab"
    );
    app.close_immediately(0);
    assert_eq!(
        app.library.recent().next().unwrap().0,
        &files[1],
        "revealing the neighbour is an activation"
    );
    drop(app);
    assert_eq!(saved(&state).unwrap().recent().next().unwrap().0, &files[1]);
}

#[test]
#[ignore = "real headless workspace; requires PDFium 8125"]
fn removing_a_text_tab_survives_loading_idle_frames_and_restart() {
    const TEST: &str =
        "app::reading_history::tests::removing_a_text_tab_survives_loading_idle_frames_and_restart";
    let Some((root, phase)) = history_phase(TEST) else {
        return;
    };
    let path = root.join("长夜.txt");
    let source = "第一章 启程\n".to_owned() + &"潮水。\n".repeat(60);
    let state = root.join("reading-state.json");
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut host = eframe::Frame::_new_kittest();
    let mut app = RustReaderApp::with_paths(&cc, []);
    pump(&mut app, &ctx, &mut host, |a| a.storage_loaded);
    if phase == "write" {
        fs::write(&path, &source).unwrap();
        app.open(path.clone());
        pump(&mut app, &ctx, &mut host, |a| a.library.recent().len() == 1);
        app.dispatch(Command::Last, &ctx);
        app.show_home();
        app.remove_recent(&path);
        frame(&mut app, &ctx, &mut host);
        assert!(app.tabs.len() == 1 && app.library.recent().len() == 0);
        drop(app);
        assert_eq!(saved(&state).unwrap().recent().len(), 0);
    } else {
        assert_eq!(app.library.recent().len(), 0);
        let saved_progress = app.library.personal().text[&path].progress;
        assert!(saved_progress > 0.5);
        app.open(path.clone());
        pump(&mut app, &ctx, &mut host, |a| a.library.recent().len() == 1);
        assert_eq!(app.library.personal().text[&path].progress, saved_progress);
        app.close(0);
        app.open(path.clone());
        assert!(app.tabs[0].loading());
        app.show_home();
        app.remove_recent(&path);
        pump(&mut app, &ctx, &mut host, |a| !a.tabs[0].loading());
        assert_eq!(app.library.recent().len(), 0);
        app.open(path.clone());
        assert_eq!(app.library.recent().next().unwrap().0, &path);
        assert_eq!(app.tabs.len(), 1);
    }
    assert_eq!(fs::read_to_string(path).unwrap(), source);
}

#[test]
#[ignore = "real headless workspace; requires PDFium 8125"]
fn real_app_reopens_evicted_legacy_view_in_a_new_process() {
    const TEST: &str =
        "app::reading_history::tests::real_app_reopens_evicted_legacy_view_in_a_new_process";
    let Some((root, phase)) = history_phase(TEST) else {
        return;
    };
    let state = root.join("reading-state.json");
    let book = root.join("旧记录.pdf");
    let others = (1..=30)
        .map(|i| root.join(format!("other-{i}.pdf")))
        .collect::<Vec<_>>();
    if phase == "write" {
        let bytes = fixture();
        for file in std::iter::once(&book).chain(&others) {
            fs::write(file, &bytes).unwrap();
        }
        let legacy = serde_json::json!({
            "version":1, "theme":"dark", "latin_font":"arial", "chinese_font":"simhei",
            "documents":[
                {"path":&book,"view":{"mode":"Paginated","fit":"Custom","percentage":250,
                    "rotation":1,"sidebar":"Bookmarks","sidebar_open":false,
                    "anchor":{"page":1,"x":0.125,"y":0.25}}},
                {"path":&others[0],"view":{}}
            ],
            "marks":{(book.to_str().unwrap()):{"bookmarks":[1],"notes":{"1":"第二页"}}}
        });
        fs::write(&state, serde_json::to_vec(&legacy).unwrap()).unwrap();
    }
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut host = eframe::Frame::_new_kittest();
    let mut app = RustReaderApp::with_paths(&cc, []);
    pump(&mut app, &ctx, &mut host, |a| a.storage_loaded);
    let library = &app.library;
    assert_eq!(library.theme, "dark");
    assert_eq!(library.latin_font, "arial");
    assert_eq!(library.chinese_font, "simhei");
    let marks = library.marks(&book).unwrap();
    assert!(marks.bookmarks.contains(&1));
    assert_eq!(marks.notes[&1], "第二页");
    if phase == "write" {
        assert!(library.recent().map(|(p, _)| p).eq([&book, &others[0]]));
        assert_eq!(library.view(&book).unwrap().page_count, None);
    } else {
        assert_eq!(library.recent().len(), 30);
        assert!(library.recent().all(|(p, _)| p != &book));
        assert_eq!(library.view(&book).unwrap().page_count, Some(3));
    }
    app.open(book.clone());
    pump(&mut app, &ctx, &mut host, |a| {
        a.tabs[0].pdf().unwrap().restored
    });
    let v = app.tabs[0].pdf().unwrap().snapshot();
    assert_eq!(v.anchor.page, 1);
    assert!((v.anchor.x - 0.125).abs() < 0.001 && (v.anchor.y - 0.25).abs() < 0.001);
    assert_eq!(v.mode, ReadingMode::Paginated);
    assert_eq!(v.fit, FitMode::Custom);
    assert_eq!(v.percentage, 250.);
    assert_eq!(v.rotation, 1);
    assert_eq!(v.sidebar, SidebarView::Bookmarks);
    assert!(!v.sidebar_open);
    if phase == "write" {
        app.close(0);
        assert!(app.tabs.is_empty());
        for path in others {
            app.open(path);
        }
        pump(&mut app, &ctx, &mut host, |a| {
            a.tabs
                .iter()
                .all(|t| t.pdf().is_some_and(|t| t.opened && t.restored))
        });
        drop(app);
        let stored = saved(&state).unwrap();
        assert_eq!(stored.recent().len(), 30);
        assert!(stored.recent().all(|(p, _)| p != &book));
        assert_eq!(stored.view(&book), Some(v));
    }
}

#[test]
#[ignore = "real tab groups and save failures; requires PDFium 8125"]
fn reorder_cancel_failed_save_and_reopen_keep_the_right_document() {
    use crate::editing::{AnnotationKind, EditAction, FileStamp, SaveTarget};
    let Some((root, phase)) = history_phase(thread::current().name().unwrap()) else {
        return;
    };
    let files = ["保留.pdf", "校对.pdf", "附录.pdf"].map(|name| root.join(name));
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut host = eframe::Frame::_new_kittest();
    if phase == "reopen" {
        let mut app = RustReaderApp::with_paths(&cc, []);
        pump(&mut app, &ctx, &mut host, |a| a.storage_loaded);
        app.dispatch(Command::Reopen, &ctx);
        assert!(app.tabs.is_empty(), "closed tabs are session-only");
        app.open(files[1].clone());
        pump(&mut app, &ctx, &mut host, |a| {
            a.tabs[0].pdf().unwrap().restored
        });
        assert_eq!(app.tabs[0].pdf().unwrap().snapshot().anchor.page, 2);
        return;
    }
    let original = fixture();
    for path in &files {
        fs::write(path, &original).unwrap();
    }
    let mut app = RustReaderApp::with_paths(&cc, files.clone());
    let idle = |a: &RustReaderApp| {
        a.tabs
            .iter()
            .all(|t| t.pdf().is_some_and(|t| t.restored && !t.edit_busy()))
    };
    pump(&mut app, &ctx, &mut host, idle);
    app.activate(1);
    app.dispatch(Command::Last, &ctx);
    let id = app.tabs[1].id();
    let note = || EditAction::Add {
        page: 2,
        kind: AnnotationKind::Note,
        boxes: vec![[0.1, 0.1, 0.2, 0.2]],
        color: [5, 80, 120],
        comment: "draft".into(),
    };
    app.tabs[1].pdf_mut().unwrap().submit_edit(note());
    pump(&mut app, &ctx, &mut host, |a| {
        idle(a) && a.tabs[1].pdf().unwrap().snapshot().anchor.page == 2
    });
    let recent = |a: &RustReaderApp| {
        a.library
            .recent()
            .map(|(p, _)| p.clone())
            .collect::<Vec<_>>()
    };
    let before = recent(&app);
    app.move_tab(0, 2);
    assert_eq!(app.active, Some(0));
    assert_eq!(app.tabs[0].id(), id);
    app.dispatch(Command::MoveTab(true), &ctx);
    assert_eq!(app.active, Some(1));
    assert_eq!(app.tabs[1].id(), id);
    app.move_tab(2, 0);
    app.dispatch(Command::MoveTab(false), &ctx);
    assert_eq!(recent(&app), before);
    assert_eq!(app.tabs[1].id(), id);
    assert!(app.tabs[1].dirty() && app.tabs[1].pdf().unwrap().history_available().0);

    app.activate(0);
    app.close_group(0, true);
    assert_eq!(app.pending_close, Some(id));
    let mut out = ctx.run_ui(
        egui::RawInput {
            events: [true, false]
                .map(|pressed| egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: Some(egui::Key::Escape),
                    modifiers: egui::Modifiers::NONE,
                    pressed,
                    repeat: false,
                })
                .into(),
            ..Default::default()
        },
        |ui| app.ui(ui, &mut host),
    );
    out.textures_delta.clear();
    frame(&mut app, &ctx, &mut host);
    assert_eq!(app.pending_close, None);
    assert_eq!(app.tabs.len(), 3);

    // Bypass just the native chooser. The real PDF owner refuses an open file.
    app.close_group(0, false);
    assert_eq!(app.pending_close, Some(id));
    let save = |app: &mut RustReaderApp, path: &Path| {
        app.close_after_save = true;
        app.tabs[1].pdf_mut().unwrap().edit.pending += 1;
        app.worker.requests().save(
            app.pending_close.unwrap(),
            SaveTarget::As {
                path: path.to_owned(),
                expected: FileStamp::read(path).unwrap(),
            },
        );
    };
    save(&mut app, &files[0]);
    pump(&mut app, &ctx, &mut host, |a| !a.close_after_save);
    assert_eq!(app.pending_close, Some(id));
    assert!(app.tabs[1].dirty() && app.tabs[1].pdf().unwrap().edit.failure.is_some());
    app.discard_for_close(id);
    pump(&mut app, &ctx, &mut host, |a| a.pending_close.is_none());
    assert_eq!(app.tabs.len(), 2, "failure must have stopped the batch");
    assert_eq!(app.tabs[1].path(), files[2]);
    app.dispatch(Command::Reopen, &ctx);
    pump(&mut app, &ctx, &mut host, idle);
    let reopened = app.tabs[2].pdf().unwrap();
    assert_eq!(reopened.path, files[1]);
    assert_ne!(reopened.id, id);
    assert_eq!(reopened.snapshot().anchor.page, 2);
    assert!(!reopened.dirty());
    // Successful save continues the original batch, never closing an extra
    // document that arrived while the confirmation was open.
    app.activate(1);
    app.tabs[1].pdf_mut().unwrap().submit_edit(note());
    pump(&mut app, &ctx, &mut host, idle);
    app.close_group(0, true);
    assert_eq!(app.pending_close, Some(app.tabs[1].id()));
    let late = root.join("后来打开.pdf");
    let copy = root.join("校对副本.pdf");
    fs::write(&late, &original).unwrap();
    app.open(late.clone());
    save(&mut app, &copy);
    pump(&mut app, &ctx, &mut host, |a| {
        a.pending_close.is_none() && idle(a)
    });
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(app.tabs[0].path(), files[0]);
    assert_eq!(app.tabs[1].path(), late);
    let pdf = Document::load(copy).unwrap();
    let notes = pdf.get_page_annotations(pdf.get_pages()[&3]).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        lopdf::decode_text_string(notes[0].get(b"Contents").unwrap()).unwrap(),
        "draft"
    );
    for path in files {
        assert_eq!(fs::read(path).unwrap(), original);
    }
}
