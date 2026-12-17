use super::*;
use lopdf::{Document, Object, Stream, dictionary};
use std::error::Error;

// Independent of the large layout fixture. Each byte stream describes a real
// painted page: this exercises PDFium's Tr, paint order, geometry and image API.
fn guard_fixture() -> Result<Vec<u8>, Box<dyn Error>> {
    let mut d = Document::with_version("1.7");
    let font =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let pixels = (0..256)
        .map(|n| if n / 16 % 4 == 0 { 60 } else { 240 })
        .collect();
    let image = d.add_object(Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>16,"Height"=>16,
        "ColorSpace"=>"DeviceGray","BitsPerComponent"=>8},
        pixels,
    ));
    let tree = d.new_object_id();
    let group=d.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),400.into(),480.into()],"Resources"=>dictionary!{}},b".2 .2 .8 rg 80 60 m 300 80 l 220 310 l h f".to_vec()));
    let content = [
        "q 400 0 0 480 0 0 cm /Im Do Q BT /F 12 Tf 50 22 Td (Page 1) Tj ET",
        "BT /F 16 Tf 40 380 Td (Visible copy) Tj 0 -50 Td 3 Tr (NEVER PUBLISH) Tj ET",
        "BT /F 18 Tf 40 380 Td (COVERED CONTENT) Tj ET 0 g 35 374 220 25 re f",
        "BT /F 18 Tf 40 420 Td (Chart) Tj ET 0 .35 .7 rg 80 100 m 280 110 l 320 280 l 130 250 l h f",
        "BT /F 18 Tf 40 420 Td (Usable note) Tj ET .6 G .4 w 40 400 m 330 400 l S",
        "BT /F 16 Tf 3 Tr 45 250 Td (Real OCR text) Tj 0 185 Td (PRIVATE ORPHAN) Tj ET q 400 0 0 390 0 0 cm /Im Do Q",
        "BT /F 16 Tf 3 Tr 45 250 Td (HIDDEN BY THE BOX) Tj ET q 400 0 0 480 0 0 cm /Im Do Q 0 g 40 246 220 22 re f",
        "BT /F 18 Tf 40 420 Td (Grouped chart) Tj ET /G Do",
    ];
    let mut kids = Vec::new();
    for c in content {
        let id = d.add_object(Stream::new(dictionary! {}, c.as_bytes().to_vec()));
        let page=d.add_object(dictionary!{"Type"=>"Page","Parent"=>tree,
            "MediaBox"=>vec![0.into(),0.into(),400.into(),480.into()],"Contents"=>id,
            "Resources"=>dictionary!{"Font"=>dictionary!{"F"=>font},"XObject"=>dictionary!{"Im"=>image,"G"=>group}}});
        kids.push(Object::Reference(page));
    }
    d.objects.insert(
        tree,
        dictionary! {"Type"=>"Pages","Count"=>kids.len() as i64,"Kids"=>kids}.into(),
    );
    let catalog = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>tree});
    d.trailer.set("Root", catalog);
    let mut bytes = vec![];
    d.save_to(&mut bytes)?;
    Ok(bytes)
}
fn text(page: Page) -> String {
    page.blocks
        .into_iter()
        .map(|b| match b {
            Block::Paragraph(p) => p.runs.into_iter().map(|r| r.text).collect::<String>(),
            Block::Image(_) => "[unexpected image]".to_owned(),
            Block::Columns { .. } => "[unexpected columns]".to_owned(),
        })
        .collect()
}
#[test]
#[ignore = "run alone with the controlled native PDFium runtime"]
fn visible_content_only_on_actual_pdfs() -> Result<(), Box<dyn Error>> {
    let pdf = Pdfium::new(Pdfium::bind_to_library(crate::pdf::runtime_path()?)?);
    let doc = pdf.load_pdf_from_byte_vec(guard_fixture()?, None)?;
    let build = |i| {
        let p = doc.pages().get(i).unwrap();
        extract(&doc, &p)
    };
    assert!(build(0).unwrap_err().contains("强制整页 OCR"));
    assert_eq!(text(build(1)?), "Visible copy");
    assert!(build(2).unwrap_err().contains("遮盖"));
    assert!(build(3).unwrap_err().contains("矢量"));
    assert_eq!(text(build(4)?), "Usable note");
    assert_eq!(text(build(5)?), "Real OCR text");
    assert!(build(6).unwrap_err().contains("遮盖"));
    assert!(build(7).unwrap_err().contains("矢量"));
    Ok(())
}
