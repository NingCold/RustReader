//! Actual multi-document PDF owner regression; uses only local generated fixtures.
use rustreader::{
    model::RenderKey,
    pdf::worker::{OpenRequest, PdfWorker, SearchRequest, WorkerEvent},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
fn wait(
    worker: &PdfWorker,
    mut accept: impl FnMut(&WorkerEvent) -> bool,
) -> Result<WorkerEvent, Box<dyn std::error::Error>> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let event = worker
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
        if let WorkerEvent::Unavailable(message) = &event {
            return Err(message.clone().into());
        }
        if accept(&event) {
            return Ok(event);
        }
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/m1-fixed"))
        .join("input");
    let worker = PdfWorker::start(eframe::egui::Context::default());
    let requests = worker.requests();
    for (id, name) in [
        (1, "中文兼容样本.pdf"),
        (2, "bulk-300.pdf"),
        (3, "structures.pdf"),
    ] {
        worker.open(OpenRequest {
            id,
            path: root.join(name),
            password: None,
        });
        let event = wait(
            &worker,
            |e| matches!(e,WorkerEvent::Opened{id:n,..}if *n==id),
        )?;
        if let WorkerEvent::Opened { pages, .. } = event {
            assert_eq!(pages.len(), if id == 2 { 300 } else { 6 });
        }
    }
    worker.render(
        1,
        &[RenderKey {
            page: 0,
            width: 800,
        }],
    );
    let event = wait(&worker, |e| {
        matches!(e, WorkerEvent::Rendered { id: 1, .. })
    })?;
    let first_text = if let WorkerEvent::Rendered {
        text: Ok(text),
        links,
        ..
    } = event
    {
        assert!(
            text.glyphs
                .iter()
                .map(|g| g.character)
                .collect::<String>()
                .contains("中文选择复制")
        );
        assert!(links.iter().any(|l| l.target.page() == Some(1)));
        text
    } else {
        return Err("text extraction failed".into());
    };
    requests.outline(3);
    if let WorkerEvent::Outline { entries, .. } =
        wait(&worker, |e| matches!(e, WorkerEvent::Outline { id: 3, .. }))?
    {
        assert!(entries.len() >= 4);
        assert!(entries.iter().any(|e| e.depth > 0));
        assert!(entries.iter().all(|e| e.page.is_none_or(|p| p < 6)));
    }
    worker.render(
        3,
        &[RenderKey {
            page: 0,
            width: 600,
        }],
    );
    if let WorkerEvent::Rendered { links, .. } = wait(&worker, |e| {
        matches!(e, WorkerEvent::Rendered { id: 3, .. })
    })? {
        assert!(links.iter().any(|l| l.target.page() == Some(2)));
    }
    requests.thumbnails(
        1,
        &[RenderKey {
            page: 2,
            width: 200,
        }],
    );
    if let WorkerEvent::Thumbnail { image, .. } = wait(&worker, |e| {
        matches!(e, WorkerEvent::Thumbnail { id: 1, .. })
    })? {
        assert_eq!(image?.size[0], 200);
    }
    let start = Instant::now();
    requests.search(SearchRequest {
        id: 1,
        generation: 1,
        query: "中文".into(),
        case_sensitive: false,
        whole_word: false,
    });
    let mut matches = 0;
    loop {
        if let WorkerEvent::SearchProgress {
            matches: found,
            finished,
            failed_pages,
            total,
            ..
        } = wait(&worker, |e| {
            matches!(
                e,
                WorkerEvent::SearchProgress {
                    id: 1,
                    generation: 1,
                    ..
                }
            )
        })? {
            matches += found.len();
            assert_eq!(failed_pages, 0);
            assert_eq!(total, 6);
            if finished {
                break;
            }
        }
    }
    assert!(matches > 10);
    println!(
        "6-page Unicode search: {matches} matches, {} ms",
        start.elapsed().as_millis()
    );
    // A bad expression is a query error, not a failed page or a "no hits"
    // result. The next query must still return the exact PDF glyphs to paint.
    requests.search_regex(SearchRequest {
        id: 1,
        generation: 2,
        query: "[".into(),
        case_sensitive: false,
        whole_word: false,
    });
    let invalid = wait(&worker, |e| {
        matches!(
            e,
            WorkerEvent::SearchInvalid {
                id: 1,
                generation: 2,
                ..
            }
        )
    })?;
    assert!(
        matches!(invalid, WorkerEvent::SearchInvalid { message, .. } if message.contains("字符集"))
    );
    requests.search_regex(SearchRequest {
        id: 1,
        generation: 3,
        query: "中[英文]选择(?:复制)".into(),
        case_sensitive: false,
        whole_word: false,
    });
    let hit = wait(&worker, |e| {
        matches!(e, WorkerEvent::SearchProgress {
        id: 1, generation: 3, matches, ..
    } if matches.iter().any(|hit| hit.page == 0))
    })?;
    if let WorkerEvent::SearchProgress { matches, .. } = hit {
        let m = matches.iter().find(|m| m.page == 0).unwrap();
        assert_eq!(first_text.selected_text(m.start, m.end), "中文选择复制");
        assert!(!m.bounds.is_empty());
        assert_eq!(
            m.bounds,
            first_text.glyphs[m.start..=m.end]
                .iter()
                .filter_map(|g| g.bounds)
                .collect::<Vec<_>>()
        );
    }
    requests.search(SearchRequest {
        id: 2,
        generation: 2,
        query: "中文".into(),
        case_sensitive: false,
        whole_word: false,
    });
    wait(&worker, |e| {
        matches!(e, WorkerEvent::SearchProgress { id: 2, .. })
    })?;
    requests.stop_search(2);
    worker.render(
        1,
        &[RenderKey {
            page: 1,
            width: 700,
        }],
    );
    wait(
        &worker,
        |e| matches!(e,WorkerEvent::Rendered{id:1,key,..}if key.page==1),
    )?;
    requests.copy_all(1);
    if let WorkerEvent::Copied { result, .. } =
        wait(&worker, |e| matches!(e, WorkerEvent::Copied { id: 1, .. }))?
    {
        let text = result?;
        assert!(text.contains("跨行选择第一行：从这里开始。"));
        assert!(text.contains("左栏第 1 行"));
        assert!(text.contains("第 6 页"));
    }
    requests.close(2);
    requests.close(3);
    worker.render(
        1,
        &[RenderKey {
            page: 4,
            width: 600,
        }],
    );
    if let WorkerEvent::Rendered { text, .. } = wait(
        &worker,
        |e| matches!(e,WorkerEvent::Rendered{id:1,key,..}if key.page==4),
    )? {
        assert!(text?.glyphs.is_empty());
    }
    println!(
        "PASS: concurrent document ownership, Unicode text/search, nested outline, direct/named links, real thumbnail, search cancellation/render priority, full-document copy, tab close isolation."
    );
    Ok(())
}
