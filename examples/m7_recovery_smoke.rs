//! Kill an actual second process after acknowledged edits, then reopen its
//! snapshots from a fresh PDF owner. Retains one orphan for desktop acceptance.
use rustreader::{
    editing::{
        AnnotationKind, EditAction, EditSnapshot, SaveTarget,
        forms::{FieldEdit, Value},
        overlay::{OverlayContent, Placement},
    },
    model::RenderKey,
    pdf::{
        recovery::{Draft, Notice},
        worker::{OpenRequest, PdfWorker, WorkerEvent},
    },
};
use std::{
    error::Error,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const WAIT: Duration = Duration::from_secs(45);
const INPUT: &str = "缺失原件.pdf";
const CHANGED: &str = "外部修改.pdf";
const GUI: &str = "桌面恢复验收.pdf";
const FINAL_NOTE: &str = "本地草稿便签";
const BASE_NOTE: &str = "分支前的草稿便签";
const UNDONE_NOTE: &str = "已撤销的评论版本";

fn event(w: &PdfWorker, accept: impl Fn(&WorkerEvent) -> bool) -> Result<WorkerEvent> {
    loop {
        let e = w.events.recv_timeout(WAIT)?;
        match &e {
            WorkerEvent::Unavailable(m)
            | WorkerEvent::OpenFailed { message: m, .. }
            | WorkerEvent::RenderFailed { message: m, .. } => return Err(m.clone().into()),
            _ => {}
        }
        if accept(&e) {
            return Ok(e);
        }
    }
}
fn open(w: &PdfWorker, id: u64, path: &Path) -> Result<()> {
    w.open(OpenRequest {
        id,
        path: path.into(),
        password: None,
    });
    event(w, |e| matches!(e,WorkerEvent::Opened{id:i,..} if *i==id))?;
    Ok(())
}
fn edit(w: &PdfWorker, id: u64, a: Option<EditAction>) -> Result<EditSnapshot> {
    if let Some(a) = a {
        w.requests().edit(id, a);
    } else {
        w.requests().prepare_edit(id);
    }
    let WorkerEvent::EditReady { result, .. } =
        event(w, |e| matches!(e,WorkerEvent::EditReady{id:i,..} if *i==id))?
    else {
        unreachable!()
    };
    Ok(result?)
}
fn note(comment: &str) -> EditAction {
    EditAction::Add {
        page: 0,
        kind: AnnotationKind::Note,
        boxes: vec![[0.4, 0.53, 0.45, 0.58]],
        color: [245, 180, 30],
        comment: comment.into(),
    }
}
fn field(w: &PdfWorker, id: u64) -> Result<()> {
    let s = edit(w, id, None)?;
    let f = s
        .forms
        .fields
        .iter()
        .find(|f| matches!(f.value,Value::Text(ref v) if v=="Initial recipient"))
        .ok_or("missing fixture's recipient field")?;
    edit(
        w,
        id,
        Some(EditAction::Fill(FieldEdit {
            field: f.id,
            value: Value::Text("恢复核对".into()),
        })),
    )?;
    Ok(())
}
fn ink() -> EditAction {
    EditAction::PlaceOverlay(Placement {
        page: 0,
        bounds: [0.10, 0.60, 0.45, 0.72],
        content: OverlayContent::Ink {
            aspect: 3.,
            strokes: vec![vec![[0.1, 0.7], [0.25, 0.2], [0.55, 0.75], [0.9, 0.3]]],
        },
    })
}
fn pixels(w: &PdfWorker, id: u64) -> Result<(usize, usize, Vec<u8>)> {
    w.render(
        id,
        &[RenderKey {
            page: 0,
            width: 600,
        }],
    );
    let WorkerEvent::Rendered {
        width,
        height,
        image,
        ..
    } = event(w, |e| matches!(e,WorkerEvent::Rendered{id:i,..} if *i==id))?
    else {
        unreachable!()
    };
    Ok((
        width,
        height,
        image.pixels.iter().flat_map(|p| p.to_array()).collect(),
    ))
}
fn png(path: &Path, width: usize, height: usize, pixels: &[u8]) -> Result<()> {
    let mut encoder = png::Encoder::new(fs::File::create(path)?, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(pixels)?;
    Ok(())
}
fn scan(rx: &mpsc::Receiver<Notice>) -> Result<Vec<Draft>> {
    match rx.recv_timeout(WAIT)? {
        Notice::List(r) => Ok(r?),
        Notice::Warning(w) => Err(w.into()),
        _ => Err("unexpected draft response".into()),
    }
}
fn restore(w: &PdfWorker, rx: &mpsc::Receiver<Notice>, d: &Draft, path: &Path) -> Result<PathBuf> {
    w.requests().recover_draft(d.key.clone(), path.into());
    match rx.recv_timeout(WAIT)? {
        Notice::Restored(r) => {
            let (saved, warning) = r?;
            if let Some(e) = warning {
                return Err(e.into());
            }
            Ok(saved)
        }
        _ => Err("expected restoration result".into()),
    }
}
fn writer(root: &Path) -> Result<()> {
    let w = PdfWorker::start(eframe::egui::Context::default());
    let rx = w.requests().enable_drafts(root.join("state/drafts-v1"));
    assert!(scan(&rx)?.is_empty());
    for (id, name) in [
        (1, INPUT),
        (2, "主动保存.pdf"),
        (3, "主动放弃.pdf"),
        (4, CHANGED),
        (5, GUI),
    ] {
        open(&w, id, &root.join(name))?;
        field(&w, id)?;
        edit(
            &w,
            id,
            Some(note(if name == CHANGED {
                BASE_NOTE
            } else {
                FINAL_NOTE
            })),
        )?;
        if id == 1 {
            let (_, _, before) = pixels(&w, id)?;
            edit(&w, id, Some(ink()))?;
            let (width, height, after) = pixels(&w, id)?;
            assert!(
                before
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(after.as_chunks::<4>().0)
                    .filter(|(a, b)| a != b)
                    .count()
                    > 50,
                "handwritten ink must appear on the rendered page"
            );
            png(&root.join("before-crash.png"), width, height, &after)?;
        } else if id == 2 {
            w.requests().save(
                id,
                SaveTarget::As {
                    path: root.join("正常保存副本.pdf"),
                    expected: None,
                },
            );
            let WorkerEvent::Saved { result, .. } =
                event(&w, |e| matches!(e, WorkerEvent::Saved { id: 2, .. }))?
            else {
                unreachable!()
            };
            result?;
            edit(&w, id, Some(ink()))?;
            assert!(!edit(&w, id, Some(EditAction::Undo))?.dirty);
        } else if id == 3 {
            w.requests().discard_draft(id).recv_timeout(WAIT)??;
            w.requests().close(id);
        } else {
            let current = edit(&w, id, Some(ink()))?;
            if name == CHANGED {
                let base = current
                    .annotations
                    .iter()
                    .find(|a| a.comment == BASE_NOTE)
                    .ok_or("missing branch-point note")?;
                let rename = |text: &str| EditAction::Update {
                    page: base.page,
                    index: base.index,
                    color: None,
                    comment: Some(text.into()),
                };
                edit(&w, id, Some(rename(UNDONE_NOTE)))?;
                let undone = edit(&w, id, Some(EditAction::Undo))?;
                assert!(
                    undone.can_redo && undone.annotations.iter().any(|a| a.comment == BASE_NOTE)
                );
                let fork = edit(&w, id, Some(rename(FINAL_NOTE)))?;
                assert!(!fork.can_redo && fork.annotations.iter().any(|a| a.comment == FINAL_NOTE));
            }
        }
    }
    println!("DRAFTS_DURABLE");
    std::io::stdout().flush()?;
    // Parent terminates this process without unwinding, save, close or Drop.
    std::thread::park();
    Ok(())
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let arg = args
        .next()
        .ok_or("usage: m7_recovery_smoke NEW_PROOF_DIRECTORY interactive.pdf")?;
    if arg == "--writer" {
        return writer(Path::new(&args.next().ok_or("missing proof directory")?));
    }
    if arg == "--recover" {
        return recovery(Path::new(&args.next().ok_or("missing proof directory")?));
    }
    let root = std::path::absolute(arg)?;
    let template = PathBuf::from(args.next().ok_or("missing form fixture")?);
    fs::create_dir(&root)?;
    for name in [INPUT, "主动保存.pdf", "主动放弃.pdf", CHANGED, GUI] {
        fs::copy(&template, root.join(name))?;
    }
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--writer")
        .arg(&root)
        .stdout(Stdio::piped())
        .spawn()?;
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line)?;
    if line.trim() != "DRAFTS_DURABLE" {
        return Err(format!(
            "writer exited before committing checkpoints: {}",
            child.wait()?
        )
        .into());
    }
    let active = PdfWorker::start(eframe::egui::Context::default());
    let rx = active
        .requests()
        .enable_drafts(root.join("state/drafts-v1"));
    let active_scan = scan(&rx);
    child.kill()?;
    child.wait()?;
    assert!(
        active_scan?.is_empty(),
        "a second process must not offer live drafts"
    );
    // Fresh process and PDF owner for actual restoration (PDFium is bound once per process).
    let status = Command::new(std::env::current_exe()?)
        .arg("--recover")
        .arg(&root)
        .status()?;
    if !status.success() {
        return Err("recovery process failed".into());
    }
    println!(
        "PASS: real abrupt termination, fresh-process recovery; remaining desktop state: {}",
        root.join("state").display()
    );
    Ok(())
}

fn recovery(root: &Path) -> Result<()> {
    let w = PdfWorker::start(eframe::egui::Context::default());
    let rx = w.requests().enable_drafts(root.join("state/drafts-v1"));
    let drafts = scan(&rx)?;
    assert_eq!(
        drafts.len(),
        3,
        "only unsaved, not explicitly discarded tabs survive"
    );
    let lookup = |name: &str| {
        drafts
            .iter()
            .find(|d| {
                d.source.as_deref().and_then(Path::file_name) == Some(std::ffi::OsStr::new(name))
            })
            .unwrap()
    };
    fs::rename(root.join(INPUT), root.join("原件归档.pdf"))?;
    let changed = root.join(CHANGED);
    let mut updated = fs::read(&changed)?;
    updated.extend_from_slice(b"\n% external revision\n");
    fs::write(&changed, &updated)?;
    let d = lookup(INPUT);
    assert!(restore(&w, &rx, d, &root.join(INPUT)).is_err());
    assert!(!root.join(INPUT).exists());
    assert!(restore(&w, &rx, d, &changed).is_err());
    for (id, name, file) in [
        (1, INPUT, "恢复-原件缺失.pdf"),
        (2, CHANGED, "恢复-外部修改.pdf"),
    ] {
        let out = root.join(file);
        assert_eq!(restore(&w, &rx, lookup(name), &out)?, out);
        open(&w, id, &out)?;
        let s = edit(&w, id, None)?;
        assert!(
            !s.dirty
                && s.forms
                    .fields
                    .iter()
                    .any(|f| f.value == Value::Text("恢复核对".into()))
        );
        assert!(s.annotations.iter().any(|a| a.comment == FINAL_NOTE));
        assert!(
            !s.annotations
                .iter()
                .any(|a| a.comment == BASE_NOTE || a.comment == UNDONE_NOTE)
        );
        let (width, height, data) = pixels(&w, id)?;
        let proof = root.join(format!("reopened-{id}.png"));
        png(&proof, width, height, &data)?;
        assert_eq!(fs::read(&proof)?, fs::read(root.join("before-crash.png"))?);
    }
    assert_eq!(fs::read(&changed)?, updated);
    w.requests().scan_drafts();
    let rest = scan(&rx)?;
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].source, Some(root.join(GUI)));
    println!(
        "PDFium bitmap, AcroForm field, note, and signature match after reopening. No source overwritten."
    );
    Ok(())
}
