//! Creation previews own the exact staged PDF the user reviews. The PDF worker
//! creates, renders, verifies and publishes it; no native handle crosses the UI.
use super::editing::{EditReport, PdfEdit};
use crate::editing::parse_pages;
use eframe::egui::ColorImage;
use image::ImageDecoder;
use lopdf::{Document, Stream, dictionary};
use pdfium_render::prelude::*;
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use tempfile::{NamedTempFile, TempPath};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub type Reply<T> = mpsc::Receiver<std::result::Result<T, String>>;
type Send<T> = mpsc::Sender<std::result::Result<T, String>>;

#[derive(Clone, Debug)]
pub enum CreationSource {
    Blank {
        width_pt: f32,
        height_pt: f32,
    },
    Image {
        path: PathBuf,
    },
    Clipboard {
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
    },
    Pdf {
        path: PathBuf,
        range: String,
    },
}
impl CreationSource {
    fn name(&self) -> String {
        match self {
            Self::Pdf { path, .. } | Self::Image { path } => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Blank { .. } => "空白页".into(),
            Self::Clipboard { .. } => "剪贴板图像".into(),
        }
    }
}
#[derive(Clone, Debug)]
pub struct PreviewPage {
    pub source: usize,
    pub source_page: usize,
    pub width_pt: f32,
    pub height_pt: f32,
}
#[derive(Clone, Debug)]
pub struct CreationPreview {
    pub pages: Vec<PreviewPage>,
    pub source_counts: Vec<usize>,
    pub notices: Vec<String>,
    staged: Arc<TempPath>,
}
pub(super) enum Task {
    Prepare(Box<Assembly>, Send<CreationPreview>),
    Thumb(Arc<TempPath>, usize, Send<ColorImage>),
    Publish(Arc<TempPath>, usize, PathBuf, Send<PathBuf>),
}
impl Task {
    pub(super) fn unavailable(self) {
        let message = "PDF 工作线程不可用，无法创建文档。".to_owned();
        match self {
            Self::Prepare(_, reply) => {
                let _ = reply.send(Err(message));
            }
            Self::Thumb(_, _, reply) => {
                let _ = reply.send(Err(message));
            }
            Self::Publish(_, _, _, reply) => {
                let _ = reply.send(Err(message));
            }
        }
    }
    pub(super) fn prepare(
        sources: Vec<CreationSource>,
        cancelled: Arc<AtomicBool>,
    ) -> (Self, Reply<CreationPreview>) {
        let (send, recv) = mpsc::channel();
        (
            Self::Prepare(Box::new(Assembly::new(sources, cancelled)), send),
            recv,
        )
    }
    pub(super) fn thumb(preview: &CreationPreview, page: usize) -> (Self, Reply<ColorImage>) {
        let (send, recv) = mpsc::channel();
        (Self::Thumb(preview.staged.clone(), page, send), recv)
    }
    pub(super) fn publish(preview: &CreationPreview, path: PathBuf) -> (Self, Reply<PathBuf>) {
        let (send, recv) = mpsc::channel();
        (
            Self::Publish(preview.staged.clone(), preview.pages.len(), path, send),
            recv,
        )
    }
    pub(super) fn step(self, pdfium: &Pdfium) -> Option<Self> {
        match self {
            Self::Prepare(mut state, reply) => match state.next_source() {
                Ok(true) => return Some(Self::Prepare(state, reply)),
                result => {
                    let result = result
                        .and_then(|_| state.preview(pdfium))
                        .map_err(|e| e.to_string());
                    let _ = reply.send(result);
                }
            },
            Self::Thumb(staged, index, reply) => {
                let _ = reply.send(thumbnail(pdfium, &staged, index).map_err(|e| e.to_string()));
            }
            Self::Publish(staged, pages, path, reply) => {
                let _ = reply.send(
                    publish(pdfium, &staged, pages, &path)
                        .map(|()| path)
                        .map_err(|e| e.to_string()),
                );
            }
        }
        None
    }
}
fn check_cancelled(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Acquire) {
        Err("已取消创建预览。".into())
    } else {
        Ok(())
    }
}

pub(super) struct Assembly {
    cancelled: Arc<AtomicBool>,
    sources: Vec<CreationSource>,
    order: std::vec::IntoIter<usize>,
    base: usize,
    counts: Vec<usize>,
    selected: Vec<Vec<usize>>,
    any_file_labels: bool,
    edit: Option<PdfEdit>,
    notices: Vec<String>,
}
impl Assembly {
    fn new(sources: Vec<CreationSource>, cancelled: Arc<AtomicBool>) -> Self {
        let n = sources.len();
        let base = sources
            .iter()
            .position(|s| matches!(s, CreationSource::Pdf { .. }))
            .unwrap_or(0);
        let order = (0..n)
            .filter(|i| *i == base)
            .chain((0..n).filter(|i| *i != base))
            .collect::<Vec<_>>()
            .into_iter();
        Self {
            cancelled,
            sources,
            order,
            base,
            counts: vec![0; n],
            selected: vec![vec![]; n],
            any_file_labels: false,
            edit: None,
            notices: Vec::new(),
        }
    }
    fn next_source(&mut self) -> Result<bool> {
        check_cancelled(&self.cancelled)?;
        let Some(index) = self.order.next() else {
            return Ok(false);
        };
        let name = self.sources[index].name();
        self.import(index)
            .map_err(|e| format!("来源 {}「{name}」：{e}", index + 1))?;
        check_cancelled(&self.cancelled)?;
        Ok(true)
    }
    fn import(&mut self, i: usize) -> Result<()> {
        let source = &self.sources[i];
        let is_pdf = matches!(source, CreationSource::Pdf { .. });
        let (mut incoming, selection) = match source {
            CreationSource::Pdf { path, range } => {
                let edit = PdfEdit::load(path)?;
                let count = edit.document().get_pages().len();
                let selected = if range.trim().is_empty() {
                    (0..count).collect()
                } else {
                    parse_pages(range, count)?
                };
                (edit, selected)
            }
            CreationSource::Blank {
                width_pt,
                height_pt,
            } => (page_pdf(*width_pt, *height_pt, None)?, vec![0]),
            CreationSource::Image { path } => (from_image(path)?, vec![0]),
            CreationSource::Clipboard {
                width,
                height,
                rgba,
            } => (from_rgba(*width, *height, rgba)?, vec![0]),
        };
        // If a later source has book labels, an earlier unlabeled PDF's page 5
        // must still read “5” after clipping. Discard temporary labels only when
        // all sources were originally unlabeled.
        if self.sources.len() > 1 {
            self.any_file_labels |= incoming.materialize_file_labels()?;
        }
        let count = incoming.document().get_pages().len();
        if selection.is_empty() {
            return Err("没有可加入的页面。".into());
        }
        if i == self.base {
            if selection.len() != count {
                let impact = incoming.arrange(&selection)?;
                if let Some(detail) = impact_note(&impact) {
                    self.notices.push(format!("{}：{detail}", source.name()));
                }
            }
            if is_pdf && self.sources.len() > 1 {
                self.notices.push(format!(
                    "保留基础 PDF「{}」的目录、附件和元数据。",
                    source.name()
                ));
            }
            self.edit = Some(incoming);
        } else {
            if is_pdf {
                self.notices.push(format!(
                    "「{}」只加入所选页、页内批注和页间链接，不合并来源目录、附件、打开动作及其他文档级元数据。",
                    source.name()
                ));
            }
            let at = self.selected[..i].iter().map(Vec::len).sum();
            let report = self
                .edit
                .as_mut()
                .expect("base created first")
                .insert_pages(&incoming, &selection, at)?;
            if report.removed_links > 0 {
                self.notices.push(format!(
                    "{}：{} 个内部链接指向未选页，未导入。",
                    source.name(),
                    report.removed_links
                ));
            }
        }
        self.selected[i] = selection;
        self.counts[i] = count;
        Ok(())
    }
    fn preview(self, pdfium: &Pdfium) -> Result<CreationPreview> {
        check_cancelled(&self.cancelled)?;
        let mut edit = self.edit.ok_or("请至少添加一个来源。")?;
        if self.sources.len() > 1 && !self.any_file_labels {
            edit.omit_file_labels()?;
        }
        let mut staged = NamedTempFile::new()?;
        edit.document().clone().save_to(staged.as_file_mut())?;
        staged.as_file_mut().flush()?;
        check_cancelled(&self.cancelled)?;
        let sizes = pdfium
            .load_pdf_from_file(staged.path(), None)?
            .pages()
            .page_sizes()?;
        let map = self
            .selected
            .iter()
            .enumerate()
            .flat_map(|(source, list)| list.iter().copied().map(move |p| (source, p)));
        if self.selected.iter().map(Vec::len).sum::<usize>() != sizes.len() {
            return Err("预览验证页数不符，未创建。".into());
        }
        let pages = map
            .zip(sizes)
            .map(|((source, source_page), s)| PreviewPage {
                source,
                source_page,
                width_pt: s.width().value,
                height_pt: s.height().value,
            })
            .collect();
        check_cancelled(&self.cancelled)?;
        Ok(CreationPreview {
            pages,
            source_counts: self.counts,
            notices: self.notices,
            staged: Arc::new(staged.into_temp_path()),
        })
    }
}
fn impact_note(r: &EditReport) -> Option<String> {
    (r.removed_links
        + r.removed_bookmarks
        + r.removed_named_destinations
        + usize::from(r.removed_open_action)
        > 0)
    .then(|| {
        format!(
            "移除了指向未选页的 {} 个链接、{} 个书签、{} 个命名目标{}。",
            r.removed_links,
            r.removed_bookmarks,
            r.removed_named_destinations,
            if r.removed_open_action {
                "和打开动作"
            } else {
                ""
            }
        )
    })
}
fn thumbnail(pdfium: &Pdfium, path: &Path, index: usize) -> Result<ColorImage> {
    let native = pdfium.load_pdf_from_file(path, None)?;
    let page = native.pages().get(i32::try_from(index)?)?;
    let scale = 540. / page.width().value.max(page.height().value);
    let w = (page.width().value * scale).round().max(1.) as i32;
    let h = (page.height().value * scale).round().max(1.) as i32;
    let image = page.render_with_config(&PdfRenderConfig::new().set_fixed_size(w, h))?;
    Ok(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &image.as_rgba_bytes(),
    ))
}
fn publish(pdfium: &Pdfium, staged: &Path, pages: usize, target: &Path) -> Result<()> {
    if target.file_name().is_none() {
        return Err("请选择新 PDF 的文件名。".into());
    }
    if target.try_exists()? {
        return Err("目标已存在，请选择新文件名。".into());
    }
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = NamedTempFile::new_in(parent)?;
    io::copy(&mut File::open(staged)?, file.as_file_mut())?;
    file.as_file_mut().flush()?;
    file.as_file().sync_all()?;
    let check = pdfium.load_pdf_from_file(file.path(), None)?;
    if check.pages().page_sizes()?.len() != pages
        || Document::load(file.path())?.get_pages().len() != pages
    {
        return Err("最终 PDF 重开页数不符，未写入目标。".into());
    }
    drop(check);
    file.persist_noclobber(target)?;
    Ok(())
}
fn image_dimensions(w: u32, h: u32) -> Result<usize> {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err("图片为空或超过 4000 万像素，请先缩小。".into());
    }
    Ok(w as usize * h as usize)
}
fn from_image(path: &Path) -> Result<PdfEdit> {
    let reader = image::ImageReader::open(path)?.with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return Err("请选择 PNG 或 JPEG 图片。".into());
    }
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    image_dimensions(w, h)?;
    let orientation = decoder.orientation()?;
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    let img = img.into_rgba8();
    from_rgba(img.width(), img.height(), img.as_raw())
}
fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Result<PdfEdit> {
    let pixels = image_dimensions(w, h)?;
    if rgba.len() != pixels * 4 {
        return Err("剪贴板图像数据与尺寸不符。".into());
    }
    let mut rgb = Vec::with_capacity(pixels * 3);
    for p in rgba.as_chunks::<4>().0 {
        let a = u32::from(p[3]);
        for c in &p[..3] {
            rgb.push(((u32::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8);
        }
    }
    let mut img = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>i64::from(w),"Height"=>i64::from(h),"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8},
        rgb,
    );
    img.compress()?;
    page_pdf(w as f32 * 0.75, h as f32 * 0.75, Some(img))
}
fn page_pdf(w: f32, h: f32, image: Option<Stream>) -> Result<PdfEdit> {
    if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. || w > 14400. || h > 14400. {
        return Err("页面宽高必须为 0 到 14400 pt 之间的正数。".into());
    }
    let mut d = Document::with_version("1.7");
    let root = d.new_object_id();
    let mut resources = dictionary! {};
    let content = if let Some(img) = image {
        let id = d.add_object(img);
        resources.set("XObject", dictionary! {"Image"=>id});
        format!("q {w} 0 0 {h} 0 0 cm /Image Do Q")
    } else {
        String::new()
    };
    let contents = d.add_object(Stream::new(dictionary! {}, content.into_bytes()));
    let page=d.add_object(dictionary!{"Type"=>"Page","Parent"=>root,"MediaBox"=>vec![0.into(),0.into(),w.into(),h.into()],"Resources"=>resources,"Contents"=>contents});
    d.objects.insert(
        root,
        dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![page.into()]}.into(),
    );
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    d.trailer.set("Root", cat);
    PdfEdit::from_document(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_between_sources_stops_before_reading_next_path() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut assembly = Assembly::new(
            vec![
                CreationSource::Blank {
                    width_pt: 72.,
                    height_pt: 72.,
                },
                CreationSource::Image {
                    path: "missing-next.png".into(),
                },
            ],
            cancelled.clone(),
        );
        assert!(assembly.next_source().unwrap());
        cancelled.store(true, Ordering::Release);
        assert!(
            assembly
                .next_source()
                .unwrap_err()
                .to_string()
                .contains("已取消")
        );
    }
}
