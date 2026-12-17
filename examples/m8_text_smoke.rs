//! Third-party ReportLab and XeTeX text through the actual single-document worker.
use rustreader::{
    editing::{
        EditAction, EditSnapshot, SaveTarget,
        original::{OriginalEdit, OriginalId, OriginalKind, OriginalPage},
    },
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
fn state(w: &PdfWorker) -> Result<EditSnapshot> {
    loop {
        match w.events.recv_timeout(WAIT)? {
            WorkerEvent::EditReady { result, .. } => return Ok(result?),
            WorkerEvent::Unavailable(e) => return Err(e.into()),
            _ => {}
        }
    }
}
fn open(w: &PdfWorker, id: u64, path: &Path) -> Result<()> {
    w.open(OpenRequest {
        id,
        path: path.into(),
        password: None,
    });
    loop {
        match w.events.recv_timeout(WAIT)? {
            WorkerEvent::Opened { .. } => break,
            WorkerEvent::OpenFailed { message, .. } | WorkerEvent::Unavailable(message) => {
                return Err(message.into());
            }
            _ => {}
        }
    }
    w.requests().prepare_edit(id);
    state(w)?;
    Ok(())
}
fn inspect(w: &PdfWorker, id: u64, page: usize) -> Result<OriginalPage> {
    let p = w
        .requests()
        .original_objects(id, page)
        .recv_timeout(WAIT)??;
    if let Some(e) = p.restriction {
        return Err(e.into());
    }
    Ok(p)
}
fn find(w: &PdfWorker, id: u64, text: &str) -> Result<OriginalId> {
    let p = inspect(w, id, 0)?;
    let f = p
        .objects
        .iter()
        .find(|o| matches!(&o.kind,OriginalKind::Text(s) if s==text))
        .ok_or_else(|| format!("找不到 {text}：{:?}", p.objects))?;
    if let Some(e) = &f.restriction {
        return Err(format!("{text}: {e}").into());
    }
    assert!(f.bounds.is_some());
    Ok(f.id)
}
fn edit(w: &PdfWorker, id: u64, a: EditAction) -> Result<EditSnapshot> {
    w.requests().edit(id, a);
    state(w)
}
fn change(w: &PdfWorker, id: u64, old: &str, to: Option<&str>) -> Result<EditSnapshot> {
    let token = find(w, id, old)?;
    edit(
        w,
        id,
        EditAction::Original(if let Some(t) = to {
            OriginalEdit::ReplaceText {
                id: token,
                text: t.into(),
            }
        } else {
            OriginalEdit::Delete { id: token }
        }),
    )
}
fn verify_copy(w: &PdfWorker, id: u64) -> Result<()> {
    let ticket = w.requests().copy_text(id, None);
    loop {
        if let WorkerEvent::Copied {
            ticket: t, result, ..
        } = w.events.recv_timeout(WAIT)?
            && t == ticket
        {
            let text = result?;
            for s in [
                "Receipt 2026",
                "交付定稿：上海",
                "FIXED NEIGHBOUR",
                "UNMOVED TEXT",
            ] {
                assert!(text.contains(s), "{s}: {text:?}")
            }
            assert!(!text.contains("PRIVATE-123") && !text.contains("交付草稿：北京"));
            return Ok(());
        }
    }
}
fn save(w: &PdfWorker, id: u64, p: PathBuf) -> Result<()> {
    w.requests().save(
        id,
        SaveTarget::As {
            path: p.clone(),
            expected: None,
        },
    );
    loop {
        if let WorkerEvent::Saved { result, .. } = w.events.recv_timeout(WAIT)? {
            assert_eq!(result?, p);
            return Ok(());
        }
    }
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let input = args.next().ok_or("fixture dir")?;
    let out = args.next().ok_or("new output dir")?;
    fs::create_dir(&out)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    open(&w, 1, &input.join("original.pdf"))?;
    let p = inspect(&w, 1, 0)?;
    for text in ["MARKED", "INVISIBLE", "CLIP"] {
        let r = p
            .objects
            .iter()
            .find(|r| matches!(&r.kind,OriginalKind::Text(s) if s==text))
            .unwrap();
        assert!(r.restriction.is_some());
        assert!(
            edit(
                &w,
                1,
                EditAction::Original(OriginalEdit::Delete { id: r.id })
            )
            .is_err()
        );
    }
    for (old, new) in [
        ("Delivery 2025", "Receipt 2026"),
        ("交付草稿：北京", "交付定稿：上海"),
        ("OLD LONG", "NEW"),
        ("Kerned", "Kern"),
    ] {
        change(&w, 1, old, Some(new))?;
    }
    let prev = find(&w, 1, "PRIVATE-123")?;
    change(&w, 1, "PRIVATE-123", None)?;
    assert!(
        edit(
            &w,
            1,
            EditAction::Original(OriginalEdit::Delete { id: prev })
        )
        .is_err()
    );
    edit(&w, 1, EditAction::Undo)?;
    find(&w, 1, "PRIVATE-123")?;
    edit(&w, 1, EditAction::Redo)?;
    assert!(
        change(
            &w,
            1,
            "Receipt 2026",
            Some("Too long for the original frame by a large margin")
        )
        .is_err()
    );
    assert!(change(&w, 1, "交付定稿：上海", Some("龘")).is_err());
    verify_copy(&w, 1)?;
    save(&w, 1, out.join("revised.pdf"))?;
    open(&w, 2, &out.join("revised.pdf"))?;
    find(&w, 2, "交付定稿：上海")?;
    verify_copy(&w, 2)?;
    open(&w, 3, &input.join("typeset.pdf"))?;
    change(&w, 3, "交付草稿北京", Some("交付定稿上海"))?;
    save(&w, 3, out.join("typeset-revised.pdf"))?;
    open(&w, 4, &input.join("shared.pdf"))?;
    change(&w, 4, "PRIVATE-123", None)?;
    save(&w, 4, out.join("shared-revised.pdf"))?;
    println!(
        "PASS: original ReportLab/TrueType, core Latin, XeTeX CID Unicode; width and glyph refusals, marked/invisible/clipping refusals, layout, undo, redo, save, reopen, shared-stream isolation."
    );
    Ok(())
}
