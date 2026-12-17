//! Edit a single top-level image paint. An XObject may be shared by several
//! Do instructions, by a Form, or by other pages; it is never edited in place.
use super::{
    original::{Found, Program},
    *,
};
use crate::editing::original::{ImageData, OriginalKind};
use lopdf::content::Operation;
#[cfg(test)]
mod tests;

fn numbers<const N: usize>(op: &Operation) -> Result<[f64; N]> {
    if op.operands.len() != N {
        return Err("页面图形变换参数不完整。".into());
    }
    let mut n = [0.; N];
    for (dst, o) in n.iter_mut().zip(&op.operands) {
        *dst = f64::from(o.as_float()?);
        if !dst.is_finite() {
            return Err("页面图形变换无效。".into());
        }
    }
    Ok(n)
}
#[derive(Clone, Copy)]
struct Matrix([f64; 6]);
impl Matrix {
    const ID: Self = Self([1., 0., 0., 1., 0., 0.]);
    fn concat(self, rhs: [f64; 6]) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [x, y, z, w, u, v] = rhs;
        Self([
            a * x + c * y,
            b * x + d * y,
            a * z + c * w,
            b * z + d * w,
            a * u + c * v + e,
            b * u + d * v + f,
        ])
    }
    fn bounds(self, x: f64, y: f64, w: f64, h: f64) -> Option<[f32; 4]> {
        let [a, b, c, d, e, f] = self.0;
        if (a * d - b * c).abs() < 1e-10 {
            return None;
        }
        let mut r = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for (u, v) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
            let (px, py) = ((a * u + c * v + e) as f32, (b * u + d * v + f) as f32);
            if !px.is_finite() || !py.is_finite() {
                return None;
            }
            r = [r[0].min(px), r[1].min(py), r[2].max(px), r[3].max(py)];
        }
        (r[0] < r[2] && r[1] < r[3]).then_some(r)
    }
    fn axial(self) -> bool {
        let [a, b, c, d, _, _] = self.0;
        (b == 0. && c == 0.) || (a == 0. && d == 0.)
    }
}
#[derive(Clone, Copy)]
enum Clip {
    None,
    Box([f32; 4]),
    Empty,
    Unknown,
}
impl Clip {
    fn intersect(self, r: Self) -> Self {
        match (self, r) {
            (Self::Empty, _) | (_, Self::Empty) => Self::Empty,
            (Self::None, x) | (x, Self::None) => x,
            (Self::Box(a), Self::Box(b)) => {
                let c = [
                    a[0].max(b[0]),
                    a[1].max(b[1]),
                    a[2].min(b[2]),
                    a[3].min(b[3]),
                ];
                if c[0] < c[2] && c[1] < c[3] {
                    Self::Box(c)
                } else {
                    Self::Empty
                }
            }
            _ => Self::Unknown,
        }
    }
}
fn name(op: &Operation) -> Result<&[u8]> {
    match op.operands.as_slice() {
        [n] => Ok(n.as_name()?),
        _ => Err("图像绘制名称无效。".into()),
    }
}
fn dims(doc: &Document, d: &Dictionary) -> Option<(u32, u32)> {
    let size = |k: &[u8]| {
        u32::try_from(resolved(doc, d.get(k).ok()?).ok()?.as_i64().ok()?)
            .ok()
            .filter(|v| *v > 0)
    };
    Some((size(b"Width")?, size(b"Height")?))
}
fn standard_keys(d: &Dictionary) -> bool {
    d.iter().all(|(k, _)| {
        matches!(
            k.as_slice(),
            b"Type"
                | b"Subtype"
                | b"Width"
                | b"Height"
                | b"ColorSpace"
                | b"BitsPerComponent"
                | b"ImageMask"
                | b"Decode"
                | b"Interpolate"
                | b"Intent"
                | b"Name"
                | b"Length"
                | b"Filter"
                | b"DecodeParms"
                | b"SMask"
                | b"SMaskInData"
        )
    })
}
fn mask_flag(doc: &Document, d: &Dictionary) -> Result<bool> {
    d.get(b"ImageMask")
        .ok()
        .map(|v| Ok(resolved(doc, v)?.as_bool()?))
        .unwrap_or(Ok(false))
}
fn restriction(doc: &Document, image: &Dictionary) -> Result<Option<&'static str>> {
    if dims(doc, image).is_none() {
        return Ok(Some("原图尺寸无效。"));
    }
    if image.has(b"Mask")
        || mask_flag(doc, image)?
        || image
            .get(b"SMaskInData")
            .ok()
            .is_some_and(|n| n.as_i64().ok() != Some(0))
    {
        return Ok(Some("模板、色键或内嵌蒙版图片暂只读。"));
    }
    if !standard_keys(image) {
        return Ok(Some("原图含图层、元数据或未适配的附加结构，已保留。"));
    }
    let space = image
        .get(b"ColorSpace")
        .ok()
        .and_then(|v| resolved(doc, v).ok())
        .and_then(|o| o.as_name().ok());
    if !matches!(space, Some(b"DeviceRGB" | b"DeviceGray" | b"DeviceCMYK")) {
        return Ok(Some("专色、色彩配置或未识别的色彩空间暂只读。"));
    }
    if let Ok(v) = image.get(b"SMask") {
        let obj = resolved(doc, v)?;
        if obj.as_name().ok() != Some(b"None") {
            let Some(d) = obj.as_stream().ok().map(|s| &s.dict) else {
                return Ok(Some("无法识别原图的透明蒙版。"));
            };
            let gray = d
                .get(b"ColorSpace")
                .ok()
                .and_then(|v| resolved(doc, v).ok())
                .and_then(|v| v.as_name().ok())
                == Some(b"DeviceGray");
            if !standard_keys(d)
                || d.has(b"SMask")
                || d.has(b"SMaskInData")
                || mask_flag(doc, d)?
                || !gray
                || d.get(b"BitsPerComponent").and_then(Object::as_i64).ok() != Some(8)
                || d.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image")
                || dims(doc, d) != dims(doc, image)
            {
                return Ok(Some("复杂透明蒙版暂只读，未改变原图。"));
            }
        }
    }
    Ok(None)
}
fn xobjects<'a>(doc: &'a Document, p: &Program) -> Result<Option<&'a Dictionary>> {
    p.resources(doc)?
        .and_then(|r| r.get(b"XObject").ok())
        .map(|v| Ok(resolved(doc, v)?.as_dict()?))
        .transpose()
}
pub(super) fn inspect(doc: &Document, p: &Program) -> Result<Vec<Found>> {
    let Some(xo) = xobjects(doc, p)? else {
        return Ok(vec![]);
    };
    let mut out = Vec::new();
    let mut matrix = Matrix::ID;
    let mut clip = Clip::None;
    let mut stack = Vec::new();
    let mut path = Clip::Empty;
    let mut clipping = false;
    let mut tagged = Vec::new();
    let mut text_mode = 0;
    let mut clip_text = false;
    for (i, op) in p.ops.iter().enumerate() {
        match op.operator.as_str() {
            "q" => stack.push((matrix, clip, text_mode)),
            "Q" => {
                (matrix, clip, text_mode) = stack.pop().ok_or("页面图形状态不匹配。")?;
            }
            "BT" => clip_text = false,
            "Tr" => {
                text_mode = op.operands.first().ok_or("文字渲染模式缺失。")?.as_i64()?;
            }
            "Tj" | "TJ" | "'" | "\"" if (4..=7).contains(&text_mode) => clip_text = true,
            "ET" if clip_text => clip = Clip::Unknown,
            "cm" => matrix = matrix.concat(numbers(op)?),
            "re" => {
                let [x, y, w, h] = numbers(op)?;
                path = if matches!(path, Clip::Empty) && matrix.axial() {
                    matrix.bounds(x, y, w, h).map_or(Clip::Empty, Clip::Box)
                } else {
                    Clip::Unknown
                };
            }
            "m" | "l" | "c" | "v" | "y" => path = Clip::Unknown,
            "W" | "W*" => clipping = true,
            "n" | "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                if clipping {
                    clip = clip.intersect(path);
                }
                path = Clip::Empty;
                clipping = false;
            }
            "BDC" | "BMC" => tagged.push(
                op.operator == "BDC"
                    || op.operands.first().and_then(|n| n.as_name().ok()) != Some(b"Artifact"),
            ),
            "EMC" => {
                tagged.pop().ok_or("页面标记内容不匹配。")?;
            }
            "Do" => {
                let Some(st) = xo
                    .get(name(op)?)
                    .ok()
                    .and_then(|v| resolved(doc, v).ok())
                    .and_then(|v| v.as_stream().ok())
                else {
                    continue;
                };
                if st.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image") {
                    continue;
                }
                let (width, height) = dims(doc, &st.dict).unwrap_or_default();
                let original_clip = matrix
                    .bounds(0., 0., 1., 1.)
                    .map_or(Clip::Empty, Clip::Box)
                    .intersect(clip);
                let pdf_bounds = if let Clip::Box(r) = original_clip {
                    Some(r)
                } else {
                    None
                };
                let reason = if pdf_bounds.is_none() {
                    Some("原图完全不可见或使用复杂裁剪，无法安全定位。")
                } else if tagged.contains(&true) {
                    Some("标记内容或可选图层内的图片暂只读。")
                } else {
                    restriction(doc, &st.dict)?
                };
                out.push(Found {
                    op: i,
                    kind: OriginalKind::Image { width, height },
                    pdf_bounds,
                    restriction: reason.map(str::to_owned),
                });
            }
            _ => {}
        }
    }
    Ok(out)
}

fn resource_owner(doc: &Document, mut id: ObjectId) -> Result<ObjectId> {
    let mut seen = BTreeSet::new();
    while seen.insert(id) {
        let d = doc.get_dictionary(id)?;
        if d.has(b"Resources") {
            return Ok(id);
        }
        id = d.get(b"Parent")?.as_reference()?;
    }
    Err("资源继承存在循环。".into())
}
fn resource_destination(doc: &Document, page: ObjectId) -> Result<ObjectId> {
    let owner = resource_owner(doc, page)?;
    if owner != page {
        for other in doc.get_pages().into_values().filter(|p| *p != page) {
            if !matches!(resource_owner(doc,other),Ok(id) if id!=owner) {
                return Ok(page);
            }
        }
    }
    Ok(owner)
}

// Ordinary annotation appearances without a resource dictionary (e.g. pure
// vector highlights) need no image binding. For a nested paint that can itself
// look up external resources, leave the name in place rather than break it.
fn implicit_stream(s: &Stream) -> bool {
    if s.dict.has(b"Resources") {
        return false;
    }
    let data = if s.dict.has(b"Filter") {
        match s.decompressed_content_with_limit(4 * 1024 * 1024) {
            Ok(b) => std::borrow::Cow::Owned(b),
            Err(_) => return true,
        }
    } else {
        if s.content.len() > 4 * 1024 * 1024 {
            return true;
        }
        std::borrow::Cow::Borrowed(&s.content)
    };
    lopdf::content::Content::decode(data.as_slice()).map_or(true, |c| {
        c.operations.iter().any(|o| {
            matches!(
                o.operator.as_str(),
                "Do" | "gs" | "SCN" | "scn" | "Tf" | "BI"
            )
        })
    })
}
fn appearance_fallback(doc: &Document, v: &Object, depth: u8) -> Result<bool> {
    if depth > 2 {
        return Ok(true);
    }
    match resolved(doc, v)? {
        Object::Stream(s) => Ok(implicit_stream(s)),
        Object::Dictionary(d) => {
            for (_, v) in d {
                if appearance_fallback(doc, v, depth + 1)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        _ => Ok(true),
    }
}
fn fallback_resources(
    doc: &Document,
    p: &Program,
    res: &Dictionary,
    xo: &Dictionary,
) -> Result<bool> {
    for o in p.ops.iter().filter(|o| o.operator == "Do") {
        if let Some(s) = xo
            .get(name(o)?)
            .ok()
            .and_then(|v| resolved(doc, v).ok())
            .and_then(|v| v.as_stream().ok())
            && s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form")
            && implicit_stream(s)
        {
            return Ok(true);
        }
    }
    if let Ok(v) = doc.get_dictionary(p.page)?.get(b"Annots") {
        for a in resolved(doc, v)?.as_array()? {
            if let Ok(ap) = resolved(doc, a)?.as_dict()?.get(b"AP")
                && appearance_fallback(doc, ap, 0)?
            {
                return Ok(true);
            }
        }
    }
    for key in [b"Font".as_slice(), b"Pattern", b"ExtGState"] {
        if let Ok(values) = res.get(key) {
            for (_, v) in resolved(doc, values)?.as_dict()? {
                match (key, resolved(doc, v)?) {
                    (b"Font", Object::Dictionary(d))
                        if d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type3")
                            && !d.has(b"Resources") =>
                    {
                        return Ok(true);
                    }
                    (b"Pattern", Object::Stream(s)) if implicit_stream(s) => return Ok(true),
                    (b"ExtGState", Object::Dictionary(d)) => {
                        if let Ok(v) = d.get(b"SMask")
                            && let Ok(mask) = resolved(doc, v)?.as_dict()
                            && let Ok(g) = mask.get(b"G")
                            && implicit_stream(resolved(doc, g)?.as_stream()?)
                        {
                            return Ok(true);
                        }
                    }
                    _ => (),
                }
            }
        }
    }
    Ok(false)
}

pub(super) fn apply(
    doc: &mut Document,
    p: &Program,
    op: usize,
    replacement: Option<&ImageData>,
) -> Result<()> {
    let selected = p
        .ops
        .get(op)
        .filter(|o| o.operator == "Do")
        .ok_or("原图指令已失效。")?;
    let key = name(selected)?.to_vec();
    let mut resources = p.resources(doc)?.ok_or("缺少页面资源。")?.clone();
    let mut xo = xobjects(doc, p)?.ok_or("缺少图像资源。")?.clone();
    let src = &resolved(doc, xo.get(&key)?)?.as_stream()?.dict;
    if src.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image") {
        return Err("所选对象不是图片。".into());
    }
    if let Some(reason) = restriction(doc, src)? {
        return Err(reason.into());
    }
    let interpolate = src
        .get(b"Interpolate")
        .ok()
        .map(|v| Ok::<_, Box<dyn Error>>(resolved(doc, v)?.as_bool()?))
        .transpose()?;
    let intent = src
        .get(b"Intent")
        .ok()
        .map(|v| Ok::<_, Box<dyn Error>>(resolved(doc, v)?.as_name()?.to_vec()))
        .transpose()?;
    let remaining = p
        .ops
        .iter()
        .enumerate()
        .any(|(i, o)| i != op && o.operator == "Do" && name(o).ok() == Some(key.as_slice()));
    // A resource-less nested Form can consume the page's name table. Conservatively
    // keep the original binding when that dependency cannot be disproved.
    let clear_name = !remaining && !fallback_resources(doc, p, &resources, &xo)?;
    if clear_name {
        xo.remove(&key);
    }
    let mut paint = Vec::new();
    if let Some(img) = replacement {
        let n = u64::from(img.width) * u64::from(img.height);
        if n == 0 || n > 40_000_000 || img.rgba.len() as u64 != n * 4 {
            return Err("替换图片尺寸或像素数据无效（上限 4000 万像素）。".into());
        }
        let id = super::overlay::image_xobject(doc, img.width, img.height, &img.rgba)?;
        if let Some(value) = interpolate {
            doc.get_object_mut(id)?
                .as_stream_mut()?
                .dict
                .set("Interpolate", value);
        }
        if let Some(value) = intent {
            doc.get_object_mut(id)?
                .as_stream_mut()?
                .dict
                .set("Intent", Object::Name(value));
        }
        let fresh = (1..)
            .map(|i| format!("RRImage{i}"))
            .find(|n| {
                !xo.has(n.as_bytes())
                    && n.as_bytes() != key
                    && !p
                        .ops
                        .iter()
                        .any(|o| o.operator == "Do" && name(o).ok() == Some(n.as_bytes()))
            })
            .expect("unused resource name");
        xo.set(fresh.clone(), id);
        paint.push(Operation::new("Do", vec![Object::Name(fresh.into_bytes())]));
    }
    if clear_name || replacement.is_some() {
        let owner = resource_destination(doc, p.page)?;
        resources.set("XObject", xo);
        doc.get_dictionary_mut(owner)?.set("Resources", resources);
    }
    p.rewrite(doc, op, &paint)
}
