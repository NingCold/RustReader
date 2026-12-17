//! Use the actual PDF worker with inputs from scripts/m8-image-proof.py fixture.
use rustreader::{
    editing::{
        EditAction, SaveTarget,
        original::{ImageData, OriginalEdit, OriginalId, OriginalKind, OriginalPage},
    },
    model::RenderKey,
    pdf::worker::{OpenRequest, PdfWorker, WorkerEvent},
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const WAIT: Duration = Duration::from_secs(45);
fn next(w: &PdfWorker, predicate: impl Fn(&WorkerEvent) -> bool) -> Result<WorkerEvent> {
    loop {
        let e = w.events.recv_timeout(WAIT)?;
        match &e {
            WorkerEvent::Unavailable(s)
            | WorkerEvent::OpenFailed { message: s, .. }
            | WorkerEvent::RenderFailed { message: s, .. } => return Err(s.clone().into()),
            _ => {}
        }
        if predicate(&e) {
            return Ok(e);
        }
    }
}
fn open(w: &PdfWorker, id: u64, p: &Path) -> Result<()> {
    w.open(OpenRequest {
        id,
        path: p.into(),
        password: None,
    });
    next(w, |e| matches!(e,WorkerEvent::Opened{id:i,..}if *i==id))?;
    Ok(())
}
fn objects(w: &PdfWorker, page: usize) -> Result<OriginalPage> {
    let p = w
        .requests()
        .original_objects(1, page)
        .recv_timeout(WAIT)??;
    if let Some(e) = &p.restriction {
        return Err(e.clone().into());
    }
    Ok(p)
}
fn id(w: &PdfWorker, page: usize, which: usize) -> Result<OriginalId> {
    let obs = objects(w, page)?;
    let obj = obs
        .objects
        .iter()
        .filter(|o| matches!(o.kind, OriginalKind::Image { .. }))
        .nth(which)
        .ok_or("expected an original image")?;
    if let Some(s) = &obj.restriction {
        return Err(s.clone().into());
    }
    Ok(obj.id)
}
fn edit(w: &PdfWorker, action: EditAction) -> Result<()> {
    w.requests().edit(1, action);
    let WorkerEvent::EditReady {
        result, changed, ..
    } = next(w, |e| matches!(e, WorkerEvent::EditReady { id: 1, .. }))?
    else {
        unreachable!()
    };
    let _ = result?;
    assert!(changed);
    Ok(())
}
fn save(w: &PdfWorker, p: &Path) -> Result<()> {
    w.requests().save(
        1,
        SaveTarget::As {
            path: p.into(),
            expected: None,
        },
    );
    let WorkerEvent::Saved { result, .. } =
        next(w, |e| matches!(e, WorkerEvent::Saved { id: 1, .. }))?
    else {
        unreachable!()
    };
    assert_eq!(result?, p);
    Ok(())
}
fn pixels(w: &PdfWorker, id: u64, page: usize) -> Result<Vec<eframe::egui::Color32>> {
    w.render(id, &[RenderKey { page, width: 400 }]);
    let WorkerEvent::Rendered { image, .. } = next(
        w,
        |e| matches!(e,WorkerEvent::Rendered{id:i,key,..} if *i==id && key.page==page),
    )?
    else {
        unreachable!()
    };
    Ok(image.pixels.to_vec())
}
fn image(path: &Path, width: u32, height: u32) -> Result<ImageData> {
    Ok(ImageData {
        width,
        height,
        rgba: fs::read(path)?.into(),
    })
}
fn main() -> Result<()> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("supply fresh generated image fixture directory")?,
    );
    let original = fs::read(root.join("source.pdf"))?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    open(&w, 1, &root.join("source.pdf"))?;
    let before = pixels(&w, 1, 0)?;
    let other = pixels(&w, 1, 1)?;
    assert_eq!(before, other);
    let listing = objects(&w, 0)?;
    assert_eq!(listing.objects.len(), 2);
    assert!(
        !listing.notices.is_empty(),
        "nested Form boundary must be visible"
    );
    let b = listing.objects[0].bounds.ok_or("missing placement")?;
    for (v, want) in b.into_iter().zip([0.06, 0.2, 0.30, 64. / 140.]) {
        assert!((v - want).abs() < 0.002, "bad normalized geometry: {b:?}");
    }
    let first = id(&w, 0, 0)?;
    edit(
        &w,
        EditAction::Original(OriginalEdit::ReplaceImage {
            id: first,
            image: image(&root.join("alpha.rgba"), 4, 3)?,
        }),
    )?;
    let changed = pixels(&w, 1, 0)?;
    assert_ne!(changed, before);
    assert_eq!(pixels(&w, 1, 1)?, other);
    save(&w, &root.join("replaced.pdf"))?;
    edit(&w, EditAction::Undo)?;
    assert_eq!(pixels(&w, 1, 0)?, before);
    edit(&w, EditAction::Redo)?;
    assert_eq!(pixels(&w, 1, 0)?, changed);
    let second = id(&w, 0, 1)?;
    edit(
        &w,
        EditAction::Original(OriginalEdit::Delete { id: second }),
    )?;
    assert_eq!(objects(&w, 0)?.objects.len(), 1);
    save(&w, &root.join("one-deleted.pdf"))?;
    let unique = id(&w, 2, 0)?;
    edit(
        &w,
        EditAction::Original(OriginalEdit::ReplaceImage {
            id: unique,
            image: image(&root.join("turn-right.rgba"), 12, 24)?,
        }),
    )?;
    save(&w, &root.join("upright.pdf"))?;
    let unique = id(&w, 2, 0)?;
    edit(
        &w,
        EditAction::Original(OriginalEdit::Delete { id: unique }),
    )?;
    assert!(objects(&w, 2)?.objects.is_empty());
    save(&w, &root.join("unique-gone.pdf"))?;
    let guarded = objects(&w, 3)?;
    assert_eq!(guarded.objects.len(), 2);
    for x in guarded.objects {
        assert!(x.restriction.is_some());
        assert!(edit(&w, EditAction::Original(OriginalEdit::Delete { id: x.id })).is_err());
    }
    open(&w, 2, &root.join("unique-gone.pdf"))?;
    assert_eq!(pixels(&w, 2, 1)?, other);
    assert_eq!(fs::read(root.join("source.pdf"))?, original);
    println!(
        "PASS: scoped original-image edits, shared source, masked replacement, delete, undo/redo and reopened PDFium image."
    );
    Ok(())
}
