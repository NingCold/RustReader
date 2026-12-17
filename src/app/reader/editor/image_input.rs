//! One bounded, off-UI-thread decoder for page additions and original-image replacements.
use super::*;
use image::ImageDecoder;
use std::path::Path;

pub(super) struct PickedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    pub preview: egui::ColorImage,
    pub filename: String,
}
pub(super) type Reply = mpsc::Receiver<Result<Option<PickedImage>, String>>;

pub(super) fn pick(
    ctx: &egui::Context,
    dir: Option<&Path>,
    title: &'static str,
) -> std::io::Result<Reply> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    let dir = dir.map(Path::to_owned);
    thread::Builder::new()
        .name("pdf-image-input".into())
        .spawn(move || {
            let mut dialog = rfd::FileDialog::new()
                .set_title(title)
                .add_filter("PNG / JPEG", &["png", "jpg", "jpeg"]);
            if let Some(dir) = dir {
                dialog = dialog.set_directory(dir);
            }
            let result = dialog
                .pick_file()
                .map(|p| decode(&p).map_err(|e| e.to_string()))
                .transpose();
            let _ = tx.send(result);
            ctx.request_repaint();
        })?;
    Ok(rx)
}
fn decode(path: &Path) -> Result<PickedImage, Box<dyn std::error::Error>> {
    let reader = image::ImageReader::open(path)?.with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return Err("请选择 PNG 或 JPEG。".into());
    }
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err("图片为空或超过 4000 万像素。".into());
    }
    let orientation = decoder.orientation()?;
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    let thumb = img.thumbnail(768, 768).into_rgba8();
    let preview = egui::ColorImage::from_rgba_unmultiplied(
        [thumb.width() as usize, thumb.height() as usize],
        thumb.as_raw(),
    );
    let rgba = img.into_rgba8();
    if rgba.pixels().all(|p| p[3] == 0) {
        return Err("图像完全透明，没有可见内容。".into());
    }
    Ok(PickedImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw().into(),
        preview,
        filename: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, RgbImage, RgbaImage, codecs::jpeg::JpegEncoder};
    #[test]
    fn exif_6_preserves_non_square_orientation_in_preview_and_embedded_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("oriented.jpg");
        let bitmap = RgbImage::from_fn(40, 20, |x, _| {
            if x < 20 {
                image::Rgb([235, 18, 18])
            } else {
                image::Rgb([12, 20, 235])
            }
        });
        let mut encoder = JpegEncoder::new_with_quality(std::fs::File::create(&file).unwrap(), 95);
        // TIFF little endian IFD, one orientation SHORT = 6 (90° clockwise).
        encoder
            .set_exif_metadata(vec![
                73, 73, 42, 0, 8, 0, 0, 0, 1, 0, 18, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
            ])
            .unwrap();
        encoder.encode_image(&bitmap).unwrap();
        drop(encoder);
        let img = decode(&file).unwrap();
        assert_eq!((img.width, img.height), (20, 40));
        let pixel = |x: usize, y: usize| &img.rgba[(y * img.width as usize + x) * 4..][..4];
        assert!(pixel(10, 3)[0] > 210 && pixel(10, 36)[2] > 210);
        let [w, h] = img.preview.size;
        assert_eq!(h, 2 * w);
        assert!(img.preview[(w / 2, h / 8)].r() > 200 && img.preview[(w / 2, 7 * h / 8)].b() > 200);
    }
    #[test]
    fn png_transparency_is_retained_when_selected_for_replacement_or_placement() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("alpha.png");
        let im = RgbaImage::from_fn(9, 3, |x, _| {
            image::Rgba([
                210,
                40,
                90,
                if x < 3 {
                    0
                } else if x < 6 {
                    128
                } else {
                    255
                },
            ])
        });
        im.save(&file).unwrap();
        let img = decode(&file).unwrap();
        assert_eq!(img.rgba.as_ref(), im.as_raw());
        let [w, h] = img.preview.size;
        assert_eq!(img.preview[(w / 2, h / 2)].a(), 128);
    }
}
