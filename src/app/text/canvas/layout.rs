use super::*;
use egui::{Galley, Painter, epaint::text::CharIndex};
use std::collections::VecDeque;
use typeset::Typesetter;

pub(super) struct Paragraph {
    pub index: usize,
    pub y: f32,
    extent: f32,
    galley: Option<Arc<Galley>>,
    pub image_size: Vec2,
}

impl Paragraph {
    fn layout(ui: &Ui, book: &Book, t: &Typesetter<'_>, index: usize) -> Self {
        let b = &book.blocks[index];
        let mut image_size = Vec2::ZERO;
        let galley = if b.image.is_some() {
            let size = vec2(b.image_size[0].max(1) as f32, b.image_size[1].max(1) as f32);
            image_size = size * (t.width / size.x).min(t.height * 0.8 / size.y).min(1.);
            None
        } else {
            Some(t.paragraph(ui, b))
        };
        let height = galley
            .as_ref()
            .map_or(image_size.y, |g| g.size().y.max(t.style.size));
        let gap = if b.text.is_empty() && b.image.is_none()
            || book
                .blocks
                .get(index + 1)
                .is_some_and(|next| next.continuation)
        {
            0.
        } else if b.heading != 0 || b.image.is_some() {
            t.style.size * 0.85
        } else if book
            .blocks
            .get(index + 1)
            .is_some_and(|next| next.heading != 0)
        {
            t.style.size * 1.6
        } else {
            t.style.size * 0.52
        };
        Self {
            index,
            y: 0.,
            extent: height + gap,
            galley,
            image_size,
        }
    }

    fn row_y(&self, ch: usize) -> f32 {
        let Some(g) = &self.galley else {
            return 0.;
        };
        let mut end = 0;
        let mut y = 0.;
        for row in &g.rows {
            end += row.glyphs.len();
            y = row.pos.y;
            if ch < end {
                break;
            }
        }
        y
    }

    /// Source position nearest to a cursor. Link hits require actual ink
    /// bounds; a click beyond the last character must not follow a footnote.
    pub fn cursor(&self, book: &Book, point: Vec2) -> (Pos, Option<Pos>) {
        let mut pos = Pos {
            block: self.index,
            ch: 0,
        };
        let Some(g) = &self.galley else {
            return (pos, None);
        };
        let p = point.to_pos2() - vec2(0., self.y);
        for row in &g.rows {
            if p.y < row.max_y() {
                let x = p.x - row.pos.x;
                let link = row
                    .glyphs
                    .iter()
                    .position(|glyph| p.y >= row.pos.y && x >= glyph.pos.x && x < glyph.max_x())
                    .and_then(|ch| {
                        book.blocks[self.index]
                            .spans
                            .iter()
                            .filter(|s| s.range.contains(&(pos.ch + ch)))
                            .find_map(|s| s.link)
                    });
                pos.ch += row.char_at(x).0;
                return (pos, link);
            }
            pos.ch += row.glyphs.len();
        }
        (pos, None)
    }

    /// Paint logical character ranges before text so the paper, ink and link
    /// styling remain independent of both the app theme and the selection.
    pub fn paint(
        &self,
        painter: &Painter,
        origin: Pos2,
        colors: &Paper,
        hit: Option<(Pos, Pos)>,
        selection: Option<(Pos, Pos)>,
    ) -> Option<Rect> {
        let g = self.galley.as_ref()?;
        let origin = origin + vec2(0., self.y);
        let mut selected = None;
        for (range, color) in [(hit, colors.hit), (selection, colors.selection)] {
            let Some((a, b)) = range else { continue };
            if self.index < a.block || self.index > b.block {
                continue;
            }
            let mut start = 0;
            for row in &g.rows {
                let n = row.glyphs.len();
                let left = if self.index == a.block {
                    a.ch.saturating_sub(start).min(n)
                } else {
                    0
                };
                let right = if self.index == b.block {
                    b.ch.saturating_sub(start).min(n)
                } else {
                    n
                };
                start += n;
                if left < right {
                    let mut rect = row.rect().translate(origin.to_vec2());
                    rect.min.x = origin.x + row.pos.x + row.x_offset(CharIndex(left));
                    rect.max.x = origin.x + row.pos.x + row.x_offset(CharIndex(right));
                    rect = rect.shrink2(vec2(0., 1.));
                    if painter.clip_rect().intersects(rect) {
                        painter.rect_filled(rect, 2., color);
                        if color == colors.selection {
                            selected = Some(rect);
                        }
                    }
                }
            }
        }
        painter.galley(origin, g.clone(), colors.ink);
        selected
    }
}

/// Layout starts at a source position, never at the beginning of the book.
/// At EOF we fill upwards so navigating to the last line doesn't show an
/// otherwise empty viewport. No document-wide height estimate is required.
pub(super) struct Page {
    pub items: VecDeque<Paragraph>,
    pub first: (Pos, f32),
    pub end: Pos,
    pub at_end: bool,
}

impl Page {
    pub fn layout(ui: &Ui, book: &Book, t: &Typesetter<'_>, anchor: Pos, distance: f32) -> Self {
        let make = |i| Paragraph::layout(ui, book, t, i);
        let last = book.blocks.len() - 1;
        let mut item = make(anchor.block.min(last));
        item.y = -item.row_y(anchor.ch) - distance;
        while item.y > 0. && item.index > 0 {
            let mut prev = make(item.index - 1);
            prev.y = item.y - prev.extent;
            item = prev;
        }
        item.y = item.y.min(0.);
        while item.y + item.extent <= 0. && item.index < last {
            let mut next = make(item.index + 1);
            next.y = item.y + item.extent;
            item = next;
        }
        let mut items = VecDeque::new();
        let mut y = item.y + item.extent;
        let mut index = item.index;
        items.push_back(item);
        while y < t.height && index < last {
            index += 1;
            let mut next = make(index);
            next.y = y;
            y += next.extent;
            items.push_back(next);
        }
        if y < t.height {
            let shift = t.height - y;
            let mut top = items[0].y + shift;
            while top > 0. && items[0].index > 0 {
                let mut prev = make(items[0].index - 1);
                top -= prev.extent;
                prev.y = top - shift;
                items.push_front(prev);
            }
            for paragraph in &mut items {
                paragraph.y += shift - top.max(0.);
            }
        }
        let first = &items[0];
        let p = first.cursor(book, Vec2::ZERO).0;
        let offset = -first.y - first.row_y(p.ch);
        let end = items
            .back()
            .unwrap()
            .cursor(book, vec2(t.width, t.height))
            .0;
        Self {
            items,
            first: (p, offset),
            end,
            at_end: index == last && y <= t.height + 0.01,
        }
    }

    pub fn cursor(&self, book: &Book, point: Vec2) -> (Pos, Option<Pos>) {
        self.items
            .iter()
            .rev()
            .find(|p| p.y <= point.y)
            .unwrap_or(&self.items[0])
            .cursor(book, point)
    }
}
