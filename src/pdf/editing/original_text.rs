//! Edit actual top-level horizontal PDF text-showing operators, using the original font.
//! A trailing TJ displacement preserves the next text origin even for removal or a shorter value.
use super::{
    Result,
    original::{Found, Program},
};
use crate::editing::original::OriginalKind;
use lopdf::{Dictionary, Document, Object, StringFormat, content::Operation};
use std::collections::HashMap;
mod cmap;
mod core_widths;
mod font;
use font::Font;

#[derive(Clone, Copy)]
struct Matrix([f64; 6]);
const ID: Matrix = Matrix([1., 0., 0., 1., 0., 0.]);
impl Matrix {
    fn at(self, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * x + c * y + e, b * x + d * y + f]
    }
    fn then_local(self, local: Self) -> Self {
        let [a, b, c, d, _, _] = self.0;
        let [l, m, n, o, p, q] = local.0;
        let [e, f] = self.at(p, q);
        Self([
            a * l + c * m,
            b * l + d * m,
            a * n + c * o,
            b * n + d * o,
            e,
            f,
        ])
    }
    fn move_by(self, x: f64, y: f64) -> Self {
        self.then_local(Self([1., 0., 0., 1., x, y]))
    }
    fn usable(self) -> bool {
        let [a, b, c, d, _, _] = self.0;
        self.0.iter().all(|v| v.is_finite() && v.abs() < 1.0e10) && (a * d - b * c).abs() > 1e-8
    }
}
#[derive(Clone)]
struct State {
    transform: Matrix,
    font: Option<Vec<u8>>,
    size: f64,
    tc: f64,
    tw: f64,
    scale: f64,
    rise: f64,
    leading: f64,
    mode: i64,
    fill_alpha: f64,
    stroke_alpha: f64,
    masked: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            transform: ID,
            font: None,
            size: 0.,
            tc: 0.,
            tw: 0.,
            scale: 1.,
            rise: 0.,
            leading: 0.,
            mode: 0,
            fill_alpha: 1.,
            stroke_alpha: 1.,
            masked: false,
        }
    }
}
fn number(o: &Object) -> Result<f64> {
    let v = f64::from(o.as_float()?);
    if !v.is_finite() || v.abs() > 1.0e10 {
        return Err("页面数值超出支持范围。".into());
    }
    Ok(v)
}
fn numbers<const N: usize>(op: &Operation) -> Result<[f64; N]> {
    let nums = op.operands.iter().map(number).collect::<Result<Vec<_>>>()?;
    nums.try_into()
        .map_err(|_| "正文操作的参数个数错误。".into())
}
fn allowed(c: char) -> bool {
    matches!(c as u32,0x20..=0x7e|0xa0..=0x2ff|0x2000..=0x200a|0x2010..=0x2027|0x2030..=0x27ff|0x2e80..=0x9fff|0xac00..=0xd7af|0xf900..=0xfaff|0xff01..=0xffef|0x20000..=0x323af)
}
struct Run {
    found: Found,
    state: State,
    total: f64,
    lead: f64,
}
type Fonts = HashMap<Vec<u8>, std::result::Result<Font, String>>;
fn font_ref<'a>(
    doc: &Document,
    res: Option<&Dictionary>,
    cache: &'a mut Fonts,
    name: &[u8],
) -> Result<&'a Font> {
    let r = cache.entry(name.to_vec()).or_insert_with(|| {
        (|| {
            let fonts = doc
                .dereference(res.ok_or("页面缺少字体资源。")?.get(b"Font")?)?
                .1
                .as_dict()?;
            Font::read(doc, doc.dereference(fonts.get(name)?)?.1.as_dict()?)
        })()
        .map_err(|e| e.to_string())
    });
    r.as_ref().map_err(|s| s.clone().into())
}
fn marked(doc: &Document, res: Option<&Dictionary>, op: &Operation) -> bool {
    let tag = op.operands.first().and_then(|v| v.as_name().ok());
    if matches!(tag, None | Some(b"OC")) {
        return true;
    }
    if op.operator == "BMC" {
        return false;
    }
    let d = (|| -> Result<&Dictionary> {
        let obj = op.operands.get(1).ok_or("缺少标记属性。")?;
        Ok(match obj {
            Object::Dictionary(d) => d,
            Object::Name(n) => {
                let props = doc
                    .dereference(res.ok_or("缺少属性资源。")?.get(b"Properties")?)?
                    .1
                    .as_dict()?;
                doc.dereference(props.get(n)?)?.1.as_dict()?
            }
            _ => return Err("未知标记属性。".into()),
        })
    })();
    d.map_or(true, |d| {
        [b"ActualText".as_slice(), b"Alt", b"E", b"MCID", b"OC"]
            .iter()
            .any(|key| d.has(key))
    })
}
fn add_glyph(state: &State, font: &Font, code: u16) -> Result<(char, f64)> {
    let &(ch, w) = font
        .glyphs
        .get(&code)
        .ok_or("原字符未对应唯一 Unicode、有效字形及字宽。")?;
    let n = w
        + (state.tc
            + if font.bytes == 1 && code == 32 {
                state.tw
            } else {
                0.
            })
            * 1000.
            / state.size;
    Ok((ch, n))
}
struct Shown {
    value: String,
    total: f64,
    lead: f64,
    ink: Option<(f64, f64)>,
    split: bool,
}
fn shown(op: &Operation, font: &Font, s: &State) -> Result<Shown> {
    let mut v = Shown {
        value: String::new(),
        total: 0.,
        lead: 0.,
        ink: None,
        split: false,
    };
    let object = op.operands.last().ok_or("显示文字缺少操作数。")?;
    let one;
    let seq = if op.operator == "TJ" {
        object.as_array()?.as_slice()
    } else {
        one = [object.clone()];
        &one
    };
    let mut last_kern = 0.;
    for el in seq {
        if let Object::String(raw, _) = el {
            for code in font.codes(raw)? {
                let (c, n) = add_glyph(s, font, code)?;
                if n <= 0. || (!v.value.is_empty() && f64::abs(last_kern) > 250.) {
                    v.split = true
                }
                last_kern = 0.;
                v.value.push(c);
                let end = v.total + font.glyphs[&code].1;
                v.ink = Some(
                    v.ink
                        .map_or((v.total, end), |(l, r)| (l.min(v.total), r.max(end))),
                );
                v.total += n;
            }
        } else if op.operator == "TJ" {
            let k = number(el)?;
            v.total -= k;
            if v.value.is_empty() {
                v.lead -= k
            } else {
                last_kern += k
            }
        } else {
            return Err("文字不是字符串。".into());
        }
    }
    Ok(v)
}
fn ext(doc: &Document, res: Option<&Dictionary>, name: &[u8], s: &mut State) -> Result<()> {
    let map = doc
        .dereference(res.ok_or("缺少图形状态。")?.get(b"ExtGState")?)?
        .1
        .as_dict()?;
    let gs = doc.dereference(map.get(name)?)?.1.as_dict()?;
    if gs.has(b"Font") {
        s.font = None
    }
    for (key, old) in [
        (b"ca".as_slice(), &mut s.fill_alpha),
        (b"CA".as_slice(), &mut s.stroke_alpha),
    ] {
        if let Ok(v) = gs.get(key) {
            *old = number(doc.dereference(v)?.1)?;
        }
    }
    if let Ok(mask) = gs.get(b"SMask") {
        s.masked = doc.dereference(mask)?.1.as_name().ok() != Some(b"None")
    }
    Ok(())
}
fn scan(doc: &Document, p: &Program) -> Result<(Vec<Run>, Fonts)> {
    let resources = p.resources(doc)?;
    let mut cache = Fonts::new();
    let mut runs = Vec::new();
    let mut s = State::default();
    let mut stack = vec![];
    let mut tags = vec![];
    let mut text = false;
    let mut tm = None;
    let mut line = ID;
    let mut unknown = false;
    for (index, op) in p.ops.iter().enumerate() {
        match op.operator.as_str() {
            "q" => stack.push(s.clone()),
            "Q" => s = stack.pop().ok_or("图形状态不配对。")?,
            "cm" => s.transform = s.transform.then_local(Matrix(numbers(op)?)),
            "gs" => {
                let n = op.operands.first().ok_or("缺少图形状态。")?.as_name()?;
                ext(doc, resources, n, &mut s)?
            }
            "BT" => {
                if text {
                    return Err("重复开始文字对象。".into());
                }
                text = true;
                unknown = false;
                tm = Some(ID);
                line = ID;
            }
            "ET" => {
                text = false;
                tm = None;
            }
            "BMC" | "BDC" => tags.push(marked(doc, resources, op)),
            "EMC" => {
                tags.pop().ok_or("标记内容未配对。")?;
            }
            "Tf" => {
                if op.operands.len() != 2 {
                    return Err("字体指令无效。".into());
                }
                s.font = Some(op.operands[0].as_name()?.to_vec());
                s.size = number(&op.operands[1])?;
            }
            "Tm" => {
                line = Matrix(numbers(op)?);
                tm = Some(line);
            }
            "Td" | "TD" => {
                let [x, y] = numbers(op)?;
                if op.operator == "TD" {
                    s.leading = -y;
                }
                line = line.move_by(x, y);
                tm = Some(line);
            }
            "T*" => {
                line = line.move_by(0., -s.leading);
                tm = Some(line);
            }
            "TL" => s.leading = numbers::<1>(op)?[0],
            "Ts" => s.rise = numbers::<1>(op)?[0],
            "Tz" => s.scale = numbers::<1>(op)?[0] / 100.,
            "Tr" => s.mode = op.operands.first().ok_or("缺少文字渲染模式。")?.as_i64()?,
            "Tw" => s.tw = numbers::<1>(op)?[0],
            "Tc" => s.tc = numbers::<1>(op)?[0],
            "Tj" | "TJ" | "'" | "\"" => {
                if op.operator == "\"" {
                    if op.operands.len() != 3 {
                        return Err("文字间距参数不完整。".into());
                    }
                    s.tw = number(&op.operands[0])?;
                    s.tc = number(&op.operands[1])?;
                } else if op.operands.len() != 1 {
                    return Err("文字显示指令格式错误。".into());
                }
                if matches!(op.operator.as_str(), "'" | "\"") {
                    line = line.move_by(0., -s.leading);
                    tm = Some(line);
                }
                let data = (|| -> Result<_> {
                    if s.size <= 0. {
                        return Err("字号非正，无法可靠修改。".into());
                    }
                    let n = s.font.as_deref().ok_or("无法确定当前原字体。")?;
                    let f = font_ref(doc, resources, &mut cache, n)?;
                    Ok((shown(op, f, &s)?, f.ascent, f.descent))
                })();
                match data {
                    Err(e) => {
                        tm = None;
                        runs.push(Run {
                            found: Found {
                                op: index,
                                kind: OriginalKind::Text("无法解码的文字".into()),
                                pdf_bounds: None,
                                restriction: Some(e.to_string()),
                            },
                            state: s.clone(),
                            total: 0.,
                            lead: 0.,
                        });
                    }
                    Ok((v, ascent, descent)) => {
                        let factor = s.size * s.scale / 1000.;
                        let mat = tm.map(|m| s.transform.then_local(m)).filter(|m| m.usable());
                        let bbox = mat.zip(v.ink).map(|(m, (lo, hi))| {
                            let b = descent * s.size / 1000. + s.rise;
                            let t = ascent * s.size / 1000. + s.rise;
                            let (l, r) = (lo * factor, hi * factor);
                            let corners = [m.at(l, b), m.at(r, b), m.at(l, t), m.at(r, t)];
                            let mut a = [
                                f64::INFINITY,
                                f64::INFINITY,
                                f64::NEG_INFINITY,
                                f64::NEG_INFINITY,
                            ];
                            for [x, y] in corners {
                                a = [a[0].min(x), a[1].min(y), a[2].max(x), a[3].max(y)];
                            }
                            a.map(|n| n as f32)
                        });
                        tm = tm.map(|m| m.move_by(v.total * factor, 0.));
                        if v.value.is_empty() {
                            continue;
                        }
                        let reason = if !text || unknown || mat.is_none() || s.scale <= 0. {
                            Some("无法确认原文字位置或变换。")
                        } else if tags.iter().any(|b| *b) {
                            Some("带替代正文、结构标签或可选图层的文字暂只读。")
                        } else if !(0..=2).contains(&s.mode)
                            || s.masked
                            || (s.mode == 0 && s.fill_alpha == 0.)
                            || (s.mode == 1 && s.stroke_alpha == 0.)
                            || (s.fill_alpha == 0. && s.stroke_alpha == 0.)
                        {
                            Some("不可见、蒙版或裁切文字暂只读。")
                        } else if v.split || v.total <= v.lead || !v.value.chars().all(allowed) {
                            Some("复杂排列、跨栏间距或需字形整形的文字暂只读。")
                        } else {
                            None
                        };
                        runs.push(Run {
                            found: Found {
                                op: index,
                                kind: OriginalKind::Text(v.value),
                                pdf_bounds: bbox,
                                restriction: reason.map(str::to_owned),
                            },
                            state: s.clone(),
                            total: v.total,
                            lead: v.lead,
                        })
                    }
                }
            }
            "rg" | "RG" | "g" | "G" | "k" | "K" | "cs" | "CS" | "sc" | "scn" | "SC" | "SCN"
            | "w" | "J" | "j" | "M" | "d" | "ri" | "i" | "MP" | "DP" => {}
            _ if text => unknown = true,
            _ => {}
        }
    }
    if text || !tags.is_empty() || !stack.is_empty() {
        return Err("页面文字或图形状态未闭合，保留原内容。".into());
    }
    Ok((runs, cache))
}
pub(super) fn inspect(doc: &Document, p: &Program) -> Result<Vec<Found>> {
    Ok(scan(doc, p)?.0.into_iter().map(|r| r.found).collect())
}
pub(super) fn apply(
    doc: &mut Document,
    p: &Program,
    op: usize,
    replacement: Option<&str>,
) -> Result<()> {
    let (runs, cache) = scan(doc, p)?;
    let r = runs
        .into_iter()
        .find(|r| r.found.op == op)
        .ok_or("所选文字已变更。")?;
    if let Some(reason) = r.found.restriction {
        return Err(reason.into());
    }
    let value = replacement.unwrap_or("");
    if value.chars().count() > 16384 || !value.chars().all(allowed) {
        return Err("只支持单行横排中英文及常见标点，不支持换行、控制字符或复杂字形整形。".into());
    }
    if let OriginalKind::Text(old) = r.found.kind
        && value == old
    {
        return Err("新旧文字相同。".into());
    }
    let font = cache
        .get(r.state.font.as_ref().ok_or("缺少原字体。")?)
        .and_then(|r| r.as_ref().ok())
        .ok_or("缺少原字体。")?;
    // Several legal source codes may extract to the same Unicode, notably
    // WinAnsi's duplicate spaces. Prefer the unambiguous original run's code:
    // choosing A0 instead of its 20 would silently lose PDF word spacing.
    let operand = p.ops[op].operands.last().ok_or("缺少原文字串。")?;
    let items = match operand {
        Object::Array(a) => a.as_slice(),
        o => std::slice::from_ref(o),
    };
    let mut local = HashMap::new();
    let mut original_codes = Vec::new();
    for item in items {
        if let Object::String(raw, _) = item {
            for code in font.codes(raw)? {
                original_codes.push(code);
                let ch = font.glyphs[&code].0;
                local
                    .entry(ch)
                    .and_modify(|v| {
                        if *v != Some(code) {
                            *v = None
                        }
                    })
                    .or_insert(Some(code));
            }
        }
    }
    let mut bytes = Vec::new();
    let mut advance = 0.;
    for (i, c) in value.chars().enumerate() {
        let previous = original_codes
            .get(i)
            .copied()
            .filter(|n| font.glyphs[n].0 == c);
        let code = previous
            .or_else(|| {
                local.get(&c).copied().unwrap_or_else(|| {
                    font.inverse.get(&c).copied().flatten().or_else(|| {
                        (c == ' '
                            && font.bytes == 1
                            && font.glyphs.get(&32).is_some_and(|g| g.0 == ' '))
                        .then_some(32)
                    })
                })
            })
            .ok_or_else(|| format!("原字体没有「{c}」的唯一可用字形；不能替换字体或写入缺字。"))?;
        if font.bytes == 2 {
            bytes.extend(code.to_be_bytes())
        } else {
            bytes.push(code as u8)
        }
        advance += add_glyph(&r.state, font, code)?.1;
    }
    // In an equal-length correction, keep authored kerning between every pair:
    // positive TJ tracking must not make an equal-advance replacement fail.
    let mut body = Vec::new();
    if !bytes.is_empty() && original_codes.len() * font.bytes == bytes.len() {
        let is_text = |o: &Object| matches!(o,Object::String(b,_) if !b.is_empty());
        let first = items.iter().position(is_text).ok_or("原文字为空。")?;
        let last = items.iter().rposition(is_text).unwrap();
        let mut offset = 0;
        for part in &items[first..=last] {
            match part {
                Object::String(raw, _) => {
                    let n = raw.len();
                    body.push(Object::String(
                        bytes[offset..offset + n].to_vec(),
                        StringFormat::Hexadecimal,
                    ));
                    offset += n;
                }
                kern => {
                    advance -= number(kern)?;
                    body.push(kern.clone())
                }
            }
        }
    } else if !bytes.is_empty() {
        body.push(Object::String(bytes, StringFormat::Hexadecimal));
    }
    let limit = r.total - r.lead;
    if advance > limit + 0.02 {
        return Err(format!(
            "新文字宽 {:.1} pt，超出原段 {:.1} pt；请缩短文字。",
            advance * r.state.size * r.state.scale / 1000.,
            limit * r.state.size * r.state.scale / 1000.
        )
        .into());
    }
    let mut ops = Vec::new();
    let old = &p.ops[op];
    if old.operator == "\"" {
        ops.push(Operation::new("Tw", vec![old.operands[0].clone()]));
        ops.push(Operation::new("Tc", vec![old.operands[1].clone()]));
    }
    if matches!(old.operator.as_str(), "'" | "\"") {
        ops.push(Operation::new("T*", vec![]))
    }
    let mut items = Vec::new();
    if r.lead.abs() > 0.00001 {
        items.push(Object::Real(-r.lead as f32))
    }
    items.extend(body);
    let compensation = advance - limit;
    if compensation.abs() > 0.00001 {
        items.push(Object::Real(compensation as f32))
    }
    if !items.is_empty() {
        ops.push(Operation::new("TJ", vec![Object::Array(items)]))
    }
    p.rewrite(doc, op, &ops)
}

#[cfg(test)]
mod tests;
