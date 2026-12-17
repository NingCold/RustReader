use super::*;
use image::{DynamicImage, ImageFormat, RgbaImage};
use std::io::Cursor;

pub(super) fn painted(page: &PdfPage<'_>) -> Result<bool, String> {
    if page.objects().is_empty() {
        return Ok(false);
    }
    // This thumbnail is used ONLY to distinguish an actually empty sheet from
    // an unsearchable drawing/scan. It is never exported.
    let ratio = (900. / page.width().value.max(page.height().value)).min(2.);
    let bmp = page
        .render_with_config(
            &PdfRenderConfig::new()
                .set_target_size(
                    (page.width().value * ratio).round().max(1.) as i32,
                    (page.height().value * ratio).round().max(1.) as i32,
                )
                .render_annotations(false)
                .render_form_data(false),
        )
        .map_err(|e| e.to_string())?;
    Ok(bmp
        .as_rgba_bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 8 && p[..3].iter().any(|&v| v < 248)))
}
pub(super) fn pictures(
    doc: &PdfDocument<'_>,
    page: &PdfPage<'_>,
    f: &Frame,
    scans: &[usize],
) -> Result<Vec<(Rect, Vec<u8>)>, String> {
    let mut images = Vec::new();
    let mut total = 0usize;
    for (id, obj) in page.objects().iter().enumerate() {
        if obj.is_inactive().unwrap_or(false) {
            continue;
        }
        let Some(im) = obj.as_image_object() else {
            continue;
        };
        let r = f.rect(obj.bounds().map_err(|e| e.to_string())?.to_rect());
        if !r.intersects(f.area()) {
            continue;
        }
        // The scan behind an OCR layer is not an illustration. Keep actual
        // independent figures on the same page; do not republish the scan.
        if scans.contains(&id) {
            continue;
        }
        if r.l < -0.6
            || r.t < -0.6
            || r.r > f.width + 0.6
            || r.b > f.height + 0.6
            || obj.get_clip_path().is_some_and(|p| !p.is_empty())
        {
            return Err("插图被裁切，不能直接导出未裁切的原图。".into());
        }
        let m = im.matrix().map_err(|e| e.to_string())?;
        if m.a() <= 0. || m.d() <= 0. || m.b().abs() > m.a() * 0.001 || m.c().abs() > m.d() * 0.001
        {
            return Err("插图带有旋转、镜像或倾斜变换，暂不能可靠还原。".into());
        }
        let (w, h) = (
            im.width().map_err(|e| e.to_string())?,
            im.height().map_err(|e| e.to_string())?,
        );
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 32_000_000 {
            return Err("原图尺寸无效或超过单幅 3200 万像素。".into());
        }
        let bmp = im
            .get_processed_bitmap_with_size(doc, w, h)
            .map_err(|e| format!("无法解码插图与蒙版：{e}"))?;
        let (w, h) = (bmp.width() as u32, bmp.height() as u32);
        let img = RgbaImage::from_raw(w, h, bmp.as_rgba_bytes()).ok_or("插图像素长度无效。")?;
        let mut img = DynamicImage::ImageRgba8(img);
        let dir = f.dx;
        img = if dir[0] > 0.9 {
            img
        } else if dir[1] > 0.9 {
            img.rotate90()
        } else if dir[0] < -0.9 {
            img.rotate180()
        } else {
            img.rotate270()
        };
        let mut bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        total += bytes.len();
        if total > 96 * 1024 * 1024 {
            return Err("单页插图数据超过 96 MiB。".into());
        }
        images.push((r, bytes));
    }
    Ok(images)
}
