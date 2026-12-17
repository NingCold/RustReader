//! Exercise original content through the real single-owner queue. Inputs from scripts/m8-content-proof.py.
use rustreader::{
    editing::{
        EditAction, EditSnapshot, SaveTarget,
        original::{ImageData, OriginalEdit, OriginalId, OriginalKind, OriginalPage},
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
fn event(w: &PdfWorker, match_it: impl Fn(&WorkerEvent) -> bool) -> Result<WorkerEvent> {
    loop {
        let e = w.events.recv_timeout(WAIT)?;
        match &e {
            WorkerEvent::OpenFailed { message, .. } | WorkerEvent::Unavailable(message) => {
                return Err(message.clone().into());
            }
            _ if match_it(&e) => return Ok(e),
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
    event(w, |e| matches!(e,WorkerEvent::Opened{id:n,..} if *n==id))?;
    Ok(())
}
fn items(w: &PdfWorker, id: u64) -> Result<OriginalPage> {
    let p = w.requests().original_objects(id, 0).recv_timeout(WAIT)??;
    if let Some(err) = &p.restriction {
        return Err(err.clone().into());
    }
    Ok(p)
}
fn text(p: &OriginalPage, needle: &str) -> Result<OriginalId> {
    let o = p
        .objects
        .iter()
        .find(|o| matches!(&o.kind,OriginalKind::Text(s) if s==needle))
        .ok_or_else(|| format!("Missing {needle}: {p:?}"))?;
    if let Some(err) = &o.restriction {
        return Err(err.clone().into());
    }
    Ok(o.id)
}
fn image_id(p: &OriginalPage) -> Result<OriginalId> {
    let o = p
        .objects
        .iter()
        .find(|o| {
            matches!(
                o.kind,
                OriginalKind::Image {
                    width: 640,
                    height: 260
                }
            )
        })
        .ok_or("Missing image")?;
    if let Some(err) = &o.restriction {
        return Err(err.clone().into());
    }
    Ok(o.id)
}
fn edit(w: &PdfWorker, tab: u64, a: EditAction) -> Result<EditSnapshot> {
    w.requests().edit(tab, a);
    if let WorkerEvent::EditReady { result, .. } =
        event(w, |e| matches!(e,WorkerEvent::EditReady{id,..} if *id==tab))?
    {
        return Ok(result?);
    }
    unreachable!()
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let root = args.next().ok_or("Pass fixture directory")?;
    let out = args.next().ok_or("Pass a new PDF output path")?;
    if out.exists() {
        return Err("Output already exists".into());
    }
    let src = root.join("specimen.pdf");
    let original = fs::read(&src)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    open(&w, 1, &src)?;
    let p = items(&w, 1)?;
    let old = text(&p, "Batch LT-041")?;
    let first_image = image_id(&p)?;
    open(&w, 2, &src)?;
    assert!(
        edit(
            &w,
            2,
            EditAction::Original(OriginalEdit::Delete { id: old })
        )
        .unwrap_err()
        .to_string()
        .contains("重新选择")
    );
    let e = edit(
        &w,
        1,
        EditAction::Original(OriginalEdit::ReplaceText {
            id: old,
            text: "Batch LT-014".into(),
        }),
    )?;
    assert!(e.dirty && e.can_undo);
    assert!(
        edit(
            &w,
            1,
            EditAction::Original(OriginalEdit::Delete { id: first_image })
        )
        .unwrap_err()
        .to_string()
        .contains("重新选择")
    );
    let p = items(&w, 1)?;
    text(&p, "Batch LT-014")?;
    let im = image::open(root.join("teal.png"))?.into_rgba8();
    edit(
        &w,
        1,
        EditAction::Original(OriginalEdit::ReplaceImage {
            id: image_id(&p)?,
            image: ImageData {
                width: im.width(),
                height: im.height(),
                rgba: im.into_raw().into(),
            },
        }),
    )?;
    let edited = items(&w, 1)?;
    edit(
        &w,
        1,
        EditAction::Original(OriginalEdit::Delete {
            id: text(&edited, "Batch LT-014")?,
        }),
    )?;
    assert!(text(&items(&w, 1)?, "Batch LT-014").is_err());
    edit(&w, 1, EditAction::Undo)?;
    edit(
        &w,
        1,
        EditAction::Original(OriginalEdit::Delete {
            id: image_id(&items(&w, 1)?)?,
        }),
    )?;
    assert!(image_id(&items(&w, 1)?).is_err());
    edit(&w, 1, EditAction::Undo)?;
    edit(&w, 1, EditAction::Redo)?;
    edit(&w, 1, EditAction::Undo)?;
    w.requests().save(
        1,
        SaveTarget::As {
            path: out.clone(),
            expected: None,
        },
    );
    if let WorkerEvent::Saved { result, .. } =
        event(&w, |e| matches!(e, WorkerEvent::Saved { id: 1, .. }))?
    {
        assert_eq!(result?, out)
    }
    open(&w, 3, &out)?;
    text(&items(&w, 3)?, "Batch LT-014")?;
    assert_eq!(original, fs::read(src)?);
    println!(
        "PASS: original text and image replace/delete, stale selections, undo/redo, independent tabs, save and reopen."
    );
    Ok(())
}
