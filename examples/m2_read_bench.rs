//! Owner-thread timings (not UI presentation latency), with no document text logged.
use rustreader::{
    model::RenderKey,
    pdf::worker::{OpenRequest, PdfWorker, SearchRequest, WorkerEvent},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(std::env::args_os().nth(1).ok_or("supply a local PDF")?);
    let query = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "transaction".into());
    let worker = PdfWorker::start(eframe::egui::Context::default());
    let start = Instant::now();
    worker.open(OpenRequest {
        id: 1,
        path,
        password: None,
    });
    let count = match worker.events.recv_timeout(Duration::from_secs(30))? {
        WorkerEvent::Opened {
            pages, elapsed_ms, ..
        } => {
            println!("owner_open_ms={elapsed_ms}, pages={}", pages.len());
            pages.len()
        }
        WorkerEvent::OpenFailed { message, .. } | WorkerEvent::Unavailable(message) => {
            return Err(message.into());
        }
        _ => return Err("unexpected open event".into()),
    };
    worker.render(
        1,
        &[RenderKey {
            page: 0,
            width: 1000,
        }],
    );
    match worker.events.recv_timeout(Duration::from_secs(30))? {
        WorkerEvent::Rendered { elapsed_ms, .. } => println!(
            "first_raster_ms={elapsed_ms}, ready_since_request_ms={}",
            start.elapsed().as_millis()
        ),
        _ => return Err("first render failed".into()),
    }
    let search = Instant::now();
    let mut first = None;
    let mut found = 0;
    let mut failures = 0;
    worker.requests().search(SearchRequest {
        id: 1,
        generation: 1,
        query,
        case_sensitive: false,
        whole_word: false,
    });
    loop {
        match worker.events.recv_timeout(Duration::from_secs(120))? {
            WorkerEvent::SearchProgress {
                matches,
                finished,
                scanned,
                failed_pages,
                ..
            } => {
                failures = failures.max(failed_pages);
                found += matches.len();
                if !matches.is_empty() && first.is_none() {
                    first = Some(search.elapsed().as_millis());
                }
                if finished {
                    assert_eq!(scanned, count);
                    break;
                }
            }
            _ => return Err("unexpected search event".into()),
        }
    }
    println!(
        "search_total_ms={}, first_match_ms={first:?}, matches={found}, failed_pages={failures}",
        search.elapsed().as_millis()
    );
    Ok(())
}
