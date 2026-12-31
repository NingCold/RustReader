use super::*;
use std::{
    fs,
    io::{BufRead, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn started(path: &Path) -> (StorageWorker, ReadingLibrary) {
    let w = StorageWorker::start_at(egui::Context::default(), Ok(path.into()));
    let StorageEvent::Loaded(Ok(l)) = event(&w) else {
        panic!("load failed")
    };
    (w, l)
}
fn event(w: &StorageWorker) -> StorageEvent {
    w.events.recv_timeout(Duration::from_secs(8)).unwrap()
}
fn await_marker(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "missing marker {path:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn await_recent(
    worker: &StorageWorker,
    library: &mut ReadingLibrary,
    pending: &Changes,
    expected: &[&Path],
) {
    let start = Instant::now();
    loop {
        worker.refresh_recent(library, pending);
        if library
            .recent()
            .map(|(p, _)| p.as_path())
            .eq(expected.iter().copied())
        {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            library.recent
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn idle_window_receives_new_visits_reordering_and_removals_without_saving() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let (reader, mut home) = started(&path);
    let (writer, mut other) = started(&path);
    let pdf = Path::new("paper.pdf");
    let book = Path::new("长夜.epub");
    let mut pending = Changes::default();
    let mut view = ViewPreferences::default();
    view.anchor.page = 7;
    pending.update_view(&mut home, pdf, &ViewPreferences::default(), view.clone());
    pending.visit(&mut home, pdf, SystemTime::UNIX_EPOCH);
    let mark = TextMark {
        body: "本窗口的草稿".into(),
        ..Default::default()
    };
    pending.edit_personal(
        &mut home,
        book,
        PersonalEdit::Bookmark("a".into(), Some(mark.clone())),
    );

    let mut changes = Changes::default();
    changes.theme("dark");
    changes.record(pdf.into(), None, Default::default());
    changes.edit_personal(
        &mut other,
        book,
        PersonalEdit::Progress(Box::new(TextRecord {
            title: "长夜".into(),
            progress: 0.75,
            ..Default::default()
        })),
    );
    changes.visit(&mut other, book, SystemTime::now());
    writer.save(changes);
    assert!(matches!(event(&writer), StorageEvent::Saved));
    await_recent(&reader, &mut home, &pending, &[book, pdf]);
    assert_eq!(home.theme, "system");
    assert_eq!(home.view_ref(pdf), Some(&view));
    assert_eq!(home.personal().text[book].title, "长夜");
    assert_eq!(home.personal().text[book].progress, 0.75);
    assert_eq!(home.personal().text[book].bookmarks["a"], mark);

    let mut revisit = Changes::default();
    revisit.visit(&mut other, pdf, SystemTime::now());
    writer.save(revisit);
    assert!(matches!(event(&writer), StorageEvent::Saved));
    await_recent(&reader, &mut home, &pending, &[pdf, book]);
    let mut remove = Changes::default();
    remove.remove_recent(&mut other, pdf);
    writer.save(remove);
    assert!(matches!(event(&writer), StorageEvent::Saved));
    await_recent(&reader, &mut home, &pending, &[book]);
    assert_eq!(home.view_ref(pdf), Some(&view));
    assert_eq!(load(&path).unwrap().view_ref(pdf).unwrap().anchor.page, 0);
    assert!(reader.events.try_recv().is_err());
    reader.save(pending);
    assert!(matches!(event(&reader), StorageEvent::Saved));
    let disk = load(&path).unwrap();
    assert_eq!(disk.recent, [book.to_owned()]);
    assert_eq!(disk.view_ref(pdf), Some(&view));
    assert_eq!(disk.personal().text[book].bookmarks["a"], mark);
}

#[test]
fn delayed_visits_and_passive_promotions_keep_the_most_recent_window_first() {
    let mut library = ReadingLibrary::default();
    let first = Path::new("first.pdf");
    let second = Path::new("second.pdf");
    let now = SystemTime::now();
    let mut changes = Changes::default();
    changes.visit(&mut library, second, now);
    changes.visit(&mut library, first, now - Duration::from_secs(2));
    changes.promote(&mut library, first);
    assert!(
        library
            .recent()
            .map(|(p, _)| p.as_path())
            .eq([second, first])
    );
    changes.visit(&mut library, first, now + Duration::from_secs(1));
    assert!(
        library
            .recent()
            .map(|(p, _)| p.as_path())
            .eq([first, second])
    );
}

#[test]
fn stale_refresh_cannot_restore_an_entry_while_its_removal_is_in_flight() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let (worker, mut home) = started(&path);
    let pdf = Path::new("paper.pdf");
    let mut initial = Changes::default();
    initial.record(pdf.into(), None, Default::default());
    worker.save(initial);
    assert!(matches!(event(&worker), StorageEvent::Saved));
    // The first committed snapshot has not yet been consumed by the UI.
    let lock = fs::File::open(path.with_extension("lock")).unwrap();
    lock.lock().unwrap();
    let mut remove = Changes::default();
    remove.remove_recent(&mut home, pdf);
    worker.save(remove);
    worker.refresh_recent(&mut home, &Changes::default());
    assert_eq!(home.recent().len(), 0);
    drop(lock);
    assert!(matches!(event(&worker), StorageEvent::Saved));
    worker.refresh_recent(&mut home, &Changes::default());
    assert_eq!(home.recent().len(), 0);
}

// Invoked by the parent test as two independent OS processes. No shared
// in-process mutex could make this pass.
#[test]
#[ignore = "child of independent_writers_merge_under_the_disk_lock"]
fn independent_writer_child() {
    let d = std::env::var_os("RR_TEST_STATE_CHILD_DIR")
        .map(PathBuf::from)
        .unwrap();
    let name = std::env::var("RR_TEST_STATE_CHILD_NAME").unwrap();
    let (w, mut lib) = started(&d.join("reading-state.json"));
    let p = Path::new("shared.pdf");
    let before = lib.view(p).unwrap();
    assert_eq!(lib.recent().len(), 1);
    assert_eq!(lib.theme, "system");
    assert_eq!(lib.latin_font, "segoe-ui");
    assert_eq!(lib.chinese_font, "simsun");
    fs::write(d.join(format!("{name}-loaded")), b"").unwrap();
    std::io::stdin().lock().lines().next().unwrap().unwrap();
    let mut changes = Changes::default();
    let mut view = before.clone();
    let mut marks = PersonalMarks::default();
    if name == "a" {
        changes.theme("dark");
        changes.set_latin_font("arial");
        view.anchor.page = 12;
        view.sidebar = SidebarView::Bookmarks;
        view.sidebar_open = true;
        marks.bookmarks.insert(12);
        marks.notes.insert(0, "序言".into());
    } else {
        changes.set_chinese_font("simhei");
        view.fit = FitMode::Custom;
        view.percentage = 150.;
        view.tools = ToolView::Search;
        view.tools_open = true;
        marks.notes.insert(12, "复习".into());
    }
    assert!(changes.update_marks(&mut lib, p, marks));
    changes.record(p.into(), Some(&before), view);
    changes.record(format!("{name}.pdf").into(), None, Default::default());
    w.save(changes);
    fs::write(d.join(format!("{name}-queued")), b"").unwrap();
    assert!(matches!(event(&w), StorageEvent::Saved));
}
#[test]
fn independent_writers_merge_under_the_disk_lock() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let path = d.join("reading-state.json");
    // Start closed so opening the left panel remains an explicit change by A.
    fs::write(
        &path,
        br#"{"documents":[{"path":"shared.pdf","view":{"sidebar_open":false}}]}"#,
    )
    .unwrap();
    let (observer, mut home) = started(&path);
    let lock = fs::File::create(path.with_extension("lock")).unwrap();
    lock.lock().unwrap();
    let mut children: Vec<_> = ["a", "b"]
        .map(|name| {
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "storage::worker_tests::independent_writer_child",
                    "--ignored",
                ])
                .env("RR_TEST_STATE_CHILD_DIR", d)
                .env("RR_TEST_STATE_CHILD_NAME", name)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .into_iter()
        .collect();
    for name in ["a", "b"] {
        await_marker(&d.join(format!("{name}-loaded")));
    }
    for c in &mut children {
        writeln!(c.stdin.take().unwrap(), "save").unwrap();
    }
    for name in ["a", "b"] {
        await_marker(&d.join(format!("{name}-queued")));
    }
    thread::sleep(Duration::from_millis(90));
    assert_eq!(load(&path).unwrap().recent().len(), 1);
    drop(lock);
    for mut c in children {
        assert!(c.wait().unwrap().success());
    }
    let done = load(&path).unwrap();
    assert_eq!(done.recent().len(), 3);
    let order: Vec<_> = done.recent().map(|(p, _)| p.as_path()).collect();
    await_recent(&observer, &mut home, &Changes::default(), &order);
    assert_eq!(
        home.view_ref(Path::new("shared.pdf")),
        done.view_ref(Path::new("shared.pdf"))
    );
    assert_eq!(done.theme, "dark");
    assert_eq!(done.latin_font, "arial");
    assert_eq!(done.chinese_font, "simhei");
    assert!(done.view(Path::new("a.pdf")).is_some());
    assert!(done.view(Path::new("b.pdf")).is_some());
    let page = done.view(Path::new("shared.pdf")).unwrap();
    assert_eq!(page.anchor.page, 12);
    assert_eq!(page.fit, FitMode::Custom);
    assert_eq!(page.percentage, 150.);
    assert!(page.sidebar_open && page.tools_open);
    assert_eq!(page.sidebar, SidebarView::Bookmarks);
    assert_eq!(page.tools, ToolView::Search);
    let marks = done.marks(Path::new("shared.pdf")).unwrap();
    assert!(marks.bookmarks.contains(&12));
    assert_eq!(marks.notes[&0], "序言");
    assert_eq!(marks.notes[&12], "复习");
}

#[test]
fn progress_and_marks_survive_recent_eviction_and_stale_window_updates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let book = Path::new(r"E:\资料\手记.pdf");
    let (first, mut local) = started(&path);
    let mut changes = Changes::default();
    assert!(!changes.update_marks(&mut local, book, PersonalMarks::default()));
    assert!(changes.is_empty());
    let initial = PersonalMarks {
        bookmarks: [0, 4].into(),
        notes: [(0, "开篇".into()), (4, "第一行\n第二行".into())].into(),
    };
    assert!(changes.update_marks(&mut local, book, initial.clone()));
    assert_eq!(local.marks(book), Some(&initial));
    let original = ViewPreferences {
        anchor: ReadingAnchor {
            page: 4,
            x: 0.25,
            y: 0.5,
        },
        page_count: Some(80),
        ..Default::default()
    };
    changes.record(book.into(), None, original.clone());
    for i in 0..30 {
        changes.record(format!("{i}.pdf").into(), None, Default::default());
    }
    first.save(changes);
    assert!(matches!(event(&first), StorageEvent::Saved));
    let (second, mut stale) = started(&path);
    assert_eq!(stale.recent().len(), 30);
    assert!(stale.recent().all(|(path, _)| path != book));
    assert_eq!(stale.view(book), Some(original.clone()));
    assert_eq!(stale.marks(book), Some(&initial));

    let mut remove = Changes::default();
    assert!(remove.update_marks(&mut local, book, PersonalMarks::default()));
    let mut next = original.clone();
    next.anchor.page = 12;
    remove.record(book.into(), Some(&original), next.clone());
    // Evict again before the stale process writes its changes.
    for i in 0..30 {
        remove.record(format!("{i}.pdf").into(), None, Default::default());
    }
    first.save(remove);
    assert!(matches!(event(&first), StorageEvent::Saved));
    let evicted = load(&path).unwrap();
    assert!(evicted.marks(book).is_none());
    assert!(evicted.recent().all(|(path, _)| path != book));
    let mut edit = Changes::default();
    let mut updated = initial;
    updated.notes.insert(4, "另一窗口的修改".into());
    assert!(edit.update_marks(&mut stale, book, updated));
    let mut rotated = original.clone();
    rotated.rotation = 2;
    edit.record(book.into(), Some(&original), rotated);
    second.save(edit);
    assert!(matches!(event(&second), StorageEvent::Saved));
    let saved = load(&path).unwrap();
    next.rotation = 2;
    assert_eq!(saved.view(book), Some(next));
    assert_eq!(saved.recent().next().unwrap().0, book);
    let marks = saved.marks(book).unwrap();
    assert!(marks.bookmarks.is_empty());
    assert_eq!(marks.notes, [(4, "另一窗口的修改".into())].into());
}

#[test]
fn removing_a_recent_entry_survives_delayed_visits_and_progress_merges() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("state.json");
    let pdf = Path::new("长夜.pdf");
    let book = Path::new("长夜.txt");
    let (first, mut local) = started(&path);
    let mut changes = Changes::default();
    changes.record(pdf.into(), None, Default::default());
    changes.update_marks(
        &mut local,
        pdf,
        PersonalMarks {
            bookmarks: [2].into(),
            notes: [(2, "页边".into())].into(),
        },
    );
    let mark = TextMark {
        quote: "潮水".into(),
        ..Default::default()
    };
    let nav = TextNavigation {
        open: false,
        bookmarks: true,
    };
    let mut outline = crate::flow::TxtOutline::default();
    outline.rule = crate::flow::OutlineRule::Chapters;
    for edit in [
        PersonalEdit::Note("n".into(), Some(mark.clone())),
        PersonalEdit::Bookmark("b".into(), Some(mark.clone())),
        PersonalEdit::Category("随笔".into()),
        PersonalEdit::Favorite(true),
        PersonalEdit::Navigation(nav),
        PersonalEdit::Outline(outline.clone()),
    ] {
        changes.edit_personal(&mut local, book, edit);
    }
    changes.visit(&mut local, book, SystemTime::now());
    first.save(changes);
    assert!(matches!(event(&first), StorageEvent::Saved));
    let (second, mut stale) = started(&path);
    let mut late = Changes::default();
    let past = SystemTime::now() - Duration::from_secs(5);
    for p in [pdf, book] {
        late.visit(&mut stale, p, past);
    }
    let mut remove = Changes::default();
    for p in [pdf, book] {
        remove.remove_recent(&mut local, p);
    }
    first.save(remove);
    assert!(matches!(event(&first), StorageEvent::Saved));
    // A second window releases an old batch, then persists its scroll.
    late.promote(&mut stale, pdf);
    let old = stale.view(pdf).unwrap();
    let mut next = old.clone();
    next.anchor.page = 2;
    late.update_view(&mut stale, pdf, &old, next.clone());
    late.edit_personal(
        &mut stale,
        book,
        PersonalEdit::Progress(Box::new(TextRecord {
            progress: 0.6,
            ..Default::default()
        })),
    );
    second.save(late);
    assert!(matches!(event(&second), StorageEvent::Saved));
    let merged = load(&path).unwrap();
    assert_eq!(merged.recent().len(), 0);
    assert_eq!(merged.view(pdf), Some(next));
    assert_eq!(merged.marks(pdf), local.marks(pdf));
    let text = &merged.personal().text[book];
    assert_eq!(text.progress, 0.6);
    assert_eq!(text.notes["n"], mark);
    assert_eq!(text.bookmarks["b"], mark);
    assert_eq!(text.navigation, Some(nav));
    assert_eq!(text.outline, outline);
    assert!(merged.personal().favorites.contains(book));
    assert_eq!(merged.personal().categories[book], "随笔");

    // A deliberate reopen, even from an old window, adds just this entry.
    let mut reopen = Changes::default();
    reopen.visit(&mut stale, book, SystemTime::now());
    second.save(reopen);
    assert!(matches!(event(&second), StorageEvent::Saved));
    let reopened = load(&path).unwrap();
    assert!(reopened.recent().map(|(p, _)| p.as_path()).eq([book]));
    assert!(!reopened.removed_at.contains_key(book));
}

#[test]
fn legacy_search_migrates_before_the_locked_view_merge() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let legacy =
        br#"{"documents":[{"path":"a.pdf","view":{"sidebar":"Search","sidebar_open":true}}]}"#;
    fs::write(&path, legacy).unwrap();
    let book = Path::new("a.pdf");
    let (worker, state) = started(&path);
    assert_eq!(fs::read(&path).unwrap(), legacy);
    let before = state.view(book).unwrap();
    assert_eq!(before.tools, ToolView::Search);
    assert!(before.tools_open && !before.sidebar_open);
    let mut after = before.clone();
    after.tools_open = false;
    let mut changes = Changes::default();
    changes.record(book.into(), Some(&before), after.clone());
    worker.save(changes);
    assert!(matches!(event(&worker), StorageEvent::Saved));
    assert_eq!(load(&path).unwrap().view(book), Some(after));
}

#[test]
fn invalid_migration_cannot_overwrite_the_file_on_startup_or_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let (writer, _) = started(&path);
    let mut pending = Changes::default();
    pending.theme("dark");
    for bad in [
        r#"{"version":1,"documents":[{"path":"a.pdf","view":{}},{"path":"a.pdf","view":{"rotation":1}}]}"#,
        r#"{"version":1,"documents":[],"views":{"a.pdf":{}}}"#,
        r#"{"version":2,"recent":["a.pdf"],"views":{}}"#,
        r#"{"version":2,"recent":[],"views":null}"#,
    ] {
        fs::write(&path, bad).unwrap();
        let reader = StorageWorker::start_at(egui::Context::default(), Ok(path.clone()));
        assert!(matches!(event(&reader), StorageEvent::Loaded(Err(_))));
        writer.save(std::mem::take(&mut pending));
        assert!(matches!(event(&writer), StorageEvent::Failed(_)));
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    }
    let legacy = r#"{"version":1,"documents":[{"path":"a.pdf","view":{"rotation":1}}],"marks":{"old.pdf":{"notes":{"3":"保留"}}}}"#;
    fs::write(&path, legacy).unwrap();
    writer.save(Default::default());
    assert!(matches!(event(&writer), StorageEvent::Saved));
    let written: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(written["version"], STATE_VERSION);
    assert!(written.get("documents").is_none());
    let library = load(&path).unwrap();
    assert_eq!(library.theme, "dark");
    assert_eq!(library.view(Path::new("a.pdf")).unwrap().rotation, 1);
    assert_eq!(
        library.marks(Path::new("old.pdf")).unwrap().notes[&3],
        "保留"
    );
}

#[test]
fn failed_write_keeps_changes_on_retry_and_flushes_on_exit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let (w, mut library) = started(&path);
    let mut add = Changes::default();
    add.record("a.pdf".into(), None, Default::default());
    add.set_latin_font("arial");
    add.set_chinese_font("simhei");
    let book = Path::new("a.pdf");
    let mut marks = PersonalMarks::default();
    marks.bookmarks.insert(2);
    marks.notes.insert(2, "草稿".into());
    add.update_marks(&mut library, book, marks.clone());
    fs::write(&path, b"broken").unwrap();
    w.save(add);
    assert!(matches!(event(&w), StorageEvent::Failed(_)));
    assert_eq!(fs::read(&path).unwrap(), b"broken");
    fs::write(&path, br#"{"version":42}"#).unwrap();
    let mut newer = Changes::default();
    newer.set_latin_font("verdana");
    marks.notes.insert(2, "定稿".into());
    newer.update_marks(&mut library, book, marks.clone());
    w.save(newer);
    assert!(matches!(event(&w), StorageEvent::Failed(_)));
    assert_eq!(fs::read(&path).unwrap(), br#"{"version":42}"#);
    let mut external = ReadingLibrary::default();
    external.remember("remote.pdf".into(), Default::default());
    save(&path, &external).unwrap();
    w.save(Default::default());
    assert!(matches!(event(&w), StorageEvent::Saved));
    let mut late = Changes::default();
    late.theme("dark");
    w.save(late);
    drop(w);
    let saved = load(&path).unwrap();
    assert_eq!(saved.recent().len(), 2);
    assert_eq!(saved.theme, "dark");
    assert_eq!(saved.latin_font, "verdana");
    assert_eq!(saved.chinese_font, "simhei");
    assert_eq!(saved.marks(book), Some(&marks));
}

#[test]
fn legacy_state_is_not_migrated_on_open_and_other_changes_keep_disk_font_choices() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let legacy = br#"{"version":1,"theme":"dark","documents":[{"path":"shared.pdf","view":{}}]}"#;
    fs::write(&path, legacy).unwrap();
    let (reader, old) = started(&path);
    let (settings, _) = started(&path);
    assert_eq!(old.latin_font, "segoe-ui");
    assert_eq!(old.chinese_font, "simsun");
    let view = old.view(Path::new("shared.pdf")).unwrap();
    assert!(view.sidebar_open && !view.tools_open);
    assert_eq!(view.sidebar, SidebarView::Outline);
    assert_eq!(fs::read(&path).unwrap(), legacy);
    let mut chosen = Changes::default();
    assert_eq!(chosen.chosen_latin_font(), None);
    assert_eq!(chosen.chosen_chinese_font(), None);
    chosen.set_latin_font("arial");
    assert_eq!(chosen.chosen_latin_font(), Some("arial"));
    assert_eq!(chosen.chosen_chinese_font(), None);
    chosen.set_chinese_font("simhei");
    assert_eq!(chosen.chosen_chinese_font(), Some("simhei"));
    settings.save(chosen);
    assert!(matches!(event(&settings), StorageEvent::Saved));
    drop(settings);
    let mut reading = Changes::default();
    reading.record("other.pdf".into(), None, Default::default());
    reader.save(reading);
    assert!(matches!(event(&reader), StorageEvent::Saved));
    let mut theme = Changes::default();
    theme.theme("light");
    reader.save(theme);
    assert!(matches!(event(&reader), StorageEvent::Saved));
    let (reopened, state) = started(&path);
    assert_eq!(state.version, STATE_VERSION);
    assert_eq!(state.recent().len(), 2);
    assert_eq!(state.theme, "light");
    assert_eq!(state.latin_font, "arial");
    assert_eq!(state.chinese_font, "simhei");
    // An explicitly chosen default is a real change, not an absent preference.
    let mut reset = Changes::default();
    reset.set_chinese_font("simsun");
    assert!(!reset.is_empty());
    reopened.save(reset);
    assert!(matches!(event(&reopened), StorageEvent::Saved));
    let saved = load(&path).unwrap();
    assert_eq!(saved.chinese_font, "simsun");
    assert_eq!(saved.latin_font, "arial");
    // An older settings file may explicitly request the previous default.
    // Opening with a new default must not override that recorded choice.
    let mut old_choice = Changes::default();
    old_choice.set_chinese_font("yahei-ui");
    reopened.save(old_choice);
    assert!(matches!(event(&reopened), StorageEvent::Saved));
    let (_, still_explicit) = started(&path);
    assert_eq!(still_explicit.chinese_font, "yahei-ui");
}
#[test]
fn mru_touch_does_not_revert_another_readers_view() {
    let mut l = ReadingLibrary::default();
    let path = PathBuf::from("old.pdf");
    l.remember(
        path.clone(),
        ViewPreferences {
            book_start: Some(4),
            ..Default::default()
        },
    );
    let mut c = Changes::default();
    c.record(path.clone(), None, Default::default());
    c.apply(&mut l);
    assert_eq!(l.view(&path).unwrap().book_start, Some(4));
}

#[test]
fn v2_upgrade_preserves_mixed_order_and_merges_independent_shelf_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reading-state.json");
    let v2 = r#"{"version":2,"recent":["旧.pdf"],"views":{"旧.pdf":{"anchor":{"page":8,"x":0.0,"y":0.25}}},"marks":{"旧.pdf":{"notes":{"8":"页边"}}}}"#;
    fs::write(&path, v2).unwrap();
    let (first, mut a) = started(&path);
    let (second, mut b) = started(&path);
    assert_eq!(fs::read_to_string(&path).unwrap(), v2);
    let book = Path::new("初稿/同名.txt");
    let other = Path::new("定稿/同名.txt");
    let mut edit = Changes::default();
    let note = TextMark {
        body: "只在初稿".into(),
        ..Default::default()
    };
    edit.edit_personal(
        &mut a,
        book,
        PersonalEdit::Note("n".into(), Some(note.clone())),
    );
    edit.edit_personal(&mut a, book, PersonalEdit::Favorite(true));
    edit.edit_personal(&mut a, book, PersonalEdit::Category("随笔".into()));
    edit.edit_personal(
        &mut a,
        book,
        PersonalEdit::Style(TextStyle {
            size: 25.,
            ..Default::default()
        }),
    );
    edit.visit(&mut a, book, SystemTime::now());
    first.save(edit);
    assert!(matches!(event(&first), StorageEvent::Saved));
    let mut reading = Changes::default();
    let pos = TextAnchor {
        offset: 345,
        ..Default::default()
    };
    reading.edit_personal(
        &mut b,
        book,
        PersonalEdit::Progress(Box::new(TextRecord {
            position: pos.clone(),
            ..Default::default()
        })),
    );
    reading.visit(&mut b, book, SystemTime::now());
    reading.record("再读.pdf".into(), None, Default::default());
    reading.edit_personal(&mut b, other, PersonalEdit::Progress(Box::default()));
    reading.visit(&mut b, other, SystemTime::now());
    second.save(reading);
    assert!(matches!(event(&second), StorageEvent::Saved));
    let final_state = load(&path).unwrap();
    assert!(final_state.recent().map(|(p, _)| p.as_path()).eq([
        other,
        Path::new("再读.pdf"),
        book,
        Path::new("旧.pdf")
    ]));
    let personal = final_state.personal();
    assert!(personal.favorites.contains(book) && !personal.favorites.contains(other));
    assert_eq!(personal.categories[book], "随笔");
    assert_eq!(personal.text[book].position, pos);
    assert_eq!(personal.text[book].style.size, 25.);
    assert_eq!(personal.text[book].notes["n"], note);
    assert!(personal.text[other].notes.is_empty());
    assert_eq!(
        final_state.view(Path::new("旧.pdf")).unwrap().anchor.page,
        8
    );
    assert_eq!(
        final_state.marks(Path::new("旧.pdf")).unwrap().notes[&8],
        "页边"
    );
}
