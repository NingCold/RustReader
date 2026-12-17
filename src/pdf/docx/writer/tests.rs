use super::*;
use std::{io::Read, path::Path};

fn span(s: &str, sz: f32, b: bool, i: bool) -> Run {
    Run {
        text: s.into(),
        size: sz,
        bold: b,
        italic: i,
    }
}
fn para(s: &str, sz: f32, bold: bool, gap: f32) -> Block {
    Block::Paragraph(Paragraph {
        runs: vec![span(s, sz, bold, false)],
        first_line: 0.,
        align: Align::Left,
        left: 0.,
        before: gap,
    })
}
fn chart() -> Vec<u8> {
    let (w, h) = (240usize, 60usize);
    let mut pixels = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let bar = [10, 29, 22, 44, 36, 51][x / 40];
            pixels.extend_from_slice(if x % 40 < 32 && y >= h - bar {
                &[21, 111, 119]
            } else {
                &[230, 239, 237]
            });
        }
    }
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    png
}
fn page(w: f32, h: f32, blocks: Vec<Block>) -> Page {
    Page {
        width: w,
        height: h,
        margins: [30., 32., 30., 28.],
        blocks,
    }
}
fn fixture(path: &Path) -> NamedTempFile {
    let mut w = Writer::new(NamedTempFile::new_in(path).unwrap()).unwrap();
    w.push(page(
        360.,
        430.,
        vec![
            para("档案交接记录", 24., true, 0.),
            Block::Paragraph(Paragraph {
                runs: vec![
                    span("River & Lake", 12., true, false),
                    span("  /  R&D <Q2>", 12., false, true),
                ],
                left: 0.,
                first_line: 0.,
                before: 10.,
                align: Align::Left,
            }),
            Block::Columns {
                widths: [136., 144.],
                gutter: 20.,
                before: 14.,
                left: vec![
                    para("收件方", 13., true, 0.),
                    para("上海档案室", 11., false, 5.),
                    para("Deliver by Friday.", 11., false, 6.),
                ],
                right: vec![
                    para("Reference", 13., true, 0.),
                    para("Batch 2048", 11., false, 5.),
                    para("签收后归档。", 11., false, 6.),
                ],
            },
        ],
    ))
    .unwrap();
    w.push(page(
        430.,
        310.,
        vec![
            para("Delivery summary", 20., true, 0.),
            Block::Image(Picture {
                png: chart(),
                width: 180.,
                height: 45.,
                left: 12.,
                before: 10.,
            }),
            para("图 1 · 六次交付 / six deliveries", 11., false, 6.),
        ],
    ))
    .unwrap();
    w.push(page(360., 430., vec![])).unwrap();
    w.push(page(
        360.,
        430.,
        vec![para("End of record · 完", 14., false, 0.)],
    ))
    .unwrap();
    w.finish().unwrap()
}
fn xml(zip: &mut zip::ZipArchive<NamedTempFile>, part: &str) -> String {
    let mut xml = String::new();
    zip.by_name(part).unwrap().read_to_string(&mut xml).unwrap();
    xml
}
#[test]
fn package_contains_editable_sections_columns_and_embedded_image() {
    let dir = tempfile::tempdir().unwrap();
    let f = fixture(dir.path());
    let mut z = zip::ZipArchive::new(f).unwrap();
    let body = xml(&mut z, "word/document.xml");
    assert_eq!(body.matches("<w:sectPr>").count(), 4);
    assert_eq!(body.matches("<w:tbl>").count(), 1);
    let ordered = [
        "档案交接记录",
        "River &amp; Lake",
        "R&amp;D &lt;Q2&gt;",
        "收件方",
        "Reference",
        "Delivery summary",
        "<w:drawing>",
        "图 1",
        "End of record",
    ];
    assert!(
        ordered
            .windows(2)
            .all(|p| body.find(p[0]).unwrap() < body.find(p[1]).unwrap())
    );
    assert!(body.ends_with("</w:sectPr></w:body></w:document>"));
    assert!(
        body.contains("w:orient=\"landscape\"")
            && body.contains("<w:b/>")
            && body.contains("<w:i/>")
    );
    let rels = xml(&mut z, "word/_rels/document.xml.rels");
    assert!(rels.contains("Target=\"media/image1.png\""));
    let mut png = vec![];
    z.by_name("word/media/image1.png")
        .unwrap()
        .read_to_end(&mut png)
        .unwrap();
    assert_eq!(png, chart());
}
#[test]
fn push_errors_cannot_publish_truncated_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Writer::new(NamedTempFile::new_in(dir.path()).unwrap()).unwrap();
    w.push(page(360., 430., vec![para("valid", 12., false, 0.)]))
        .unwrap();
    assert!(
        w.push(page(360., 430., vec![para("bad\u{b}text", 12., false, 0.)]))
            .is_err()
    );
    assert!(w.finish().is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn first_line_and_hanging_indent_are_not_applied_to_all_lines() {
    for (inset, expected) in [
        (12., r#"w:left="400" w:firstLine="240""#),
        (-9., r#"w:left="400" w:hanging="180""#),
    ] {
        let p = Paragraph {
            runs: vec![span("段落", 11., false, false)],
            align: Align::Left,
            left: 20.,
            before: 0.,
            first_line: inset,
        };
        let p = markup::paragraph(p, 0.).unwrap();
        let mut bytes = vec![];
        p.write(&mut bytes, "").unwrap();
        assert!(std::str::from_utf8(&bytes).unwrap().contains(expected));
    }
}

#[test]
#[ignore = "set RUSTREADER_DOCX_PROOF to a fresh DOCX path for an independent renderer"]
fn emit_word_fixture() {
    let path = std::path::PathBuf::from(std::env::var_os("RUSTREADER_DOCX_PROOF").unwrap());
    fixture(path.parent().unwrap())
        .persist_noclobber(path)
        .unwrap();
}
