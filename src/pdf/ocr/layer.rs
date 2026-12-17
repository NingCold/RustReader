//! Add selectable text without repainting or decoding any original page stream.
use super::{LayerPage, LayerWord};
use lopdf::{
    Dictionary, Document, IncrementalDocument, LoadOptions, Object, ObjectId, Stream, dictionary,
};
use std::{collections::BTreeSet, fmt::Write};
mod font;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn effective_resources(doc: &Document, mut id: ObjectId) -> Result<Dictionary> {
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(id) {
            return Err("页面资源继承循环。".into());
        }
        let p = doc.get_dictionary(id)?;
        if let Ok(r) = p.get(b"Resources") {
            return Ok(doc.dereference(r)?.1.as_dict()?.clone());
        }
        if !p.has(b"Parent") {
            return Ok(Dictionary::new());
        }
        id = p.get(b"Parent")?.as_reference()?;
    }
}
fn original_contents(doc: &Document, page: &Dictionary) -> Result<Vec<Object>> {
    let Ok(o) = page.get(b"Contents") else {
        return Ok(vec![]);
    };
    Ok(match doc.dereference(o)?.1 {
        Object::Null => vec![],
        Object::Stream(_) if o.as_reference().is_ok() => vec![o.clone()],
        Object::Array(a) => {
            for v in a {
                v.as_reference()?;
                doc.dereference(v)?.1.as_stream()?;
            }
            a.clone()
        }
        _ => return Err("无法保留此页的原始内容流结构。".into()),
    })
}
type Point = [f32; 2];
fn diff(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn len(v: Point) -> f32 {
    v[0].hypot(v[1])
}
struct Box2 {
    base: Point,
    right: Point,
    up: Point,
}
impl Box2 {
    fn from(q: [Point; 4]) -> Result<Self> {
        let [top_left, top_right, bottom_right, base] = q;
        let right = diff(bottom_right, base);
        let up = diff(top_left, base);
        let width = len(right);
        let height = len(up);
        let err = len(diff(diff(top_right, top_left), right));
        if !q.iter().flatten().all(|x| x.is_finite())
            || !width.is_finite()
            || !height.is_finite()
            || width < 0.0001
            || height < 0.0001
            || err > 0.025 + 0.001 * width.max(height)
            || (right[0] / width) * (up[1] / height) - (right[1] / width) * (up[0] / height) < 0.001
        {
            return Err("识别文字框退化、镜像或不是可定位的平行四边形。".into());
        }
        Ok(Self { base, right, up })
    }
    fn matrix(&self, out: &mut String, n: usize) -> Result<()> {
        let n = n as f32;
        writeln!(
            out,
            "{:.6} {:.6} {:.6} {:.6} {:.6} {:.6} Tm",
            self.right[0] / n,
            self.right[1] / n,
            self.up[0],
            self.up[1],
            self.base[0] + 0.1 * self.up[0],
            self.base[1] + 0.1 * self.up[1]
        )?;
        Ok(())
    }
}
fn cjk(c: char) -> bool {
    matches!(c as u32,0x2e80..=0xa4cf|0xac00..=0xd7af|0xf900..=0xfaff|0xfe30..=0xfe4f|
        0xff00..=0xffef|0x20000..=0x323af)
}
/// Short ink gaps between Han words do not necessarily mean a textual space.
/// PDF extractors infer a space from the *advance* of the last CID. Carry a
/// small same-line gap in just that CID's advance, not in the glyph's actual
/// bounding box, placement, Unicode value, or in every use of that character.
fn tail_advance(words: &[LayerWord], i: usize) -> u16 {
    let ordinary = 1000;
    let a = &words[i];
    let Some(b) = words.get(i + 1) else {
        return ordinary;
    };
    if a.line != b.line
        || !a.text.chars().last().is_some_and(cjk)
        || !b.text.chars().next().is_some_and(cjk)
    {
        return ordinary;
    }
    let (Ok(ax), Ok(bx)) = (Box2::from(a.quad), Box2::from(b.quad)) else {
        return ordinary;
    };
    let (aw, bw) = (len(ax.right), len(bx.right));
    let (ah, bh) = (len(ax.up), len(bx.up));
    let unit = [ax.right[0] / aw, ax.right[1] / aw];
    let dot = |v: Point, w: Point| v[0] * w[0] + v[1] * w[1];
    let gap_vec = diff(bx.base, a.quad[2]);
    let gap = dot(gap_vec, unit);
    let drift = (gap_vec[1] * unit[0] - gap_vec[0] * unit[1]).abs();
    let cell = aw / a.text.chars().count() as f32;
    let other = bw / b.text.chars().count() as f32;
    if gap <= 0.
        || gap > 0.65 * ah.min(bh)
        || gap > 0.75 * cell.min(other)
        || drift > 0.35 * ah.min(bh)
        || ah.max(bh) > 1.6 * ah.min(bh)
        || dot(unit, [bx.right[0] / bw, bx.right[1] / bw]) < 0.99
    {
        return ordinary;
    }
    // 2.5% bins limit the number of contextual CIDs even for long documents.
    ordinary + 25 * (40. * gap / cell).round() as u16
}
fn separator(prev: &LayerWord, next: &LayerWord, box_: &Box2) -> Option<Box2> {
    if prev.line != next.line {
        return None;
    }
    let a = prev.text.chars().last()?;
    let b = next.text.chars().next()?;
    if a.is_whitespace() || b.is_whitespace() {
        return None;
    }
    let end = prev.quad[2];
    let v = diff(next.quad[3], end);
    let w = len(box_.right);
    let unit = [box_.right[0] / w, box_.right[1] / w];
    let gap = v[0] * unit[0] + v[1] * unit[1];
    let h = len(box_.up);
    // Chinese/Japanese OCR can return a separate word per ideograph. Geometric
    // gaps distinguish a real mixed-script space without splitting each word.
    if (cjk(a) && cjk(b))
        || ((cjk(a) || cjk(b)) && gap < h * 0.24)
        || (",.!?:;%)]}".contains(b) || "([{".contains(a))
    {
        return None;
    }
    let width = gap.max(h * 0.08);
    Some(Box2 {
        base: end,
        right: [unit[0] * width, unit[1] * width],
        up: box_.up,
    })
}
fn word_stream(page: &LayerPage, font: &font::Font, name: &str) -> Result<Vec<u8>> {
    // Prefix, not append: start from the page's default CTM/clip even if the
    // source finishes under a transformed CTM or narrow clip. q/Q isolates our
    // own text-state changes from all original operators.
    let mut out = format!("q\nBT\n/{name} 1 Tf\n3 Tr\n");
    for (i, word) in page.words.iter().enumerate() {
        let n = word.text.chars().count();
        if n == 0 {
            return Err("识别结果含空词。".into());
        }
        let bx = Box2::from(word.quad)?;
        bx.matrix(&mut out, n)?;
        out.push('<');
        let last = tail_advance(&page.words, i);
        for (j, c) in word.text.chars().enumerate() {
            let width = if j + 1 == n { last } else { 1000 };
            write!(out, "{:04X}", font.codes[&(c, width)])?;
        }
        out.push_str("> Tj\n");
        if let Some(s) = page
            .words
            .get(i + 1)
            .and_then(|next| separator(word, next, &bx))
        {
            s.matrix(&mut out, 1)?;
            out.push_str("<0020> Tj\n");
        }
    }
    out.push_str("ET\nQ\n");
    Ok(out.into_bytes())
}
fn inner(bytes: &[u8], pages: &[LayerPage]) -> Result<Vec<u8>> {
    if pages.iter().all(|p| p.words.is_empty()) {
        return Ok(bytes.to_vec());
    }
    let doc = Document::load_mem_with_options(
        bytes,
        LoadOptions {
            strict: true,
            ..Default::default()
        },
    )?;
    if doc.is_encrypted() || doc.was_encrypted() || doc.xref_recovery.is_some() {
        return Err("加密或需要修复的 PDF 不能写入 OCR 层。".into());
    }
    let ids = doc.get_pages().into_values().collect::<Vec<_>>();
    let mut inc = IncrementalDocument::create_from(bytes.to_vec(), doc);
    let font = font::build(&mut inc.new_document, pages)?;
    let mut seen = BTreeSet::new();
    for p in pages {
        let id = *ids.get(p.page).ok_or("OCR 目标页不存在。")?;
        if !seen.insert(id) {
            return Err("OCR 同一目标页出现多次。".into());
        }
        if p.words.is_empty() {
            continue;
        }
        let doc = inc.get_prev_documents();
        let mut page = doc.get_dictionary(id)?.clone();
        let mut res = effective_resources(doc, id)?;
        // Older producers sometimes enumerate required procedure sets explicitly.
        if let Ok(procs) = res.get(b"ProcSet") {
            let mut procs = doc.dereference(procs)?.1.as_array()?.clone();
            if !procs.iter().any(|p| p.as_name().ok() == Some(b"Text")) {
                procs.push(Object::Name(b"Text".to_vec()));
                res.set("ProcSet", procs);
            }
        }
        let mut fonts = match res.get(b"Font") {
            Ok(v) => doc.dereference(v)?.1.as_dict()?.clone(),
            Err(_) => Dictionary::new(),
        };
        let name = (1..)
            .map(|n| format!("RROcr{n}"))
            .find(|n| !fonts.has(n.as_bytes()))
            .unwrap();
        fonts.set(name.clone(), font.id);
        res.set("Font", fonts);
        let mut contents = original_contents(doc, &page)?;
        let mut layer = Stream::new(dictionary! {}, word_stream(p, &font, &name)?);
        layer.compress()?;
        contents.insert(0, inc.new_document.add_object(layer).into());
        page.set("Resources", res);
        page.set("Contents", contents);
        inc.new_document.set_object(id, page);
    }
    let mut out = Vec::new();
    inc.save_to(&mut out)?;
    Ok(out)
}
pub(super) fn write(bytes: &[u8], pages: &[LayerPage]) -> std::result::Result<Vec<u8>, String> {
    inner(bytes, pages).map_err(|e| format!("无法生成 OCR 文字层：{e}"))
}

#[cfg(test)]
mod tests;
