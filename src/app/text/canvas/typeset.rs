//! Shape with the reader's installed faces. Breaks and indentation affect only
//! the galley: its glyphs remain one-to-one with the source block's characters.
use super::*;
use egui::{
    FontFamily, FontId, Galley, Stroke,
    epaint::text::{Glyph, LayoutJob, TextFormat},
};

#[derive(Clone, Copy, Default, PartialEq)]
struct Emphasis {
    bold: bool,
    italic: bool,
    link: bool,
}

pub(super) struct Typesetter<'a> {
    pub style: &'a TextStyle,
    pub width: f32,
    pub height: f32,
    regular: FontFamily,
    bold: FontFamily,
    ink: Color32,
    link: Color32,
}

impl<'a> Typesetter<'a> {
    pub fn new(ui: &Ui, style: &'a TextStyle, size: Vec2, colors: &Paper) -> Self {
        let available = |suffix: &str, fallback| {
            let family = FontFamily::Name(format!("reader-{}{suffix}", style.font).into());
            if ui.fonts(|f| f.definitions().families.contains_key(&family)) {
                family
            } else {
                fallback
            }
        };
        Self {
            style,
            width: size.x,
            height: size.y,
            regular: available("", FontFamily::Proportional),
            bold: available("-bold", egui::TextStyle::Heading.resolve(ui.style()).family),
            ink: colors.ink,
            link: colors.link,
        }
    }

    pub fn paragraph(&self, ui: &Ui, block: &Block) -> Arc<Galley> {
        let size = self.style.size
            * match block.heading {
                0 => 1.,
                1 => 1.52,
                2 => 1.29,
                _ => 1.12,
            };
        let line_height = size
            * if block.heading == 0 {
                self.style.spacing
            } else {
                1.5
            };
        let indent = if block.heading == 0
            && !block.continuation
            && !block.text.starts_with(char::is_whitespace)
            && block.text.chars().any(is_cjk)
        {
            (2. * size).min(self.width * 0.33)
        } else {
            0.
        };

        let mut emphasis = vec![Emphasis::default(); block.text.chars().count()];
        for span in &block.spans {
            for kind in &mut emphasis[span.range.clone()] {
                kind.bold |= span.bold;
                kind.italic |= span.italic;
                kind.link |= span.link.is_some();
            }
        }
        let format = |kind: Emphasis| {
            let family = if block.heading != 0 || kind.bold {
                &self.bold
            } else {
                &self.regular
            };
            TextFormat {
                font_id: FontId::new(size, family.clone()),
                line_height: Some(line_height),
                color: if kind.link { self.link } else { self.ink },
                italics: kind.italic,
                underline: if kind.link {
                    Stroke::new(1., self.link)
                } else {
                    Stroke::NONE
                },
                ..Default::default()
            }
        };
        let shape = |breaks: &[usize]| {
            let mut job = LayoutJob::default();
            let mut start = 0;
            let mut kind = emphasis.first().copied().unwrap_or_default();
            let mut breaks = breaks.iter().copied().peekable();
            for (i, (byte, _)) in block.text.char_indices().enumerate() {
                let wrap = breaks.next_if_eq(&i).is_some();
                if wrap || kind != emphasis[i] {
                    job.append(
                        &block.text[start..byte],
                        if start == 0 { indent } else { 0. },
                        format(kind),
                    );
                    if wrap {
                        job.append("\n", 0., format(kind));
                    }
                    start = byte;
                    kind = emphasis[i];
                }
            }
            job.append(
                &block.text[start..],
                if start == 0 { indent } else { 0. },
                format(kind),
            );
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let measured = shape(&[]);
        if measured.size().x <= self.width || measured.rows.is_empty() {
            return measured;
        }
        // Derive breaks from the shaped advance widths (including kerning),
        // not character counts. Insert layout-only newlines, never extra glyphs.
        let breaks = line_breaks(&measured.rows[0].glyphs, self.width, indent);
        shape(&breaks)
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c, '⺀'..='鿿' | '豈'..='﫿' | '𠀀'..='𲎯')
}

fn allowed(a: char, b: char) -> bool {
    !"（〔［｛【《〈「『〖“‘([{".contains(a)
        && !"、，。．？！：；…）〕］｝】》〉」』〗”’％,.:;!?%)]}".contains(b)
        && !(a == '—' && b == '—')
}

fn line_breaks(glyphs: &[Glyph], width: f32, indent: f32) -> Vec<usize> {
    let mut breaks = Vec::new();
    let mut start = 0;
    while start < glyphs.len() {
        let right = glyphs[start].pos.x + width - if start == 0 { indent } else { 0. };
        let mut end = start + 1;
        while end < glyphs.len() && glyphs[end].max_x() <= right {
            end += 1;
        }
        if end == glyphs.len() {
            break;
        }
        let mut fallback = None;
        for i in (start + 1..=end).rev() {
            let (a, b) = (glyphs[i - 1].chr, glyphs[i].chr);
            if allowed(a, b) {
                fallback.get_or_insert(i);
                if is_cjk(a) || is_cjk(b) || a.is_whitespace() || a == '-' {
                    fallback = Some(i);
                    break;
                }
            }
        }
        // Very long words and runs of punctuation must still make progress.
        start = fallback.unwrap_or(end);
        breaks.push(start);
    }
    breaks
}
