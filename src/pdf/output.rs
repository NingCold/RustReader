//! Page-at-a-time output transactions. Only the PDF owner reads document handles.
//! A file or an entire image directory becomes visible only after every page succeeds.
use super::{access::Access, docx};
use crate::editing::FileStamp;
use pdfium_render::prelude::*;
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};
use tempfile::{NamedTempFile, TempDir};

pub const CANCELLED: &str = "输出已取消。";
pub const NO_WORD_TEXT: &str = "此页没有可导出的文字层，请先识别扫描文字（OCR）。";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}
#[derive(Debug)]
pub enum OutputKind {
    Print {
        dpi: u16,
        annotations: bool,
    },
    Images {
        directory: PathBuf,
        format: ImageFormat,
        dpi: u16,
        annotations: bool,
    },
    Text {
        path: PathBuf,
    },
    Word {
        path: PathBuf,
    },
}
#[derive(Debug)]
pub struct OutputRequest {
    pub pages: Vec<usize>,
    pub kind: OutputKind,
}
#[derive(Clone, Debug)]
pub struct PrintPage {
    pub file: PathBuf,
    pub width_pt: f32,
    pub height_pt: f32,
    pub page: usize,
}
#[derive(Debug)]
pub struct PreparedPrint {
    pub pages: Vec<PrintPage>,
    pub dpi: u16,
    _directory: TempDir,
}
#[derive(Debug)]
pub enum OutputResult {
    Print(PreparedPrint),
    Files {
        path: PathBuf,
        pages: usize,
        without_text: usize,
    },
}
#[derive(Debug)]
pub enum OutputEvent {
    Progress { done: usize, total: usize },
    Finished(std::result::Result<OutputResult, String>),
}
pub struct OutputHandle {
    pub events: mpsc::Receiver<OutputEvent>,
    cancelled: Arc<AtomicBool>,
}
impl OutputHandle {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}
impl Drop for OutputHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

enum Stage {
    Images {
        dir: TempDir,
        format: ImageFormat,
        dpi: u16,
        annotations: bool,
    },
    Print {
        dir: TempDir,
        dpi: u16,
        annotations: bool,
        pages: Vec<PrintPage>,
    },
    Text {
        file: NamedTempFile,
        without_text: usize,
    },
    Word {
        writer: Box<docx::Writer>,
        blank: usize,
    },
}
pub(super) struct OutputJob {
    pub id: u64,
    request: OutputRequest,
    stage: Option<Stage>,
    done: usize,
    cancelled: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    revision: u64,
    notices: mpsc::Sender<OutputEvent>,
}
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type SourceStamp<'a> = Option<(&'a Path, &'a FileStamp)>;
fn check_word_source(source: SourceStamp<'_>) -> Result<()> {
    let (path, opened) = source.ok_or("无法核对 Word 导出的源文件；请重新打开 PDF。")?;
    if FileStamp::read(path)?.as_ref() != Some(opened) {
        return Err("源文件在外部发生变化，未创建 Word 文档；请重新打开 PDF。".into());
    }
    Ok(())
}
pub(super) fn job(
    id: u64,
    request: OutputRequest,
    epoch: Arc<AtomicU64>,
) -> (OutputHandle, OutputJob) {
    let (notices, events) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let revision = epoch.load(Ordering::Acquire);
    (
        OutputHandle {
            events,
            cancelled: cancelled.clone(),
        },
        OutputJob {
            id,
            request,
            stage: None,
            done: 0,
            cancelled,
            epoch,
            revision,
            notices,
        },
    )
}
impl OutputJob {
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        if self.epoch.load(Ordering::Acquire) != self.revision {
            return Err("文档已变更或关闭，输出已停止；请重新选择页面。".into());
        }
        Ok(())
    }
    /// A successor is requeued, so visible rendering can preempt a long export.
    pub(super) fn step(
        mut self,
        doc: Option<&PdfDocument<'_>>,
        access: Access,
        source: SourceStamp<'_>,
    ) -> Option<Self> {
        let result = self.advance(doc, access, source);
        match result {
            Ok(None) => {
                self.notices
                    .send(OutputEvent::Progress {
                        done: self.done,
                        total: self.request.pages.len(),
                    })
                    .ok()?;
                Some(self)
            }
            result => {
                // Release all incomplete output before reporting the final state.
                drop(self.stage.take());
                let _ = self.notices.send(OutputEvent::Finished(
                    result
                        .map(|r| r.expect("completed output"))
                        .map_err(|e| e.to_string()),
                ));
                None
            }
        }
    }
    fn advance(
        &mut self,
        doc: Option<&PdfDocument<'_>>,
        access: Access,
        source: SourceStamp<'_>,
    ) -> Result<Option<OutputResult>> {
        self.check()?;
        let doc = doc.ok_or("文档没有打开，无法输出。")?;
        if self.stage.is_none() {
            let pages = &self.request.pages;
            if pages.is_empty()
                || pages
                    .last()
                    .is_none_or(|&p| p >= doc.pages().len() as usize)
                || pages.windows(2).any(|p| p[0] >= p[1])
            {
                return Err("请选择有效的页码范围；按文档顺序输出，每页仅一次。".into());
            }
            self.stage = Some(Stage::start(&self.request.kind, access)?);
            if matches!(self.request.kind, OutputKind::Word { .. }) {
                check_word_source(source)?;
            }
        }
        // The last page also yields: callers may still cancel before publication.
        if self.done == self.request.pages.len() {
            return self.finish(source).map(Some);
        }
        let number = self.request.pages[self.done];
        let page = doc.pages().get(number as i32)?;
        let padded = (doc.pages().len() as usize).to_string().len().max(4);
        let result = match self.stage.as_mut().unwrap() {
            Stage::Images {
                dir,
                format,
                dpi,
                annotations,
            } => {
                let ext = match format {
                    ImageFormat::Png => "png",
                    ImageFormat::Jpeg => "jpg",
                };
                let path = dir
                    .path()
                    .join(format!("page-{:0padded$}.{ext}", number + 1));
                image_page(&page, &path, *format, *dpi, *annotations, false)
            }
            Stage::Print {
                dir,
                dpi,
                annotations,
                pages,
            } => {
                let file = dir.path().join(format!("page-{:0padded$}.png", number + 1));
                image_page(&page, &file, ImageFormat::Png, *dpi, *annotations, true)?;
                pages.push(PrintPage {
                    file,
                    page: number,
                    width_pt: page.width().value,
                    height_pt: page.height().value,
                });
                Ok(())
            }
            Stage::Word { writer, blank } => (|| -> Result<()> {
                for annotation in page.annotations().iter() {
                    match annotation {
                        PdfPageAnnotation::Redacted(_) => return Err(
                            "此页有待应用的密文标记，导出正文可能显露已标记的内容。".into(),
                        ),
                        PdfPageAnnotation::Widget(_) | PdfPageAnnotation::XfaWidget(_) => return Err(
                            "此页含交互表单字段，Word 无法保留字段及填写值。请保留 PDF 或选择其他页。".into(),
                        ),
                        _ => {}
                    }
                }
                let content = docx::extract(doc, &page)?;
                *blank += usize::from(content.is_blank());
                writer.push(content)?;
                Ok(())
            })(),
            Stage::Text { file, without_text } => {
                let text = page
                    .text()?
                    .chars()
                    .iter()
                    .map(|c| c.unicode_char().unwrap_or('\u{fffd}'))
                    .filter(|&c| c != '\0')
                    .collect::<String>()
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                if self.done > 0 {
                    file.write_all(b"\n\x0c\n")?;
                }
                if text.trim().is_empty() {
                    *without_text += 1;
                } else {
                    file.write_all(text.as_bytes())?;
                }
                Ok(())
            }
        };
        result.map_err(|e| format!("第 {} 页输出失败：{e}", number + 1))?;
        self.done += 1;
        self.check()?;
        Ok(None)
    }
    fn finish(&mut self, source: SourceStamp<'_>) -> Result<OutputResult> {
        self.check()?;
        let stage = self.stage.take().expect("initialized stage");
        match (stage, &self.request.kind) {
            (
                Stage::Print {
                    dir, dpi, pages, ..
                },
                _,
            ) => Ok(OutputResult::Print(PreparedPrint {
                _directory: dir,
                dpi,
                pages,
            })),
            (Stage::Images { dir, .. }, OutputKind::Images { directory, .. }) => {
                new_target(directory)?;
                // On Windows a directory rename cannot replace an existing directory or file.
                // Stage and destination are siblings on the same filesystem.
                fs::rename(dir.path(), directory)?;
                let _ = dir.keep();
                Ok(OutputResult::Files {
                    path: directory.clone(),
                    pages: self.done,
                    without_text: 0,
                })
            }
            (
                Stage::Text {
                    mut file,
                    without_text,
                },
                OutputKind::Text { path },
            ) => {
                if without_text == self.done {
                    return Err("所选页面没有可导出的文字层，未创建 TXT 文件。".into());
                }
                file.flush()?;
                file.as_file().sync_all()?;
                file.persist_noclobber(path)?;
                Ok(OutputResult::Files {
                    path: path.clone(),
                    pages: self.done,
                    without_text,
                })
            }
            (Stage::Word { writer, blank }, OutputKind::Word { path }) => {
                if blank == self.done {
                    return Err("所选页面全是空白页，未创建 Word 文档。".into());
                }
                let mut file = writer.finish()?;
                file.flush()?;
                file.as_file().sync_all()?;
                check_word_source(source)?;
                self.check()?;
                file.persist_noclobber(path)?;
                Ok(OutputResult::Files {
                    path: path.clone(),
                    pages: self.done,
                    without_text: blank,
                })
            }
            _ => unreachable!(),
        }
    }
}
fn new_target(path: &Path) -> Result<&Path> {
    if path.file_name().is_none() {
        return Err("请选择新的输出文件或文件夹名称。".into());
    }
    match fs::symlink_metadata(path) {
        Ok(_) => return Err("目标已存在。请选择新的名称，不会覆盖现有文件或文件夹。".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new(".")))
}
fn validate_dpi(dpi: u16) -> Result<u16> {
    if !(36..=600).contains(&dpi) {
        return Err("输出分辨率应在 36 至 600 DPI 之间。".into());
    }
    Ok(dpi)
}
impl Stage {
    fn start(kind: &OutputKind, permissions: Access) -> Result<Self> {
        match kind {
            OutputKind::Print { dpi, annotations } => {
                let dpi = validate_dpi(*dpi)?;
                if permissions.print_limit == 0 {
                    return Err("文档权限不允许打印。".into());
                }
                let dpi = dpi.min(permissions.print_limit);
                Ok(Self::Print {
                    dir: tempfile::Builder::new()
                        .prefix("rustreader-print-")
                        .tempdir()?,
                    dpi,
                    annotations: *annotations,
                    pages: Vec::new(),
                })
            }
            OutputKind::Images {
                directory,
                format,
                dpi,
                annotations,
            } => {
                if !permissions.copy {
                    return Err("文档权限不允许导出图片。".into());
                }
                let dpi = validate_dpi(*dpi)?;
                Ok(Self::Images {
                    dir: tempfile::Builder::new()
                        .prefix(".rustreader-output-")
                        .tempdir_in(new_target(directory)?)?,
                    format: *format,
                    dpi,
                    annotations: *annotations,
                })
            }
            OutputKind::Word { path } => {
                if !permissions.copy {
                    return Err("文档权限不允许导出 Word。".into());
                }
                if !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("docx"))
                {
                    return Err("请选择扩展名为 .docx 的新文件。".into());
                }
                let file = NamedTempFile::new_in(new_target(path)?)?;
                Ok(Self::Word {
                    writer: Box::new(docx::Writer::new(file)?),
                    blank: 0,
                })
            }
            OutputKind::Text { path } => {
                if !permissions.copy {
                    return Err("文档权限不允许导出文字。".into());
                }
                Ok(Self::Text {
                    file: NamedTempFile::new_in(new_target(path)?)?,
                    without_text: 0,
                })
            }
        }
    }
}
fn image_page(
    page: &PdfPage<'_>,
    path: &Path,
    format: ImageFormat,
    dpi: u16,
    annotations: bool,
    print: bool,
) -> Result<()> {
    let px = |pt: f32| ((pt as f64) * f64::from(dpi) / 72.).round().max(1.) as u32;
    let (w, h) = (px(page.width().value), px(page.height().value));
    if w > 32767 || h > 32767 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err("此页在所选 DPI 下过大，请降低分辨率。".into());
    }
    let config = PdfRenderConfig::new()
        .set_fixed_size(w as i32, h as i32)
        .render_annotations(annotations)
        .render_form_data(true)
        .use_print_quality(print);
    let bitmap = page.render_with_config(&config)?;
    let rgba = bitmap.as_rgba_bytes();
    drop(bitmap);
    if rgba.len() != w as usize * h as usize * 4 {
        return Err("渲染器返回了意外的页面尺寸。".into());
    }
    let mut writer = BufWriter::new(File::create_new(path)?);
    match format {
        ImageFormat::Png => {
            let mut encoder = png::Encoder::new(&mut writer, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let ppm = (f64::from(dpi) / 0.0254).round() as u32;
            encoder.set_pixel_dims(Some(png::PixelDimensions {
                xppu: ppm,
                yppu: ppm,
                unit: png::Unit::Meter,
            }));
            let mut png = encoder.write_header()?;
            png.write_image_data(&rgba)?;
            png.finish()?;
        }
        ImageFormat::Jpeg => {
            let mut rgb = rgba;
            for i in 0..w as usize * h as usize {
                rgb.copy_within(i * 4..i * 4 + 3, i * 3);
            }
            rgb.truncate(w as usize * h as usize * 3);
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 90);
            encoder.set_pixel_density(image::codecs::jpeg::PixelDensity::dpi(dpi));
            encoder.encode(&rgb, w, h, image::ExtendedColorType::Rgb8)?;
        }
    }
    writer.flush()?;
    Ok(())
}
