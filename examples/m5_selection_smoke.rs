//! Exercise the real PDF owner with no rendered pages, using the M5 navigation fixture.
use rustreader::{
    model::{TextCursor, TextPosition, TextRange},
    pdf::worker::{OpenRequest, PdfWorker, SearchRequest, WorkerEvent},
    reading::SearchMatch,
};
use std::{
    error::Error,
    path::PathBuf,
    time::{Duration, Instant},
};

fn wait(
    worker: &PdfWorker,
    accept: impl Fn(&WorkerEvent) -> bool,
) -> Result<WorkerEvent, Box<dyn Error>> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let event = worker
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
        match &event {
            WorkerEvent::Unavailable(e) | WorkerEvent::OpenFailed { message: e, .. } => {
                return Err(e.clone().into());
            }
            _ if accept(&event) => return Ok(event),
            _ => {}
        }
    }
}
fn find(worker: &PdfWorker, generation: u64, phrase: &str) -> Result<SearchMatch, Box<dyn Error>> {
    worker.requests().search(SearchRequest {
        id: 1,
        generation,
        query: phrase.into(),
        case_sensitive: true,
        whole_word: false,
    });
    let WorkerEvent::SearchProgress { mut matches, .. } = wait(
        worker,
        |e| matches!(e,WorkerEvent::SearchProgress{generation:g,matches,..} if *g==generation && !matches.is_empty()),
    )?
    else {
        unreachable!()
    };
    Ok(matches.remove(0))
}
fn copy(
    worker: &PdfWorker,
    selection: TextRange,
) -> Result<Result<String, String>, Box<dyn Error>> {
    let ticket = worker.requests().copy_text(1, Some(selection));
    let WorkerEvent::Copied { result, .. } = wait(
        worker,
        |e| matches!(e,WorkerEvent::Copied{ticket:t,..} if *t==ticket),
    )?
    else {
        unreachable!()
    };
    Ok(result)
}
fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/m5a/input/navigation.pdf")
        });
    let worker = PdfWorker::start(eframe::egui::Context::default());
    worker.open(OpenRequest {
        id: 1,
        path: path.clone(),
        password: None,
    });
    wait(&worker, |e| {
        matches!(
            e,
            WorkerEvent::Opened {
                id: 1,
                copy_allowed: true,
                ..
            }
        )
    })?;
    let first = find(&worker, 1, "甲页末：落日入海。")?;
    let last = find(&worker, 2, "乙页首：潮声又起。")?;
    let a = TextPosition::glyph(first.page, first.start);
    let b = TextPosition::glyph(last.page, last.end);
    let center = |p: [f32; 4]| [(p[0] + p[2]) * 0.5, (p[1] + p[3]) * 0.5];
    let cold_start = TextPosition {
        page: first.page,
        cursor: TextCursor::Nearest(center(first.bounds[0])),
    };
    let cold_end = TextPosition {
        page: last.page,
        cursor: TextCursor::Nearest(center(*last.bounds.last().unwrap())),
    };
    for (anchor, focus) in [(a, b), (b, a), (a, cold_end), (b, cold_start)] {
        let text = copy(&worker, TextRange { anchor, focus })??;
        assert_eq!(text, "甲页末：落日入海。\n\n乙页首：潮声又起。");
    }
    let invalid = copy(
        &worker,
        TextRange {
            anchor: a,
            focus: TextPosition::glyph(99, 0),
        },
    )?;
    assert!(invalid.is_err());
    // Verify the worker boundary itself, not only a disabled Copy button.
    // Use a throwaway copy of the same generated document with extraction denied.
    let mut restricted = lopdf::Document::load(&path)?;
    let state = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
        document: &restricted,
        owner_password: "m5-fixture-owner",
        user_password: "",
        key_length: 128,
        permissions: lopdf::Permissions::empty(),
    })?;
    restricted.encrypt(&state)?;
    let mut temporary = tempfile::NamedTempFile::new_in(
        path.parent().unwrap_or_else(|| std::path::Path::new(".")),
    )?;
    restricted.save_to(temporary.as_file_mut())?;
    worker.open(OpenRequest {
        id: 1,
        path: temporary.path().to_path_buf(),
        password: None,
    });
    let WorkerEvent::Opened { copy_allowed, .. } =
        wait(&worker, |e| matches!(e, WorkerEvent::Opened { id: 1, .. }))?
    else {
        unreachable!()
    };
    assert!(!copy_allowed);
    let denied = copy(
        &worker,
        TextRange {
            anchor: a,
            focus: b,
        },
    )?
    .unwrap_err();
    assert!(denied.contains("权限"), "{denied}");
    println!(
        "Forward/reverse Chinese selection, cold endpoints, all-or-error copy and PDF extraction permission passed."
    );
    Ok(())
}
