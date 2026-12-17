use super::*;
use encoding_rs::{BIG5, GB18030, UTF_8};
use std::{
    fs,
    io::{Cursor, Write},
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn text(book: &Book) -> String {
    let mut out = String::new();
    let mut offset = 0;
    for (i, block) in book.blocks.iter().enumerate() {
        if i > 0 && !block.continuation {
            out.push('\n');
            offset += 1;
        }
        assert_eq!(block.offset, offset);
        out.push_str(&block.text);
        offset += block.text.chars().count();
    }
    out
}

#[test]
fn txt_detect_and_manual_correction_leave_the_source_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("海岸.TXT");
    for (encoding, name, sample) in [
        (UTF_8, "UTF-8", "潮水有信。The tide always returns. 🌊"),
        (
            GB18030,
            "GB18030",
            "简体中文。小船沿着潮水的方向驶向远方，鱼群跟着它游过码头。𠀀",
        ),
        (
            BIG5,
            "Big5",
            "繁體中文。黃昏時分，燈塔的光穿過海霧，照亮了遠處的帆船。",
        ),
    ] {
        let source = format!("第一章　潮汐\r\n\r\n　　{}\r\n", sample.repeat(8));
        let (bytes, _, errors) = encoding.encode(&source);
        assert!(!errors);
        fs::write(&path, &bytes).unwrap();
        let book = load(&path, "自动").unwrap();
        assert_eq!(book.encoding, name);
        assert_eq!(book.toc.len(), 1);
        assert_eq!(book.toc[0].title, "第一章　潮汐");
        assert_eq!(text(&book), source.replace("\r\n", "\n"));
        if encoding != UTF_8 {
            let wrong = load(&path, "UTF-8").unwrap();
            assert!(!wrong.warnings.is_empty());
            assert_eq!(text(&load(&path, name).unwrap()), text(&book));
        }
        assert_eq!(fs::read(&path).unwrap(), bytes.as_ref());
    }
}

#[test]
fn long_paragraph_has_no_fake_newlines_or_headings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("夏日.txt");
    let paragraph = "“一场雨，落了整个夏天。”A summer rain. ".repeat(1000);
    fs::write(&path, format!("\u{feff}{paragraph}")).unwrap();
    let book = load(&path, "自动").unwrap();
    assert!(book.toc.is_empty() && book.blocks.len() > 20);
    assert!(
        book.blocks[1..]
            .iter()
            .all(|b| b.continuation && !b.text.starts_with(['，', '。', '”']))
    );
    assert_eq!(text(&book), paragraph);
}

// One two-resource publication, with manifest order deliberately opposite to
// the spine. Exercise ID fragments inside paragraphs, not just chapter links.
pub(crate) fn write_epub(path: &Path, metadata: &str, navigation: &str, extra: &str) {
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
    let mut write = |name: &str, body: &str| {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    };
    write("mimetype", "application/epub+zip");
    write(
        "META-INF/container.xml",
        r#"<container><rootfiles><rootfile full-path="Book/book.opf"/></rootfiles></container>"#,
    );
    write(
        "Book/book.opf",
        &format!(
            r#"<package xmlns="http://www.idpf.org/2007/opf">
      <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
        <dc:title>潮汐图志</dc:title><dc:creator>许川</dc:creator><dc:subject>自然</dc:subject>
        {metadata}
      </metadata>
      <manifest>
        <item id="b" href="text/dusk.xhtml"/>
        <item id="a" href="text/dawn.xhtml"/>
        <item id="cover" href="images/blue%20sea.png" properties="cover-image"/>
        <item id="nav" href="nav.xml" properties="nav"/>
        <item id="extra" href="notes.xhtml" media-type="application/xhtml+xml"/>
      </manifest>
      <spine><itemref idref="a"/><itemref idref="b"/></spine>
      </package>"#
        ),
    );
    write("Book/nav.xml", navigation);
    write(
        "Book/notes.xhtml",
        r#"<html><body><p id="more">补充说明</p></body></html>"#,
    );
    write(
        "Book/text/dawn.xhtml",
        &format!(
            r#"
        <!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml"><body>
        <h1>晨渡</h1><p>水面有<strong>微光</strong>。<a id="ref" href="dusk.xhtml#note">〔注〕</a></p>
        <img src="../images/blue%20sea.png"/><p>云里有<em>一只白鹭</em>。</p>{extra}</body></html>"#
        ),
    );
    write(
        "Book/text/dusk.xhtml",
        r#"<html><body><h2>归帆</h2>
        <aside id="note">潮间带。<a href="dawn.xhtml#ref">返回</a></aside>
        </body></html>"#,
    );
    zip.start_file("Book/images/blue sea.png", SimpleFileOptions::default())
        .unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(12, 8)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    zip.write_all(png.get_ref()).unwrap();
    zip.finish().unwrap();
}

#[test]
fn epub_body_precedes_toc_and_preserves_emphasis_cover_and_bidirectional_footnote() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.epub");
    let nav = r#"<nav xmlns:epub="http://www.idpf.org/2007/ops" epub:type="toc"><ol>
               <li><a href="text/dawn.xhtml">上篇</a>
                 <ol><li><a href="text/dusk.xhtml#note">注释</a></li></ol></li></ol></nav>"#;
    write_epub(&path, "", nav, "");
    let before = fs::read(&path).unwrap();
    let meta = catalog_metadata(&path).unwrap();
    assert_eq!(meta.author, "许川");
    assert_eq!(meta.title, "潮汐图志");
    assert_eq!(meta.categories, ["自然"]);
    assert!(meta.cover.is_none());
    assert!(metadata(&path).unwrap().cover.is_some());
    let (book, toc) = read_body(&path, "自动").unwrap();
    assert!(book.warnings.is_empty());
    assert_eq!(book.toc[0].title, "晨渡");
    assert_eq!(book.blocks[0].heading, 1);
    assert_eq!(book.blocks[1].text, "水面有微光。〔注〕");
    assert_eq!(book.blocks[1].offset, 3);
    assert!(book.blocks[1].spans[0].bold);
    assert_eq!(book.blocks[1].spans[0].range, 3..5);
    assert_eq!(book.blocks[2].image_size, [12, 8]);
    assert!(Arc::ptr_eq(
        book.cover.as_ref().unwrap(),
        book.blocks[2].image.as_ref().unwrap()
    ));
    assert!(book.blocks[3].spans[0].italic);
    assert_eq!(book.blocks[4].text, "归帆");
    assert_eq!(book.blocks[4].offset, 0);
    assert_eq!(book.blocks[4].resource.as_ref(), "Book/text/dusk.xhtml");
    let notes = Pos { block: 5, ch: 0 };
    assert_eq!(book.blocks[1].spans[1].link, Some(notes));
    assert_eq!(book.blocks[5].spans[0].link, Some(Pos { block: 1, ch: 6 }));
    let nav = toc.unwrap()();
    assert_eq!(nav[0].title, "上篇");
    assert_eq!(nav[1].level, 1);
    assert_eq!(nav[1].pos, notes);
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn ncx_links_are_local_and_missing_images_keep_readable_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.epub");
    let nav = r#"<ncx><navMap><navPoint><navLabel><text>晨间</text></navLabel>
        <content src="text/dawn.xhtml"/><navPoint><navLabel><text>傍晚</text></navLabel>
        <content src="text/dusk.xhtml"/></navPoint></navPoint></navMap></ncx>"#;
    write_epub(
        &path,
        "",
        nav,
        r#"
        <p><a href="https://example.invalid/page">外部</a></p>
        <img src="missing.png" alt="港口"/><img src="//external.invalid/img"/>
        <script>not content</script><iframe>not content</iframe>"#,
    );
    let book = load(&path, "").unwrap();
    assert!(!book.warnings.is_empty());
    assert_eq!(book.toc[1].title, "傍晚");
    assert_eq!(book.toc[1].level, 1);
    assert!(book.blocks[4].spans.is_empty());
    assert_eq!(book.blocks[5].text, "港口");
    assert_eq!(book.blocks[6].text, "归帆");
    for href in [
        "../file",
        "%2e%2e/file",
        "//remote/path",
        "https://remote/path",
        "file:///C:/file",
        r"C:\file",
        "javascript:void(0)",
    ] {
        assert!(epub::resolve("book.opf", href).is_none());
    }
}

#[test]
fn cannot_load_broken_zip_or_fixed_layout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.epub");
    fs::write(&path, "not an archive").unwrap();
    assert!(load(&path, "").unwrap_err().contains("压缩包"));
    write_epub(
        &path,
        r#"<meta property="rendition:layout">pre-paginated</meta>"#,
        "",
        "",
    );
    assert!(load(&path, "").unwrap_err().contains("固定版式"));
}

#[test]
fn linked_endnotes_survive_soft_splitting_and_drm_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.epub");
    let words = "长段落，有句读。".repeat(300);
    let paragraph = format!(
        r#"<p><a href="../notes.xhtml#more"><span style="font-style:italic">{words}</span></a></p>"#
    );
    write_epub(&path, "", "", &paragraph);
    let book = load(&path, "").unwrap();
    let note = book.blocks.len() - 1;
    assert_eq!(book.blocks[note].text, "补充说明");
    assert_eq!(book.blocks[note - 2].text, "归帆");
    let chunks = &book.blocks[4..note - 2];
    assert!(chunks.len() >= 2);
    for block in chunks {
        assert!(block.spans[0].italic);
        assert_eq!(block.spans[1].link, Some(Pos { block: note, ch: 0 }));
        assert_eq!(block.spans[1].range, 0..block.text.chars().count());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut z = ZipWriter::new_append(file).unwrap();
    z.start_file("META-INF/encryption.xml", SimpleFileOptions::default())
        .unwrap();
    z.write_all(br#"<encryption><EncryptedData><EncryptionMethod Algorithm="aes"/></EncryptedData></encryption>"#).unwrap();
    z.finish().unwrap();
    assert!(load(&path, "").unwrap_err().contains("DRM"));
}

#[test]
#[ignore = "prepare the original acceptance corpus with python scripts/m10_fixtures.py"]
fn generated_multiformat_fixtures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".cache/multi");
    let fixtures = root.join("fixtures");
    for (folder, encoding) in [("北岸", "Big5"), ("南岸", "GB18030")] {
        let book = load(&fixtures.join(folder).join("渡口来信.txt"), "自动").unwrap();
        assert_eq!(book.encoding, encoding);
        assert!(book.warnings.is_empty());
        assert!(book.blocks[0].text.ends_with(folder));
    }
    let novel = fixtures.join("潮汐来信.txt");
    let book = load(&novel, "自动").unwrap();
    assert_eq!(book.toc.len(), 80);
    assert_eq!(
        text(&book),
        fs::read_to_string(novel).unwrap().replace("\r\n", "\n")
    );
    let book = load(&fixtures.join("潮汐图志.epub"), "").unwrap();
    assert!(book.warnings.is_empty());
    assert_eq!(book.toc.len(), 4);
    assert_eq!(book.toc[3].level, 1);
    assert!(
        book.blocks[2]
            .spans
            .iter()
            .any(|s| s.link == Some(book.toc[3].pos))
    );
    assert_eq!(book.blocks[3].image_size, [800, 240]);
    let damaged = load(&root.join("negative/缺图.epub"), "").unwrap();
    assert!(!damaged.warnings.is_empty() && damaged.blocks.len() > 4);
}
