//! Static, archive-local EPUB 2/3. No temporary extraction, browser or network.
use super::*;
use image::{ImageFormat, ImageReader};
use roxmltree::{Document, Node, ParsingOptions};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io::{BufReader, Cursor, Read},
};
use zip::ZipArchive;

mod content;
#[cfg(test)]
mod cover_tests;

const MIB: u64 = 1024 * 1024;

#[derive(Clone)]
struct Picture {
    data: Arc<[u8]>,
    size: [u32; 2],
}

struct Archive {
    zip: ZipArchive<BufReader<File>>,
    remaining: u64,
    pictures: HashMap<String, Picture>,
}
impl Archive {
    fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("无法打开 EPUB：{e}"))?;
        let zip =
            ZipArchive::new(BufReader::new(file)).map_err(|_| "EPUB 压缩包已损坏或格式无效。")?;
        if zip.len() > 50_000 {
            return Err("EPUB 包含过多资源。".into());
        }
        Ok(Self {
            zip,
            remaining: 128 * MIB,
            pictures: HashMap::new(),
        })
    }
    fn bytes(&mut self, path: &str, limit: u64) -> Result<Vec<u8>, String> {
        let f = self
            .zip
            .by_name(path)
            .map_err(|_| format!("EPUB 资源缺失或受保护：{path}"))?;
        let limit = limit.min(self.remaining);
        if f.size() > limit {
            return Err(format!("EPUB 资源超过读取上限：{path}"));
        }
        let mut bytes = Vec::new();
        f.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| format!("无法读取 EPUB 资源：{path}"))?;
        if bytes.len() as u64 > limit {
            return Err(format!("EPUB 解压数据过大：{path}"));
        }
        self.remaining -= bytes.len() as u64;
        Ok(bytes)
    }
    fn xml(&mut self, path: &str, limit: u64) -> Result<String, String> {
        let bytes = self.bytes(path, limit)?;
        let enc = encoding_rs::Encoding::for_bom(&bytes).map_or(encoding_rs::UTF_8, |v| v.0);
        let (text, errors) = enc.decode_with_bom_removal(&bytes);
        if errors {
            return Err(format!("EPUB 文本编码无效：{path}"));
        }
        let mut text = text.into_owned();
        for (key, value) in [
            ("&nbsp;", "\u{a0}"),
            ("&mdash;", "—"),
            ("&hellip;", "…"),
            ("&ldquo;", "“"),
            ("&rdquo;", "”"),
        ] {
            if text.contains(key) {
                text = text.replace(key, value);
            }
        }
        Ok(text)
    }
    fn picture(&mut self, path: &str) -> Option<Picture> {
        if let Some(pic) = self.pictures.get(path) {
            return Some(pic.clone());
        }
        let bytes = self.bytes(path, 12 * MIB).ok()?;
        let (w, h) = ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        if w == 0 || h == 0 || w > 8192 || h > 8192 || u64::from(w) * u64::from(h) > 16_000_000 {
            return None;
        }
        let pic = Picture {
            data: bytes.into(),
            size: [w, h],
        };
        self.pictures.insert(path.to_owned(), pic.clone());
        Some(pic)
    }
    fn cover(&mut self, path: &str) -> Option<Picture> {
        let extension = path.rsplit('.').next()?.to_ascii_lowercase();
        if !matches!(extension.as_str(), "html" | "xhtml" | "htm" | "svg") {
            return self.picture(path);
        }
        // EPUB 2 guide references often identify a cover *page*.
        let source = self.xml(path, MIB).ok()?;
        let page = parse(&source).ok()?;
        let img = page
            .descendants()
            .find(|n| n.has_tag_name("img") || n.has_tag_name("image"))?;
        let href = img.attribute("src").or_else(|| attr(img, "href"))?;
        self.picture(&resolve(path, href)?)
    }
}

fn parse(xml: &str) -> Result<Document<'_>, String> {
    Document::parse_with_options(
        xml,
        ParsingOptions {
            // Accept the standard XHTML doctype but not entity declarations.
            allow_dtd: !xml.contains("<!ENTITY"),
            nodes_limit: 300_000,
            entity_resolver: None,
        },
    )
    .map_err(|e| format!("EPUB XML 格式错误：{e}"))
}

fn attr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}
fn token(n: Node<'_, '_>, key: &str, value: &str) -> bool {
    attr(n, key).is_some_and(|v| v.split_whitespace().any(|s| s == value))
}
fn label(n: Node<'_, '_>) -> String {
    n.descendants()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// URI paths always resolve inside the archive, not against the Windows cwd.
// Decode before validating so escaped "..", backslashes and schemes can't
// change how a resource is interpreted by a subsequent stage.
fn decode(s: &str) -> Option<String> {
    let mut bytes = s.as_bytes().iter().copied();
    let mut result = Vec::with_capacity(s.len());
    while let Some(b) = bytes.next() {
        result.push(if b == b'%' {
            let a = (bytes.next()? as char).to_digit(16)?;
            let b = (bytes.next()? as char).to_digit(16)?;
            (a * 16 + b) as u8
        } else {
            b
        });
    }
    String::from_utf8(result).ok()
}
pub(super) fn resolve(base: &str, href: &str) -> Option<String> {
    if href.len() > 4096 {
        return None;
    }
    let href = href.split(['?', '#']).next()?.trim();
    if href.is_empty() {
        return (!base.is_empty()).then(|| base.to_owned());
    }
    let path = decode(href)?;
    if path.starts_with('/') || path.contains([':', '\\', '#', '\0']) {
        return None;
    }
    let mut parts = base.split('/').collect::<Vec<_>>();
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

struct Package {
    meta: Metadata,
    spine: VecDeque<String>,
    linked: HashSet<String>,
    covers: Vec<String>,
    nav: Option<String>,
    ncx: Option<String>,
}

fn cover_name(name: &str) -> bool {
    [
        "cover",
        "cover-image",
        "coverimage",
        "cover_image",
        "coverpage",
        "cover-page",
        "cover_page",
        "封面",
    ]
    .iter()
    .any(|marker| name.eq_ignore_ascii_case(marker))
}

fn package(archive: &mut Archive, path: &Path) -> Result<Package, String> {
    let container = archive.xml("META-INF/container.xml", MIB)?;
    let container = parse(&container)?;
    let opf = container
        .descendants()
        .find(|n| n.has_tag_name("rootfile"))
        .and_then(|n| n.attribute("full-path"))
        .and_then(|p| resolve("", p))
        .ok_or("EPUB 缺少图书描述文件。")?;
    if archive
        .zip
        .index_for_name("META-INF/encryption.xml")
        .is_some()
    {
        let enc = archive.xml("META-INF/encryption.xml", MIB)?;
        let enc = parse(&enc)?;
        let mut methods = enc
            .descendants()
            .filter(|n| n.has_tag_name("EncryptionMethod"))
            .peekable();
        if methods.peek().is_none()
            || methods.any(|method| {
                !matches!(
                    method.attribute("Algorithm"),
                    Some("http://www.idpf.org/2008/embedding" | "http://ns.adobe.com/pdf/enc#RC")
                )
            })
        {
            return Err("暂不支持受 DRM 保护的 EPUB。".into());
        }
    }
    let source = archive.xml(&opf, 4 * MIB)?;
    let opf_doc = parse(&source)?;
    let root = opf_doc.root_element();
    if root.descendants().any(|n| {
        (n.attribute("property") == Some("rendition:layout")
            && n.text().map(str::trim) == Some("pre-paginated"))
            || token(n, "properties", "rendition:layout-pre-paginated")
            || (n.attribute("name") == Some("fixed-layout")
                && n.attribute("content") == Some("true"))
    }) {
        return Err("暂不支持固定版式 EPUB，请选择可重排电子书。".into());
    }
    let fields = |tag: &str| {
        root.children()
            .filter(|n| n.has_tag_name("metadata"))
            .flat_map(|n| n.children())
            .filter(|n| n.has_tag_name(tag))
            .map(label)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
    };
    let meta = Metadata {
        title: fields("title")
            .into_iter()
            .next()
            .unwrap_or_else(|| file_title(path)),
        author: fields("creator").join("、"),
        categories: fields("subject"),
        cover: None,
    };
    let mut manifest = HashMap::new();
    let mut linked = HashSet::new();
    let mut nav = None;
    let guide_cover = root
        .descendants()
        .find(|n| n.has_tag_name("reference") && token(*n, "type", "cover"))
        .and_then(|n| n.attribute("href"))
        .and_then(|href| resolve(&opf, href));
    let mut ncx = None;
    let cover_id = root
        .descendants()
        .find(|n| n.has_tag_name("meta") && n.attribute("name") == Some("cover"))
        .and_then(|n| n.attribute("content"));
    let mut declared_cover = None;
    let mut named_image = None;
    let mut named_page = None;
    for item in root.descendants().filter(|n| n.has_tag_name("item")) {
        let Some(id) = item.attribute("id") else {
            continue;
        };
        let Some(file) = item.attribute("href").and_then(|v| resolve(&opf, v)) else {
            continue;
        };
        if token(item, "properties", "nav") {
            nav = Some(file.clone());
        } else if matches!(
            item.attribute("media-type"),
            Some("application/xhtml+xml" | "text/html")
        ) {
            linked.insert(file.clone());
        }
        if token(item, "properties", "cover-image") {
            declared_cover = Some(file.clone());
        }
        // Some publishers omit the OPF declaration. Only trust a cover-specific
        // resource name or ID; a book's first illustration need not be its cover.
        if let Some((name, ext)) = file.rsplit('/').next().and_then(|s| s.rsplit_once('.'))
            && (cover_name(name) || cover_name(id))
        {
            match ext.to_ascii_lowercase().as_str() {
                "jpg" | "jpeg" | "png" => named_image = Some(file.clone()),
                "xhtml" | "html" | "htm" | "svg" => named_page = Some(file.clone()),
                _ => (),
            }
        }
        if item.attribute("media-type") == Some("application/x-dtbncx+xml") {
            ncx = Some(file.clone());
        }
        manifest.insert(id, file);
    }
    let spine = root
        .children()
        .find(|n| n.has_tag_name("spine"))
        .ok_or("EPUB 缺少阅读顺序。")?;
    if let Some(target) = spine.attribute("toc").and_then(|id| manifest.get(id)) {
        ncx = Some(target.clone());
    }
    let mut seen = HashSet::new();
    let spine = spine
        .children()
        .filter(|n| n.has_tag_name("itemref"))
        .filter_map(|n| n.attribute("idref"))
        .filter_map(|id| manifest.get(id))
        .filter(|path| seen.insert(*path))
        .cloned()
        .collect::<VecDeque<_>>();
    for file in &spine {
        linked.remove(file);
    }
    if spine.is_empty() {
        return Err("EPUB 未找到可阅读的章节。".into());
    }
    // Prefer explicit EPUB 3 and EPUB 2 declarations regardless of manifest
    // order. Bound fallback attempts to one candidate per source.
    let mut covers = Vec::new();
    let legacy_cover = cover_id.and_then(|id| manifest.get(id)).cloned();
    for file in [
        declared_cover,
        legacy_cover,
        guide_cover,
        named_image,
        named_page,
    ]
    .into_iter()
    .flatten()
    {
        if !covers.contains(&file) {
            covers.push(file);
        }
    }
    Ok(Package {
        meta,
        spine,
        linked,
        covers,
        nav,
        ncx,
    })
}

pub(super) fn metadata(path: &Path, with_cover: bool) -> Result<Metadata, String> {
    let mut archive = Archive::open(path)?;
    let Package {
        mut meta, covers, ..
    } = package(&mut archive, path)?;
    if with_cover
        && let Some(image) = covers
            .iter()
            .filter_map(|path| archive.cover(path))
            .find_map(|pic| image::load_from_memory(&pic.data).ok())
    {
        let mut out = Cursor::new(Vec::new());
        if image
            .thumbnail(300, 420)
            .write_to(&mut out, ImageFormat::Png)
            .is_ok()
        {
            meta.cover = Some(out.into_inner().into());
        }
    }
    Ok(meta)
}

/// Fragments and references can point forward to a later chapter.
#[derive(Default)]
struct Index {
    anchors: HashMap<String, Pos>,
    links: Vec<(usize, Range<usize>, String)>,
}
fn target(base: &str, href: &str) -> Option<String> {
    let path = resolve(base, href)?;
    if let Some((_, id)) = href.split_once('#')
        && !id.is_empty()
    {
        Some(format!("{path}#{}", decode(id)?))
    } else {
        Some(path)
    }
}
fn navigation(archive: &mut Archive, path: &str, index: &Index) -> Result<Vec<Chapter>, String> {
    let source = archive.xml(path, 4 * MIB)?;
    let doc = parse(&source)?;
    let mut toc = Vec::new();
    if let Some(nav) = doc.descendants().find(|n| {
        n.has_tag_name("nav") && (token(*n, "type", "toc") || token(*n, "role", "doc-toc"))
    }) {
        for a in nav.descendants().filter(|n| n.has_tag_name("a")) {
            if let Some(uri) = a.attribute("href").and_then(|href| target(path, href))
                && let Some(&pos) = index.anchors.get(&uri)
            {
                let level = a
                    .ancestors()
                    .filter(|n| n.has_tag_name("li"))
                    .count()
                    .saturating_sub(1);
                toc.push(Chapter {
                    title: label(a),
                    level,
                    pos,
                });
            }
        }
    } else {
        for point in doc.descendants().filter(|n| n.has_tag_name("navPoint")) {
            let heading = point.children().find(|n| n.has_tag_name("navLabel"));
            let uri = point
                .children()
                .find(|n| n.has_tag_name("content"))
                .and_then(|n| n.attribute("src"))
                .and_then(|s| target(path, s));
            if let (Some(title), Some(&pos)) =
                (heading, uri.and_then(|uri| index.anchors.get(&uri)))
            {
                let level = point
                    .ancestors()
                    .filter(|n| n.has_tag_name("navPoint"))
                    .count()
                    .saturating_sub(1);
                toc.push(Chapter {
                    title: label(title),
                    level,
                    pos,
                });
            }
        }
    }
    Ok(toc)
}

pub(super) fn read(path: &Path) -> Result<(Book, Option<ContentsTask>), String> {
    let mut archive = Archive::open(path)?;
    let Package {
        meta,
        mut spine,
        mut linked,
        covers,
        nav,
        ncx,
    } = package(&mut archive, path)?;
    let mut book = Book {
        title: meta.title,
        author: meta.author,
        categories: meta.categories,
        ..Default::default()
    };
    let mut index = Index::default();
    while let Some(resource) = spine.pop_front() {
        let first = index.links.len();
        if let Err(e) = content::chapter(&mut archive, &mut book, &mut index, &resource)
            && book.warnings.len() < 12
        {
            book.warnings.push(e);
        }
        // Endnotes can be manifest-only XHTML. Append referenced resources
        // once, after the spine; never enumerate or render arbitrary ZIP files.
        for (_, _, uri) in &index.links[first..] {
            let name = uri.split_once('#').map_or(uri.as_str(), |(name, _)| name);
            if let Some(path) = linked.take(name) {
                spine.push_back(path)
            }
        }
    }
    if book.blocks.is_empty() {
        return Err(book
            .warnings
            .into_iter()
            .next()
            .unwrap_or_else(|| "EPUB 没有可阅读的正文。".into()));
    }
    for (block, range, key) in index.links.drain(..) {
        if let Some(&pos) = index.anchors.get(&key) {
            book.blocks[block].spans.push(Span {
                range,
                link: Some(pos),
                ..Default::default()
            });
        }
    }
    book.cover = covers
        .iter()
        .find_map(|path| archive.cover(path))
        .map(|pic| pic.data);
    if nav.is_none() && ncx.is_none() {
        return Ok((book, None));
    }
    archive.pictures.clear();
    let contents = Box::new(move || {
        [nav, ncx]
            .into_iter()
            .flatten()
            .find_map(|path| {
                navigation(&mut archive, &path, &index)
                    .ok()
                    .filter(|toc| !toc.is_empty())
            })
            .unwrap_or_default()
    });
    Ok((book, Some(contents)))
}
