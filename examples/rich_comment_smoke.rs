//! Generated PDF, real edit transaction + native PDFium reopen, no private input.
use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use rustreader::{
    editing::{CommentFormat, EditAction as A, SaveTarget},
    pdf::{self, editing::session::EditSession},
};
use std::{
    error::Error,
    path::{Path, PathBuf},
};
type R<T> = Result<T, Box<dyn Error>>;
const XML: &str = r#"<?xml version="1.0"?><body xmlns="http://www.w3.org/1999/xhtml"><p><b>Original rich comment</b> RC-EXCLUSIVE-9751</p></body>"#;
const NEW: &str = "交接已确认 · Plain text verified";

fn fixture(path: &Path, variant: usize) -> R<()> {
    let mut d = Document::with_version("1.7");
    let pages = d.new_object_id();
    let page = d.new_object_id();
    let rich = match variant {
        0 => Object::Reference(d.add_object(Stream::new(dictionary! {}, XML.as_bytes().to_vec()))),
        1 => Object::string_literal(XML),
        2 | 3 => Object::Reference(d.add_object(Object::string_literal(XML))),
        _ => Object::Integer(73),
    };
    let note=d.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Text","Name"=>"Comment","P"=>page,
        "F"=>4,"Rect"=>vec![72.into(),655.into(),98.into(),681.into()],"C"=>vec![1.into(),0.8.into(),0.1.into()],
        "T"=>Object::string_literal("RustReader QA"),"Contents"=>Object::string_literal("Original plain fallback"),"RC"=>rich.clone()});
    let mut annots = vec![Object::Reference(note)];
    if variant == 3 {
        annots.push(d.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Text","P"=>page,"Rect"=>vec![150.into(),655.into(),176.into(),681.into()],"Contents"=>Object::string_literal("Second note"),"RC"=>rich}).into());
    }
    let font =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let body = d.add_object(Stream::new(
        dictionary! {},
        b"BT /F1 21 Tf 72 730 Td (Annotation review) Tj ET".to_vec(),
    ));
    d.objects.insert(page,dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),595.into(),792.into()],"Contents"=>body,"Annots"=>annots,"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}}.into());
    d.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}.into(),
    );
    let catalog = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", catalog);
    d.save(path)?;
    Ok(())
}
fn run(pdfium: &Pdfium, dir: &Path, variant: usize) -> R<()> {
    let input = dir.join("source.pdf");
    fixture(&input, variant)?;
    let mut s = EditSession::load(&input)?;
    let mut doc = pdfium.load_pdf_from_file(&input, None)?;
    let a = |revision, comment: &str| A::ConvertRichComment {
        page: 0,
        index: 0,
        revision,
        comment: comment.into(),
    };
    let state = s.snapshot(&doc, None)?;
    let initial = s.bytes()?;
    assert_eq!(state.annotations[0].comment, "Original plain fallback");
    assert!(
        s.apply(
            pdfium,
            &doc,
            A::Update {
                page: 0,
                index: 0,
                color: None,
                comment: Some("Unconfirmed".into())
            }
        )
        .is_err()
    );
    assert!(
        s.apply(pdfium, &doc, a(0, "Original plain fallback"))
            .is_err()
    );
    if variant == 4 {
        assert!(matches!(
            state.annotations[0].comment_format,
            CommentFormat::Unsupported(_)
        ));
        assert!(s.apply(pdfium, &doc, a(0, NEW)).is_err());
        assert_eq!(s.bytes()?, initial);
        return Ok(());
    }
    assert_eq!(state.annotations[0].comment_format, CommentFormat::Rich);
    doc = s
        .apply(
            pdfium,
            &doc,
            A::Update {
                page: 0,
                index: 0,
                color: Some([37, 122, 203]),
                comment: None,
            },
        )?
        .0;
    let color_state = s.snapshot(&doc, None)?;
    assert_eq!(
        color_state.annotations[0].comment_format,
        CommentFormat::Rich
    );
    assert!(s.apply(pdfium, &doc, a(0, NEW)).is_err());
    doc = s.apply(pdfium, &doc, a(color_state.revision, NEW))?.0;
    let state = s.snapshot(&doc, None)?;
    assert_eq!(
        (
            &state.annotations[0].comment,
            state.annotations[0].comment_format
        ),
        (&NEW.to_string(), CommentFormat::Plain)
    );
    let output = dir.join("converted.pdf");
    s.save(
        pdfium,
        SaveTarget::As {
            path: output.clone(),
            expected: None,
        },
    )?;
    let independent = pdfium.load_pdf_from_file(&output, None)?;
    assert_eq!(
        independent
            .pages()
            .get(0)?
            .annotations()
            .get(0)?
            .contents()
            .as_deref(),
        Some(NEW)
    );
    assert_eq!(
        std::fs::read(&output)?
            .windows(12)
            .any(|a| a == b"RC-EXCLUSIVE"),
        variant == 3
    );
    if variant == 3 {
        assert_eq!(state.annotations[1].comment_format, CommentFormat::Rich);
    }
    doc = s.apply(pdfium, &doc, A::Undo)?.0;
    let restored = s.snapshot(&doc, None)?;
    assert_eq!(restored.annotations[0].comment_format, CommentFormat::Rich);
    assert_eq!(restored.annotations[0].comment, "Original plain fallback");
    s.save(
        pdfium,
        SaveTarget::As {
            path: dir.join("restored.pdf"),
            expected: None,
        },
    )?;
    doc = s.apply(pdfium, &doc, A::Redo)?.0;
    assert_eq!(s.snapshot(&doc, None)?.annotations[0].comment, NEW);
    Ok(())
}
fn main() -> R<()> {
    let dst = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("new output directory required")?,
    );
    std::fs::create_dir(&dst)?;
    let pdfium = Pdfium::new(Pdfium::bind_to_library(pdf::runtime_path()?)?);
    run(&pdfium, &dst, 0)?;
    for v in 1..=4 {
        let tmp = tempfile::tempdir_in(&dst)?;
        run(&pdfium, tmp.path(), v)?;
    }
    println!(
        "Rich comment conversion, native reopen, shared payload, rejection, undo and redo verified."
    );
    Ok(())
}
