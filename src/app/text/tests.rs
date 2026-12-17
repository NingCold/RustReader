use super::*;
use crate::editing::{AnnotationKind, EditAction};
use eframe::App;
use std::fs;

#[test]
fn chapter_steps_skip_duplicate_anchors_and_toggle_bookmarks_by_source_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("船歌.txt");
    fs::write(&path, "序\n开篇\n正文\n终章").unwrap();
    let mut book = flow::load(&path, "自动").unwrap();
    book.toc.clear();
    let doc = Arc::new(Content::new(book).unwrap());
    let first = Pos { block: 1, ch: 0 };
    let last = Pos { block: 3, ch: 0 };
    assert_eq!(doc.neighbors(first), (None, None));
    doc.navigation
        .set(
            [first, first, last]
                .map(|pos| flow::Chapter {
                    pos,
                    ..Default::default()
                })
                .into(),
        )
        .unwrap();
    assert_eq!(doc.neighbors(Pos::default()), (None, Some(first)));
    assert_eq!(doc.neighbors(first), (None, Some(last)));
    assert_eq!(doc.neighbors(last), (Some(first), None));

    let mut tab = TextTab::new(1, path.clone());
    tab.started = true;
    tab.doc = Some(doc.clone());
    let mut lib = ReadingLibrary::default();
    let mut pending = Changes::default();
    let target = Pos { block: 2, ch: 1 };
    tab.jump(target);
    tab.toggle_bookmark(&lib);
    tab.remember(&mut lib, &mut pending);
    tab.jump(last);
    tab.navigate(false);
    assert_eq!(tab.canvas.top, target);
    assert_eq!(
        lib.personal().text[&path]
            .bookmarks
            .values()
            .next()
            .unwrap()
            .start,
        doc.anchor(target)
    );
    tab.toggle_bookmark(&lib);
    tab.remember(&mut lib, &mut pending);
    assert!(lib.personal().text[&path].bookmarks.is_empty());
    tab.detached = true;
    tab.toggle_bookmark(&lib);
    assert!(tab.changes.is_empty());
}

#[test]
fn source_coordinates_and_copy_distinguish_repetitions_and_soft_breaks() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("海岸.txt");
    let source = format!(
        "{}\n第二段：。\n{}",
        "潮水有信，潮水有信。".repeat(500),
        "原句".repeat(1200)
    );
    fs::write(&path, &source).unwrap();
    let doc = Content::new(flow::load(&path, "自动").unwrap()).unwrap();
    assert_eq!(doc.slice((Pos::default(), doc.at(1.))), source);
    let range = (Pos::default(), doc.at(1.));
    assert_eq!(
        doc.quote(range, 5001),
        source.chars().take(5001).collect::<String>()
    );
    let hits = doc.search("潮水有信", &AtomicBool::new(false));
    assert_eq!(hits.len(), 1000);
    let point = doc.anchor(hits[583].0);
    assert_eq!(doc.resolve(&point), Some(hits[583].0));
    assert_eq!(doc.slice(hits[583]), "潮水有信");
    let mut text = TextTab::new(7, path.clone());
    text.canvas.jump(hits[583].0);
    text.started = true;
    text.doc = Some(Arc::new(doc));
    let mut lib = ReadingLibrary::default();
    let mut pending = Changes::default();
    assert!(text.remember(&mut lib, &mut pending));
    assert!(!text.remember(&mut lib, &mut pending));
    fs::write(&path, format!("更正 {source}")).unwrap();
    let other = Content::new(flow::load(&path, "自动").unwrap()).unwrap();
    assert!(other.resolve(&point).is_none());
}

#[test]
fn trying_another_encoding_preserves_original_progress() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("渡口.txt");
    fs::write(&path, "南岸的潮水每天涨落两次。\n潮水有信。").unwrap();
    let ctx = egui::Context::default();
    let mut tab = TextTab::new(1, path.clone());
    let mut library = ReadingLibrary::default();
    let mut pending = Changes::default();
    let load = |tab: &mut TextTab, library: &ReadingLibrary, encoding: &str| {
        tab.encoding = encoding.to_owned();
        tab.load(&ctx);
        let start = Instant::now();
        while !tab.poll(&ctx, library) {
            assert!(tab.error.is_none() && start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(2));
        }
    };
    load(&mut tab, &library, "自动");
    let original = Pos { block: 1, ch: 2 };
    tab.jump(original);
    tab.remember(&mut library, &mut pending);
    let record = library.personal().text[&path].clone();
    load(&mut tab, &library, "Big5");
    assert!(tab.detached);
    tab.remember(&mut library, &mut pending);
    assert_eq!(library.personal().text[&path], record);
    load(&mut tab, &library, "UTF-8");
    assert!(!tab.detached);
    assert_eq!(tab.canvas.top, original);
    tab.remember(&mut library, &mut pending);
    assert_eq!(library.personal().text[&path].encoding, "UTF-8");
}

#[test]
fn changed_outline_is_local_preserves_position_and_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("札记.txt");
    let source = "序章\n札记：海\n一片海。\n札记：湖\n一片湖。";
    fs::write(&path, source).unwrap();
    let ctx = egui::Context::default();
    let mut library = ReadingLibrary::default();
    let mut pending = Changes::default();
    let wait = |tab: &mut TextTab, library: &ReadingLibrary| {
        let start = Instant::now();
        while !tab.poll(&ctx, library) {
            assert!(tab.error.is_none() && start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(2));
        }
    };
    let mut tab = TextTab::new(1, path.clone());
    wait(&mut tab, &library);
    assert!(tab.left && !tab.bookmarks);
    let pos = Pos { block: 4, ch: 1 };
    tab.jump(pos);
    tab.remember(&mut library, &mut pending);
    let mut outline = tab.outline.clone();
    outline.rule = flow::OutlineRule::custom("^札记：").unwrap();
    tab.rebuild(&ctx, outline);
    wait(&mut tab, &library);
    assert_eq!(tab.canvas.top, pos);
    assert_eq!(tab.doc.as_ref().unwrap().toc().len(), 2);
    tab.bookmarks = true;
    tab.left = false;
    tab.remember(&mut library, &mut pending);
    let mut reopened = TextTab::new(2, path.clone());
    wait(&mut reopened, &library);
    assert!(!reopened.left && reopened.bookmarks);
    assert_eq!(reopened.canvas.top, pos);
    assert_eq!(reopened.doc.as_ref().unwrap().chapter(pos), "札记：湖");
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    fs::write(&path, "另一份文档。").unwrap();
    reopened.rebuild(&ctx, flow::TxtOutline::default());
    wait(&mut reopened, &library);
    assert!(reopened.notice.unwrap().contains("正文已变化"));
    assert_eq!(reopened.doc.as_ref().unwrap().chapter(pos), "札记：湖");
}

#[derive(Debug)]
struct DropPath(PathBuf);
impl egui::DroppedFile for DropPath {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        panic!("native drops must not read files on the UI thread")
    }
}

fn text(tab: &Tab) -> &TextTab {
    let Tab::Text(t) = tab else {
        panic!("expected text")
    };
    t
}

// Run the full mixed workspace in two independent processes, never reading
// actual user state. This includes editor and PDFium, not parser-only mocks.
#[test]
#[ignore = "requires PDFium 8125 and python scripts/m10_fixtures.py"]
fn mixed_workspace_restores_exact_ranges_and_keeps_pdf_changes_local() {
    use crate::app::picker::{OpenDialog, Picked, Picker};
    use std::process::Command as Process;
    let Ok(phase) = std::env::var("RR_MULTI_PHASE") else {
        let dir = tempfile::tempdir().unwrap();
        for phase in ["write", "read"] {
            let status = Process::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    thread::current().name().unwrap(),
                    "--ignored",
                    "--nocapture",
                ])
                .env("RR_MULTI_PHASE", phase)
                .env("RUSTREADER_STATE_DIR", dir.path())
                .status()
                .unwrap();
            assert!(status.success());
        }
        return;
    };
    let root = PathBuf::from(std::env::var_os("RUSTREADER_STATE_DIR").unwrap());
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join(".cache/multi/fixtures");
    let paths = [
        root.join("手记.pdf"),
        sample.join("潮汐来信.txt"),
        sample.join("潮汐图志.epub"),
    ];
    if phase == "write" {
        let mut pdf = lopdf::Document::with_version("1.7");
        let root = pdf.new_object_id();
        let page=pdf.add_object(lopdf::dictionary!{"Type"=>"Page","Parent"=>root,"MediaBox"=>vec![0.into(),0.into(),400.into(),680.into()],"Resources"=>lopdf::dictionary!{}});
        pdf.objects.insert(
            root,
            lopdf::dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}.into(),
        );
        let catalog = pdf.add_object(lopdf::dictionary! {"Type"=>"Catalog","Pages"=>root});
        pdf.trailer.set("Root", catalog);
        pdf.save(&paths[0]).unwrap();
    }
    let original = paths.each_ref().map(|p| fs::read(p).unwrap());
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut host = eframe::Frame::_new_kittest();
    let mut app = RustReaderApp::with_paths(&cc, []);
    let mut held_scan = None;
    if phase == "write" {
        // Wait only for the isolated store; then feed an actual egui drop while
        // the shelf has an unfinished scan of an unrelated directory.
        let start = Instant::now();
        while !app.storage_loaded {
            app.poll(&ctx);
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(3));
        }
        let (tx, dialog) = OpenDialog::channel(Picker::Folder);
        app.dialog = Some(dialog);
        app.poll(&ctx);
        assert_eq!(
            app.picker_caption(Picker::Folder, "添加文件夹…"),
            "正在打开…"
        );
        assert_eq!(app.picker_caption(Picker::Files, "打开文件…"), "打开文件…");
        tx.send(None).unwrap();
        app.poll(&ctx);
        assert!(app.dialog.is_none() && app.library.personal().folders.is_empty());
        let (tx, dialog) = OpenDialog::channel(Picker::Folder);
        app.dialog = Some(dialog);
        tx.send(Some(Picked::Folder(root.clone()))).unwrap();
        app.poll(&ctx);
        assert!(app.dialog.is_none() && app.library.personal().folders.contains(&root));
        held_scan = Some(app.shelf.hold_scan(&root));
        let mut dropped = ctx.run_ui(
            egui::RawInput {
                dropped_files: paths
                    .iter()
                    .map(|p| Arc::new(DropPath(p.clone())) as egui::DroppedFileHandle)
                    .collect(),
                ..Default::default()
            },
            |ui| app.ui(ui, &mut host),
        );
        dropped.textures_delta.clear();
    } else {
        // Same return path as the native multiple-selection dialog.
        let (tx, dialog) = OpenDialog::channel(Picker::Files);
        tx.send(Some(Picked::Files(paths.to_vec()))).unwrap();
        app.dialog = Some(dialog);
    }
    let mut pump = |app: &mut RustReaderApp, width: f32| {
        let start = Instant::now();
        loop {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 540.),
                    )),
                    ..Default::default()
                },
                |ui| app.ui(ui, &mut host),
            );
            out.textures_delta.clear();
            assert!(app.runtime_error.is_none() && app.storage_error.is_none());
            for t in &app.tabs[1..] {
                assert!(text(t).error.is_none(), "{:?}", text(t).error);
            }
            if app.tabs.iter().all(|tab| match tab {
                Tab::Pdf(t) => t.restored && !t.edit_busy(),
                Tab::Text(t) => t.doc.is_some() && t.search.task.is_none(),
            }) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(6));
        }
    };
    pump(&mut app, 940.);
    assert_eq!(app.tabs.len(), 3);
    assert_eq!(app.library.recent().next().unwrap().0, &paths[2]);
    if phase == "write" {
        app.activate(0);
        app.tabs[0].pdf_mut().unwrap().submit_edit(EditAction::Add {
            page: 0,
            kind: AnnotationKind::Note,
            boxes: vec![[0.1, 0.1, 0.2, 0.2]],
            color: [5, 80, 120],
            comment: "draft".into(),
        });
        pump(&mut app, 940.);
        assert!(app.tabs[0].dirty());
        // This file has no outline. Wait for its asynchronous fallback before
        // checking that commands in another tab leave the full PDF view intact.
        let start = Instant::now();
        while app.tabs[0].pdf().unwrap().view.sidebar != crate::reading::SidebarView::Pages {
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::sleep(Duration::from_millis(6));
            pump(&mut app, 940.);
        }
    }
    // Capture the laid-out, edited page, not the initial pre-render anchor.
    let pdf_state = app.tabs[0].pdf().unwrap().snapshot();
    for (i, target) in [(1, 198), (2, 1)] {
        app.activate(i);
        let doc = text(&app.tabs[i]).doc.clone().unwrap();
        let hits = doc.search("潮水有信", &AtomicBool::new(false));
        let chosen = hits[target];
        if i == 2 {
            assert_ne!(
                doc.book.blocks[hits[0].0.block].resource,
                doc.book.blocks[chosen.0.block].resource
            );
        }
        if phase == "write" {
            let Tab::Text(tab) = &mut app.tabs[i] else {
                unreachable!()
            };
            tab.jump(chosen.0);
            tab.canvas.selection = Some(chosen);
            tab.write_note(&doc, None);
            let (key, mark) = tab.note.clone().unwrap();
            assert_eq!(mark.quote, "潮水有信");
            tab.changes
                .push(PersonalEdit::Bookmark(key.clone(), Some(mark.clone())));
            tab.changes.push(PersonalEdit::Note(
                key,
                Some(TextMark {
                    body: "同一句，不同位置".into(),
                    ..mark
                }),
            ));
            tab.style = TextStyle {
                size: 28.,
                width: 515.,
                spacing: 2.,
                paper: 1,
                font: "simhei".into(),
            };
            assert!(tab.left && !tab.bookmarks);
            tab.left = false;
            tab.bookmarks = true;
            tab.search.query = "潮水有信".into();
            tab.next_result(&ctx, false);
            pump(&mut app, 640.);
            let current = text(&app.tabs[i]);
            assert_eq!(current.canvas.top, hits[0].0);
            if i == 1 {
                assert_eq!(current.search.results.len(), 960);
                assert!(current.viewport > 0. && current.viewport < 480.);
                held_scan.take().unwrap()();
            }
            // On a narrow window requesting search covers, but must not
            // permanently close, the bookmark panel. F9 reclaims the space.
            for (cmd, width, prefer_right) in [
                (Command::Sidebar, 640., false),
                (Command::Find, 640., true),
                (Command::Sidebar, 640., false),
                (Command::Find, 1280., true),
            ] {
                app.dispatch(cmd, &ctx);
                pump(&mut app, width);
                let t = text(&app.tabs[i]);
                assert!(t.left && t.bookmarks && t.right == Some(Right::Search));
                assert_eq!(t.prefer_right, prefer_right);
                assert_eq!(t.search.query, "潮水有信");
                assert_eq!(t.canvas.top, hits[0].0);
            }
            app.dispatch(Command::Sidebar, &ctx);
            assert!(!text(&app.tabs[i]).left);
            app.dispatch(Command::Back, &ctx);
            for cmd in [
                Command::Save,
                Command::SaveAs,
                Command::Delete,
                Command::Undo,
                Command::PdfTools,
            ] {
                app.dispatch(cmd, &ctx);
            }
            assert!(app.tabs[0].dirty());
            assert_eq!(app.tabs[0].pdf().unwrap().snapshot(), pdf_state);
            app.set_favorite(paths[i].clone(), true);
        }
        pump(&mut app, 815.);
        assert!(!text(&app.tabs[i]).left && text(&app.tabs[i]).bookmarks);
        assert_eq!(text(&app.tabs[i]).canvas.top, chosen.0);
        let record = &app.library.personal().text[&paths[i]];
        assert_eq!(record.style.size, 28.);
        assert_eq!(record.style.paper, 1);
        assert_eq!(record.style.font, "simhei");
        assert_eq!(record.bookmarks.len(), 1);
        assert!(app.library.personal().favorites.contains(&paths[i]));
        let key = record.notes.keys().next().unwrap().clone();
        app.dispatch(Command::First, &ctx);
        app.show_home();
        app.open_note(paths[i].clone(), key);
        pump(&mut app, 640.);
        let tab = text(&app.tabs[i]);
        assert_eq!(tab.canvas.top, chosen.0);
        assert_eq!(tab.canvas.selection, Some(chosen));
        assert!(!tab.canvas.show_actions);
        assert_eq!(tab.note.as_ref().unwrap().1.body, "同一句，不同位置");
        assert_eq!(app.tabs.len(), 3);
    }
    if phase == "write" {
        app.activate(0);
        app.dispatch(Command::Undo, &ctx);
        pump(&mut app, 940.);
        assert!(!app.tabs[0].dirty());
    } else {
        // The file is offline at first. A retry must still land on the quoted
        // range rather than silently discarding the request from the shelf.
        let path = root.join("临时离线.txt");
        let mut record = app.library.personal().text[&paths[1]].clone();
        let key = record.notes.keys().next().unwrap().clone();
        let mark = record.notes.remove(&key).unwrap();
        app.history.pending.edit_personal(
            &mut app.library,
            &path,
            PersonalEdit::Progress(Box::new(record)),
        );
        app.history.pending.edit_personal(
            &mut app.library,
            &path,
            PersonalEdit::Note(key.clone(), Some(mark)),
        );
        app.open_note(path.clone(), key);
        let start = Instant::now();
        while text(&app.tabs[3]).error.is_none() {
            app.poll(&ctx);
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(3));
        }
        assert!(app.pending_notes.contains_key(&app.tabs[3].id()));
        fs::write(&path, &original[1]).unwrap();
        let Tab::Text(tab) = &mut app.tabs[3] else {
            unreachable!()
        };
        tab.load(&ctx);
        pump(&mut app, 815.);
        let tab = text(&app.tabs[3]);
        assert_eq!(tab.canvas.selection, text(&app.tabs[1]).canvas.selection);
        assert!(tab.note.is_some() && app.pending_notes.is_empty());
    }
    drop(app);
    for (p, bytes) in paths.iter().zip(original) {
        assert_eq!(fs::read(p).unwrap(), bytes);
    }
}
