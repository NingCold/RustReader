use rustreader::{
    model::RenderKey,
    pdf::worker::{OpenRequest, PdfWorker, WorkerEvent},
};
use std::{path::PathBuf, time::Duration};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/m1"))
        .join("input");
    let worker = PdfWorker::start(eframe::egui::Context::default());
    let receive = || worker.events.recv_timeout(Duration::from_secs(15));
    worker.open(OpenRequest {
        id: 1,
        path: root.join("中文兼容样本.pdf"),
        password: None,
    });
    match receive()? {
        WorkerEvent::Opened { id: 1, pages, .. } if pages.len() == 6 => {}
        _ => return Err("Chinese fixture did not open".into()),
    }
    let key = RenderKey {
        page: 0,
        width: 800,
    };
    worker.render(1, &[key]);
    match receive()? {
        WorkerEvent::Rendered {
            id: 1,
            text: Ok(text),
            width: 800,
            ..
        } => {
            let all = text
                .glyphs
                .iter()
                .map(|glyph| glyph.character)
                .collect::<String>();
            assert!(all.contains("中文选择复制"));
        }
        _ => return Err("Chinese render or text extraction failed".into()),
    }
    worker.open(OpenRequest {
        id: 2,
        path: root.join("broken.pdf"),
        password: None,
    });
    match receive()? {
        WorkerEvent::OpenFailed {
            id: 2,
            password_required: false,
            ..
        } => {}
        _ => return Err("broken PDF must fail".into()),
    }
    worker.render(1, &[key]);
    match receive()? {
        WorkerEvent::Rendered { id: 1, .. } => {}
        _ => return Err("failed open replaced the previous document".into()),
    }
    worker.open(OpenRequest {
        id: 3,
        path: root.join("encrypted.pdf"),
        password: Some("wrong".into()),
    });
    match receive()? {
        WorkerEvent::OpenFailed {
            id: 3,
            password_required: true,
            ..
        } => {}
        _ => return Err("wrong password was not reported".into()),
    }
    worker.open(OpenRequest {
        id: 4,
        path: root.join("encrypted.pdf"),
        password: Some("m1-test".into()),
    });
    match receive()? {
        WorkerEvent::Opened { id: 4, pages, .. } if pages.len() == 6 => {}
        _ => return Err("encrypted fixture did not unlock".into()),
    }
    worker.render(
        4,
        &[RenderKey {
            page: 4,
            width: 600,
        }],
    );
    match receive()? {
        WorkerEvent::Rendered {
            id: 4,
            text: Ok(text),
            ..
        } if text.glyphs.is_empty() => {}
        _ => return Err("image-only fixture unexpectedly has text or failed to render".into()),
    }
    println!(
        "PASS: Chinese render/text, failed-open recovery, wrong/correct password, image-only page; all on one PDF worker."
    );
    Ok(())
}
