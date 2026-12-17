use super::*;

pub(super) fn chapter(
    archive: &mut Archive,
    book: &mut Book,
    index: &mut Index,
    path: &str,
) -> Result<(), String> {
    let source = archive.xml(path, 12 * MIB)?;
    let doc = parse(&source)?;
    let body = doc
        .descendants()
        .find(|n| n.has_tag_name("body"))
        .ok_or_else(|| format!("缺少正文：{path}"))?;
    let start = book.blocks.len();
    let mut page = Page {
        archive,
        book,
        index,
        path: path.into(),
        current: Block::default(),
        offset: 0,
        len: 0,
        space: false,
        anchors: vec![],
        links: vec![],
    };
    page.walk(body, Style::default(), 0)?;
    page.flush()?;
    let anchors = page.anchors;
    let blocks = &book.blocks[start..];
    if blocks.is_empty() {
        return Ok(());
    }
    index.anchors.insert(
        path.to_owned(),
        Pos {
            block: start,
            ch: 0,
        },
    );
    for (id, offset) in anchors {
        let b = blocks
            .partition_point(|b| b.offset <= offset)
            .saturating_sub(1);
        let ch = (offset - blocks[b].offset).min(blocks[b].text.chars().count());
        index.anchors.entry(format!("{path}#{id}")).or_insert(Pos {
            block: start + b,
            ch,
        });
    }
    Ok(())
}

#[derive(Default, Clone, Copy)]
struct Style<'a> {
    bold: bool,
    italic: bool,
    heading: u8,
    link: Option<&'a str>,
}

struct Page<'a> {
    archive: &'a mut Archive,
    book: &'a mut Book,
    index: &'a mut Index,
    path: Arc<str>,
    current: Block,
    offset: usize,
    len: usize,
    space: bool,
    anchors: Vec<(String, usize)>,
    links: Vec<(Range<usize>, String)>,
}

impl Page<'_> {
    fn flush(&mut self) -> Result<(), String> {
        self.space = false;
        if self.len == 0 && self.current.image.is_none() {
            return Ok(());
        }
        let mut paragraph = std::mem::take(&mut self.current);
        paragraph.resource = self.path.clone();
        let start = self.book.blocks.len();
        if paragraph.heading > 0 && !paragraph.text.is_empty() {
            self.book.toc.push(Chapter {
                title: paragraph.text.chars().take(120).collect(),
                level: usize::from(paragraph.heading - 1),
                pos: Pos {
                    block: start,
                    ch: 0,
                },
            });
        }
        let base = self.offset;
        self.book.paragraph(paragraph, &mut self.offset)?;
        if !self.links.is_empty() {
            for (i, block) in self.book.blocks.iter().enumerate().skip(start) {
                let offset = block.offset - base;
                let len = block.text.chars().count();
                let first = self.links.partition_point(|(range, _)| range.end <= offset);
                for (link, key) in &self.links[first..] {
                    if link.start >= offset + len {
                        break;
                    }
                    let range =
                        link.start.saturating_sub(offset)..link.end.saturating_sub(offset).min(len);
                    if !range.is_empty() {
                        self.index.links.push((i, range, key.clone()))
                    }
                }
            }
            self.links.clear();
        }
        self.len = 0;
        Ok(())
    }

    fn text(&mut self, text: &str, style: Style<'_>) {
        let start = self.len;
        for c in text.chars() {
            if c.is_ascii_whitespace() {
                self.space = self.len > 0;
                continue;
            }
            if self.space {
                self.current.text.push(' ');
                self.len += 1;
                self.space = false
            }
            self.current.text.push(c);
            self.len += 1;
        }
        if start == self.len {
            return;
        }
        self.current.heading = style.heading;
        if style.bold || style.italic {
            self.current.spans.push(Span {
                range: start..self.len,
                bold: style.bold,
                italic: style.italic,
                link: None,
            });
        }
        if let Some(key) = style.link.and_then(|link| target(&self.path, link)) {
            self.links.push((start..self.len, key));
        }
    }

    fn walk<'a>(&mut self, n: Node<'a, '_>, mut style: Style<'a>, depth: u8) -> Result<(), String> {
        if depth > 100 {
            return Err("EPUB 正文层级过深。".into());
        }
        if n.is_text() {
            self.text(n.text().unwrap_or_default(), style);
            return Ok(());
        }
        if !n.is_element() {
            return Ok(());
        }
        let tag = n.tag_name().name();
        if matches!(
            tag,
            "script" | "style" | "iframe" | "object" | "template" | "audio" | "video" | "noscript"
        ) || n.has_attribute("hidden")
        {
            return Ok(());
        }
        if let Some(css) = n.attribute("style") {
            for declaration in css.split(';') {
                if let Some((name, value)) = declaration.split_once(':') {
                    match (name.trim(), value.trim()) {
                        ("display", "none") => return Ok(()),
                        ("font-style", "italic" | "oblique") => style.italic = true,
                        ("font-weight", "bold" | "700" | "800" | "900") => style.bold = true,
                        _ => (),
                    }
                }
            }
        }
        let separate = matches!(
            tag,
            "p" | "div"
                | "section"
                | "article"
                | "blockquote"
                | "li"
                | "aside"
                | "figure"
                | "figcaption"
                | "br"
                | "tr"
                | "pre"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "img"
                | "image"
        );
        if separate {
            self.flush()?
        }
        if let Some(id) = n.attribute("id").or_else(|| n.attribute("name")) {
            self.anchors.push((id.into(), self.offset + self.len));
        }
        match tag {
            "img" | "image" => {
                let picture = n
                    .attribute("src")
                    .or_else(|| attr(n, "href"))
                    .and_then(|s| resolve(&self.path, s))
                    .and_then(|p| self.archive.picture(&p));
                if let Some(pic) = picture {
                    self.current.image = Some(pic.data);
                    self.current.image_size = pic.size;
                } else {
                    if let Some(alt) = n.attribute("alt") {
                        self.text(alt, style)
                    }
                    if self.book.warnings.is_empty() {
                        self.book
                            .warnings
                            .push("书中有缺失、外部或不受支持的图片。".into())
                    }
                }
            }
            "strong" | "b" => style.bold = true,
            "em" | "i" => style.italic = true,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => style.heading = tag.as_bytes()[1] - b'0',
            "a" => style.link = n.attribute("href"),
            _ => (),
        }
        for child in n.children() {
            self.walk(child, style, depth + 1)?;
        }
        if separate {
            self.flush()?
        }
        Ok(())
    }
}
