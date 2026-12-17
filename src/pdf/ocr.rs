//! Create a searchable copy from the displayed revision. Native PDF handles
//! never leave the PDF owner; recognition receives a single page's pixels.
mod engine;
mod layer;

use super::{access::Source, certificates, editing::session::EditSession};
use crate::editing::FileStamp;
use pdfium_render::prelude::*;
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OcrLanguage {
    Chinese,
    English,
}
#[derive(Debug)]
pub(super) struct OcrWord {
    pub text: String,
    pub bounds: [f32; 4],
    pub line: usize,
}
#[derive(Debug)]
pub(super) struct LayerWord {
    pub text: String,
    pub quad: [[f32; 2]; 4],
    pub line: usize,
}
#[derive(Debug)]
pub(super) struct LayerPage {
    pub page: usize,
    pub words: Vec<LayerWord>,
}
#[derive(Clone, Debug, Default)]
pub struct OcrSummary {
    pub path: Option<PathBuf>,
    pub recognized: usize,
    pub skipped_text: usize,
    pub empty: usize,
}
#[derive(Debug)]
pub enum OcrEvent {
    Progress {
        done: usize,
        total: usize,
        page: usize,
    },
    Finished(Result<OcrSummary, String>),
}
pub struct OcrHandle {
    pub events: mpsc::Receiver<OcrEvent>,
    cancelled: Arc<AtomicBool>,
}
impl OcrHandle {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}
impl Drop for OcrHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}
#[derive(Clone)]
struct Guard {
    cancelled: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    version: u64,
}
impl Guard {
    fn live(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
            && self.version == self.epoch.load(Ordering::Acquire)
    }
    fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Acquire) {
            Err("已取消文字识别，未创建副本。".into())
        } else if !self.live() {
            Err("文档已更改或关闭，文字识别已停止。".into())
        } else {
            Ok(())
        }
    }
}

pub(super) struct Job {
    pub id: u64,
    pub ticket: u64,
    pages: Vec<usize>,
    language: OcrLanguage,
    destination: PathBuf,
    notices: mpsc::Sender<OcrEvent>,
    guard: Guard,
    summary: OcrSummary,
    snapshot: Option<Snapshot>,
    layers: Vec<LayerPage>,
    next: usize,
    received: Option<Result<Vec<LayerWord>, String>>,
}
struct Snapshot {
    path: PathBuf,
    disk: super::SharedBytes,
    input: super::SharedBytes,
}
impl Snapshot {
    fn check_disk(&self) -> Result<(), String> {
        if fs::read(&self.path)
            .map_err(|_| CHANGED.to_owned())?
            .as_slice()
            != self.disk.as_ref()
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }
}
pub(super) struct View<'a> {
    pub path: Option<&'a PathBuf>,
    pub stamp: Option<&'a FileStamp>,
    pub source: Option<&'a mut Source>,
    pub edit: Option<&'a EditSession>,
}
pub(super) fn job(
    id: u64,
    ticket: u64,
    pages: Vec<usize>,
    language: OcrLanguage,
    destination: PathBuf,
    epoch: Arc<AtomicU64>,
) -> (OcrHandle, Box<Job>) {
    let (notices, events) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let guard = Guard {
        cancelled: cancelled.clone(),
        version: epoch.load(Ordering::Acquire),
        epoch,
    };
    (
        OcrHandle { events, cancelled },
        Box::new(Job {
            id,
            ticket,
            pages,
            language,
            destination,
            notices,
            guard,
            summary: OcrSummary::default(),
            snapshot: None,
            layers: vec![],
            next: 0,
            received: None,
        }),
    )
}
struct Raster {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    axes: [[f32; 2]; 3],
}
impl Raster {
    fn recognize(self, lang: OcrLanguage, guard: &Guard) -> Result<Vec<LayerWord>, String> {
        let words =
            engine::recognize(&self.rgba, self.width, self.height, lang, &|| !guard.live())?;
        let [origin, x_axis, y_axis] = self.axes;
        let point = |x: f32, y: f32| {
            std::array::from_fn(|i| {
                origin[i]
                    + x / self.width as f32 * (x_axis[i] - origin[i])
                    + y / self.height as f32 * (y_axis[i] - origin[i])
            })
        };
        words
            .into_iter()
            .filter(|word| !word.text.trim().is_empty())
            .map(|word| {
                let [l, t, r, b] = word.bounds;
                if !word.bounds.iter().all(|v| v.is_finite())
                    || l < 0.
                    || t < 0.
                    || r > self.width as f32
                    || b > self.height as f32
                    || r <= l
                    || b <= t
                {
                    return Err("识别引擎返回了无效的文字位置。".into());
                }
                Ok(LayerWord {
                    text: word.text,
                    quad: [point(l, t), point(r, t), point(r, b), point(l, b)],
                    line: word.line,
                })
            })
            .collect()
    }
}
fn dimensions(width: f32, height: f32) -> Result<(i32, i32), String> {
    let (w, h) = (f64::from(width), f64::from(height));
    if !(w.is_finite() && h.is_finite() && w > 0. && h > 0.) {
        return Err("页面尺寸无效。".into());
    }
    let scale = (300.0_f64 / 72.)
        .min(4096. / w.max(h))
        .min((12_000_000. / (w * h)).sqrt());
    let (w, h) = ((w * scale).floor() as i32, (h * scale).floor() as i32);
    if w < 1 || h < 1 {
        return Err("页面过于狭长，无法可靠识别。".into());
    }
    Ok((w, h))
}
fn raster(page: &PdfPage<'_>) -> Result<Raster, String> {
    let (w, h) = dimensions(page.width().value, page.height().value)?;
    let config = PdfRenderConfig::new()
        .set_target_size(w, h)
        .render_annotations(false)
        .render_form_data(false);
    let bitmap = page
        .render_with_config(&config)
        .map_err(|e| e.to_string())?;
    if (bitmap.width(), bitmap.height()) != (w, h) {
        return Err("识别位图与页面坐标尺寸不符。".into());
    }
    let xy = |x, y| {
        page.pixels_to_points(x, y, &config)
            .map(|(p, q)| [p.value, q.value])
            .map_err(|e| e.to_string())
    };
    let axes = [xy(0, 0)?, xy(w, 0)?, xy(0, h)?];
    Ok(Raster {
        rgba: bitmap.as_rgba_bytes(),
        width: w as u32,
        height: h as u32,
        axes,
    })
}

const CHANGED: &str = "源文件已改变或不可核对，请重新打开再识别。";
enum Next {
    Again,
    Recognize(Raster),
    Done,
}
impl Job {
    pub(super) fn unavailable(&self) {
        let _ = self
            .notices
            .send(OcrEvent::Finished(Err("PDF 工作线程不可用。".into())));
    }
    fn snapshot(&self, mut view: View<'_>) -> Result<Snapshot, String> {
        if let Some(Source::ReadingOnly(reason)) = view.source.as_deref() {
            return Err(reason.clone());
        }
        if matches!(view.source, Some(Source::Protected | Source::Signed(_))) {
            return Err("受密码保护或含数字签名的 PDF 保持只读，不能生成 OCR 副本。".into());
        }
        let path = view.path.ok_or("文档已关闭。")?;
        if view.stamp.is_none()
            || FileStamp::read(path).map_err(|e| e.to_string())?.as_ref() != view.stamp
        {
            return Err(CHANGED.into());
        }
        let disk: super::SharedBytes = fs::read(path).map_err(|e| e.to_string())?.into();
        if let Some(src) = view.source.as_mut()
            && !src.matches(&disk)?
        {
            return Err(CHANGED.into());
        }
        if view.edit.is_some_and(|e| e.saved_bytes() != &*disk)
            || (view.source.is_none() && view.edit.is_none())
        {
            return Err(CHANGED.into());
        }
        certificates::check_copy_source(&disk).map_err(|e| format!("不能安全添加文字层：{e}"))?;
        let input = if let Some(e) = view.edit.filter(|e| e.has_unsaved_changes()) {
            e.revision_bytes().map_err(|e| e.to_string())?
        } else {
            disk.clone()
        };
        Ok(Snapshot {
            path: path.clone(),
            disk,
            input,
        })
    }
    fn advance<'p>(
        &mut self,
        pdfium: &'p Pdfium,
        views: &mut HashMap<u64, PdfDocument<'p>>,
        view: View<'_>,
    ) -> Result<Next, String> {
        self.guard.check()?;
        if self.snapshot.is_none() {
            if self.destination.file_name().is_none()
                || self.destination.try_exists().map_err(|e| e.to_string())?
            {
                return Err("请选择新的 PDF 文件名；不会覆盖原件或已有副本。".into());
            }
            let snap = self.snapshot(view)?;
            let native = pdfium
                .load_pdf_from_reader(Cursor::new(snap.input.clone()), None)
                .map_err(|e| e.to_string())?;
            if self.pages.is_empty()
                || self
                    .pages
                    .last()
                    .is_none_or(|&p| p >= native.pages().len() as usize)
                || self.pages.windows(2).any(|p| p[1] <= p[0])
            {
                return Err("请选择有效的文件页范围，每页仅一次。".into());
            }
            views.insert(self.ticket, native);
            self.snapshot = Some(snap);
        } else if view.path != self.snapshot.as_ref().map(|s| &s.path) {
            return Err(CHANGED.into());
        }
        let native = views.get(&self.ticket).ok_or("识别快照已关闭。")?;
        if let Some(result) = self.received.take() {
            let page = self.pages[self.next];
            let words = result.map_err(|e| format!("文件第 {} 页：{e}", page + 1))?;
            if words.is_empty() {
                self.summary.empty += 1;
            } else {
                self.summary.recognized += 1;
                self.layers.push(LayerPage { page, words });
            }
            self.next += 1;
        }
        if self.next == self.pages.len() {
            let snap = self.snapshot.as_ref().unwrap();
            if self.layers.is_empty() {
                snap.check_disk()?;
            } else {
                let bytes = layer::write(&snap.input, &self.layers)?;
                self.guard.check()?;
                validate(pdfium, &bytes, native.pages().len() as usize, &self.layers)?;
                publish(&self.destination, &bytes, snap, &self.guard)?;
                self.summary.path = Some(self.destination.clone());
            }
            return Ok(Next::Done);
        }
        let index = self.pages[self.next];
        let _ = self.notices.send(OcrEvent::Progress {
            done: self.next,
            total: self.pages.len(),
            page: index,
        });
        let page = native
            .pages()
            .get(index as i32)
            .map_err(|e| e.to_string())?;
        if page
            .text()
            .map_err(|e| e.to_string())?
            .all()
            .chars()
            .any(|c| !c.is_whitespace() && !c.is_control())
        {
            self.next += 1;
            self.summary.skipped_text += 1;
            return Ok(Next::Again);
        }
        raster(&page)
            .map(Next::Recognize)
            .map_err(|e| format!("第 {} 页渲染失败：{e}", index + 1))
    }
    pub(super) fn step<'p>(
        mut self: Box<Self>,
        pdfium: &'p Pdfium,
        views: &mut HashMap<u64, PdfDocument<'p>>,
        view: View<'_>,
        resume: impl FnOnce(Box<Self>) + Send + 'static,
    ) {
        let ticket = self.ticket;
        let result = match self.advance(pdfium, views, view) {
            Ok(Next::Again) => {
                resume(self);
                return;
            }
            Ok(Next::Recognize(raster)) => {
                let notices = self.notices.clone();
                let launch = std::thread::Builder::new()
                    .name("ocr-page".into())
                    .spawn(move || {
                        self.received = Some(raster.recognize(self.language, &self.guard));
                        resume(self);
                    });
                if let Err(e) = launch {
                    views.remove(&ticket);
                    let _ = notices.send(OcrEvent::Finished(Err(format!("无法启动文字识别：{e}"))));
                }
                return;
            }
            Ok(Next::Done) => Ok(self.summary),
            Err(e) => Err(e),
        };
        views.remove(&ticket);
        let _ = self.notices.send(OcrEvent::Finished(result));
    }
}
fn validate(
    pdfium: &Pdfium,
    bytes: &[u8],
    count: usize,
    layers: &[LayerPage],
) -> Result<(), String> {
    let document = pdfium
        .load_pdf_from_byte_slice(bytes, None)
        .map_err(|e| e.to_string())?;
    if document
        .pages()
        .page_sizes()
        .map_err(|e| e.to_string())?
        .len()
        != count
    {
        return Err("副本页数校验失败，未写出。".into());
    }
    let compact = |s: &str| {
        s.chars()
            .filter(|c| !c.is_whitespace() && !c.is_control())
            .collect::<String>()
    };
    for layer in layers {
        let page = document
            .pages()
            .get(layer.page as i32)
            .map_err(|e| e.to_string())?;
        let text = page.text().map_err(|e| e.to_string())?.all();
        let wanted = layer
            .words
            .iter()
            .map(|w| compact(&w.text))
            .collect::<String>();
        if compact(&text) != wanted {
            return Err(format!(
                "第 {} 页文字层未能按识别顺序读回，未创建副本。",
                layer.page + 1
            ));
        }
    }
    Ok(())
}
fn publish(path: &Path, bytes: &[u8], snapshot: &Snapshot, guard: &Guard) -> Result<(), String> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp =
        tempfile::NamedTempFile::new_in(dir).map_err(|e| format!("无法暂存 OCR 副本：{e}"))?;
    temp.write_all(bytes)
        .and_then(|()| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    snapshot.check_disk()?;
    guard.check()?;
    temp.persist_noclobber(path)
        .map_err(|e| format!("不能保存为这一文件名：{}", e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bitmap_bounds_keep_aspect_and_fit_engine() {
        assert_eq!(dimensions(612., 792.).unwrap(), (2550, 3300));
        for (x, y) in [(9999., 9999.), (8000., 500.), (12., 18000.)] {
            let (w, h) = dimensions(x, y).unwrap();
            assert!(w.max(h) <= 4096 && w * h <= 12_000_000);
        }
        assert!(dimensions(0., 60.).is_err());
    }
}
