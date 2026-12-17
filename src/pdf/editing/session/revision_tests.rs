use super::*;
use crate::pdf::recovery::{Notice, Owner, Request};
use std::{cell::Cell, sync::mpsc};

fn page_width(doc: &PdfDocument<'_>) -> Result<f32> {
    Ok(doc.pages().get(0)?.width().value)
}

fn checkpoint(root: &Path) -> Result<Option<Vec<u8>>> {
    let checkpoints = fs::read_dir(root)?
        .map(|entry| Ok(entry?.path().join("checkpoint")))
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut live = checkpoints.iter().filter(|p| p.is_file());
    let Some(path) = live.next() else {
        return Ok(None);
    };
    assert!(live.next().is_none());
    let file = fs::read(path)?;
    assert_eq!(&file[..8], b"RRDRAFT1");
    let header_len = u32::from_le_bytes(file[8..12].try_into()?) as usize;
    Ok(Some(file[12 + header_len..].to_vec()))
}

fn two_page_source(path: &Path) -> Result<()> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let children = [200, 400]
        .into_iter()
        .map(|width| {
            let id = doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages, "Rotate" => 0, "Resources" => dictionary! {},
                "MediaBox" => vec![0.into(), 0.into(), width.into(), 300.into()],
            });
            Object::Reference(id)
        })
        .collect::<Vec<_>>();
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages", "Count"=>2, "Kids"=>children}.into(),
    );
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>pages});
    doc.trailer.set("Root", catalog);
    doc.save(path)?;
    Ok(())
}

#[test]
#[ignore = "requires the project's pinned PDFium DLL in an isolated test process"]
fn one_encoding_per_edit_undo_redo_including_checkpoint_and_save() -> Result<()> {
    let pdfium = Pdfium::new(Pdfium::bind_to_library(crate::pdf::runtime_path()?)?);
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.pdf");
    two_page_source(&source)?;
    let input = fs::read(&source)?;
    let original = pdfium.load_pdf_from_byte_slice(&input, None)?;
    let mut session = EditSession::load(&source)?;
    let count = || REVISION_ENCODINGS.with(Cell::get);
    let initial_count = count();
    // The old standalone save API also works before the first edit or checkpoint.
    let first_copy = temp.path().join("first-copy.pdf");
    session.save(
        &pdfium,
        SaveTarget::As {
            path: first_copy.clone(),
            expected: None,
        },
    )?;
    assert_eq!(count() - initial_count, 1);
    assert_eq!(session.saved_bytes(), fs::read(&first_copy)?);
    let count_before_edit = count();
    let root = temp.path().join("drafts");
    let (tx, rx) = mpsc::channel();
    let mut recovery = Owner::default();
    recovery.run(Request::Start(root.clone(), tx), &pdfium);
    assert!(matches!(rx.recv()?, Notice::List(Ok(all)) if all.is_empty()));

    let (edited, _) = session.apply(&pdfium, &original, EditAction::Arrange(vec![1, 0]))?;
    assert_eq!(page_width(&edited)?, 400.0);
    let encoded = session.revision_bytes()?;
    assert_eq!(encoded.as_ptr(), session.revision_bytes()?.as_ptr());
    assert_eq!(session.bytes()?, encoded.as_ref());
    recovery.edited(1, &first_copy, &session, edited.pages().len() as usize);
    assert_eq!(checkpoint(&root)?.as_deref(), Some(encoded.as_ref()));
    assert_eq!(count() - count_before_edit, 1);

    // A no-op on an already validated revision reuses the same current bytes.
    let revision = session.revision;
    let (same, _) = session.apply(
        &pdfium,
        &edited,
        EditAction::Rotate {
            pages: vec![0],
            turns: 0,
        },
    )?;
    assert_eq!(session.revision, revision);
    assert_eq!(page_width(&same)?, 400.0);
    assert!(
        session
            .apply(&pdfium, &same, EditAction::Arrange(vec![99]))
            .is_err()
    );
    assert_eq!(session.revision_bytes()?.as_ptr(), encoded.as_ptr());

    // Even when length and timestamp match, the saved copy's contents must match.
    let old_time = fs::metadata(&first_copy)?.modified()?;
    let mut externally_changed = fs::read(&first_copy)?;
    externally_changed[0] = b'!';
    fs::write(&first_copy, &externally_changed)?;
    fs::File::options()
        .write(true)
        .open(&first_copy)?
        .set_modified(old_time)?;
    assert_eq!(FileStamp::read(&first_copy)?, session.stamp);
    assert!(session.save(&pdfium, SaveTarget::Current).is_err());
    assert_eq!(fs::read(&first_copy)?, externally_changed);
    assert!(session.has_unsaved_changes());
    assert_eq!(checkpoint(&root)?.as_deref(), Some(encoded.as_ref()));
    assert_eq!(count() - count_before_edit, 1);

    let (undone, _) = session.apply(&pdfium, &edited, EditAction::Undo)?;
    assert_eq!(page_width(&undone)?, 200.0);
    assert_eq!(page_width(&edited)?, 400.0);
    assert!(!session.has_unsaved_changes());
    assert_ne!(session.revision_bytes()?.as_ref(), encoded.as_ref());
    recovery.edited(1, &first_copy, &session, undone.pages().len() as usize);
    assert!(checkpoint(&root)?.is_none());
    assert_eq!(count() - count_before_edit, 2);

    let (redone, _) = session.apply(&pdfium, &undone, EditAction::Redo)?;
    assert_eq!(page_width(&redone)?, 400.0);
    let restored = session.revision_bytes()?;
    recovery.edited(1, &first_copy, &session, redone.pages().len() as usize);
    assert_eq!(checkpoint(&root)?.as_deref(), Some(restored.as_ref()));
    for name in ["note.TXT", "book.epub"] {
        let path = temp.path().join(name);
        fs::write(&path, b"original")?;
        let target = SaveTarget::As {
            expected: FileStamp::read(&path)?,
            path: path.clone(),
        };
        assert!(session.save(&pdfium, target).is_err());
        assert_eq!(fs::read(path)?, b"original");
        assert!(session.has_unsaved_changes());
    }
    let retry = temp.path().join("retry.pdf");
    let target = || SaveTarget::As {
        path: retry.clone(),
        expected: None,
    };
    // A destination that appears after the save dialog fails at publication.
    fs::write(&retry, b"another file")?;
    assert!(session.save(&pdfium, target()).is_err());
    assert_eq!(fs::read(&retry)?, b"another file");
    assert!(session.has_unsaved_changes());
    assert_eq!(session.revision_bytes()?.as_ptr(), restored.as_ptr());
    let final_path = temp.path().join("saved.pdf");
    session.save(
        &pdfium,
        SaveTarget::As {
            path: final_path.clone(),
            expected: None,
        },
    )?;
    assert_eq!(fs::read(&final_path)?, restored.as_ref());
    assert_eq!(restored.as_ptr(), session.saved_bytes().as_ptr());
    assert_eq!(
        page_width(&pdfium.load_pdf_from_file(&final_path, None)?)?,
        400.0
    );
    recovery.saved(1);
    assert!(checkpoint(&root)?.is_none());
    assert!(!session.has_unsaved_changes());
    assert!(rx.try_recv().is_err());
    assert_eq!(count() - count_before_edit, 3);
    Ok(())
}
