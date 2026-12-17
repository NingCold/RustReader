//! Real OCR, page positions and copy through the single PDF owner. Input: scripts/m8c-ocr-proof.py make.
use rustreader::{
    editing::{AnnotationKind, EditAction},
    model::{TextPosition, TextRange},
    pdf::{
        ocr::{OcrEvent, OcrHandle, OcrLanguage, OcrSummary},
        worker::{OpenRequest, PdfWorker, SearchRequest, WorkerEvent},
    },
    reading::SearchMatch,
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const WAIT: Duration = Duration::from_secs(120);
fn event(w: &PdfWorker, accept: impl Fn(&WorkerEvent) -> bool) -> Result<WorkerEvent> {
    loop {
        let e = w.events.recv_timeout(WAIT)?;
        match &e {
            WorkerEvent::Unavailable(s) | WorkerEvent::OpenFailed { message: s, .. } => {
                return Err(s.clone().into());
            }
            _ if accept(&e) => return Ok(e),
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
    event(w, |e| matches!(e,WorkerEvent::Opened{id:i,..} if *i==id))?;
    Ok(())
}
fn finished(h: OcrHandle) -> std::result::Result<OcrSummary, String> {
    loop {
        match h.events.recv_timeout(WAIT).map_err(|e| e.to_string())? {
            OcrEvent::Progress { done, total, page } => {
                println!("page {} ({}/{total} completed)", page + 1, done)
            }
            OcrEvent::Finished(x) => return x,
        }
    }
}
fn search(w: &PdfWorker, id: u64, generation: u64, text: &str) -> Result<Vec<SearchMatch>> {
    w.requests().search(SearchRequest {
        id,
        generation,
        query: text.into(),
        case_sensitive: true,
        whole_word: false,
    });
    let mut found = vec![];
    loop {
        let WorkerEvent::SearchProgress {
            matches, finished, ..
        } = event(
            w,
            |e| matches!(e,WorkerEvent::SearchProgress{generation:g,..} if *g==generation),
        )?
        else {
            unreachable!()
        };
        found.extend(matches);
        if finished {
            return Ok(found);
        }
    }
}
fn locate_copy(w: &PdfWorker, g: u64, text: &str, page: usize, left: f32, top: f32) -> Result<()> {
    let found = search(w, 2, g, text)?;
    let Some(hit) = found.first() else {
        return Err(format!("OCR text missing: {text}").into());
    };
    assert_eq!(hit.page, page);
    let bounds = hit.bounds[0]; // union may be split into glyph/line runs
    assert!(
        (bounds[0] - left).abs() < 0.025 && (bounds[1] - top).abs() < 0.03,
        "{text}: {bounds:?} vs {left} {top}"
    );
    let range = TextRange {
        anchor: TextPosition::glyph(page, hit.start),
        focus: TextPosition::glyph(page, hit.end),
    };
    let ticket = w.requests().copy_text(2, Some(range));
    let WorkerEvent::Copied { result, .. } = event(
        w,
        |e| matches!(e,WorkerEvent::Copied{ticket:t,..} if *t==ticket),
    )?
    else {
        unreachable!()
    };
    assert_eq!(result?, text);
    println!("page {} copied {text:?}, bounds {bounds:?}", page + 1);
    Ok(())
}
fn main() -> Result<()> {
    use OcrLanguage::{Chinese, English};
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let input = args.next().ok_or("input directory required")?;
    let out = args.next().ok_or("fresh output directory required")?;
    fs::create_dir(&out)?;
    let path = input.join("scans.pdf");
    let original = fs::read(&path)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    let r = w.requests();
    open(&w, 1, &path)?;
    let conflict = out.join("existing.pdf");
    fs::write(&conflict, b"keep previous file")?;
    assert!(finished(r.ocr(1, vec![0], Chinese, conflict.clone())).is_err());
    assert_eq!(fs::read(conflict)?, b"keep previous file");
    let target = out.join("cancelled.pdf");
    let cancel = r.ocr(1, vec![0, 1, 2, 3], Chinese, target.clone());
    let ev = cancel.events.recv_timeout(WAIT)?;
    assert!(matches!(ev, OcrEvent::Progress { .. }));
    cancel.cancel();
    assert!(finished(cancel).unwrap_err().contains("已取消") && !target.exists());
    let target = out.join("searchable.pdf");
    let result = finished(r.ocr(1, vec![0, 1, 2, 3], Chinese, target.clone()))?;
    assert_eq!(result.path, Some(target.clone()));
    assert_eq!(
        (result.recognized, result.skipped_text, result.empty),
        (2, 1, 1)
    );
    assert_eq!(fs::read(&path)?, original);
    open(&w, 2, &target)?;
    locate_copy(&w, 1, "档案交接记录", 0, 26. / 360., 43. / 440.)?;
    locate_copy(&w, 2, "Archive Room", 2, 31. / 360., 147. / 440.)?;
    let second = out.join("no-duplicate.pdf");
    let none = finished(r.ocr(2, vec![0, 1, 2], English, second.clone()))?;
    assert_eq!((none.skipped_text, none.path), (3, None));
    assert!(!second.exists());
    r.edit(
        1,
        EditAction::Add {
            page: 1,
            kind: AnnotationKind::Note,
            boxes: vec![[0.4, 0.4, 0.45, 0.45]],
            color: [230, 150, 40],
            comment: "pending OCR proof".into(),
        },
    );
    let WorkerEvent::EditReady { result, .. } =
        event(&w, |e| matches!(e, WorkerEvent::EditReady { id: 1, .. }))?
    else {
        unreachable!()
    };
    assert!(result?.dirty);
    let dirty = out.join("only-third-with-note.pdf");
    let one = finished(r.ocr(1, vec![2], English, dirty.clone()))?;
    assert_eq!((one.recognized, one.skipped_text), (1, 0));
    open(&w, 3, &dirty)?;
    r.prepare_edit(3);
    let WorkerEvent::EditReady { result, .. } =
        event(&w, |e| matches!(e, WorkerEvent::EditReady { id: 3, .. }))?
    else {
        unreachable!()
    };
    assert!(
        result?
            .annotations
            .iter()
            .any(|a| a.comment == "pending OCR proof")
    );
    assert!(search(&w, 3, 3, "档案交接记录")?.is_empty());
    r.prepare_edit(1);
    let WorkerEvent::EditReady { result, .. } =
        event(&w, |e| matches!(e, WorkerEvent::EditReady { id: 1, .. }))?
    else {
        unreachable!()
    };
    assert!(result?.dirty);
    assert_eq!(fs::read(path)?, original);
    open(&w, 4, &input.join("protected.pdf"))?;
    let refused = out.join("refused.pdf");
    assert!(finished(r.ocr(4, vec![0], Chinese, refused.clone())).is_err() && !refused.exists());
    if let Some(signed) = args.next() {
        open(&w, 5, &signed)?;
        assert!(
            finished(r.ocr(5, vec![0], Chinese, refused.clone())).is_err() && !refused.exists()
        );
    }
    // A new file can appear after the save dialog, or the source can change
    // during recognition. Neither race is allowed to publish a stale copy.
    let late = out.join("late-destination.pdf");
    let in_flight = r.ocr(1, vec![2], English, late.clone());
    assert!(matches!(
        in_flight.events.recv_timeout(WAIT)?,
        OcrEvent::Progress { .. }
    ));
    fs::write(&late, b"concurrent writer")?;
    assert!(finished(in_flight).is_err());
    assert_eq!(fs::read(&late)?, b"concurrent writer");
    let changed = out.join("external-source.pdf");
    fs::write(&changed, &original)?;
    open(&w, 6, &changed)?;
    let in_flight = r.ocr(6, vec![0], Chinese, refused.clone());
    assert!(matches!(
        in_flight.events.recv_timeout(WAIT)?,
        OcrEvent::Progress { .. }
    ));
    {
        use std::io::Write;
        fs::OpenOptions::new()
            .append(true)
            .open(&changed)?
            .write_all(b"\n% external change\n")?;
    }
    assert!(finished(in_flight).unwrap_err().contains("源文件已改变") && !refused.exists());
    let in_flight = r.ocr(1, vec![2], English, refused.clone());
    assert!(matches!(
        in_flight.events.recv_timeout(WAIT)?,
        OcrEvent::Progress { .. }
    ));
    r.close(1);
    assert!(finished(in_flight).unwrap_err().contains("关闭") && !refused.exists());
    println!(
        "OCR copy, position, ranges, cancellation, external files, protections and pending edits passed."
    );
    Ok(())
}
