//! Export actual PDF revisions and verify the Word transaction (scripts/m8d-word-proof.py).
use rustreader::{
    editing::{
        EditAction,
        original::{OriginalEdit, OriginalKind},
    },
    pdf::{
        output::{
            CANCELLED, NO_WORD_TEXT, OutputEvent, OutputHandle, OutputKind, OutputRequest,
            OutputResult,
        },
        worker::{OpenRequest, PdfWorker, WorkerEvent},
    },
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const WAIT: Duration = Duration::from_secs(75);

fn open(w: &PdfWorker, id: u64, path: &Path, password: Option<&str>) -> Result<bool> {
    w.open(OpenRequest {
        id,
        path: path.into(),
        password: password.map(String::from),
    });
    loop {
        match w.events.recv_timeout(WAIT)? {
            WorkerEvent::Opened {
                id: n,
                copy_allowed,
                ..
            } if n == id => return Ok(copy_allowed),
            WorkerEvent::OpenFailed { message, .. } | WorkerEvent::Unavailable(message) => {
                return Err(message.into());
            }
            _ => {}
        }
    }
}
fn start(w: &PdfWorker, id: u64, pages: &[usize], path: &Path) -> OutputHandle {
    w.requests().output(
        id,
        OutputRequest {
            pages: pages.to_vec(),
            kind: OutputKind::Word { path: path.into() },
        },
    )
}
fn finish(h: &OutputHandle) -> std::result::Result<(usize, usize), String> {
    loop {
        match h.events.recv_timeout(WAIT).map_err(|e| e.to_string())? {
            OutputEvent::Finished(out) => match out? {
                OutputResult::Files {
                    pages,
                    without_text,
                    ..
                } => return Ok((pages, without_text)),
                _ => return Err("wrong output type".into()),
            },
            OutputEvent::Progress { done, total } => assert!(done > 0 && done <= total),
        }
    }
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let input = args.next().ok_or("expected input fixture directory")?;
    // Run only one layout proof through the actual document owner.
    if input == Path::new("--export") {
        let pdf = args.next().ok_or("expected input PDF")?;
        let dest = args.next().ok_or("expected new output DOCX")?;
        let range = args.next().ok_or("expected physical pages, e.g. 1,2")?;
        let w = PdfWorker::start(eframe::egui::Context::default());
        open(&w, 1, &pdf, None)?;
        let pages = range
            .to_str()
            .ok_or("invalid page range")?
            .split(',')
            .map(|s| {
                s.parse::<usize>()?
                    .checked_sub(1)
                    .ok_or_else(|| "page numbers start at one".into())
            })
            .collect::<Result<Vec<_>>>()?;
        finish(&start(&w, 1, &pages, &dest))?;
        return Ok(());
    }
    let out = args.next().ok_or("expected new output directory")?;
    fs::create_dir(&out)?;
    let src = input.join("field-notes.pdf");
    let initial = fs::read(&src)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    assert!(open(&w, 1, &src, None)?);
    let export = |id, pages: &[usize], name: &str| finish(&start(&w, id, pages, &out.join(name)));
    assert_eq!(export(1, &[0, 1], "whole.docx")?, (2, 0));
    assert_eq!(export(1, &[1], "second.docx")?, (1, 0));
    let target = out.join("existing.docx");
    fs::write(&target, b"previous contents")?;
    assert!(export(1, &[0], "existing.docx").is_err() && fs::read(target)? == b"previous contents");
    assert!(export(1, &[0], "wrong.pdf").is_err() && !out.join("wrong.pdf").exists());
    open(&w, 2, &input.join("with-scan.pdf"), None)?;
    let msg = export(2, &[0, 1, 2], "scanned.docx").unwrap_err();
    assert!(
        msg.contains("第 3 页") && msg.ends_with(NO_WORD_TEXT),
        "{msg}"
    );
    assert!(!out.join("scanned.docx").exists());
    open(&w, 3, &input.join("with-blank.pdf"), None)?;
    assert_eq!(export(3, &[0, 2, 4], "with-blank.docx")?, (3, 1));
    assert!(
        export(3, &[2], "all-blank.docx")
            .unwrap_err()
            .contains("空白")
            && !out.join("all-blank.docx").exists()
    );
    assert!(!open(&w, 4, &input.join("restricted.pdf"), Some("view"))?);
    assert!(
        export(4, &[0], "forbidden.docx")
            .unwrap_err()
            .contains("权限")
            && !out.join("forbidden.docx").exists()
    );
    for (id, name, reason) in [(8, "form", "交互表单"), (9, "redaction", "密文标记")] {
        open(&w, id, &input.join(format!("{name}.pdf")), None)?;
        let name = format!("{name}.docx");
        assert!(export(id, &[0], &name).unwrap_err().contains(reason) && !out.join(name).exists());
    }
    // The object list and its IDs belong to the displayed document revision.
    let page = w.requests().original_objects(1, 0).recv_timeout(WAIT)??;
    let obj = page
        .objects
        .iter()
        .find(|o| matches!(&o.kind,OriginalKind::Text(t) if t=="Field note 12"))
        .ok_or("missing editable source label")?;
    w.requests().edit(
        1,
        EditAction::Original(OriginalEdit::ReplaceText {
            id: obj.id,
            text: "Field note 13".into(),
        }),
    );
    loop {
        if let WorkerEvent::EditReady { id: 1, result, .. } = w.events.recv_timeout(WAIT)? {
            assert!(result?.dirty);
            break;
        }
    }
    assert_eq!(export(1, &[0, 1], "dirty.docx")?, (2, 0));
    assert_eq!(fs::read(src)?, initial);
    if let Some(ocr) = args.next() {
        open(&w, 5, &ocr, None)?;
        assert_eq!(export(5, &[0], "ocr.docx")?, (1, 0));
        assert_eq!(export(5, &[2], "ocr-rotated.docx")?, (1, 0));
    }
    // Keep enough work queued to exercise cancellation and publish races
    // after the first real page has been written to the private staging file.
    let mut many = lopdf::Document::with_version("1.5");
    let pages = many.new_object_id();
    let font = many
        .add_object(lopdf::dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let stream = many.add_object(lopdf::Stream::new(
        lopdf::dictionary! {},
        b"BT /F1 16 Tf 20 100 Td (Cancel after first page) Tj ET".to_vec(),
    ));
    let kids = (0..48)
        .map(|_| {
            many.add_object(lopdf::dictionary! {"Type"=>"Page","Parent"=>pages,"Contents"=>stream})
                .into()
        })
        .collect::<Vec<lopdf::Object>>();
    many.set_object(pages,lopdf::dictionary!{"Type"=>"Pages","Kids"=>kids,"Count"=>48,"MediaBox"=>vec![0.into(),0.into(),300.into(),250.into()],"Resources"=>lopdf::dictionary!{"Font"=>lopdf::dictionary!{"F1"=>font}}});
    let catalog = many.add_object(lopdf::dictionary! {"Type"=>"Catalog","Pages"=>pages});
    many.trailer.set("Root", catalog);
    let many_path = out.join("many.pdf");
    many.save(&many_path)?;
    open(&w, 6, &many_path, None)?;
    let seq = (0..48).collect::<Vec<_>>();
    for name in ["cancel", "late", "closed"] {
        let path = out.join(format!("{name}.docx"));
        let h = start(&w, 6, &seq, &path);
        assert!(matches!(
            h.events.recv_timeout(WAIT)?,
            OutputEvent::Progress { .. }
        ));
        match name {
            "cancel" => h.cancel(),
            "late" => fs::write(&path, b"concurrent file")?,
            _ => w.requests().close(6),
        }
        let err = finish(&h).unwrap_err();
        match name {
            "cancel" => assert!(err == CANCELLED && !path.exists()),
            "late" => assert_eq!(fs::read(path)?, b"concurrent file"),
            _ => assert!(err.contains("关闭") && !path.exists(), "{err}"),
        }
    }
    open(&w, 7, &many_path, None)?;
    let external = out.join("external-change.docx");
    let running = start(&w, 7, &seq, &external);
    assert!(matches!(
        running.events.recv_timeout(WAIT)?,
        OutputEvent::Progress { .. }
    ));
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(&many_path)?
        .write_all(b"\n% another program updated this fixture\n")?;
    assert!(finish(&running).unwrap_err().contains("在外部发生变化") && !external.exists());
    println!(
        "Word export: page order/range, blank/scan, OCR, current edits, cancellation/close, conflict and permissions passed."
    );
    Ok(())
}
