use super::*;
use std::fs;

#[test]
fn private_spool_has_the_opened_bytes_until_the_last_reader_drops() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let spooldir = dir.path().join("private");
    fs::create_dir(&spooldir)?;
    let path = dir.path().join("source");
    fs::write(&path, b"original version")?;
    let snapshot = Snapshot::copy(
        &mut File::open(&path)?,
        4,
        tempfile::spooled_tempfile_in(4, &spooldir),
    )
    .expect("disk spool");
    assert!(matches!(&snapshot.0, Backing::Disk(_)));
    let mut reader = snapshot.reader()?;
    fs::write(&path, b"modified version")?;
    assert!(snapshot.matches(b"original version")?);
    assert!(!snapshot.matches(b"modified version")?);
    #[cfg(windows)]
    {
        let tmp = fs::read_dir(&spooldir)?.next().unwrap()?.path();
        assert!(
            File::open(&tmp).is_err(),
            "anonymous temporary backing must be exclusive"
        );
    }
    drop(snapshot);
    reader.rewind()?;
    let mut displayed = Vec::new();
    reader.read_to_end(&mut displayed)?;
    assert_eq!(displayed, b"original version");
    drop(reader);
    assert_eq!(fs::read_dir(&spooldir)?.count(), 0);
    // A storage failure must not retry an arbitrarily large file in memory.
    let missing = spooldir.join("nonexistent");
    let failure = Snapshot::copy(
        &mut File::open(&path)?,
        4,
        tempfile::spooled_tempfile_in(4, missing),
    );
    assert!(matches!(failure, Err(CaptureError::Storage(_))));
    // An error reading the source after the spool has been created must
    // also drop the partial snapshot.
    let mut write_only = File::options().write(true).open(&path)?;
    assert!(matches!(
        Snapshot::copy(
            &mut write_only,
            4,
            tempfile::spooled_tempfile_in(4, &spooldir)
        ),
        Err(CaptureError::Source(_))
    ));
    assert_eq!(fs::read_dir(&spooldir)?.count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires the project's pinned PDFium 8125 DLL in an isolated test process"]
fn missing_spool_preserves_ordinary_reading_and_security_permissions()
-> Result<(), Box<dyn std::error::Error>> {
    use lopdf::{Document, EncryptionState, EncryptionVersion, Object, dictionary};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("input.pdf");
    let pdfium = Pdfium::new(Pdfium::bind_to_library(crate::pdf::runtime_path()?)?);
    let mut template = Document::with_version("1.7");
    let pages = template.new_object_id();
    let page = template.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),300.into(),350.into()],"Resources"=>dictionary!{}});
    template.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![Object::Reference(page)]}.into(),
    );
    let catalog = template.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    template.trailer.set("Root", catalog);
    template
        .trailer
        .set("ID", vec![Object::string_literal("0123456789abcdef"); 2]);
    for case in ["ordinary", "encrypted", "signature"] {
        let mut doc = template.clone();
        let password = if case == "encrypted" {
            Some("reader")
        } else {
            None
        };
        if let Some(pw) = password {
            let state = EncryptionState::try_from(EncryptionVersion::V2 {
                document: &doc,
                owner_password: "owner",
                user_password: pw,
                key_length: 128,
                permissions: Permissions::empty(),
            })?;
            doc.encrypt(&state)?;
        }
        if case == "signature" {
            let sig=doc.add_object(dictionary!{"Type"=>"Sig","Filter"=>"Adobe.PPKLite","SubFilter"=>"adbe.pkcs7.detached","ByteRange"=>vec![0.into(),100.into(),104.into(),50.into()],"Contents"=>Object::string_literal("xx")});
            let field = doc.add_object(
                dictionary! {"FT"=>"Sig","T"=>Object::string_literal("Approval"),"V"=>sig},
            );
            doc.catalog_mut()?.set(
                "AcroForm",
                dictionary! {"Fields"=>vec![Object::Reference(field)]},
            );
        }
        doc.save(&path)?;
        let bytes = fs::read(&path)?;
        let (native, access, source) = open_with_spool(
            &pdfium,
            File::open(&path)?,
            password,
            1,
            tempfile::spooled_tempfile_in(1, dir.path().join("does-not-exist")),
        )?;
        assert_eq!(native.pages().len(), 1);
        assert_eq!(native.pages().get(0)?.width().value, 300.);
        let msg = source.can_start_edit().unwrap_err();
        match case {
            "ordinary" => {
                assert!(matches!(source, Source::ReadingOnly(_)) && access.copy);
                assert!(msg.starts_with("无法核对文档版本，不能执行此操作。"));
                assert!(msg.contains("重新打开") && msg.contains("临时目录"));
                assert!(source.matches(&bytes).is_err());
                // Sole live mode must not deny write sharing on the original.
                let _writer = File::options().write(true).open(&path)?;
            }
            "encrypted" => {
                assert!(matches!(source, Source::Protected) && msg.contains("密码保护"));
                assert!(!access.copy && access.print_limit == 0);
            }
            _ => {
                assert!(matches!(source, Source::Signed(_)) && msg.contains("签名"));
                assert!(source.matches(&bytes)?);
            }
        }
    }
    Ok(())
}
