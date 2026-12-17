use super::*;

fn intersection(a: Rect, b: Rect) -> f32 {
    (a.r.min(b.r) - a.l.max(b.l)).max(0.) * (a.b.min(b.b) - a.t.max(b.t)).max(0.)
}
fn contains_char(image: Rect, g: &Glyph) -> bool {
    let x = (g.rect.l + g.rect.r) * 0.5;
    let y = g.rect.mid();
    x >= image.l && x <= image.r && y >= image.t && y <= image.b
}
fn covered(text: &[Rect], paint: Rect) -> bool {
    text.iter().any(|&t| {
        let area = intersection(t, paint);
        area > 2.
            && area > 0.16 * (t.w() * t.h()).min(paint.w() * paint.h())
            && (t.b.min(paint.b) - t.t.max(paint.t)) > 0.32 * t.h()
    })
}
#[derive(Default)]
struct Group {
    text: bool,
    image: bool,
    drawing: bool,
}
fn group(form: &PdfPageXObjectFormObject<'_>, depth: u8) -> Result<Group, String> {
    if depth >= 24 {
        return Err("组合对象嵌套过深，不能可靠导出。".into());
    }
    let mut kind = Group::default();
    for child in form.iter() {
        if let Some(inner) = child.as_x_object_form_object() {
            let c = group(inner, depth + 1)?;
            kind.text |= c.text;
            kind.image |= c.image;
            kind.drawing |= c.drawing;
        } else if let Some(text) = child.as_text_object() {
            kind.text |= !matches!(
                text.render_mode(),
                PdfPageTextRenderMode::Invisible | PdfPageTextRenderMode::InvisibleClipping
            );
        } else if child.as_image_object().is_some() {
            kind.image = true;
        } else if let Some(path) = child.as_path_object() {
            let b = child.bounds().map_err(|e| e.to_string())?;
            kind.drawing |= b.width().value.abs() > 1.8
                && b.height().value.abs() > 1.8
                && (path.fill_mode().map_err(|e| e.to_string())? != PdfPathFillMode::None
                    || path.is_stroked().unwrap_or(false));
        } else {
            kind.drawing = true;
        }
    }
    Ok(kind)
}
/// Identify scanned backgrounds *before* letting invisible strings enter the
/// editable document. Standalone invisible strings (including accessibility
/// artifacts or discarded text) must never turn into visible paragraphs.
pub(super) fn assess(
    page: &PdfPage<'_>,
    f: &Frame,
    gs: &mut Vec<Glyph>,
) -> Result<Vec<usize>, String> {
    let mut scans = Vec::new();
    let mut footprints = Vec::new();
    let mut painted_text = Vec::new();
    let total_area = f.width * f.height;
    let mut shapes = Vec::new();
    for (id, o) in page.objects().iter().enumerate() {
        if o.is_inactive().unwrap_or(false) {
            continue;
        }
        let r = f.rect(o.bounds().map_err(|e| e.to_string())?.to_rect());
        if !r.intersects(f.area()) {
            continue;
        }
        let area = intersection(r, f.area());
        if let Some(text) = o.as_text_object() {
            if !matches!(
                text.render_mode(),
                PdfPageTextRenderMode::Invisible | PdfPageTextRenderMode::InvisibleClipping
            ) {
                painted_text.push(r);
            }
        } else if o.as_image_object().is_some() {
            let hidden = gs
                .iter()
                .filter(|g| g.hidden && !g.c.is_whitespace() && contains_char(r, g))
                .count();
            if area >= total_area * 0.70 && hidden < 2 && gs.iter().any(|g| !g.hidden) {
                return Err("整页图片上已有页码、页眉或正文，不能据此还原整张扫描页。请使用支持强制整页 OCR 的工具重新识别后再导出。".into());
            }
            if covered(&painted_text, r) {
                return Err("后绘的图片遮盖了原文字，导出会显露被遮挡的内容。".into());
            }
            if area >= total_area * 0.45 && hidden >= 2 {
                scans.push(id);
                footprints.push(r);
                // A mask painted later can cover the scan's OCR words too.
                painted_text.extend(
                    gs.iter()
                        .filter(|g| g.hidden && !g.c.is_whitespace() && contains_char(r, g))
                        .map(|g| g.rect),
                );
            }
        } else if let Some(form) = o.as_x_object_form_object() {
            let kind = group(form, 0)?;
            if kind.image {
                return Err("插图嵌在组合对象中，暂不能可靠还原。".into());
            }
            if kind.drawing && (area > total_area * 0.08 || kind.text || covered(&painted_text, r))
            {
                return Err("组合对象中有矢量图或文字遮盖，不能可靠拆解。".into());
            }
            if kind.text {
                painted_text.push(r);
            }
        } else if let Some(path) = o.as_path_object() {
            let filled = path.fill_mode().map_err(|e| e.to_string())? != PdfPathFillMode::None
                && path.fill_color().is_ok_and(|c| c.alpha() > 0);
            let stroked = path.is_stroked().unwrap_or(false)
                && path.stroke_color().is_ok_and(|c| c.alpha() > 0);
            if (!filled && !stroked) || r.w() < 1.8 || r.h() < 1.8 {
                continue;
            }
            if filled && covered(&painted_text, r) {
                return Err("绘图遮盖了原文字，导出会显露被遮挡的内容。".into());
            }
            let white = path
                .fill_color()
                .is_ok_and(|c| c.red() >= 250 && c.green() >= 250 && c.blue() >= 250);
            if filled && !stroked && white {
                continue;
            }
            if area > total_area * 0.08 {
                return Err("此页含占据正文区域的矢量插图，不能把它丢掉后导出文字。".into());
            }
            shapes.push(r);
        } else if o.as_shading_object().is_some()
            && (area > total_area * 0.06 || covered(&painted_text, r))
        {
            return Err("此页含大幅渐变图形，暂不能可靠还原为 Word。".into());
        }
    }
    if shapes.len() >= 4 {
        let span = shapes.iter().copied().reduce(Rect::union).unwrap();
        let sum: f32 = shapes.iter().map(|r| r.w() * r.h()).sum();
        if sum > total_area * 0.06 && span.w() * span.h() > total_area * 0.12 {
            return Err("此页含由多条路径构成的矢量插图，暂不能可靠还原为 Word。".into());
        }
    }
    gs.retain(|g| !g.hidden || footprints.iter().any(|r| contains_char(*r, g)));
    Ok(scans)
}
