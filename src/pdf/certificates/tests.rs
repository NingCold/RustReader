//! Real Windows end-to-end proof; never enumerate or use personal certificates.
use super::*;
use crate::editing::{
    EditAction, SaveTarget,
    forms::{FieldEdit, Value},
};
use crate::pdf::worker::{OpenRequest, PdfWorker, WorkerEvent};
use std::{error::Error, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn event(w: &PdfWorker) -> WorkerEvent {
    w.events
        .recv_timeout(Duration::from_secs(60))
        .expect("PDF worker timed out")
}
fn open(w: &PdfWorker, id: u64, path: &Path) {
    w.open(OpenRequest {
        id,
        path: path.into(),
        password: None,
    });
    match event(w) {
        WorkerEvent::Opened { id: i, .. } => assert_eq!(i, id),
        WorkerEvent::Unavailable(e) | WorkerEvent::OpenFailed { message: e, .. } => panic!("{e}"),
        _ => panic!("expected Opened"),
    }
}
fn verify(w: &PdfWorker, id: u64) -> std::result::Result<Vec<CertificateReport>, String> {
    w.requests().verify_certificates(id);
    match event(w) {
        WorkerEvent::CertificatesVerified { result, .. } => result,
        _ => panic!("expected verification"),
    }
}
fn signed(w: &PdfWorker) -> std::result::Result<Option<PathBuf>, String> {
    match event(w) {
        WorkerEvent::CertificateSigned { result, .. } => result,
        _ => panic!("expected signing result"),
    }
}

#[test]
fn a_racing_existing_destination_or_cancellation_never_overwrites() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("copy.pdf");
    fs::write(&path, b"previous output").unwrap();
    assert!(publish_new(&path, b"different", &AtomicBool::new(true)).is_err());
    assert_eq!(fs::read(path).unwrap(), b"previous output");
    let path = folder.path().join("cancelled.pdf");
    assert!(publish_new(&path, b"not published", &AtomicBool::new(false)).is_err());
    assert!(!path.exists());
}

#[test]
#[ignore = "requires the synthetic interactive.pdf and a fresh RUSTREADER_M8B_PROOF output directory"]
fn certificate_delivery() -> Result<()> {
    let out =
        PathBuf::from(std::env::var_os("RUSTREADER_M8B_PROOF").ok_or("set RUSTREADER_M8B_PROOF")?);
    let input =
        PathBuf::from(std::env::var_os("RUSTREADER_M8B_INPUT").ok_or("set RUSTREADER_M8B_INPUT")?);
    fs::create_dir(&out)?;
    let source = out.join("original.pdf");
    fs::copy(input, &source)?;
    let original = fs::read(&source)?;
    let target = out.join("signed.pdf");
    let w = PdfWorker::start(eframe::egui::Context::default());
    open(&w, 1, &source);
    assert!(verify(&w, 1)?.is_empty());
    let r = w.requests();
    r.prepare_edit(1);
    let WorkerEvent::EditReady { result, .. } = event(&w) else {
        panic!("no form")
    };
    let field = result?
        .forms
        .fields
        .into_iter()
        .find(|f| f.name == "收件人")
        .ok_or("no recipient")?;
    r.edit(
        1,
        EditAction::Fill(FieldEdit {
            field: field.id,
            value: Value::Text("M8b Proof Recipient".into()),
        }),
    );
    let WorkerEvent::EditReady { result, .. } = event(&w) else {
        panic!("no edit")
    };
    assert!(result?.dirty);
    assert!(verify(&w, 1).unwrap_err().contains("保存"));
    r.certificate(Task::new(1, Action::Sign(target.clone())).with_test_signer(|_| Ok(None)));
    assert!(signed(&w)?.is_none() && !target.exists());
    r.certificate(
        Task::new(1, Action::Sign(target.clone())).with_test_signer(crypto::sign_ephemeral),
    );
    assert_eq!(signed(&w)?, Some(target.clone()));
    assert_eq!(fs::read(&source)?, original);
    r.prepare_edit(1);
    let WorkerEvent::EditReady { result, .. } = event(&w) else {
        panic!("missing original tab")
    };
    assert!(result?.dirty);
    let baseline = out.join("unsigned-filled.pdf");
    r.save(
        1,
        SaveTarget::As {
            path: baseline.clone(),
            expected: None,
        },
    );
    let WorkerEvent::Saved { result, .. } = event(&w) else {
        panic!("no saved baseline")
    };
    assert_eq!(result?, baseline);
    open(&w, 2, &target);
    let good = verify(&w, 2)?;
    assert_eq!(good.len(), 1);
    let good = &good[0];
    assert_eq!(
        (good.integrity, good.whole_file, good.trusted),
        (Some(true), Some(true), Some(false)),
        "{good:?}"
    );
    assert!(!good.signer.is_empty());
    r.sign_certificate(2, out.join("refused.pdf"));
    assert!(signed(&w).unwrap_err().contains("签名"));
    r.sign_certificate(1, target.clone());
    assert!(signed(&w).unwrap_err().contains("新文件"));
    let bytes = fs::read(&target)?;
    let mut payloads = structure::inspect(&bytes)?;
    let data = payloads.pop().unwrap().data?;
    fs::write(out.join("detached.der"), data.cms)?;
    fs::write(out.join("covered.bin"), data.covered)?;
    // Change a harmless in-file metadata sentinel, leaving the PDF readable.
    let mut tampered = bytes.clone();
    let marker = b"fixture sentinel";
    let offset = tampered
        .windows(marker.len())
        .position(|s| s == marker)
        .ok_or("missing sentinel")?;
    tampered[offset] = b'F';
    let path = out.join("altered.pdf");
    fs::write(&path, tampered)?;
    open(&w, 3, &path);
    let bad = verify(&w, 3)?;
    assert_eq!(bad[0].integrity, Some(false), "{bad:?}");
    assert_eq!(bad[0].trusted, Some(false), "{bad:?}");
    // An actual incremental metadata revision; its bytes are not covered by the prior CMS.
    let mut inc = lopdf::IncrementalDocument::load(&target)?;
    let info = inc.new_document.add_object(
        lopdf::dictionary! {"Title"=>lopdf::Object::string_literal("Later unsigned revision")},
    );
    inc.new_document.trailer.set("Info", info);
    let updated = out.join("later-revision.pdf");
    inc.save(&updated)?;
    open(&w, 4, &updated);
    let historical = verify(&w, 4)?;
    assert_eq!(
        (historical[0].integrity, historical[0].whole_file),
        (Some(true), Some(false)),
        "{historical:?}"
    );
    // Replacing this independent QA input must never produce a current-view verdict.
    let replaced = out.join("external-change.pdf");
    fs::copy(&target, &replaced)?;
    open(&w, 5, &replaced);
    fs::write(&replaced, &original)?;
    assert!(verify(&w, 5).unwrap_err().contains("变化"));
    Ok(())
}
