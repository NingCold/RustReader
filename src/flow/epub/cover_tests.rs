use super::*;
use std::io::Write;
use zip::{ZipWriter, write::SimpleFileOptions};

/// Distinct colors let these tests check the actual image, not just its presence.
fn cover_pixel(metadata_xml: &str, items: &str, guide: &str) -> Option<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("暮潮.epub");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let mut write = |name: &str, body: &[u8]| {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
    };
    write(
        "META-INF/container.xml",
        br#"<container><rootfile full-path="book/book.opf"/></container>"#,
    );
    write(
        "book/book.opf",
        format!(
            r#"<package><metadata>{metadata_xml}</metadata>
        <manifest><item id="text" href="chapter.xhtml"/>{items}</manifest>
        <spine><itemref idref="text"/></spine>{guide}</package>"#
        )
        .as_bytes(),
    );
    write(
        "book/chapter.xhtml",
        br#"<html><body><p>One</p><img src="a.png"/></body></html>"#,
    );
    write(
        "book/text/start.xhtml",
        br#"<html><body><svg xmlns:xlink="http://www.w3.org/1999/xlink">
           <image xlink:href="../b.png"/></svg></body></html>"#,
    );
    for (file, value) in [("a.png", 10), ("b.png", 20), ("COVER.PNG", 30)] {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(2, 3, image::Rgb([value, 0, 0]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        write(&format!("book/{file}"), out.get_ref());
    }
    write("book/broken.png", b"invalid");
    zip.finish().unwrap();
    assert!(metadata(&path, false).unwrap().cover.is_none());
    let png = metadata(&path, true).unwrap().cover?;
    Some(
        image::load_from_memory(&png)
            .unwrap()
            .to_rgb8()
            .get_pixel(0, 0)[0],
    )
}

#[test]
fn declared_covers_win_over_legacy_and_named_resources() {
    let legacy = r#"<meta name="cover" content="old"/>"#;
    let items = r#"<item id="art" properties="cover-image" href="a.png"/>
                   <item id="old" href="b.png"/><item id="fallback" href="COVER.PNG"/>"#;
    assert_eq!(cover_pixel(legacy, items, ""), Some(10));
    assert_eq!(
        cover_pixel(legacy, &items.replace("a.png", "broken.png"), ""),
        Some(20)
    );
    let guide = r#"<guide><reference type="cover" href="text/start.xhtml"/></guide>"#;
    assert_eq!(
        cover_pixel("", &items.replace("a.png", "missing.png"), guide),
        Some(20)
    );
}

#[test]
fn conventional_names_are_local_and_never_guess_from_an_illustration() {
    assert_eq!(
        cover_pixel("", r#"<item id="i" href="COVER.PNG"/>"#, ""),
        Some(30)
    );
    assert_eq!(
        cover_pixel("", r#"<item id="cover" href="text/start.xhtml"/>"#, ""),
        Some(20)
    );
    let ordinary = r#"<item id="art" href="a.png"/><item id="page" href="text/start.xhtml"/>
                      <item id="cover" href="https://example.invalid/COVER.PNG"/>"#;
    assert_eq!(cover_pixel("", ordinary, ""), None);
}
