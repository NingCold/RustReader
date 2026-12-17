//! Search and navigation share source coordinates, independent of line wrapping.
use crate::{
    flow::{Book, Pos},
    storage::TextAnchor,
};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) type Hit = (Pos, Pos);
pub(super) const LIMIT: usize = 50_000;

pub(super) struct Content {
    pub book: Book,
    pub navigation: Arc<std::sync::OnceLock<Vec<crate::flow::Chapter>>>,
    pub(super) revision: u32,
    starts: Vec<usize>,
    resources: HashMap<Arc<str>, Range<usize>>,
    length: usize,
}

impl Content {
    pub fn new(book: Book) -> Result<Self, String> {
        if book.blocks.is_empty() {
            return Err("书中没有可阅读的内容。".into());
        }
        let mut resources = HashMap::new();
        let mut starts = Vec::with_capacity(book.blocks.len());
        let mut length = 0;
        // A changed text or a different decoding must not silently attach a
        // note to an unrelated sentence at the same numeric offset.
        let mut revision = crc32fast::Hasher::new();
        for (i, b) in book.blocks.iter().enumerate() {
            resources.entry(b.resource.clone()).or_insert(i..i).end = i + 1;
            if i != 0 && !b.continuation {
                length += 1;
            }
            starts.push(length);
            length += b.text.chars().count();
            TextAnchor::update_revision(&mut revision, b);
        }
        Ok(Self {
            navigation: Default::default(),
            revision: revision.finalize(),
            book,
            starts,
            resources,
            length,
        })
    }
    pub fn anchor(&self, p: Pos) -> TextAnchor {
        let b = &self.book.blocks[p.block];
        TextAnchor {
            resource: b.resource.to_string(),
            offset: b.offset + p.ch,
            revision: self.revision,
        }
    }
    pub fn resolve(&self, a: &TextAnchor) -> Option<Pos> {
        if self.revision != a.revision {
            return None;
        }
        let r = self.resources.get(a.resource.as_str())?;
        let n = self.book.blocks[r.clone()].partition_point(|b| b.offset <= a.offset);
        let block = r.start + n.checked_sub(1)?;
        let b = &self.book.blocks[block];
        let ch = a.offset - b.offset;
        (b.resource.as_ref() == a.resource && ch <= b.text.chars().count())
            .then_some(Pos { block, ch })
    }
    pub fn progress(&self, p: Pos) -> f32 {
        (self.starts[p.block] + p.ch) as f32 / self.length.max(1) as f32
    }
    pub fn at(&self, f: f32) -> Pos {
        let offset = (f.clamp(0., 1.) * self.length as f32).round() as usize;
        let block = self
            .starts
            .partition_point(|&x| x <= offset)
            .saturating_sub(1);
        Pos {
            block,
            ch: (offset - self.starts[block]).min(self.book.blocks[block].text.chars().count()),
        }
    }
    pub fn toc(&self) -> &[crate::flow::Chapter] {
        self.contents().1
    }
    pub fn contents(&self) -> (bool, &[crate::flow::Chapter]) {
        match self.navigation.get().filter(|v| !v.is_empty()) {
            Some(toc) => (true, toc),
            None => (false, &self.book.toc),
        }
    }
    pub fn neighbors(&self, p: Pos) -> (Option<Pos>, Option<Pos>) {
        let toc = self.toc();
        let Some(i) = toc.iter().rposition(|c| c.pos <= p) else {
            return (None, toc.first().map(|c| c.pos));
        };
        // A volume and its first section can point to the same EPUB anchor.
        let previous = toc[..i].iter().rev().find(|c| c.pos != toc[i].pos);
        (previous.map(|c| c.pos), toc.get(i + 1).map(|c| c.pos))
    }
    pub fn chapter(&self, p: Pos) -> &str {
        self.toc()
            .iter()
            .rev()
            .find(|c| c.pos <= p)
            .map_or(&self.book.title, |c| &c.title)
    }
    pub fn slice(&self, range: Hit) -> String {
        self.quote(range, usize::MAX)
    }

    pub fn quote(&self, (start, end): Hit, mut remaining: usize) -> String {
        let mut out = String::new();
        for (i, b) in self
            .book
            .blocks
            .iter()
            .enumerate()
            .take(end.block + 1)
            .skip(start.block)
        {
            if remaining == 0 {
                break;
            }
            if i > start.block && !b.continuation {
                out.push('\n');
                remaining -= 1;
            }
            let from = if i == start.block { start.ch } else { 0 };
            let to = if i == end.block {
                end.ch
            } else {
                b.text.chars().count()
            };
            let count = remaining.min(to.saturating_sub(from));
            out.extend(b.text.chars().skip(from).take(count));
            remaining -= count;
        }
        out
    }
    pub fn excerpt(&self, p: Pos) -> String {
        let b = &self.book.blocks[p.block];
        b.text
            .chars()
            .skip(p.ch.saturating_sub(5))
            .take(55)
            .collect()
    }
    pub fn search(&self, needle: &str, cancelled: &AtomicBool) -> Vec<Hit> {
        let mut hits = Vec::new();
        if needle.is_empty() {
            return hits;
        }
        let mut buffer = String::new();
        let mut first = 0;
        // Search each paragraph, joining soft splits without inventing text.
        // Incremental byte->character conversion avoids quadratic work in a long line.
        for (i, b) in self.book.blocks.iter().enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            if !b.continuation {
                buffer.clear();
                first = i;
            }
            buffer.push_str(&b.text);
            if self.book.blocks.get(i + 1).is_some_and(|b| b.continuation) {
                continue;
            }
            let pos = |offset: usize| {
                let value = self.starts[first] + offset;
                let block = first + self.starts[first..=i].partition_point(|&s| s <= value) - 1;
                Pos {
                    block,
                    ch: value - self.starts[block],
                }
            };
            let mut byte = 0;
            let mut chars = 0;
            for (start, found) in buffer.match_indices(needle) {
                chars += buffer[byte..start].chars().count();
                let a = pos(chars);
                chars += found.chars().count();
                hits.push((a, pos(chars)));
                byte = start + found.len();
                if hits.len() >= LIMIT {
                    return hits;
                }
            }
        }
        hits
    }
}
