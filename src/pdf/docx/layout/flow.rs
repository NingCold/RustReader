use super::*;
mod columns;

struct Line {
    r: Rect,
    base: f32,
    style: Style,
    runs: Vec<Run>,
}
enum Item {
    Text(Line),
    Art(Rect, Vec<u8>),
}
impl Item {
    fn rect(&self) -> Rect {
        match self {
            Self::Text(l) => l.r,
            Self::Art(r, _) => *r,
        }
    }
}
fn cjk(c: char) -> bool {
    matches!(c as u32,0x2e80..=0x9fff|0xac00..=0xd7af|0xf900..=0xfaff|0xff00..=0xffef|0x20000..=0x323af)
}
fn add(runs: &mut Vec<Run>, style: Style, c: char) {
    if let Some(last) = runs.last_mut()
        && style.like(Style {
            size: last.size,
            bold: last.bold,
            italic: last.italic,
        })
    {
        last.text.push(c);
    } else {
        runs.push(style.run(c.to_string()));
    }
}
fn line(gs: Vec<Glyph>) -> Option<Line> {
    let first = gs.iter().position(|g| !g.c.is_whitespace())?;
    let last = gs.iter().rposition(|g| !g.c.is_whitespace())?;
    let gs = &gs[first..=last];
    let mut rr = gs[0].rect;
    let mut runs = Vec::new();
    let mut prev: Option<&Glyph> = None;
    let mut sizes = gs.iter().map(|g| g.style.size).collect::<Vec<_>>();
    sizes.sort_by(f32::total_cmp);
    let mut style = gs[0].style;
    style.size = sizes[sizes.len() / 2];
    for g in gs {
        if let Some(p) = prev {
            let gap = g.rect.l - p.rect.r;
            if gap > 0.20 * style.size
                && !p.c.is_whitespace()
                && !g.c.is_whitespace()
                && !cjk(p.c)
                && !cjk(g.c)
                && !(",.;:!?)]}".contains(g.c) || "([{".contains(p.c))
            {
                add(&mut runs, p.style, ' ');
            }
        }
        add(
            &mut runs,
            if g.hidden { style } else { g.style },
            if g.c.is_whitespace() { ' ' } else { g.c },
        );
        rr = rr.union(g.rect);
        prev = Some(g);
    }
    Some(Line {
        r: rr,
        base: gs[gs.len() / 2].baseline,
        style,
        runs,
    })
}
fn rows(mut gs: Vec<Glyph>) -> Vec<Vec<Line>> {
    gs.sort_by(|a, b| {
        a.rect
            .mid()
            .total_cmp(&b.rect.mid())
            .then(a.rect.l.total_cmp(&b.rect.l))
    });
    struct Row {
        r: Rect,
        base: f32,
        gs: Vec<Glyph>,
    }
    let mut rows: Vec<Row> = vec![];
    for g in gs {
        let row = rows.iter_mut().rev().take(12).find(|q| {
            let h = q.r.h().min(g.rect.h());
            (q.base - g.baseline).abs() < 0.25 * h
                || ((q.r.mid() - g.rect.mid()).abs() < 0.40 * h
                    && q.r.b.min(g.rect.b) - q.r.t.max(g.rect.t) > 0.5 * h)
        });
        if let Some(q) = row {
            q.r = q.r.union(g.rect);
            q.gs.push(g);
        } else {
            rows.push(Row {
                r: g.rect,
                base: g.baseline,
                gs: vec![g],
            });
        }
    }
    rows.sort_by(|a, b| a.r.t.total_cmp(&b.r.t));
    rows.into_iter()
        .map(|mut row| {
            row.gs.sort_by(|a, b| a.rect.l.total_cmp(&b.rect.l));
            let mut fragments = vec![];
            let mut group: Vec<Glyph> = vec![];
            for g in row.gs {
                if let Some(prev) = group.last()
                    && g.rect.l - prev.rect.r > (prev.style.size.max(g.style.size) * 1.7).max(18.)
                    && let Some(l) = line(std::mem::take(&mut group))
                {
                    fragments.push(l);
                }
                group.push(g);
            }
            if let Some(l) = line(group) {
                fragments.push(l);
            }
            fragments
        })
        .filter(|r| !r.is_empty())
        .collect()
}
fn align(r: Rect, left: f32, right: f32) -> Align {
    let w = right - left;
    let pad = r.l - left;
    if pad > w * 0.10 && (r.l + r.r - left - right).abs() < w * 0.06 {
        Align::Center
    } else if pad > w * 0.35 && (right - r.r).abs() < w * 0.045 {
        Align::Right
    } else {
        Align::Left
    }
}
fn wrap_space(prev: char, next: char) -> bool {
    !prev.is_whitespace()
        && !next.is_whitespace()
        && !cjk(prev)
        && !cjk(next)
        && !("-‐\u{ad}([{".contains(prev) || ",.;:!?)]}".contains(next))
}
fn blocks(mut items: Vec<Item>, left: f32, right: f32, top: f32) -> Vec<Block> {
    items.sort_by(|a, b| {
        a.rect()
            .t
            .total_cmp(&b.rect().t)
            .then(a.rect().l.total_cmp(&b.rect().l))
    });
    let mut out = vec![];
    let mut bottom = top;
    let mut last: Option<(Rect, f32, Style, Align)> = None;
    for item in items {
        let r = item.rect();
        let before = (r.t - bottom).max(0.);
        match item {
            Item::Art(r, png) => {
                out.push(Block::Image(Picture {
                    png,
                    width: r.w(),
                    height: r.h(),
                    left: (r.l - left).max(0.),
                    before,
                }));
                last = None;
            }
            Item::Text(l) => {
                let a = align(r, left, right);
                let follows = last.is_some_and(|(prev, base, style, al)| {
                    let linegap = l.base - base;
                    let ratio = l.style.size / style.size;
                    let ind = r.l - prev.l;
                    linegap > 0.0
                        && linegap <= style.size.max(l.style.size) * 1.78 + 1.0
                        && (0.86..=1.16).contains(&ratio)
                        && style.bold == l.style.bold
                        && style.italic == l.style.italic
                        && al == Align::Left
                        && a == al
                        && ind < l.style.size * 0.65
                        && ind >= -l.style.size * 2.5
                        && !(l
                            .runs
                            .first()
                            .is_some_and(|run| run.text.starts_with(['•', '●', '▪'])))
                });
                if follows && let Some(Block::Paragraph(p)) = out.last_mut() {
                    if let Some((previous, _, _, _)) = last
                        && p.first_line == 0.
                        && (previous.l - (left + p.left)).abs() < 1.
                        && (r.l - previous.l).abs() > 2.
                    {
                        // An indented lead line is not the whole paragraph's margin.
                        p.first_line = previous.l - r.l;
                        p.left = (r.l - left).max(0.);
                    }
                    let prev = p.runs.last_mut().unwrap();
                    let after = prev.text.chars().last().unwrap();
                    let first = l.runs[0].text.chars().next().unwrap();
                    if after == '\u{ad}' {
                        prev.text.pop();
                    } else if wrap_space(after, first) {
                        prev.text.push(' ');
                    }
                    for run in l.runs {
                        let old = p.runs.last_mut().unwrap();
                        if (old.size - run.size).abs() < 0.45
                            && old.bold == run.bold
                            && old.italic == run.italic
                        {
                            old.text.push_str(&run.text);
                        } else {
                            p.runs.push(run);
                        }
                    }
                } else {
                    out.push(Block::Paragraph(Paragraph {
                        runs: l.runs,
                        first_line: 0.,
                        left: if a == Align::Left {
                            (r.l - left).max(0.)
                        } else {
                            0.
                        },
                        before,
                        align: a,
                    }));
                }
                last = Some((r, l.base, l.style, a));
            }
        }
        bottom = r.b;
    }
    out
}

pub(super) fn page(
    f: Frame,
    gs: Vec<Glyph>,
    pictures: Vec<(Rect, Vec<u8>)>,
) -> Result<Page, String> {
    let rows = rows(gs);
    let band = columns::detect(&rows, f.width)?;
    let mut items: Vec<Item> = rows.into_iter().flatten().map(Item::Text).collect();
    items.extend(pictures.into_iter().map(|(r, b)| Item::Art(r, b)));
    let bounds = items
        .iter()
        .map(Item::rect)
        .reduce(Rect::union)
        .ok_or("没有可导出的内容。")?;
    // A short final line is not evidence of a huge right margin.
    let left = bounds.l.clamp(0., (f.width * 0.24).min(108.));
    let right = (f.width - bounds.r).clamp(0., (left + 12.).min(f.width * 0.24));
    let top = bounds.t.clamp(0., (f.height * 0.24).min(108.));
    let bottom = (f.height - bounds.b).clamp(0., (top + 12.).min(f.height * 0.24));
    let edge = f.width - right;
    let structured = if let Some(band) = band {
        let columns::Parts {
            above,
            left: lhs,
            right: rhs,
            below,
        } = band.partition(items)?;
        let colbottom = lhs
            .iter()
            .chain(&rhs)
            .map(|i| i.rect().b)
            .fold(top, f32::max);
        let coltop = lhs
            .iter()
            .chain(&rhs)
            .map(|i| i.rect().t)
            .fold(f32::INFINITY, f32::min);
        let endtop = above.iter().map(|i| i.rect().b).fold(top, f32::max);
        let first_right = rhs.iter().map(|i| i.rect().l).fold(edge, f32::min);
        let end_left = lhs.iter().map(|i| i.rect().r).fold(left, f32::max);
        // On narrow label stock, 15% of the content can be less than 6 pt.
        let gutter = (first_right - end_left).max(6.).min((edge - left) * 0.15);
        let first_edge = first_right - gutter;
        let mut v = blocks(above, left, edge, top);
        v.push(Block::Columns {
            left: blocks(lhs, left, first_edge, coltop),
            right: blocks(rhs, first_right, edge, coltop),
            widths: [first_edge - left, edge - first_right],
            gutter,
            before: (coltop - endtop).max(0.),
        });
        v.extend(blocks(below, left, edge, colbottom));
        v
    } else {
        blocks(items, left, edge, top)
    };
    Ok(Page {
        width: f.width,
        height: f.height,
        margins: [left, top, right, bottom],
        blocks: structured,
    })
}
