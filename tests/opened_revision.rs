//! Exercises the real PDF owner without a window or a user document.
use lopdf::{
    Document, EncryptionState, EncryptionVersion, Object, Permissions, Stream, dictionary,
};
use rustreader::{
    editing::{AnnotationKind, EditAction, FileStamp, SaveTarget},
    model::RenderKey,
    pdf::worker::{OpenRequest, PdfWorker, WorkerEvent},
};
use std::{error::Error, fs, path::Path, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn document(word: &str) -> Document {
    let mut doc = Document::with_version("1.7");
    let root = doc.new_object_id();
    let font =
        doc.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let kids = (0..2).map(|_| {
        let contents = doc.add_object(Stream::new(dictionary!{},format!("BT /F1 14 Tf 30 80 Td ({word}) Tj ET").into_bytes()));
        Object::Reference(doc.add_object(dictionary!{"Type"=>"Page","Parent"=>root,"MediaBox"=>vec![0.into(),0.into(),300.into(),300.into()],"Contents"=>contents,"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}}))
    }).collect::<Vec<_>>();
    doc.objects.insert(
        root,
        dictionary! {"Type"=>"Pages","Count"=>2,"Kids"=>kids}.into(),
    );
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    doc.trailer.set("Root", catalog);
    doc.trailer
        .set("ID", vec![Object::string_literal("0123456789abcdef"); 2]);
    doc
}

fn bytes(mut doc: Document) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    doc.save_to(&mut data)?;
    Ok(data)
}
fn event(w: &PdfWorker) -> Result<WorkerEvent> {
    match w.events.recv_timeout(Duration::from_secs(30))? {
        WorkerEvent::Unavailable(e)
        | WorkerEvent::RenderFailed { message: e, .. }
        | WorkerEvent::OpenFailed { message: e, .. } => Err(e.into()),
        other => Ok(other),
    }
}
fn open(w: &PdfWorker, path: &Path, password: Option<&str>) -> Result<()> {
    w.open(OpenRequest {
        id: 1,
        path: path.into(),
        password: password.map(str::to_owned),
    });
    assert!(matches!(event(w)?, WorkerEvent::Opened { id: 1, .. }));
    Ok(())
}
fn text(w: &PdfWorker, page: usize) -> Result<String> {
    w.render(1, &[RenderKey { page, width: 300 }]);
    let WorkerEvent::Rendered { text, .. } = event(w)? else {
        panic!("expected rendered page")
    };
    Ok(text?.glyphs.iter().map(|g| g.character).collect::<String>())
}
fn note() -> EditAction {
    EditAction::Add {
        page: 0,
        kind: AnnotationKind::Note,
        boxes: vec![[0.4, 0.4, 0.45, 0.45]],
        color: [255, 200, 70],
        comment: "only new version".into(),
    }
}

#[test]
#[ignore = "requires the project's pinned PDFium 8125 DLL"]
fn same_stamp_replacement_or_in_place_write_requires_reload() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (a, b) = (bytes(document("VERSION A"))?, bytes(document("VERSION B"))?);
    assert_eq!(a.len(), b.len());
    let w = PdfWorker::start(eframe::egui::Context::default());
    let req = w.requests();
    for (n, replace) in [true, false].into_iter().enumerate() {
        let path = dir.path().join(format!("{n}.pdf"));
        fs::write(&path, &a)?;
        let stamp = FileStamp::read(&path)?.unwrap();
        open(&w, &path, None)?;
        assert_eq!(text(&w, 0)?, "VERSION A");
        let stage = if replace {
            dir.path().join("incoming.pdf")
        } else {
            path.clone()
        };
        fs::write(&stage, &b)?;
        fs::File::options()
            .write(true)
            .open(&stage)?
            .set_modified(stamp.modified)?;
        if replace {
            fs::rename(&stage, &path)?;
        }
        assert_eq!(FileStamp::read(&path)?, Some(stamp));
        // Page 2 was never rendered: native lazy reads must still use revision A.
        assert_eq!(text(&w, 1)?, "VERSION A");
        for apply in [false, true] {
            if apply {
                req.edit(1, note());
            } else {
                req.prepare_edit(1);
            }
            let WorkerEvent::EditReady {
                result, changed, ..
            } = event(&w)?
            else {
                panic!("expected refusal")
            };
            assert!(!changed);
            assert!(result.unwrap_err().contains("重新加载"));
        }
        assert_eq!(fs::read(&path)?, b);
        if !replace {
            // A same-stamp non-PDF must be rejected as a changed source, not
            // parsed in the original tab as a supposedly damaged open document.
            let time = fs::metadata(&path)?.modified()?;
            fs::write(&path, vec![b'x'; b.len()])?;
            fs::File::options()
                .write(true)
                .open(&path)?
                .set_modified(time)?;
            req.prepare_edit(1);
            let WorkerEvent::EditReady {
                result, changed, ..
            } = event(&w)?
            else {
                panic!("expected conflict")
            };
            assert!(!changed && result.unwrap_err().contains("重新加载"));
            fs::write(&path, &b)?;
        }
        open(&w, &path, None)?;
        assert_eq!(text(&w, 0)?, "VERSION B");
        req.edit(1, note());
        let WorkerEvent::EditReady {
            result, changed, ..
        } = event(&w)?
        else {
            panic!("expected accepted edit")
        };
        assert!(changed && result?.dirty);
        let copy = dir.path().join(format!("saved-{n}.pdf"));
        req.save(
            1,
            SaveTarget::As {
                path: copy.clone(),
                expected: None,
            },
        );
        let WorkerEvent::Saved { result, .. } = event(&w)? else {
            panic!("expected saved copy")
        };
        assert_eq!(result?, copy);
        open(&w, &copy, None)?;
        assert_eq!(text(&w, 0)?, "VERSION B");
        req.prepare_edit(1);
        let WorkerEvent::EditReady { result, .. } = event(&w)? else {
            panic!("expected editable copy")
        };
        assert_eq!(result?.annotations[0].comment, "only new version");
        assert_eq!(fs::read(&path)?, b);
    }
    // A protected file still opens for reading, without becoming an editable
    // plaintext snapshot. An existing signature structure remains read-only.
    let path = dir.path().join("restricted.pdf");
    let mut locked = document("RESTRICTED");
    let state = EncryptionState::try_from(EncryptionVersion::V2 {
        document: &locked,
        owner_password: "owner",
        user_password: "reader",
        key_length: 128,
        permissions: Permissions::empty(),
    })?;
    locked.encrypt(&state)?;
    fs::write(&path, bytes(locked)?)?;
    open(&w, &path, Some("reader"))?;
    req.prepare_edit(1);
    let WorkerEvent::EditReady { result, .. } = event(&w)? else {
        panic!("expected protected refusal")
    };
    assert!(result.unwrap_err().contains("只读"));
    let path = dir.path().join("signature.pdf");
    let mut signed = document("SIGNED STRUCTURE");
    let sig = signed.add_object(dictionary! {"Type"=>"Sig"});
    let field = signed
        .add_object(dictionary! {"FT"=>"Sig","T"=>Object::string_literal("Approval"),"V"=>sig});
    signed.catalog_mut()?.set(
        "AcroForm",
        dictionary! {"Fields"=>vec![Object::Reference(field)]},
    );
    fs::write(&path, bytes(signed)?)?;
    open(&w, &path, None)?;
    req.prepare_edit(1);
    let WorkerEvent::EditReady { result, .. } = event(&w)? else {
        panic!("expected signed refusal")
    };
    assert!(result.unwrap_err().contains("签名"));
    Ok(())
}
