//! One PDFium owner for every tab. Visible renders preempt incremental background work.
use super::certificates::{self, Action as CertificateAction, CertificateReport};
use super::creation::{self, CreationPreview, CreationSource, Reply};
use super::editing::parts::{SplitChannel, SplitHandle, SplitStage, SplitStep};
use super::editing::session::EditSession;
use super::ocr::{self, OcrHandle, OcrLanguage};
use super::output::{self, OutputHandle, OutputJob, OutputRequest};
use super::recovery::{self, Notice as DraftNotice};
use crate::editing::SplitPlan;
use crate::editing::{EditAction, EditSnapshot, SaveTarget};
use crate::{
    model::{Glyph, PageSize, PageText, RenderKey, TextRange},
    reading::{OutlineEntry, PageLink, SearchMatch, SearchPattern},
};
use eframe::egui;
use pdfium_render::prelude::*;
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
    time::Instant,
};

pub struct OpenRequest {
    pub id: u64,
    pub path: PathBuf,
    pub password: Option<String>,
}
pub struct SearchRequest {
    pub id: u64,
    pub generation: u64,
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
}
struct SearchJob {
    request: SearchRequest,
    regex: bool,
    pattern: std::cell::OnceCell<Result<SearchPattern, String>>,
    page: usize,
    failed: usize,
    without_text: usize,
}
struct CopyJob {
    id: u64,
    ticket: u64,
    selection: Option<TextRange>,
    page: usize,
    text: String,
}
struct CoverJob {
    path: PathBuf,
    reply: mpsc::Sender<Option<egui::ColorImage>>,
}
enum EditTask {
    Certificate(certificates::Task),
    Load(u64),
    Originals(
        u64,
        usize,
        mpsc::Sender<Result<crate::editing::original::OriginalPage, String>>,
    ),
    Apply(u64, EditAction),
    Save(u64, SaveTarget),
    Extract(u64, Vec<usize>, PathBuf),
    Split(u64, SplitPlan, PathBuf, SplitChannel),
}
#[derive(Default)]
struct Mailbox {
    certificates: HashMap<u64, Arc<AtomicBool>>,
    recovery: VecDeque<recovery::Request>,
    opens: VecDeque<OpenRequest>,
    closes: Vec<u64>,
    renders: VecDeque<(u64, RenderKey)>,
    thumbnails: VecDeque<(u64, RenderKey)>,
    covers: VecDeque<CoverJob>,
    outlines: VecDeque<u64>,
    labels: VecDeque<(u64, Vec<String>)>,
    searches: VecDeque<SearchJob>,
    generations: HashMap<u64, u64>,
    copies: VecDeque<CopyJob>,
    copying: HashMap<u64, u64>,
    next_copy: u64,
    edits: VecDeque<EditTask>,
    ocr: VecDeque<Box<ocr::Job>>,
    next_ocr: u64,
    outputs: VecDeque<OutputJob>,
    creations: VecDeque<creation::Task>,
    creation_closed: bool,
    output_epochs: HashMap<u64, Arc<AtomicU64>>,
    stop: bool,
}
pub enum WorkerEvent {
    CertificateSigned {
        id: u64,
        result: Result<Option<PathBuf>, String>,
    },
    CertificatesVerified {
        id: u64,
        result: Result<Vec<CertificateReport>, String>,
    },
    Opened {
        id: u64,
        path: PathBuf,
        pages: Vec<PageSize>,
        elapsed_ms: u128,
        copy_allowed: bool,
    },
    OpenFailed {
        id: u64,
        message: String,
        password_required: bool,
    },
    Rendered {
        id: u64,
        key: RenderKey,
        width: usize,
        height: usize,
        image: egui::ColorImage,
        text: Result<Arc<PageText>, String>,
        links: Arc<Vec<PageLink>>,
        label: Option<String>,
        elapsed_ms: u128,
    },
    RenderFailed {
        id: u64,
        key: RenderKey,
        message: String,
    },
    Thumbnail {
        id: u64,
        key: RenderKey,
        image: Result<egui::ColorImage, String>,
    },
    Outline {
        id: u64,
        entries: Vec<OutlineEntry>,
    },
    PageLabels {
        id: u64,
        result: Result<Vec<String>, String>,
    },
    SearchProgress {
        id: u64,
        generation: u64,
        matches: Vec<SearchMatch>,
        scanned: usize,
        total: usize,
        finished: bool,
        failed_pages: usize,
        without_text: usize,
    },
    SearchInvalid {
        id: u64,
        generation: u64,
        message: String,
    },
    CopyProgress {
        id: u64,
        ticket: u64,
        scanned: usize,
        total: usize,
    },
    Copied {
        id: u64,
        ticket: u64,
        result: Result<String, String>,
    },
    EditReady {
        id: u64,
        result: Result<EditSnapshot, String>,
        changed: bool,
    },
    Saved {
        id: u64,
        result: Result<PathBuf, String>,
    },
    Extracted {
        id: u64,
        result: Result<(PathBuf, Option<String>), String>,
    },
    Unavailable(String),
}
impl WorkerEvent {
    pub fn document_id(&self) -> Option<u64> {
        match self {
            Self::CertificateSigned { id, .. }
            | Self::CertificatesVerified { id, .. }
            | Self::EditReady { id, .. }
            | Self::Saved { id, .. }
            | Self::Extracted { id, .. }
            | Self::Opened { id, .. }
            | Self::OpenFailed { id, .. }
            | Self::Rendered { id, .. }
            | Self::RenderFailed { id, .. }
            | Self::Thumbnail { id, .. }
            | Self::Outline { id, .. }
            | Self::PageLabels { id, .. }
            | Self::SearchProgress { id, .. }
            | Self::SearchInvalid { id, .. }
            | Self::CopyProgress { id, .. }
            | Self::Copied { id, .. } => Some(*id),
            Self::Unavailable(_) => None,
        }
    }
}
#[derive(Clone)]
pub struct PdfRequests {
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
}
impl PdfRequests {
    pub(in crate::pdf) fn certificate(&self, task: certificates::Task) {
        self.change(|s| {
            if let Some(previous) = s.certificates.insert(task.id, task.active.clone()) {
                previous.store(false, Ordering::Release);
            }
            s.edits.push_back(EditTask::Certificate(task));
        });
    }
    pub fn sign_certificate(&self, id: u64, destination: PathBuf) {
        self.certificate(certificates::Task::new(
            id,
            CertificateAction::Sign(destination),
        ));
    }
    pub fn verify_certificates(&self, id: u64) {
        self.certificate(certificates::Task::new(id, CertificateAction::Verify));
    }
    /// Opt in explicitly: diagnostics and PDF workers without an application
    /// state directory do not create persistent recovery data.
    pub fn enable_drafts(&self, root: PathBuf) -> mpsc::Receiver<DraftNotice> {
        let (tx, rx) = mpsc::channel();
        self.change(|s| s.recovery.push_back(recovery::Request::Start(root, tx)));
        rx
    }
    pub fn scan_drafts(&self) {
        self.change(|s| s.recovery.push_back(recovery::Request::Scan));
    }
    pub fn recover_draft(&self, key: String, dest: PathBuf) {
        self.change(|s| s.recovery.push_back(recovery::Request::Restore(key, dest)));
    }
    pub fn delete_draft(&self, key: String) {
        self.change(|s| s.recovery.push_back(recovery::Request::Delete(key)));
    }
    pub fn discard_draft(&self, id: u64) -> mpsc::Receiver<Result<(), String>> {
        let (tx, rx) = mpsc::channel();
        self.change(|s| s.recovery.push_back(recovery::Request::Discard(id, tx)));
        rx
    }
    #[cfg(test)]
    pub(crate) fn detached() -> Self {
        Self {
            mailbox: Arc::new((Mutex::new(Mailbox::default()), Condvar::new())),
        }
    }
    fn change<T>(&self, apply: impl FnOnce(&mut Mailbox) -> T) -> T {
        let (lock, notify) = &*self.mailbox;
        let mut state = lock.lock().expect("PDF mailbox poisoned");
        let result = apply(&mut state);
        notify.notify_one();
        result
    }
    pub fn open(&self, request: OpenRequest) {
        self.change(|s| {
            if let Some(active) = s.certificates.remove(&request.id) {
                active.store(false, Ordering::Release);
            }
            if let Some(epoch) = s.output_epochs.remove(&request.id) {
                epoch.fetch_add(1, Ordering::Release);
            }
            s.opens.retain(|r| r.id != request.id);
            s.opens.push_back(request);
        });
    }
    pub fn render(&self, id: u64, keys: &[RenderKey]) {
        self.change(|s| s.renders = keys.iter().take(8).map(|k| (id, *k)).collect());
    }
    pub fn thumbnails(&self, id: u64, keys: &[RenderKey]) {
        self.change(|s| s.thumbnails = keys.iter().take(12).map(|k| (id, *k)).collect());
    }
    /// Independent of tab IDs, rendering plans and the shared event channel.
    /// A stale request can be abandoned when the shelf is refreshed.
    pub(crate) fn cover(&self, path: PathBuf) -> mpsc::Receiver<Option<egui::ColorImage>> {
        let (reply, rx) = mpsc::channel();
        self.change(|s| {
            if !s.stop && !s.creation_closed {
                if s.covers.len() >= 2 {
                    s.covers.pop_front();
                }
                s.covers.push_back(CoverJob { path, reply });
            }
        });
        rx
    }
    pub fn outline(&self, id: u64) {
        self.change(|s| {
            if !s.outlines.contains(&id) {
                s.outlines.push_back(id);
            }
        });
    }
    pub fn page_labels(&self, id: u64) {
        self.change(|s| {
            if !s.labels.iter().any(|job| job.0 == id) {
                s.labels.push_back((id, Vec::new()));
            }
        });
    }
    pub fn search(&self, request: SearchRequest) {
        self.queue_search(request, false);
    }
    pub fn search_regex(&self, request: SearchRequest) {
        self.queue_search(request, true);
    }
    fn queue_search(&self, request: SearchRequest, regex: bool) {
        self.change(|s| {
            s.searches.retain(|j| j.request.id != request.id);
            s.generations.insert(request.id, request.generation);
            s.searches.push_back(SearchJob {
                request,
                regex,
                pattern: std::cell::OnceCell::new(),
                page: 0,
                failed: 0,
                without_text: 0,
            });
        });
    }
    pub fn stop_search(&self, id: u64) {
        self.change(|s| {
            s.searches.retain(|j| j.request.id != id);
            s.generations.remove(&id);
        });
    }
    pub fn copy_all(&self, id: u64) {
        self.copy_text(id, None);
    }
    pub fn copy_text(&self, id: u64, selection: Option<TextRange>) -> u64 {
        self.change(|s| {
            s.copies.retain(|j| j.id != id);
            s.next_copy += 1;
            let ticket = s.next_copy;
            s.copying.insert(id, ticket);
            s.copies.push_back(CopyJob {
                id,
                ticket,
                page: selection.map_or(0, |r| *r.pages().start()),
                selection,
                text: String::new(),
            });
            ticket
        })
    }
    pub fn stop_copy(&self, id: u64) {
        self.change(|s| {
            s.copying.remove(&id);
            s.copies.retain(|j| j.id != id);
        });
    }
    pub fn prepare_edit(&self, id: u64) {
        self.change(|s| s.edits.push_back(EditTask::Load(id)));
    }
    pub fn original_objects(
        &self,
        id: u64,
        page: usize,
    ) -> Reply<crate::editing::original::OriginalPage> {
        let (tx, rx) = mpsc::channel();
        self.change(|s| {
            if s.stop || s.creation_closed {
                let _ = tx.send(Err("PDF 工作线程不可用。".into()));
            } else {
                // Only the latest visible page needs inspection. Preserve every edit/save
                // task, and complete superseded readers rather than leaving them waiting.
                s.edits.retain(|job| {
                    if let EditTask::Originals(doc, _, reply) = job
                        && *doc == id
                    {
                        let _ = reply.send(Err("已切换检查页面。".into()));
                        false
                    } else {
                        true
                    }
                });
                s.edits.push_back(EditTask::Originals(id, page, tx))
            }
        });
        rx
    }
    pub fn edit(&self, id: u64, action: EditAction) {
        self.change(|s| {
            if let Some(active) = s.certificates.get(&id) {
                active.store(false, Ordering::Release);
            }
            if let Some(epoch) = s.output_epochs.remove(&id) {
                epoch.fetch_add(1, Ordering::Release);
            }
            s.edits.push_back(EditTask::Apply(id, action));
        });
    }
    pub fn ocr(
        &self,
        id: u64,
        pages: Vec<usize>,
        language: OcrLanguage,
        destination: PathBuf,
    ) -> OcrHandle {
        self.change(|s| {
            s.next_ocr += 1;
            let epoch = s.output_epochs.entry(id).or_default().clone();
            let (handle, job) = ocr::job(id, s.next_ocr, pages, language, destination, epoch);
            if s.stop || s.creation_closed {
                job.unavailable();
            } else {
                s.ocr.push_back(job);
            }
            handle
        })
    }
    pub fn output(&self, id: u64, request: OutputRequest) -> OutputHandle {
        self.change(|s| {
            let epoch = s.output_epochs.entry(id).or_default().clone();
            let (handle, job) = output::job(id, request, epoch);
            s.outputs.push_back(job);
            handle
        })
    }
    pub fn prepare_creation(&self, sources: Vec<CreationSource>) -> Reply<CreationPreview> {
        self.prepare_creation_cancellable(sources, Arc::new(AtomicBool::new(false)))
    }
    pub fn prepare_creation_cancellable(
        &self,
        sources: Vec<CreationSource>,
        cancelled: Arc<AtomicBool>,
    ) -> Reply<CreationPreview> {
        self.enqueue_creation(creation::Task::prepare(sources, cancelled))
    }
    pub fn creation_thumbnail(
        &self,
        preview: &CreationPreview,
        page: usize,
    ) -> Reply<egui::ColorImage> {
        self.enqueue_creation(creation::Task::thumb(preview, page))
    }
    pub fn publish_creation(&self, preview: &CreationPreview, path: PathBuf) -> Reply<PathBuf> {
        self.enqueue_creation(creation::Task::publish(preview, path))
    }
    fn enqueue_creation<T>(&self, (task, reply): (creation::Task, Reply<T>)) -> Reply<T> {
        self.change(|s| {
            if s.stop || s.creation_closed {
                task.unavailable()
            } else {
                s.creations.push_back(task)
            }
        });
        reply
    }
    pub fn save(&self, id: u64, target: SaveTarget) {
        self.change(|s| {
            if let Some(active) = s.certificates.get(&id) {
                active.store(false, Ordering::Release);
            }
            s.edits.push_back(EditTask::Save(id, target));
        });
    }
    pub fn extract(&self, id: u64, pages: Vec<usize>, path: PathBuf) {
        self.change(|s| s.edits.push_back(EditTask::Extract(id, pages, path)));
    }
    pub fn split(&self, id: u64, plan: SplitPlan, directory: PathBuf) -> SplitHandle {
        self.change(|s| {
            let (channel, handle) =
                SplitChannel::new(s.output_epochs.entry(id).or_default().clone());
            s.edits
                .push_back(EditTask::Split(id, plan, directory, channel));
            handle
        })
    }
    pub fn close(&self, id: u64) {
        self.change(|s| {
            if let Some(active) = s.certificates.remove(&id) {
                active.store(false, Ordering::Release);
            }
            if let Some(epoch) = s.output_epochs.remove(&id) {
                epoch.fetch_add(1, Ordering::Release);
            }
            s.closes.push(id);
            s.opens.retain(|r| r.id != id);
            s.renders.retain(|r| r.0 != id);
            s.thumbnails.retain(|r| r.0 != id);
            s.outlines.retain(|r| *r != id);
            s.labels.retain(|job| job.0 != id);
            s.searches.retain(|r| r.request.id != id);
            s.generations.remove(&id);
            s.copying.remove(&id);
            s.copies.retain(|r| r.id != id);
        });
    }
}
pub struct PdfWorker {
    requests: PdfRequests,
    pub events: mpsc::Receiver<WorkerEvent>,
}
impl PdfWorker {
    pub fn start(context: egui::Context) -> Self {
        let mailbox = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let (sender, events) = mpsc::sync_channel(2);
        let shared = mailbox.clone();
        thread::Builder::new()
            .name("pdf-owner".into())
            .spawn(move || run_worker(shared, sender, context))
            .expect("could not start PDF worker");
        Self {
            requests: PdfRequests { mailbox },
            events,
        }
    }
    pub fn requests(&self) -> PdfRequests {
        self.requests.clone()
    }
    pub fn open(&self, request: OpenRequest) {
        self.requests.open(request);
    }
    pub fn render(&self, id: u64, keys: &[RenderKey]) {
        self.requests.render(id, keys);
    }
}
impl Drop for PdfWorker {
    fn drop(&mut self) {
        self.requests.change(|s| {
            s.stop = true;
            for epoch in s.output_epochs.values() {
                epoch.fetch_add(1, Ordering::Release);
            }
            for active in s.certificates.values() {
                active.store(false, Ordering::Release);
            }
        });
    }
}
fn publish(
    sender: &mpsc::SyncSender<WorkerEvent>,
    context: &egui::Context,
    event: WorkerEvent,
) -> bool {
    let ok = sender.send(event).is_ok();
    context.request_repaint();
    ok
}
fn run_worker(
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
    sender: mpsc::SyncSender<WorkerEvent>,
    context: egui::Context,
) {
    // Creation is available even before a tab opens. A missing DLL must answer
    // outstanding and subsequent requests rather than leave its dialog pending.
    struct CreationLifetime<'a>(&'a Mutex<Mailbox>);
    impl Drop for CreationLifetime<'_> {
        fn drop(&mut self) {
            if let Ok(mut s) = self.0.lock() {
                s.creation_closed = true;
                s.covers.clear();
                for job in s.ocr.drain(..) {
                    job.unavailable();
                }
                for task in s.creations.drain(..) {
                    task.unavailable();
                }
            }
        }
    }
    let _creation_lifetime = CreationLifetime(&mailbox.0);
    let runtime_path = match super::runtime_path() {
        Ok(p) => p,
        Err(e) => {
            publish(
                &sender,
                &context,
                WorkerEvent::Unavailable(format!("无法定位 PDF 运行库：{e}")),
            );
            return;
        }
    };
    let pdfium = match Pdfium::bind_to_library(runtime_path) {
        Ok(b) => Pdfium::new(b),
        Err(e) => {
            publish(
                &sender,
                &context,
                WorkerEvent::Unavailable(format!(
                    "PDF 运行库无法加载：{e}。请运行 scripts/setup-pdfium.ps1 后重新启动。"
                )),
            );
            return;
        }
    };
    let mut documents = HashMap::new();
    let mut recovery = recovery::Owner::default();
    let mut paths = HashMap::<u64, PathBuf>::new();
    let mut stamps = HashMap::new();
    let mut sources = HashMap::new();
    let mut ocr_views = HashMap::new();
    let mut edits = HashMap::<u64, EditSession>::new();
    let mut splits = VecDeque::new();
    let mut permissions = HashMap::new();
    let mut texts: HashMap<(u64, usize), Arc<PageText>> = HashMap::new();
    enum Task {
        Recovery(recovery::Request),
        Close(u64),
        Open(OpenRequest),
        Render(u64, RenderKey),
        Thumb(u64, RenderKey),
        Outline(u64),
        Labels(u64, Vec<String>),
        Search(SearchJob),
        Copy(CopyJob),
        Edit(EditTask),
        Split(u64, SplitStage, SplitChannel),
        Output(Box<OutputJob>),
        Ocr(Box<ocr::Job>),
        Creation(creation::Task),
        Cover(CoverJob),
    }
    loop {
        let task = {
            let (lock, notify) = &*mailbox;
            let mut s = lock.lock().expect("PDF mailbox poisoned");
            while !s.stop
                && s.recovery.is_empty()
                && s.closes.is_empty()
                && s.opens.is_empty()
                && s.renders.is_empty()
                && s.thumbnails.is_empty()
                && s.outlines.is_empty()
                && s.labels.is_empty()
                && s.searches.is_empty()
                && s.copies.is_empty()
                && s.edits.is_empty()
                && splits.is_empty()
                && s.outputs.is_empty()
                && s.ocr.is_empty()
                && s.creations.is_empty()
                && s.covers.is_empty()
            {
                s = notify.wait(s).expect("PDF mailbox poisoned");
            }
            if s.stop {
                break;
            }
            if let Some(id) = s.closes.pop() {
                Task::Close(id)
            } else if let Some(request) = s.recovery.pop_front() {
                Task::Recovery(request)
            } else if let Some((id, key)) = s.renders.pop_front() {
                Task::Render(id, key)
            } else if let Some(r) = s.opens.pop_front() {
                Task::Open(r)
            } else if let Some(edit) = s.edits.pop_front() {
                Task::Edit(edit)
            } else if let Some(job) = s.outputs.pop_front() {
                Task::Output(Box::new(job))
            } else if let Some(job) = s.ocr.pop_front() {
                Task::Ocr(job)
            } else if let Some(job) = s.creations.pop_front() {
                Task::Creation(job)
            } else if let Some((id, key)) = s.thumbnails.pop_front() {
                Task::Thumb(id, key)
            } else if let Some(id) = s.outlines.pop_front() {
                Task::Outline(id)
            } else if let Some(job) = s.copies.pop_front() {
                Task::Copy(job)
            } else if let Some(job) = s.searches.pop_front() {
                Task::Search(job)
            } else if let Some((id, found)) = s.labels.pop_front() {
                Task::Labels(id, found)
            } else if let Some((id, stage, channel)) = splits.pop_front() {
                Task::Split(id, stage, channel)
            } else {
                Task::Cover(s.covers.pop_front().expect("cover task"))
            }
        };
        let event = match task {
            Task::Cover(job) => {
                let _ = job.reply.send(shelf_cover(&pdfium, &job.path));
                None
            }
            Task::Recovery(request) => {
                recovery.run(request, &pdfium);
                context.request_repaint();
                None
            }
            Task::Split(id, stage, channel) => {
                let step = stage.step(&channel, |pages, path| {
                    edits
                        .get(&id)
                        .ok_or("文档已关闭。")?
                        .extract_objects(&pdfium, pages, path)
                });
                match step {
                    Ok(SplitStep::More(stage)) => splits.push_back((id, stage, channel)),
                    Ok(SplitStep::Done(report)) => channel.finish(Ok(report)),
                    Err(e) => channel.finish(Err(e.to_string())),
                }
                context.request_repaint();
                None
            }
            Task::Creation(job) => {
                if let Some(job) = job.step(&pdfium) {
                    mailbox
                        .0
                        .lock()
                        .expect("PDF mailbox poisoned")
                        .creations
                        .push_back(job);
                } else {
                    context.request_repaint();
                }
                None
            }
            Task::Ocr(job) => {
                let id = job.id;
                let view = ocr::View {
                    path: paths.get(&id),
                    stamp: stamps.get(&id).and_then(Option::as_ref),
                    source: sources.get_mut(&id),
                    edit: edits.get(&id),
                };
                let request = PdfRequests {
                    mailbox: mailbox.clone(),
                };
                job.step(&pdfium, &mut ocr_views, view, move |next| {
                    request.change(|s| {
                        if s.stop || s.creation_closed {
                            next.unavailable();
                        } else {
                            s.ocr.push_back(next);
                        }
                    })
                });
                context.request_repaint();
                None
            }
            Task::Output(job) => {
                let document = documents.get(&job.id);
                let access = permissions.get(&job.id).copied().unwrap_or_default();
                let source = paths
                    .get(&job.id)
                    .map(PathBuf::as_path)
                    .zip(stamps.get(&job.id).and_then(Option::as_ref));
                if let Some(job) = job.step(document, access, source) {
                    mailbox
                        .0
                        .lock()
                        .expect("PDF mailbox poisoned")
                        .outputs
                        .push_back(job);
                }
                context.request_repaint();
                None
            }
            Task::Close(id) => {
                recovery.close(id);
                sources.remove(&id);
                documents.remove(&id);
                paths.remove(&id);
                stamps.remove(&id);
                edits.remove(&id);
                permissions.remove(&id);
                texts.retain(|(doc, _), _| *doc != id);
                None
            }
            Task::Open(request) => {
                let start = Instant::now();
                let result =
                    super::access::open(&pdfium, &request.path, request.password.as_deref())
                        .and_then(|(candidate, access, source)| {
                            let sizes = candidate.pages().page_sizes()?;
                            if sizes.is_empty() {
                                return Err(PdfiumError::NoPagesInDocument);
                            }
                            if sizes.iter().any(|s| {
                                !s.width().value.is_finite()
                                    || !s.height().value.is_finite()
                                    || s.width().value <= 0.0
                                    || s.height().value <= 0.0
                            }) {
                                return Err(PdfiumError::PdfiumFunctionReturnValueIndicatedFailure);
                            }
                            let pages = sizes
                                .into_iter()
                                .map(|s| PageSize {
                                    width: s.width().value,
                                    height: s.height().value,
                                })
                                .collect();
                            Ok((candidate, pages, access, source))
                        });
                Some(match result {
                    Ok((candidate, pages, access, source)) => {
                        recovery.saved(request.id);
                        sources.insert(request.id, source);
                        stamps.insert(
                            request.id,
                            crate::editing::FileStamp::read(&request.path)
                                .ok()
                                .flatten(),
                        );
                        paths.insert(request.id, request.path.clone());
                        edits.remove(&request.id);
                        texts.retain(|(id, _), _| *id != request.id);
                        documents.insert(request.id, candidate);
                        permissions.insert(request.id, access);
                        WorkerEvent::Opened {
                            id: request.id,
                            path: request.path,
                            pages,
                            copy_allowed: access.copy,
                            elapsed_ms: start.elapsed().as_millis(),
                        }
                    }
                    Err(error) => WorkerEvent::OpenFailed {
                        id: request.id,
                        password_required: matches!(
                            error,
                            PdfiumError::PdfiumLibraryInternalError(
                                PdfiumInternalError::PasswordError
                            )
                        ),
                        message: format!("无法打开 PDF：{error}"),
                    },
                })
            }
            Task::Edit(EditTask::Certificate(cert)) => {
                let id = cert.id;
                let request = PdfRequests {
                    mailbox: mailbox.clone(),
                };
                let current = request.change(|s| {
                    s.certificates
                        .get(&id)
                        .is_some_and(|a| Arc::ptr_eq(a, &cert.active))
                });
                if !current {
                    continue;
                }
                let token = cert.active.clone();
                let view = certificates::View {
                    pdfium: &pdfium,
                    native: documents.get(&id),
                    path: paths.get(&id),
                    stamp: stamps.get(&id).and_then(Option::as_ref),
                    source: sources.get_mut(&id),
                    edit: edits.get(&id),
                };
                let event = cert.run(view, move |task| {
                    request.change(|s| {
                        if !s.stop {
                            s.edits.push_back(EditTask::Certificate(task));
                        }
                    })
                });
                if event.is_some() {
                    let mut state = mailbox.0.lock().expect("PDF mailbox poisoned");
                    if !state
                        .certificates
                        .get(&id)
                        .is_some_and(|a| Arc::ptr_eq(a, &token))
                    {
                        continue;
                    }
                    state.certificates.remove(&id);
                }
                event
            }
            Task::Edit(task) => {
                let id = match &task {
                    EditTask::Certificate(_) => unreachable!(),
                    EditTask::Load(id)
                    | EditTask::Originals(id, _, _)
                    | EditTask::Apply(id, _)
                    | EditTask::Save(id, _)
                    | EditTask::Extract(id, _, _)
                    | EditTask::Split(id, _, _, _) => *id,
                };
                let Some(document) = documents.get(&id) else {
                    if let EditTask::Originals(_, _, tx) = &task {
                        let _ = tx.send(Err("文档已关闭。".into()));
                        context.request_repaint();
                    }
                    if let EditTask::Split(_, _, _, reply) = task {
                        reply.finish(Err("文档已关闭。".into()));
                        context.request_repaint();
                    }
                    continue;
                };
                if let std::collections::hash_map::Entry::Vacant(entry) = edits.entry(id) {
                    let result = paths
                        .get(&id)
                        .ok_or_else(|| "文档已关闭。".to_string())
                        .and_then(|path| {
                            const CHANGED: &str =
                                "文件自打开后已被其他程序修改，请重新加载后编辑。";
                            let stamp =
                                crate::editing::FileStamp::read(path).map_err(|e| e.to_string())?;
                            if stamp.is_none() || stamp != stamps.get(&id).cloned().flatten() {
                                return Err(CHANGED.into());
                            }
                            let source = sources
                                .get(&id)
                                .ok_or("无法确认已打开的文件版本，请重新加载。")?;
                            source.can_start_edit()?;
                            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                            if !source.matches(&bytes)? {
                                return Err(CHANGED.into());
                            }
                            EditSession::from_source(path, bytes, stamp).map_err(|e| e.to_string())
                        });
                    match result {
                        Ok(session) => {
                            entry.insert(session);
                        }
                        Err(error) => {
                            if let EditTask::Originals(_, _, tx) = &task {
                                let _ = tx.send(Err(error));
                                context.request_repaint();
                                continue;
                            }
                            if let EditTask::Split(_, _, _, reply) = task {
                                reply.finish(Err(error));
                                context.request_repaint();
                                continue;
                            }
                            if !publish(
                                &sender,
                                &context,
                                WorkerEvent::EditReady {
                                    id,
                                    result: Err(error),
                                    changed: false,
                                },
                            ) {
                                break;
                            }
                            continue;
                        }
                    }
                }
                let session = edits.get_mut(&id).expect("edit session loaded");
                Some(match task {
                    EditTask::Certificate(_) => unreachable!(),
                    EditTask::Originals(_, page, tx) => {
                        let _ = tx.send(
                            session
                                .original_objects(document, page)
                                .map_err(|e| e.to_string()),
                        );
                        context.request_repaint();
                        continue;
                    }
                    EditTask::Split(_, plan, directory, reply) => {
                        match session.prepare_split(document, &plan, directory) {
                            Ok(stage) => splits.push_back((id, stage, reply)),
                            Err(e) => reply.finish(Err(e.to_string())),
                        }
                        context.request_repaint();
                        continue;
                    }
                    EditTask::Load(_) => WorkerEvent::EditReady {
                        id,
                        result: session.snapshot(document, None).map_err(|e| e.to_string()),
                        changed: false,
                    },
                    EditTask::Apply(_, action) => {
                        let result = session
                            .apply(&pdfium, document, action)
                            .map_err(|e| e.to_string());
                        match result {
                            Ok((candidate, impact)) => {
                                if let Some(path) = paths.get(&id) {
                                    recovery.edited(
                                        id,
                                        path,
                                        session,
                                        candidate.pages().len() as usize,
                                    );
                                }
                                let snapshot = session
                                    .snapshot(&candidate, impact)
                                    .map_err(|e| e.to_string());
                                documents.insert(id, candidate);
                                texts.retain(|(doc, _), _| *doc != id);
                                let mut s = mailbox.0.lock().expect("PDF mailbox poisoned");
                                s.renders.retain(|r| r.0 != id);
                                s.thumbnails.retain(|r| r.0 != id);
                                s.labels.retain(|(doc, _)| *doc != id);
                                s.searches.retain(|j| j.request.id != id);
                                s.generations.remove(&id);
                                s.copies.retain(|j| j.id != id);
                                s.copying.remove(&id);
                                WorkerEvent::EditReady {
                                    id,
                                    result: snapshot,
                                    changed: true,
                                }
                            }
                            Err(error) => WorkerEvent::EditReady {
                                id,
                                result: Err(error),
                                changed: false,
                            },
                        }
                    }
                    EditTask::Save(_, target) => {
                        let destination = match &target {
                            SaveTarget::Current => paths.get(&id),
                            SaveTarget::As { path, .. } => Some(path),
                        };
                        let conflict = destination.is_some_and(|target| {
                            paths.iter().any(|(other, path)| {
                                *other != id
                                    && path
                                        .canonicalize()
                                        .ok()
                                        .zip(target.canonicalize().ok())
                                        .is_some_and(|(a, b)| a == b)
                            })
                        });
                        let result = if conflict {
                            Err("目标文件已在另一个标签打开。请关闭该标签，或另存到新路径。".into())
                        } else {
                            session.save(&pdfium, target).map_err(|e| e.to_string())
                        };
                        if let Ok(path) = &result {
                            recovery.saved(id);
                            sources.remove(&id); // EditSession now owns the exact saved bytes.
                            stamps.insert(id, crate::editing::FileStamp::read(path).ok().flatten());
                            paths.insert(id, path.clone());
                        }
                        WorkerEvent::Saved { id, result }
                    }
                    EditTask::Extract(_, selected, path) => {
                        let result = session
                            .extract_report(&pdfium, &selected, &path)
                            .map(|impact| (path, impact))
                            .map_err(|e| e.to_string());
                        WorkerEvent::Extracted { id, result }
                    }
                })
            }
            Task::Render(id, key) => {
                let Some(document) = documents.get(&id) else {
                    continue;
                };
                let start = Instant::now();
                let result = (|| {
                    let page = document.pages().get(key.page as i32)?;
                    let bitmap = page.render_with_config(
                        &PdfRenderConfig::new().set_target_width(key.width as i32),
                    )?;
                    let (width, height) = (bitmap.width() as usize, bitmap.height() as usize);
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [width, height],
                        &bitmap.as_rgba_bytes(),
                    );
                    let text = if let Some(text) = texts.get(&(id, key.page)) {
                        Ok(text.clone())
                    } else {
                        extract_text(&page)
                            .map(|text| {
                                if texts.len() >= 16 {
                                    texts.clear();
                                }
                                let text = Arc::new(text);
                                texts.insert((id, key.page), text.clone());
                                text
                            })
                            .map_err(|e| e.to_string())
                    };
                    let links = Arc::new(super::navigation::links(document, &page));
                    Ok::<_, PdfiumError>((
                        width,
                        height,
                        image,
                        text,
                        links,
                        page.label().map(str::to_owned),
                    ))
                })();
                Some(match result {
                    Ok((width, height, image, text, links, label)) => WorkerEvent::Rendered {
                        id,
                        key,
                        width,
                        height,
                        image,
                        text,
                        links,
                        label,
                        elapsed_ms: start.elapsed().as_millis(),
                    },
                    Err(e) => WorkerEvent::RenderFailed {
                        id,
                        key,
                        message: e.to_string(),
                    },
                })
            }
            Task::Thumb(id, key) => {
                let Some(document) = documents.get(&id) else {
                    continue;
                };
                let image = document
                    .pages()
                    .get(key.page as i32)
                    .and_then(|p| {
                        let b = p.render_with_config(
                            &PdfRenderConfig::new().set_target_width(key.width as i32),
                        )?;
                        Ok(egui::ColorImage::from_rgba_unmultiplied(
                            [b.width() as usize, b.height() as usize],
                            &b.as_rgba_bytes(),
                        ))
                    })
                    .map_err(|e| e.to_string());
                Some(WorkerEvent::Thumbnail { id, key, image })
            }
            Task::Outline(id) => documents.get(&id).map(|d| WorkerEvent::Outline {
                id,
                entries: super::navigation::outline(d),
            }),
            Task::Labels(id, mut found) => {
                let Some(document) = documents.get(&id) else {
                    continue;
                };
                let pages = document.pages();
                let count = pages.len() as usize;
                // Only index when labels were observed or explicitly requested. Yield between
                // small batches so thumbnail, search and visible-page jobs keep their priority.
                let end = (found.len() + 8).min(count);
                let chunk = (found.len()..end).try_for_each(|index| {
                    let page = pages.get(index as i32)?;
                    found.push(page.label().unwrap_or_default().to_owned());
                    Ok::<(), PdfiumError>(())
                });
                match chunk {
                    Err(e) => Some(WorkerEvent::PageLabels {
                        id,
                        result: Err(e.to_string()),
                    }),
                    Ok(()) if end == count => Some(WorkerEvent::PageLabels {
                        id,
                        result: Ok(found),
                    }),
                    Ok(()) => {
                        mailbox
                            .0
                            .lock()
                            .expect("PDF mailbox poisoned")
                            .labels
                            .push_back((id, found));
                        None
                    }
                }
            }
            Task::Search(mut job) => 'search: {
                let id = job.request.id;
                let generation = job.request.generation;
                if mailbox
                    .0
                    .lock()
                    .expect("PDF mailbox poisoned")
                    .generations
                    .get(&id)
                    != Some(&generation)
                {
                    break 'search None;
                }
                let Some(document) = documents.get(&id) else {
                    break 'search None;
                };
                let request = &job.request;
                let pattern = match job.pattern.get_or_init(|| {
                    if job.regex {
                        SearchPattern::regex(
                            &request.query,
                            request.case_sensitive,
                            request.whole_word,
                        )
                    } else {
                        Ok(SearchPattern::literal(
                            &request.query,
                            request.case_sensitive,
                            request.whole_word,
                        ))
                    }
                }) {
                    Ok(pattern) => pattern,
                    Err(message) => {
                        break 'search Some(WorkerEvent::SearchInvalid {
                            id,
                            generation,
                            message: message.clone(),
                        });
                    }
                };
                let total = document.pages().len() as usize;
                let text = document
                    .pages()
                    .get(job.page as i32)
                    .and_then(|p| extract_text(&p));
                let matches = match text {
                    Ok(text) => {
                        if text.glyphs.is_empty() {
                            job.without_text += 1;
                        }
                        // One overflow hit lets the UI distinguish a truncated
                        // page from a completed search with exactly 10,000 hits.
                        pattern.find(&text, job.page, 10_001)
                    }
                    Err(_) => {
                        job.failed += 1;
                        Vec::new()
                    }
                };
                job.page += 1;
                let finished = job.page >= total;
                let scanned = job.page;
                let event = if !matches.is_empty() || finished || scanned % 16 == 0 {
                    Some(WorkerEvent::SearchProgress {
                        id,
                        generation,
                        matches,
                        scanned,
                        total,
                        finished,
                        failed_pages: job.failed,
                        without_text: job.without_text,
                    })
                } else {
                    None
                };
                let mut s = mailbox.0.lock().expect("PDF mailbox poisoned");
                if !finished && s.generations.get(&id) == Some(&generation) {
                    s.searches.push_back(job);
                }
                event
            }
            Task::Copy(mut job) => {
                let id = job.id;
                let ticket = job.ticket;
                if mailbox
                    .0
                    .lock()
                    .expect("PDF mailbox poisoned")
                    .copying
                    .get(&id)
                    != Some(&ticket)
                {
                    continue;
                }
                let Some(document) = documents.get(&id) else {
                    continue;
                };
                let count = document.pages().len() as usize;
                let pages = job
                    .selection
                    .map_or_else(|| 0..=count.saturating_sub(1), |r| r.pages());
                let piece = (|| -> Result<String, String> {
                    if !permissions.get(&id).is_some_and(|a| a.copy) {
                        return Err("文档权限不允许复制文字。".into());
                    }
                    if *pages.end() >= count {
                        return Err("选区已不在当前文档中。".into());
                    }
                    let page = document
                        .pages()
                        .get(job.page as i32)
                        .map_err(|e| e.to_string())?;
                    if let Some(range) = job.selection {
                        let text = if let Some(cached) = texts.get(&(id, job.page)) {
                            cached.clone()
                        } else {
                            Arc::new(extract_text(&page).map_err(|e| e.to_string())?)
                        };
                        let slice = range.glyphs(job.page, &text)?;
                        Ok(text.glyphs[slice].iter().map(|g| g.character).collect())
                    } else {
                        page.text().map(|t| t.all()).map_err(|e| e.to_string())
                    }
                })();
                match piece {
                    Err(error) => Some(WorkerEvent::Copied {
                        id,
                        ticket,
                        result: Err(format!("复制在第 {} 页失败：{error}", job.page + 1)),
                    }),
                    Ok(text) => {
                        if !job.text.is_empty() && (job.selection.is_none() || !text.is_empty()) {
                            job.text.push_str("\n\n");
                        }
                        job.text.push_str(&text);
                        if job.page == *pages.end() {
                            Some(WorkerEvent::Copied {
                                id,
                                ticket,
                                result: if job.selection.is_some() && job.text.is_empty() {
                                    Err("所选范围没有可复制的文字。".into())
                                } else {
                                    Ok(job.text.replace("\r\n", "\n"))
                                },
                            })
                        } else {
                            job.page += 1;
                            let scanned = job.page - pages.start();
                            let total = pages.end() - pages.start() + 1;
                            let event = if scanned % 16 == 0 {
                                Some(WorkerEvent::CopyProgress {
                                    id,
                                    ticket,
                                    scanned,
                                    total,
                                })
                            } else {
                                None
                            };
                            let mut s = mailbox.0.lock().expect("PDF mailbox poisoned");
                            if s.copying.get(&id) == Some(&ticket) {
                                s.copies.push_back(job);
                            }
                            event
                        }
                    }
                }
            }
        };
        if let Some(event) = event
            && !publish(&sender, &context, event)
        {
            break;
        }
    }
}

/// Load only the first page, not a snapshot of the entire file or a reading
/// session. No native handle or password is retained in the shelf cache.
fn shelf_cover(pdfium: &Pdfium, path: &Path) -> Option<egui::ColorImage> {
    let document = pdfium.load_pdf_from_file(path, None).ok()?;
    if !super::access::unprotected(&document) {
        return None;
    }
    let page = document.pages().get(0).ok()?;
    let (w, h) = (page.width().value, page.height().value);
    if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
        return None;
    }
    // A fixed bitmap size merely clips at 1:1. Target width plus a height
    // constraint scales the whole page without rotating landscape covers.
    let config = PdfRenderConfig::new()
        .set_target_width(260)
        .set_maximum_height(360)
        .render_annotations(false)
        .render_form_data(false);
    let bitmap = page.render_with_config(&config).ok()?;
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [bitmap.width() as usize, bitmap.height() as usize],
        &bitmap.as_rgba_bytes(),
    );
    // An empty sheet would make the file look as if it had no icon at all.
    image
        .pixels
        .iter()
        .any(|c| *c != egui::Color32::WHITE)
        .then_some(image)
}

pub(super) fn extract_text(page: &PdfPage<'_>) -> Result<PageText, PdfiumError> {
    let text = page.text()?;
    let config = PdfRenderConfig::new().set_target_width(10_000);
    // Use PDFium's own transform, including intrinsic rotation and non-zero crop.
    let (ox, oy) = page.points_to_pixels(PdfPoints::ZERO, PdfPoints::ZERO, &config)?;
    let (xx, xy) = page.points_to_pixels(PdfPoints::new(100.0), PdfPoints::ZERO, &config)?;
    let (yx, yy) = page.points_to_pixels(PdfPoints::ZERO, PdfPoints::new(100.0), &config)?;
    let width = 10_000.0;
    let height = (10_000.0 * page.height().value / page.width().value).round();
    let transform = |x: f32, y: f32| {
        [
            (ox as f32 + x * (xx - ox) as f32 / 100.0 + y * (yx - ox) as f32 / 100.0) / width,
            (oy as f32 + x * (xy - oy) as f32 / 100.0 + y * (yy - oy) as f32 / 100.0) / height,
        ]
    };
    let glyphs = text
        .chars()
        .iter()
        .map(|glyph| {
            let character = glyph.unicode_char().unwrap_or('\u{fffd}');
            let bounds = glyph
                .loose_bounds()
                .or_else(|_| glyph.tight_bounds())
                .ok()
                .map(|rect| {
                    let corners = [
                        transform(rect.left().value, rect.top().value),
                        transform(rect.right().value, rect.top().value),
                        transform(rect.left().value, rect.bottom().value),
                        transform(rect.right().value, rect.bottom().value),
                    ];
                    [
                        corners.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min),
                        corners.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min),
                        corners
                            .iter()
                            .map(|p| p[0])
                            .fold(f32::NEG_INFINITY, f32::max),
                        corners
                            .iter()
                            .map(|p| p[1])
                            .fold(f32::NEG_INFINITY, f32::max),
                    ]
                });
            Glyph { character, bounds }
        })
        .collect();
    Ok(PageText { glyphs })
}
