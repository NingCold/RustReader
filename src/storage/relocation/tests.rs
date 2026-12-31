use super::*;
use std::{fs, time::Duration};

fn receive(worker: &StorageWorker) -> StorageEvent {
    worker.events.recv_timeout(Duration::from_secs(10)).unwrap()
}

#[test]
fn a_verified_move_preserves_pdf_state_and_personal_order_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let state = root.join("state.json");
    let old = root.join("old.pdf");
    let new = root.join("new.pdf");
    let other = root.join("first.epub");
    // Storage compares original bytes. It does not open a PDF document.
    let document = b"sample content";
    fs::write(&old, document).unwrap();
    let worker = StorageWorker::start_at(egui::Context::default(), Ok(state.clone()));
    let StorageEvent::Loaded(Ok(mut library)) = receive(&worker) else {
        panic!()
    };
    let mut edit = Changes::default();
    let mut view = ViewPreferences::default();
    view.anchor.page = 4;
    view.anchor.y = 0.7;
    let mut marks = PersonalMarks::default();
    marks.bookmarks.insert(4);
    marks.notes.insert(4, "bookmark".into());
    edit.update_view(
        &mut library,
        &old,
        &ViewPreferences::default(),
        view.clone(),
    );
    edit.update_marks(&mut library, &old, marks.clone());
    let at = SystemTime::now();
    edit.visit(&mut library, &old, at);
    edit.set_status(&mut library, &old, ReadingStatus::Read);
    edit.edit_personal(
        &mut library,
        &old,
        PersonalEdit::Category("classified".into()),
    );
    edit.edit_personal(&mut library, &old, PersonalEdit::Favorite(true));
    edit.edit_personal(&mut library, &other, PersonalEdit::Favorite(true));
    assert!(edit.move_favorite(&mut library, &other, &old));
    let added = library.favorited_at(&old);
    worker.save(edit);
    assert!(matches!(receive(&worker), StorageEvent::Saved));
    drop(worker);
    fs::rename(&old, &new).unwrap();

    let worker = StorageWorker::start_at(egui::Context::default(), Ok(state.clone()));
    let StorageEvent::Loaded(Ok(mut current)) = receive(&worker) else {
        panic!()
    };
    // A pre-move flush may still have an unconsumed snapshot in the UI.
    let mut flush = Changes::default();
    flush.theme("dark");
    worker.save(flush);
    assert!(matches!(receive(&worker), StorageEvent::Saved));
    worker.relocate(old.clone(), new.clone());
    let StorageEvent::Relocated { from, to, result } = receive(&worker) else {
        panic!()
    };
    result.unwrap();
    current.apply_relocation(&from, &to);
    worker.refresh_recent(&mut current, &Changes::default());
    drop(worker);

    let saved = load(&state).unwrap();
    for library in [&current, &saved] {
        assert!(!library.has_record(&old));
        assert_eq!(library.recent().next().unwrap().0, &new);
        assert_eq!(library.status(&new), ReadingStatus::Read);
        assert_eq!(library.view_ref(&new), Some(&view));
        assert_eq!(library.marks(&new), Some(&marks));
        assert_eq!(library.last_read(&new), Some(at));
        assert_eq!(library.favorited_at(&new), added);
        assert_eq!(library.personal().categories[&new], "classified");
        assert_eq!(library.favorite_order(), [other.clone(), new.clone()]);
    }
    assert_eq!(fs::read(&new).unwrap(), document);
}

#[test]
fn legacy_text_uses_decoded_content_and_preserves_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.json");
    let old = dir.path().join("old.txt");
    let new = dir.path().join("new.txt");
    fs::write(&new, "clock\r\ntower").unwrap();
    let mut library = ReadingLibrary::default();
    // Two blocks, exactly as stored by the 1.1.0 flow anchor.
    let position = TextAnchor {
        offset: 3,
        revision: crc32fast::hash(b"\0clock\xff\0tower\xff"),
        ..Default::default()
    };
    let note = TextMark {
        start: position.clone(),
        end: Some(TextAnchor {
            offset: 4,
            ..position.clone()
        }),
        body: "kept".into(),
        ..Default::default()
    };
    let record = TextRecord {
        position,
        progress: 0.3,
        chapter: "text".into(),
        encoding: "UTF-8".into(),
        notes: BTreeMap::from([("note".into(), note.clone())]),
        bookmarks: BTreeMap::from([("mark".into(), note)]),
        ..Default::default()
    };
    library.personal.text.insert(old.clone(), record.clone());
    save(&state, &library).unwrap();
    fs::write(&new, "click\r\ntower").unwrap();
    assert!(relocate(&state, &old, &new).is_err());
    assert_eq!(load(&state).unwrap(), library);
    fs::write(&new, "clock\r\ntower").unwrap();
    relocate(&state, &old, &new).unwrap();
    let saved = load(&state).unwrap();
    assert_eq!(saved.personal.text.get(&new), Some(&record));
    assert_eq!(saved.personal.text.get(&old), None);
}

#[test]
fn mismatched_or_unverifiable_files_late_conflicts_and_failed_writes_keep_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let state = root.join("state.json");
    let old = root.join("missing").join("paper.pdf");
    let new = root.join("paper.pdf");
    let mut library = ReadingLibrary::default();
    library.remember(old.clone(), ViewPreferences::default());
    save(&state, &library).unwrap();
    fs::write(&new, b"123").unwrap();
    assert!(
        relocate(&state, &old, &new).is_err(),
        "old PDF has no proof"
    );
    let original = Identity::inspect(&new, None).unwrap();
    library.personal.identities.insert(old.clone(), original);
    save(&state, &library).unwrap();
    fs::write(&new, b"321").unwrap();
    assert!(
        relocate(&state, &old, &new).is_err(),
        "same name and size do not establish identity"
    );
    assert_eq!(load(&state).unwrap(), library);

    fs::write(&new, b"123").unwrap();
    let candidate = Identity::inspect(&new, None).unwrap();
    let expected = library.proof(&old, &new).unwrap();
    let mut other = library.clone();
    other.personal.categories.insert(new.clone(), "keep".into());
    save(&state, &other).unwrap();
    assert!(commit(&state, &old, &new, expected, candidate).is_err());
    assert_eq!(load(&state).unwrap(), other);

    save(&state, &library).unwrap();
    let blocked = root.join("blocked.json");
    save(&blocked, &library).unwrap();
    fs::create_dir(blocked.with_extension("lock")).unwrap();
    assert!(relocate(&blocked, &old, &new).is_err());
    assert_eq!(load(&blocked).unwrap(), library);
    assert_eq!(fs::read(&new).unwrap(), b"123");
}

#[test]
fn legacy_epub_keeps_the_resource_and_character_anchor_after_a_rename() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.epub");
    let new = dir.path().join("new.epub");
    let state = dir.path().join("state.json");
    crate::flow::write_epub(&old, "", "", "");
    let book = crate::flow::load(&old, "").unwrap();
    let mut crc = crc32fast::Hasher::new();
    for block in &book.blocks {
        TextAnchor::update_revision(&mut crc, block);
    }
    let resource = book
        .blocks
        .iter()
        .find(|b| !b.resource.is_empty() && b.text.chars().count() >= 2)
        .unwrap()
        .resource
        .to_string();
    let position = TextAnchor {
        resource,
        revision: crc.finalize(),
        offset: 1,
    };
    let mark = TextMark {
        start: position.clone(),
        body: "海岸".into(),
        ..Default::default()
    };
    let record = TextRecord {
        position,
        notes: BTreeMap::from([("n".into(), mark.clone())]),
        bookmarks: BTreeMap::from([("b".into(), mark)]),
        ..Default::default()
    };
    let mut library = ReadingLibrary::default();
    library.personal.text.insert(old.clone(), record.clone());
    save(&state, &library).unwrap();
    fs::rename(&old, &new).unwrap();
    relocate(&state, &old, &new).unwrap();
    let saved = load(&state).unwrap();
    assert_eq!(saved.personal.text[&new], record);
    assert!(!saved.personal.text.contains_key(&old));
}
