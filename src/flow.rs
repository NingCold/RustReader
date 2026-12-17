//! Read-only TXT and EPUB content. Character indices, never byte offsets or
//! visual line numbers, form the boundary with layout, navigation and notes.
use std::{ops::Range, path::Path, sync::Arc};

mod epub;
mod outline;
pub use outline::{OutlineRule, TxtOutline};
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::write_epub;
mod txt;

/// EPUB can be shown with its headings before the optional navigation document
/// is parsed on the loading thread. An empty result keeps the heading list.
pub type ContentsTask = Box<dyn FnOnce() -> Vec<Chapter> + Send>;

pub fn load(path: &Path, encoding: &str) -> Result<Book, String> {
    let (mut book, contents) = read_body(path, encoding)?;
    if let Some(contents) = contents {
        let toc = contents();
        if !toc.is_empty() {
            book.toc = toc;
        }
    }
    Ok(book)
}

pub fn read_body(path: &Path, encoding: &str) -> Result<(Book, Option<ContentsTask>), String> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("txt") => Ok((txt::read(path, encoding)?, None)),
        Some(ext) if ext.eq_ignore_ascii_case("epub") => epub::read(path),
        _ => Err("请选择 TXT 或可重排 EPUB。".into()),
    }
}

/// Only the package metadata. Directory scans must not decode covers or chapters.
pub fn catalog_metadata(path: &Path) -> Result<Metadata, String> {
    epub::metadata(path, false)
}

/// Includes a small PNG thumbnail, suitable for loading visible shelf rows.
pub fn metadata(path: &Path) -> Result<Metadata, String> {
    epub::metadata(path, true)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub block: usize,
    pub ch: usize,
}

#[derive(Debug, Default, Clone)]
pub struct Span {
    pub range: Range<usize>,
    pub bold: bool,
    pub italic: bool,
    pub link: Option<Pos>,
}

#[derive(Debug, Default, Clone)]
pub struct Block {
    /// Empty for TXT; normalized, archive-local spine resource for EPUB.
    pub resource: Arc<str>,
    pub offset: usize,
    pub text: String,
    pub heading: u8,
    pub spans: Vec<Span>,
    pub image: Option<Arc<[u8]>>,
    pub image_size: [u32; 2],
    /// A long paragraph can occupy multiple layout blocks. No newline,
    /// paragraph spacing or first-line indent before a continuation.
    pub continuation: bool,
}

#[derive(Debug, Default, Clone)]
pub struct Chapter {
    pub title: String,
    pub level: usize,
    pub pos: Pos,
}

#[derive(Debug, Default)]
pub struct Metadata {
    pub title: String,
    pub author: String,
    pub categories: Vec<String>,
    pub cover: Option<Arc<[u8]>>,
}

#[derive(Debug, Default)]
pub struct Book {
    pub title: String,
    pub author: String,
    pub categories: Vec<String>,
    pub cover: Option<Arc<[u8]>>,
    pub blocks: Vec<Block>,
    pub toc: Vec<Chapter>,
    pub encoding: String,
    pub warnings: Vec<String>,
}

fn file_title(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl Book {
    /// Split only at Unicode boundaries, preferring sentence ends. Offsets in
    /// the source and inline styles are independent of this implementation limit.
    fn paragraph(&mut self, mut block: Block, offset: &mut usize) -> Result<(), String> {
        let mut consumed = 0;
        let mut text = block.text.as_str();
        loop {
            if self.blocks.len() >= 1_000_000 {
                return Err("文档段落过多，无法载入。".into());
            }
            let Some((end, len)) = split_line(text) else {
                break;
            };
            self.blocks.push(Block {
                resource: block.resource.clone(),
                offset: *offset + consumed,
                text: text[..end].to_owned(),
                heading: block.heading,
                continuation: consumed != 0,
                spans: clipped(&block.spans, consumed, len),
                image: None,
                image_size: [0, 0],
            });
            text = &text[end..];
            consumed += len;
        }
        let len = text.chars().count();
        if consumed > 0 {
            block.text = text.to_owned();
            block.spans = clipped(&block.spans, consumed, len);
            block.continuation = true;
        }
        block.offset = *offset + consumed;
        *offset += consumed + len + 1;
        self.blocks.push(block);
        Ok(())
    }
}

fn split_line(text: &str) -> Option<(usize, usize)> {
    if text.len() < 1100 {
        return None;
    }
    let mut sentence = None;
    let mut fallback = None;
    let mut prev = ' ';
    for (ch, (byte, c)) in text.char_indices().enumerate().take(1101) {
        if ch >= 920
            && !"）】》〉」』”’。！？：；、，…,.?!:;)]".contains(c)
            && !"（【《〈「『“‘([".contains(prev)
        {
            fallback = Some((byte, ch));
            if "。！？；.?!」』”".contains(prev) {
                sentence = fallback;
            }
        }
        if ch == 1100 {
            return sentence.or(fallback).or(Some((byte, ch)));
        }
        prev = c;
    }
    None
}

fn clipped(spans: &[Span], start: usize, len: usize) -> Vec<Span> {
    // The XML walk emits disjoint style runs in document order. Don't
    // re-scan the whole paragraph once for each chunk in long chapters.
    spans[spans.partition_point(|s| s.range.end <= start)..]
        .iter()
        .take_while(|s| s.range.start < start + len)
        .filter_map(|s| {
            let range =
                s.range.start.saturating_sub(start)..s.range.end.saturating_sub(start).min(len);
            (!range.is_empty()).then(|| Span { range, ..s.clone() })
        })
        .collect()
}
