//! Edit/save requests through the actual single-owner mailbox, with a second tab.
use rustreader::{
    editing::{AnnotationKind, EditAction, SaveTarget},
    model::RenderKey,
    pdf::worker::{OpenRequest, PdfWorker, WorkerEvent},
};
use std::{error::Error, path::PathBuf, time::Duration};
fn next(
    w: &PdfWorker,
    accept: impl Fn(&WorkerEvent) -> bool,
) -> Result<WorkerEvent, Box<dyn Error>> {
    loop {
        let e = w.events.recv_timeout(Duration::from_secs(30))?;
        if let WorkerEvent::Unavailable(s) = &e {
            return Err(s.clone().into());
        }
        if accept(&e) {
            return Ok(e);
        }
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".cache/m1-fixed/input"));
    let out = std::env::args_os()
        .nth(2)
        .map(PathBuf::from)
        .ok_or("Specify a new output file")?;
    if out.exists() {
        return Err("Refusing to overwrite test output".into());
    }
    let worker = PdfWorker::start(eframe::egui::Context::default());
    let r = worker.requests();
    for (id, name) in [(1, "中文兼容样本.pdf"), (2, "structures.pdf")] {
        r.open(OpenRequest {
            id,
            path: root.join(name),
            password: None,
        });
        next(
            &worker,
            |e| matches!(e,WorkerEvent::Opened{id:n,..}if *n==id),
        )?;
    }
    r.prepare_edit(1);
    if let WorkerEvent::EditReady { result, .. } = next(&worker, |e| {
        matches!(e, WorkerEvent::EditReady { id: 1, .. })
    })? {
        assert_eq!(result?.annotations.len(), 2);
    }
    r.edit(
        1,
        EditAction::Add {
            page: 0,
            kind: AnnotationKind::Note,
            boxes: vec![[0.7, 0.3, 0.735, 0.33]],
            color: [240, 200, 50],
            comment: "工作线程批注隔离验证".into(),
        },
    );
    if let WorkerEvent::EditReady {
        result, changed, ..
    } = next(&worker, |e| {
        matches!(e, WorkerEvent::EditReady { id: 1, .. })
    })? {
        let s = result?;
        assert!(changed && s.dirty && s.can_undo);
        assert_eq!(s.annotations.len(), 3);
    }
    r.render(
        2,
        &[RenderKey {
            page: 0,
            width: 600,
        }],
    );
    next(&worker, |e| {
        matches!(e, WorkerEvent::Rendered { id: 2, .. })
    })?;
    r.save(
        1,
        SaveTarget::As {
            path: out.clone(),
            expected: None,
        },
    );
    if let WorkerEvent::Saved { result, .. } =
        next(&worker, |e| matches!(e, WorkerEvent::Saved { id: 1, .. }))?
    {
        assert_eq!(result?, out);
    }
    r.edit(1, EditAction::Undo);
    if let WorkerEvent::EditReady { result, .. } = next(&worker, |e| {
        matches!(e, WorkerEvent::EditReady { id: 1, .. })
    })? {
        let s = result?;
        assert!(s.dirty && s.can_redo);
        assert_eq!(s.annotations.len(), 2);
    }
    r.edit(1, EditAction::Redo);
    if let WorkerEvent::EditReady { result, .. } = next(&worker, |e| {
        matches!(e, WorkerEvent::EditReady { id: 1, .. })
    })? {
        assert!(!result?.dirty);
    }
    // A source currently open in another tab cannot be overwritten by save-as.
    let other = root.join("structures.pdf");
    r.save(
        1,
        SaveTarget::As {
            path: other.clone(),
            expected: rustreader::editing::FileStamp::read(&other)?,
        },
    );
    if let WorkerEvent::Saved { result, .. } =
        next(&worker, |e| matches!(e, WorkerEvent::Saved { id: 1, .. }))?
    {
        assert!(result.unwrap_err().contains("另一个标签"));
    }
    r.close(1);
    r.render(
        2,
        &[RenderKey {
            page: 1,
            width: 600,
        }],
    );
    next(
        &worker,
        |e| matches!(e,WorkerEvent::Rendered{id:2,key,..}if key.page==1),
    )?;
    println!(
        "M3/M4 owner: edit/save/history, cross-tab isolation and conflicting open target passed."
    );
    Ok(())
}
