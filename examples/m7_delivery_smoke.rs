//! Assemble a synthetic handover sheet and image; fill, sign, save and prepare its print job.
use rustreader::{
    editing::{
        EditAction, SaveTarget,
        overlay::{OverlayContent as Content, Placement},
    },
    pdf::{
        creation::CreationSource,
        output::{OutputEvent, OutputKind, OutputRequest, OutputResult},
        worker::{OpenRequest, PdfWorker, WorkerEvent},
    },
};
use std::{error::Error, fs, path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const TIMEOUT: Duration = Duration::from_secs(60);

fn event(w: &PdfWorker, until: impl Fn(&WorkerEvent) -> bool) -> Result<WorkerEvent> {
    loop {
        let e = w.events.recv_timeout(TIMEOUT)?;
        match &e {
            WorkerEvent::OpenFailed { message, .. } | WorkerEvent::Unavailable(message) => {
                return Err(message.clone().into());
            }
            _ if until(&e) => return Ok(e),
            _ => {}
        }
    }
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let input = args
        .next()
        .ok_or("Pass the generate-m7-delivery.py fixture directory")?;
    let out = std::path::absolute(args.next().ok_or("Pass a new proof directory")?)?;
    fs::create_dir(&out)?;
    let template = input.join("handover.pdf");
    let original = fs::read(&template)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    let r = w.requests();
    let prepared = r
        .prepare_creation(vec![
            CreationSource::Pdf {
                path: template.clone(),
                range: "1".into(),
            },
            CreationSource::Image {
                path: input.join("plate.png"),
            },
        ])
        .recv_timeout(TIMEOUT)??;
    assert_eq!(prepared.pages.len(), 2);
    let assembled = r
        .publish_creation(&prepared, out.join("assembled.pdf"))
        .recv_timeout(TIMEOUT)??;
    let before = fs::read(&assembled)?;
    r.open(OpenRequest {
        id: 1,
        path: assembled.clone(),
        password: None,
    });
    event(&w, |e| matches!(e, WorkerEvent::Opened { id: 1, .. }))?;
    for (bounds, content) in [
        (
            [0.088, 0.37, 0.70, 0.423],
            Content::Text("林晓 / M7-204".into()),
        ),
        ([0.089, 0.545, 0.126, 0.574], Content::Check),
        (
            [0.09, 0.71, 0.48, 0.813],
            Content::Ink {
                aspect: 3.,
                strokes: vec![
                    vec![
                        [0.02, 0.89],
                        [0.18, 0.15],
                        [0.13, 0.81],
                        [0.30, 0.24],
                        [0.22, 0.79],
                        [0.49, 0.64],
                        [0.63, 0.30],
                        [0.56, 0.70],
                        [0.76, 0.51],
                        [0.94, 0.50],
                    ],
                    vec![[0.29, 0.89], [0.97, 0.78]],
                ],
            },
        ),
    ] {
        r.edit(
            1,
            EditAction::PlaceOverlay(Placement {
                page: 0,
                bounds,
                content,
            }),
        );
        if let WorkerEvent::EditReady {
            result, changed, ..
        } = event(&w, |e| matches!(e, WorkerEvent::EditReady { id: 1, .. }))?
        {
            let s = result?;
            assert!(changed && s.dirty && s.can_undo);
        }
    }
    let file = out.join("signed.pdf");
    r.save(
        1,
        SaveTarget::As {
            path: file.clone(),
            expected: None,
        },
    );
    if let WorkerEvent::Saved { result, .. } =
        event(&w, |e| matches!(e, WorkerEvent::Saved { id: 1, .. }))?
    {
        assert_eq!(result?, file);
    }
    assert_eq!(fs::read(template)?, original);
    assert_eq!(fs::read(assembled)?, before);
    r.close(1);
    r.open(OpenRequest {
        id: 2,
        path: file,
        password: None,
    });
    event(&w, |e| matches!(e, WorkerEvent::Opened { id: 2, .. }))?;
    let job = r.output(
        2,
        OutputRequest {
            pages: vec![0, 1],
            kind: OutputKind::Print {
                dpi: 150,
                annotations: false,
            },
        },
    );
    let print = loop {
        if let OutputEvent::Finished(result) = job.events.recv_timeout(TIMEOUT)? {
            match result? {
                OutputResult::Print(p) => break p,
                _ => return Err("Not a print job".into()),
            }
        }
    };
    assert_eq!(print.pages.len(), 2);
    let mut pages = Vec::new();
    for (i, p) in print.pages.iter().enumerate() {
        let dest = out.join(format!("print-{}.png", i + 1));
        fs::copy(&p.file, &dest)?;
        pages.push(serde_json::json!({"file":dest,"width":p.width_pt,"height":p.height_pt,"number":p.page+1}));
    }
    fs::write(
        out.join("job.json"),
        serde_json::to_vec(
            &serde_json::json!({"title":"Material handover","fit":true,"pages":pages}),
        )?,
    )?;
    println!(
        "Saved, reopened and prepared both pages with ordinary annotations off: {}",
        out.display()
    );
    Ok(())
}
