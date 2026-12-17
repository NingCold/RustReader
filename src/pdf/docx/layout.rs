//! Turn PDF display geometry into reading-order flow; never put a page bitmap in Word.
mod flow;
mod images;
#[cfg(test)]
mod tests;
mod visibility;

use super::{Align, Block, Page, Paragraph, Picture, Run};
use pdfium_render::prelude::*;

#[derive(Clone, Copy, Debug)]
struct Rect {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
}
impl Rect {
    fn w(self) -> f32 {
        self.r - self.l
    }
    fn h(self) -> f32 {
        self.b - self.t
    }
    fn mid(self) -> f32 {
        (self.t + self.b) * 0.5
    }
    fn union(self, o: Self) -> Self {
        Self {
            l: self.l.min(o.l),
            t: self.t.min(o.t),
            r: self.r.max(o.r),
            b: self.b.max(o.b),
        }
    }
    fn intersects(self, o: Self) -> bool {
        self.l < o.r && o.l < self.r && self.t < o.b && o.t < self.b
    }
}
struct Frame {
    width: f32,
    height: f32,
    origin: [f32; 2],
    dx: [f32; 2],
    dy: [f32; 2],
}
impl Frame {
    fn new(page: &PdfPage<'_>) -> Result<Self, String> {
        let (width, height) = (page.width().value, page.height().value);
        if !(width.is_finite() && height.is_finite() && width > 0. && height > 0.) {
            return Err("页面尺寸无效。".into());
        }
        let c = PdfRenderConfig::new().set_target_width(10000);
        let k = width / 10000.;
        let device = |x, y| {
            page.points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &c)
                .map(|(a, b)| [a as f32 * k, b as f32 * k])
                .map_err(|e| e.to_string())
        };
        let (origin, x, y) = (device(0., 0.)?, device(100., 0.)?, device(0., 100.)?);
        Ok(Self {
            width,
            height,
            origin,
            dx: std::array::from_fn(|i| (x[i] - origin[i]) / 100.),
            dy: std::array::from_fn(|i| (y[i] - origin[i]) / 100.),
        })
    }
    fn delta(&self, x: f32, y: f32) -> [f32; 2] {
        std::array::from_fn(|i| x * self.dx[i] + y * self.dy[i])
    }
    fn point(&self, x: f32, y: f32) -> [f32; 2] {
        let p = self.delta(x, y);
        [self.origin[0] + p[0], self.origin[1] + p[1]]
    }
    fn rect(&self, r: PdfRect) -> Rect {
        let (l, t, r, b) = (
            r.left().value,
            r.top().value,
            r.right().value,
            r.bottom().value,
        );
        let p = [
            self.point(l, t),
            self.point(r, t),
            self.point(l, b),
            self.point(r, b),
        ];
        Rect {
            l: p.iter().map(|q| q[0]).fold(f32::INFINITY, f32::min),
            r: p.iter().map(|q| q[0]).fold(f32::NEG_INFINITY, f32::max),
            t: p.iter().map(|q| q[1]).fold(f32::INFINITY, f32::min),
            b: p.iter().map(|q| q[1]).fold(f32::NEG_INFINITY, f32::max),
        }
    }
    fn area(&self) -> Rect {
        Rect {
            l: 0.,
            t: 0.,
            r: self.width,
            b: self.height,
        }
    }
}
#[derive(Clone, Copy)]
struct Style {
    size: f32,
    bold: bool,
    italic: bool,
}
impl Style {
    fn like(self, o: Self) -> bool {
        (self.size - o.size).abs() < 0.45 && self.bold == o.bold && self.italic == o.italic
    }
    fn run(self, text: String) -> Run {
        Run {
            text,
            size: self.size,
            bold: self.bold,
            italic: self.italic,
        }
    }
}
struct Glyph {
    c: char,
    rect: Rect,
    baseline: f32,
    style: Style,
    hidden: bool,
}
fn glyphs(page: &PdfPage<'_>, frame: &Frame) -> Result<Vec<Glyph>, String> {
    let text = page.text().map_err(|e| e.to_string())?;
    let chars = text.chars();
    let mut gs = Vec::new();
    for ch in chars.iter() {
        let Some(c) = ch.unicode_char() else {
            continue;
        };
        if c.is_control() || c == '\u{200b}' {
            continue;
        }
        let Ok(raw) = ch.loose_bounds().or_else(|_| ch.tight_bounds()) else {
            continue;
        };
        let rect = frame.rect(raw);
        if !rect.intersects(frame.area()) || rect.w() <= 0. || rect.h() <= 0. {
            continue;
        }
        if ch.is_generated().unwrap_or(false) {
            continue;
        }
        if c == '\u{fffd}' || ('\u{e000}'..='\u{f8ff}').contains(&c) {
            return Err("文字含无法映射的字形；请先生成可靠的 OCR 文字层。".into());
        }
        let mode = ch.render_mode().map_err(|e| e.to_string())?;
        if mode == PdfPageTextRenderMode::InvisibleClipping
            || (matches!(
                mode,
                PdfPageTextRenderMode::FilledUnstroked
                    | PdfPageTextRenderMode::FilledUnstrokedClipping
            ) && ch.fill_color().is_ok_and(|v| v.alpha() == 0))
            || (matches!(
                mode,
                PdfPageTextRenderMode::StrokedUnfilled
                    | PdfPageTextRenderMode::StrokedUnfilledClipping
            ) && ch.stroke_color().is_ok_and(|v| v.alpha() == 0))
            || (matches!(
                mode,
                PdfPageTextRenderMode::FilledThenStroked
                    | PdfPageTextRenderMode::FilledThenStrokedClipping
            ) && ch.fill_color().is_ok_and(|v| v.alpha() == 0)
                && ch.stroke_color().is_ok_and(|v| v.alpha() == 0))
        {
            continue;
        }
        let matrix = ch.matrix().map_err(|e| e.to_string())?;
        let dir = frame.delta(matrix.a(), matrix.b());
        let n = dir[0].hypot(dir[1]);
        if n > 0.0001 && (dir[0] < 0.98 * n || dir[1].abs() > 0.10 * n) {
            return Err("该页有竖排、斜排或反向文字，不能可靠还原为可编辑段落。".into());
        }
        let hidden = mode == PdfPageTextRenderMode::Invisible;
        let mut size = ch.unscaled_font_size().value * matrix.c().hypot(matrix.d());
        if !size.is_finite() || size < 0.4 * rect.h() || size > 3.0 * rect.h() {
            size = rect.h();
        }
        let font = ch.font_name().to_ascii_lowercase();
        let bold = font.contains("bold")
            || font.contains("black")
            || matches!(
                ch.font_weight(),
                Some(
                    PdfFontWeight::Weight600
                        | PdfFontWeight::Weight700Bold
                        | PdfFontWeight::Weight800
                        | PdfFontWeight::Weight900
                )
            );
        let italic = font.contains("italic") || font.contains("oblique") || ch.font_is_italic();
        let baseline = ch
            .origin()
            .map_or(rect.b, |(x, y)| frame.point(x.value, y.value)[1]);
        gs.push(Glyph {
            c,
            rect,
            baseline,
            style: Style {
                size: size.clamp(1., 400.),
                bold,
                italic,
            },
            hidden,
        });
    }
    Ok(gs)
}
pub(super) fn extract(document: &PdfDocument<'_>, page: &PdfPage<'_>) -> Result<Page, String> {
    let frame = Frame::new(page)?;
    let mut gs = glyphs(page, &frame)?;
    let scans = if gs.iter().any(|g| !g.c.is_whitespace()) {
        visibility::assess(page, &frame, &mut gs)?
    } else {
        vec![]
    };
    if !gs.iter().any(|g| !g.c.is_whitespace()) {
        if images::painted(page)? {
            return Err(super::super::output::NO_WORD_TEXT.to_string());
        }
        return Ok(Page {
            width: frame.width,
            height: frame.height,
            margins: [0.; 4],
            blocks: vec![],
        });
    }
    let pictures = images::pictures(document, page, &frame, &scans)?;
    flow::page(frame, gs, pictures)
}
