//! Bounded M1 diagnostics. Outputs are copies, never writes to the input PDF.

use std::{
    error::Error,
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
    time::Instant,
};

use pdfium_render::prelude::*;
use serde::Serialize;

use super::editing::PdfEdit;
use crate::model::PageText;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Serialize)]
struct PageProbe {
    page: usize,
    width: f32,
    height: f32,
    render_ms: u128,
    text: PageText,
}

pub fn inspect(input: &Path, output: &Path, password: Option<&str>) -> Result<()> {
    fs::create_dir_all(output)?;
    let pdfium = Pdfium::new(Pdfium::bind_to_library(super::runtime_path()?)?);
    let start = Instant::now();
    let document = pdfium.load_pdf_from_file(input, password)?;
    let page_count = document.pages().len() as usize;
    let sizes = document.pages().page_sizes()?;
    let open_ms = start.elapsed().as_millis();
    let mut indices = if page_count <= 12 {
        (0..page_count).collect()
    } else {
        vec![0, 1, page_count / 2, page_count.saturating_sub(1)]
    };
    indices.retain(|index| *index < page_count);
    indices.sort_unstable();
    indices.dedup();
    let mut probes = Vec::new();
    for index in indices {
        let page = document.pages().get(index as i32)?;
        let start = Instant::now();
        let bitmap = page.render_with_config(
            &PdfRenderConfig::new()
                .set_target_width(1000)
                .set_maximum_height(6000),
        )?;
        let render_ms = start.elapsed().as_millis();
        write_ppm(&output.join(format!("page-{}.ppm", index + 1)), &bitmap)?;
        let text = super::worker::extract_text(&page)?;
        println!(
            "page={} size={}x{} glyphs={} render_ms={render_ms}",
            index + 1,
            bitmap.width(),
            bitmap.height(),
            text.glyphs.len()
        );
        probes.push(PageProbe {
            page: index + 1,
            width: page.width().value,
            height: page.height().value,
            render_ms,
            text,
        });
    }
    fs::write(
        output.join("inspection.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "page_count": page_count, "open_and_sizes_ms": open_ms, "page_sizes": sizes.iter().map(|size| [size.width().value, size.height().value]).collect::<Vec<_>>(), "probes": probes
        }))?,
    )?;
    println!("pages={page_count} open_and_sizes_ms={open_ms}");
    Ok(())
}

fn write_ppm(path: &Path, bitmap: &PdfBitmap<'_>) -> Result<()> {
    let mut writer = BufWriter::new(File::create(path)?);
    write!(writer, "P6\n{} {}\n255\n", bitmap.width(), bitmap.height())?;
    let rgba = bitmap.as_rgba_bytes();
    for pixel in rgba.as_chunks::<4>().0 {
        writer.write_all(&pixel[..3])?;
    }
    writer.flush()?;
    Ok(())
}

fn text_bounds(page: &PdfPage<'_>, needle: &str) -> Result<PdfRect> {
    let text = page.text()?;
    let glyphs = text.chars();
    let characters = glyphs
        .iter()
        .map(|glyph| glyph.unicode_char().unwrap_or('\u{fffd}'))
        .collect::<Vec<_>>();
    let target = needle.chars().collect::<Vec<_>>();
    let start = characters
        .windows(target.len())
        .position(|window| window == target)
        .ok_or_else(|| format!("fixture text missing: {needle}"))?;
    let mut bounds = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for index in start..start + target.len() {
        let rect = glyphs.get(index)?.loose_bounds()?;
        bounds[0] = bounds[0].min(rect.left().value);
        bounds[1] = bounds[1].min(rect.bottom().value);
        bounds[2] = bounds[2].max(rect.right().value);
        bounds[3] = bounds[3].max(rect.top().value);
    }
    Ok(PdfRect::new(
        PdfPoints::new(bounds[1]),
        PdfPoints::new(bounds[0]),
        PdfPoints::new(bounds[3]),
        PdfPoints::new(bounds[2]),
    ))
}

fn quad(rect: &PdfRect) -> PdfQuadPoints {
    // Adobe-compatible text-markup Z order: upper-left, upper-right, lower-left, lower-right.
    PdfQuadPoints::new(
        rect.left(),
        rect.top(),
        rect.right(),
        rect.top(),
        rect.left(),
        rect.bottom(),
        rect.right(),
        rect.bottom(),
    )
}

pub fn compatibility(input: &Path, output: &Path) -> Result<()> {
    if output.exists() && fs::read_dir(output)?.next().is_some() {
        return Err("兼容验证必须使用空目录，避免覆盖原件或混入上一次候选。".into());
    }
    fs::create_dir_all(output)?;
    let original = input.canonicalize()?;
    for filename in [
        "roundtrip.pdf",
        "annotated.pdf",
        "edited-annotations.pdf",
        "rotated.pdf",
        "deleted.pdf",
        "reordered.pdf",
        "extracted.pdf",
        "inserted.pdf",
    ] {
        let target = output.join(filename);
        if target.exists() && target.canonicalize()? == original {
            return Err("输出目录会覆盖输入 PDF，请选择独立的验证目录。".into());
        }
    }
    let pdfium = Pdfium::new(Pdfium::bind_to_library(super::runtime_path()?)?);
    let load = || pdfium.load_pdf_from_file(input, None);
    let source = load()?;
    source.save_to_file(&output.join("roundtrip.pdf"))?;

    let annotated = load()?;
    {
        let mut page = annotated.pages().get(0)?;
        let highlight_rect = text_bounds(&page, "中文选择复制")?;
        let underline_rect = text_bounds(&page, "English selection")?;
        let strikeout_rect = text_bounds(&page, "数字与标点")?;
        macro_rules! markup {
            ($method:ident, $rect:expr, $comment:literal, $color:expr) => {{
                let mut annotation = page.annotations_mut().$method()?;
                annotation.set_bounds($rect)?;
                annotation.set_stroke_color($color)?;
                annotation.set_contents($comment)?;
                annotation.set_is_printed(true)?;
                annotation
                    .attachment_points_mut()
                    .create_attachment_point_at_end(quad(&$rect))?;
            }};
        }
        markup!(
            create_highlight_annotation,
            highlight_rect,
            "RustReader 高亮：中文保存兼容测试",
            PdfColor::new(255, 220, 30, 110)
        );
        markup!(
            create_underline_annotation,
            underline_rect,
            "RustReader 下划线",
            PdfColor::new(30, 110, 180, 255)
        );
        markup!(
            create_strikeout_annotation,
            strikeout_rect,
            "RustReader 删除线",
            PdfColor::new(190, 60, 50, 255)
        );
        let mut note = page
            .annotations_mut()
            .create_text_annotation("RustReader 便签：中文评论，保存后再次读取。")?;
        note.set_bounds(PdfRect::new(
            PdfPoints::new(580.0),
            PdfPoints::new(470.0),
            PdfPoints::new(604.0),
            PdfPoints::new(494.0),
        ))?;
        note.set_is_printed(true)?;
    }
    annotated.save_to_file(&output.join("annotated.pdf"))?;

    let mut edited = PdfEdit::load(input)?;
    edited.set_note_contents(0, 0, "已有便签已更新：中文内容保留。")?;
    edited.recolor_highlight(0, 1, [40, 160, 240, 128])?;
    edited.save_copy(&output.join("edited-annotations.pdf"))?;
    let existing_edit = serde_json::json!({"note_update":"ok", "appearance_color_update":"ok: regenerated standard quad appearance with object-graph adapter"});

    let mut reports = serde_json::Map::new();
    let mut rotated = PdfEdit::load(input)?;
    rotated.rotate_page(0, 1)?;
    rotated.save_copy(&output.join("rotated.pdf"))?;
    let mut deleted = PdfEdit::load(input)?;
    reports.insert(
        "deleted".into(),
        serde_json::to_value(deleted.arrange(&[0, 2, 3, 4, 5])?)?,
    );
    deleted.save_copy(&output.join("deleted.pdf"))?;
    let mut reordered = PdfEdit::load(input)?;
    reports.insert(
        "reordered".into(),
        serde_json::to_value(reordered.arrange(&[1, 0, 2, 3, 4, 5])?)?,
    );
    reordered.save_copy(&output.join("reordered.pdf"))?;
    let mut extracted = PdfEdit::load(input)?;
    reports.insert(
        "extracted".into(),
        serde_json::to_value(extracted.arrange(&[0, 1])?)?,
    );
    extracted.save_copy(&output.join("extracted.pdf"))?;
    let mut inserted = PdfEdit::load(input)?;
    let donor = PdfEdit::load(input)?;
    reports.insert(
        "inserted".into(),
        serde_json::to_value(inserted.insert_pages(&donor, &[1], 1)?)?,
    );
    inserted.save_copy(&output.join("inserted.pdf"))?;

    // Reopen every output with the same native engine; independent checks follow in Python/Poppler.
    let mut reopen = Vec::new();
    for filename in [
        "roundtrip.pdf",
        "annotated.pdf",
        "edited-annotations.pdf",
        "rotated.pdf",
        "deleted.pdf",
        "reordered.pdf",
        "extracted.pdf",
        "inserted.pdf",
    ] {
        let path = output.join(filename);
        let candidate = pdfium.load_pdf_from_file(&path, None)?;
        let mut rendered = 0;
        for index in 0..candidate.pages().len() {
            let page = candidate.pages().get(index)?;
            let bitmap = page.render_with_config(&PdfRenderConfig::new().set_target_width(1000))?;
            if index == 0 {
                write_ppm(
                    &output.join(format!("{}.ppm", filename.trim_end_matches(".pdf"))),
                    &bitmap,
                )?;
            }
            rendered += 1;
        }
        reopen.push(serde_json::json!({"file": filename, "pages": candidate.pages().len(), "rendered_pages": rendered}));
    }
    fs::write(
        output.join("native-results.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"existing_edit": existing_edit, "page_edits":reports, "reopen": reopen}),
        )?,
    )?;
    println!(
        "Saved and reopened {} compatibility candidates.",
        reopen.len()
    );
    Ok(())
}
