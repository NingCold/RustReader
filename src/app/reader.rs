//! Per-document reading UI and state. No native handles or disk I/O.
mod book_pages;
mod canvas;
mod certificates;
mod controls;
mod destination;
mod editor;
mod marks;
mod new_pdf;
mod ocr;
mod outline;
mod output;
mod panel_switch;
mod selection;
use super::{appearance, shortcuts::Command};
use crate::{
    model::{PageSize, PageText, RenderKey, TextCursor, TextPosition, TextRange, ZoomInput},
    pdf::worker::{OpenRequest, PdfRequests, SearchRequest, WorkerEvent},
    reading::{
        self, CanvasLayout, FitMode, LinkTarget, NavigationHistory, OutlineEntry, PageLayout,
        PageLink, ReadingAnchor, ReadingMode, SearchMatch, SidebarView, ToolView, ViewPreferences,
    },
};
pub(in crate::app) use editor::WorkspaceMode;
use eframe::egui::{self, Align2, Color32, Pos2, Rect, Sense, Vec2};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
const BASE_SCALE: f32 = 96.0 / 72.0;
struct CachedPage {
    key: RenderKey,
    texture: egui::TextureHandle,
    text: Result<Arc<PageText>, String>,
    links: Arc<Vec<PageLink>>,
    bytes: usize,
    touched: u64,
}
struct Thumbnail {
    texture: egui::TextureHandle,
    bytes: usize,
    touched: u64,
}
#[derive(PartialEq)]
enum SearchStatus {
    Idle,
    Running,
    Complete,
    Stopped,
    Limited,
    Invalid(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchField {
    Dock,
    Sidebar,
}
impl SearchField {
    fn id(self, tab: u64) -> egui::Id {
        egui::Id::unique((
            match self {
                Self::Dock => "search",
                Self::Sidebar => "sidebar-search",
            },
            tab,
        ))
    }
}
struct SearchState {
    query: String,
    submitted: String,
    case: bool,
    word: bool,
    regex: bool,
    generation: u64,
    matches: Vec<SearchMatch>,
    active: Option<usize>,
    status: SearchStatus,
    scanned: usize,
    total: usize,
    failed: usize,
    without_text: usize,
    focus_sidebar: bool,
}
impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            submitted: String::new(),
            case: false,
            word: false,
            regex: false,
            generation: 0,
            matches: Vec::new(),
            active: None,
            status: SearchStatus::Idle,
            scanned: 0,
            total: 0,
            failed: 0,
            without_text: 0,
            focus_sidebar: false,
        }
    }
}
impl SearchState {
    fn needle(&self) -> &str {
        if self.regex {
            &self.query
        } else {
            self.query.trim()
        }
    }
}
/// A normal navigation anchor is the viewport origin. A search destination is
/// resolved against the final canvas size (the search sidebar may just have opened).
#[derive(Clone, Copy)]
enum ViewTarget {
    Origin(ReadingAnchor),
    Author(destination::AuthorTarget),
    Match {
        page: usize,
        first: [f32; 4],
        extent: [f32; 4],
    },
}
impl From<ReadingAnchor> for ViewTarget {
    fn from(anchor: ReadingAnchor) -> Self {
        Self::Origin(anchor)
    }
}
impl ViewTarget {
    fn search(hit: &SearchMatch) -> Self {
        let Some(&first) = hit.bounds.first() else {
            return ReadingAnchor {
                page: hit.page,
                ..Default::default()
            }
            .into();
        };
        let extent = hit.bounds.iter().fold(first, |a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        });
        Self::Match {
            page: hit.page,
            first,
            extent,
        }
    }

    fn origin(self, tab: &ReaderTab) -> ReadingAnchor {
        match self {
            Self::Origin(anchor) => anchor,
            Self::Author(target) => target.origin(tab),
            Self::Match {
                page,
                first,
                extent,
            } => {
                let size = reading::rotated_size(tab.pages[page], tab.view.rotation);
                let visible = tab.viewport / (Vec2::new(size.width, size.height) * tab.scale);
                let bounds = reading::rotate_bounds(extent, tab.view.rotation);
                // Keep the complete match in view when possible. For a match spanning
                // more than a screen, start at its first glyph, not in a gap between lines.
                let [l, t, r, b] =
                    if bounds[2] - bounds[0] <= visible.x && bounds[3] - bounds[1] <= visible.y {
                        bounds
                    } else {
                        reading::rotate_bounds(first, tab.view.rotation)
                    };
                ReadingAnchor {
                    page,
                    x: (l + r - visible.x) * 0.5,
                    y: (t + b - visible.y) * 0.5,
                }
            }
        }
    }
}
pub(super) struct ReaderTab {
    pub id: u64,
    pub path: PathBuf,
    pub opened: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub view: ViewPreferences,
    /// Which panel to keep visible when the window cannot fit both.
    pub prefer_tools: bool,
    pub frame: u64,
    pub restored: bool,
    worker: PdfRequests,
    pub edit: editor::EditUi,
    output: output::OutputUi,
    certificates: certificates::CertificateUi,
    ocr: ocr::OcrUi,
    pages: Arc<Vec<PageSize>>,
    copy_allowed: bool,
    pub password_required: bool,
    pub password: String,
    password_attempted: bool,
    cache: HashMap<usize, CachedPage>,
    failures: HashMap<RenderKey, String>,
    last_plan: Vec<RenderKey>,
    thumbnails: HashMap<usize, Thumbnail>,
    thumb_failures: HashMap<usize, String>,
    thumb_plan: Vec<RenderKey>,
    outline: Vec<OutlineEntry>,
    outline_loaded: bool,
    outline_requested: bool,
    /// Only a first open without a stored or explicitly chosen navigation tab
    /// may switch to thumbnails when the deferred outline turns out empty.
    auto_pages: bool,
    outline_nav: outline::Navigation,
    selection: Option<TextRange>,
    drag_text: selection::DragText,
    select_all: bool,
    copying: Option<u64>,
    copy_progress: Option<(usize, usize)>,
    pub current_page: usize,
    page_input: String,
    numbering: book_pages::Numbering,
    page_error: Option<String>,
    focus_page: bool,
    scale: f32,
    scroll: Vec2,
    pending_scroll: Option<Vec2>,
    pending_anchor: Option<ViewTarget>,
    layout: CanvasLayout,
    viewport: Vec2,
    zoom_input: ZoomInput,
    raster_settle_at: Option<Instant>,
    reveal_page: bool,
    scroll_requested: bool,
    motion_frame: Option<u64>,
    history: NavigationHistory<ViewPreferences>,
    search: SearchState,
    hand: bool,
    pub external_url: Option<String>,
    ime_active: bool,
}
impl ReaderTab {
    pub fn new(id: u64, path: PathBuf, worker: PdfRequests) -> Self {
        worker.open(OpenRequest {
            id,
            path: path.clone(),
            password: None,
        });
        Self {
            id,
            path,
            opened: false,
            loading: true,
            error: None,
            view: ViewPreferences::default(),
            prefer_tools: false,
            frame: 0,
            restored: false,
            worker,
            edit: editor::EditUi::default(),
            output: Default::default(),
            certificates: Default::default(),
            ocr: Default::default(),
            pages: Arc::new(Vec::new()),
            copy_allowed: false,
            password_required: false,
            password: String::new(),
            password_attempted: false,
            cache: HashMap::new(),
            failures: HashMap::new(),
            last_plan: Vec::new(),
            thumbnails: HashMap::new(),
            thumb_failures: HashMap::new(),
            thumb_plan: Vec::new(),
            outline: Vec::new(),
            outline_loaded: false,
            outline_requested: false,
            auto_pages: true,
            outline_nav: Default::default(),
            selection: None,
            drag_text: Default::default(),
            select_all: false,
            copying: None,
            copy_progress: None,
            current_page: 0,
            page_input: "1".into(),
            numbering: Default::default(),
            page_error: None,
            focus_page: false,
            scale: BASE_SCALE,
            scroll: Vec2::ZERO,
            pending_scroll: None,
            pending_anchor: None,
            layout: CanvasLayout::default(),
            viewport: Vec2::ZERO,
            zoom_input: ZoomInput::default(),
            raster_settle_at: None,
            reveal_page: true,
            scroll_requested: false,
            motion_frame: None,
            history: NavigationHistory::default(),
            search: SearchState::default(),
            hand: false,
            external_url: None,
            ime_active: false,
        }
    }
    pub fn activate(&mut self) {
        self.drag_text = Default::default();
        self.last_plan.clear();
        self.thumb_plan.clear();
        self.worker.render(self.id, &[]);
        self.worker.thumbnails(self.id, &[]);
    }
    pub fn label(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    pub fn restore(&mut self, mut view: ViewPreferences) {
        if !self.opened || self.restored {
            return;
        }
        view.migrate_sidebars();
        self.auto_pages = false;
        self.prefer_tools = view.tools_open;
        view.anchor.page = view.anchor.page.min(self.pages.len() - 1);
        view.rotation %= 4;
        view.percentage = if view.percentage.is_finite() {
            view.percentage.clamp(1.0, 400.0)
        } else {
            100.0
        };
        self.current_page = view.anchor.page;
        self.pending_anchor = Some(view.anchor.into());
        if view.fit == FitMode::Custom {
            self.scale = BASE_SCALE * view.percentage / 100.0;
        }
        view.book_start = view.book_start.filter(|&page| page < self.pages.len());
        self.view = view;
        self.refresh_page_input();
        self.restored = true;
        self.reveal_page = true;
        self.outline_nav.reveal = true;
    }
    pub fn snapshot(&self) -> ViewPreferences {
        let mut view = self.view.clone();
        view.anchor = self.anchor();
        view.page_count = Some(self.pages.len());
        view
    }
    pub fn anchor(&self) -> ReadingAnchor {
        if let Some(target) = self.pending_anchor {
            return target.origin(self);
        }
        if let Some(p) = self
            .layout
            .pages
            .iter()
            .find(|p| p.page == self.current_page)
        {
            ReadingAnchor {
                page: p.page,
                x: (self.scroll.x - p.rect[0]) / (p.rect[2] - p.rect[0]),
                y: (self.scroll.y - p.rect[1]) / (p.rect[3] - p.rect[1]),
            }
        } else {
            ReadingAnchor {
                page: self.current_page,
                ..Default::default()
            }
        }
    }
    pub fn handle(&mut self, event: WorkerEvent, context: &egui::Context) {
        match event {
            WorkerEvent::CertificateSigned { result, .. } => {
                self.certificates.signed(&self.path, result)
            }
            WorkerEvent::CertificatesVerified { result, .. } => {
                self.certificates.verified(&self.path, result)
            }
            WorkerEvent::EditReady {
                result, changed, ..
            } => self.edit_result(result, changed),
            WorkerEvent::Saved { result, .. } => self.save_result(result),
            WorkerEvent::Extracted { result, .. } => {
                self.edit.pending = self.edit.pending.saturating_sub(1);
                match result {
                    Ok((path, impact)) => {
                        self.edit.extracted = Some(path);
                        if let Some(s) = &mut self.edit.snapshot {
                            s.impact = impact;
                        }
                    }
                    Err(e) => self.edit.failure = Some(e),
                }
            }
            WorkerEvent::Opened {
                path,
                pages,
                copy_allowed,
                ..
            } => {
                self.certificates = Default::default();
                self.ocr = Default::default();
                self.edit = editor::EditUi::default();
                self.cache.clear();
                self.thumbnails.clear();
                self.failures.clear();
                self.thumb_failures.clear();
                self.last_plan.clear();
                self.thumb_plan.clear();
                self.outline.clear();
                self.outline_loaded = false;
                self.outline_requested = false;
                self.numbering = Default::default();
                self.outline_nav = Default::default();
                self.search = SearchState::default();
                self.selection = None;
                self.select_all = false;
                self.drag_text = Default::default();
                self.copying = None;
                self.copy_progress = None;
                self.history = NavigationHistory::default();
                self.current_page = self.current_page.min(pages.len().saturating_sub(1));
                self.refresh_page_input();
                self.pending_anchor = Some(
                    ReadingAnchor {
                        page: self.current_page,
                        ..self.anchor()
                    }
                    .into(),
                );
                self.path = path;
                self.pages = Arc::new(pages);
                self.copy_allowed = copy_allowed;
                self.opened = true;
                self.loading = false;
                self.password_required = false;
                self.password.clear();
                self.error = None;
            }
            WorkerEvent::OpenFailed {
                message,
                password_required,
                ..
            } => {
                // The worker drops the previous certificate ticket when opening
                // is requested, even if the replacement document fails to load.
                self.certificates = Default::default();
                self.ocr = Default::default();
                self.loading = false;
                self.password_required = password_required;
                self.error = if password_required {
                    self.password_attempted
                        .then(|| "密码不正确，请重试。".to_string())
                } else {
                    Some(message)
                };
            }
            WorkerEvent::Rendered {
                key,
                width,
                height,
                image,
                text,
                links,
                label,
                ..
            } => {
                if label.is_some() && !self.numbering.indexed {
                    self.request_book_pages(false);
                }
                let zooming=self.raster_settle_at.is_some_and(|t|Instant::now()<t)
                    || context.input(|i|i.events.iter().any(|e|matches!(e,egui::Event::MouseWheel{modifiers,..} if modifiers.ctrl||modifiers.command)));
                if self.cache.contains_key(&key.page)
                    && (zooming
                        || self.pages.get(key.page).is_some_and(|p| {
                            raster_width(*p, self.scale, context.pixels_per_point()) != key.width
                        }))
                {
                    self.last_plan.clear();
                    return;
                }
                let texture = context.load_texture(
                    format!("pdf-{}-{}-{}", self.id, key.page, key.width),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                if let Some(range) = &mut self.selection
                    && range.focus.page == key.page
                    && let TextCursor::Nearest([x, y]) = range.focus.cursor
                    && let Ok(text) = &text
                    && let Some((glyph, _)) = text.nearest_character(x, y)
                {
                    range.focus = TextPosition::glyph(key.page, glyph);
                }
                self.cache.insert(
                    key.page,
                    CachedPage {
                        key,
                        texture,
                        text,
                        links,
                        bytes: width * height * 4,
                        touched: self.frame,
                    },
                );
                if !self.outline_requested {
                    self.outline_requested = true;
                    self.worker.outline(self.id);
                }
            }
            WorkerEvent::RenderFailed { key, message, .. } => {
                self.failures.insert(key, message);
            }
            WorkerEvent::Thumbnail { key, image, .. } => match image {
                Ok(image) => {
                    let bytes = image.size[0] * image.size[1] * 4;
                    let texture = context.load_texture(
                        format!("thumb-{}-{}", self.id, key.page),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.thumbnails.insert(
                        key.page,
                        Thumbnail {
                            texture,
                            bytes,
                            touched: self.frame,
                        },
                    );
                }
                Err(message) => {
                    self.thumb_failures.insert(key.page, message);
                }
            },
            WorkerEvent::Outline { entries, .. } => {
                if std::mem::take(&mut self.auto_pages)
                    && entries.is_empty()
                    && self.view.sidebar == SidebarView::Outline
                {
                    // Do not change which side is open/foreground in a narrow window.
                    self.view.sidebar = SidebarView::Pages;
                }
                self.outline = entries;
                self.outline_loaded = true;
                self.outline_nav = outline::Navigation::new(&self.outline);
            }
            WorkerEvent::PageLabels { result, .. } => self.receive_book_pages(result, context),
            WorkerEvent::SearchInvalid {
                generation,
                message,
                ..
            } => {
                if generation == self.search.generation
                    && self.search.status == SearchStatus::Running
                {
                    self.search.status = SearchStatus::Invalid(message);
                }
            }
            WorkerEvent::SearchProgress {
                generation,
                matches,
                scanned,
                total,
                finished,
                failed_pages,
                without_text,
                ..
            } => {
                if generation != self.search.generation
                    || self.search.status != SearchStatus::Running
                {
                    return;
                }
                self.search.scanned = scanned;
                self.search.total = total;
                self.search.failed = failed_pages;
                self.search.without_text = without_text;
                self.search.matches.extend(matches);
                let limited = self.search.matches.len() > 10_000
                    || self.search.matches.len() == 10_000 && !finished;
                self.search.matches.truncate(10_000);
                if limited {
                    self.search.status = SearchStatus::Limited;
                    self.worker.stop_search(self.id);
                } else if finished {
                    self.search.status = SearchStatus::Complete;
                }
                if self.search.active.is_none() && !self.search.matches.is_empty() {
                    self.find_result(false);
                }
            }
            WorkerEvent::CopyProgress {
                ticket,
                scanned,
                total,
                ..
            } => {
                if self.copying == Some(ticket) {
                    self.copy_progress = Some((scanned, total));
                }
            }
            WorkerEvent::Copied { ticket, result, .. } => {
                if self.copying == Some(ticket) {
                    self.copying = None;
                    self.copy_progress = None;
                    match result {
                        Ok(text) => context.copy_text(text),
                        Err(error) => self.error = Some(error),
                    }
                }
            }
            WorkerEvent::Unavailable(message) => self.error = Some(message),
        }
    }
    pub fn retry_password(&mut self) {
        let password = std::mem::take(&mut self.password);
        self.password_attempted = true;
        self.error = None;
        self.loading = true;
        self.password_required = false;
        self.worker.open(OpenRequest {
            id: self.id,
            path: self.path.clone(),
            password: Some(password),
        });
    }
    pub fn keyboard_context(&mut self, context: &egui::Context) -> (bool, bool) {
        let mut ime_event = false;
        context.input(|i| {
            for event in &i.events {
                if let egui::Event::Ime(event) = event {
                    ime_event = true;
                    match event {
                        egui::ImeEvent::Preedit { text, .. } => self.ime_active = !text.is_empty(),
                        egui::ImeEvent::Commit(_) => self.ime_active = false,
                        _ => {}
                    }
                }
            }
        });
        (
            context.egui_wants_keyboard_input(),
            context.memory(|m| {
                [SearchField::Dock, SearchField::Sidebar]
                    .iter()
                    .any(|field| m.has_focus(field.id(self.id)))
            }) && !self.ime_active
                && !ime_event,
        )
    }
    pub(in crate::app) fn show_tools(&mut self, view: ToolView) {
        if self.edit.mode != WorkspaceMode::Read
            && !(view == ToolView::Annotations && self.edit.mode == WorkspaceMode::Annotate)
        {
            self.mode(WorkspaceMode::Read);
        }
        if view != ToolView::Annotations {
            self.flush_comment();
        }
        self.view.tools = view;
        self.view.tools_open = true;
        self.prefer_tools = true;
    }

    pub(in crate::app) fn hide_tools(&mut self) {
        self.mode(WorkspaceMode::Read);
        self.view.tools_open = false;
        self.search.focus_sidebar = false;
    }

    fn show_search(&mut self, context: &egui::Context) {
        self.show_tools(ToolView::Search);
        if super::workspace::single_panel(context) {
            self.view.sidebar_open = false;
        }
    }

    pub fn command(&mut self, command: Command, context: &egui::Context) {
        if self.certificates.open() || self.ocr.form_open() {
            return;
        }
        if self.original_handles_command(command, context) {
            return;
        }
        if !self.opened {
            if command == Command::Escape {
                self.password_required = false;
                self.password.clear();
            }
            return;
        }
        match command {
            Command::Print | Command::Export => self.show_output(command == Command::Print),
            Command::PdfTools => self.open_pdf_tools(context),
            Command::Escape if self.output.form_open => self.output.form_open = false,
            Command::Save => self.request_save(false),
            Command::SaveAs => self.request_save(true),
            Command::Undo if self.history_available().0 => {
                self.submit_edit(crate::editing::EditAction::Undo)
            }
            Command::Redo if self.history_available().1 => {
                self.submit_edit(crate::editing::EditAction::Redo)
            }
            Command::Delete => self.delete_command(context),
            Command::Escape
                if self.edit.mode == WorkspaceMode::Fill && self.cancel_overlay_stage() => {}
            Command::SelectAll if self.edit.mode == WorkspaceMode::Organize => {
                self.edit.selected = (0..self.pages.len()).collect()
            }
            Command::Escape if self.edit.dragging || self.edit.dialog.is_some() => {
                self.edit.dragging = false;
                self.edit.dialog = None;
            }
            Command::Escape if self.edit.tool.is_some() => self.edit.tool = None,
            Command::Find => {
                self.show_search(context);
                self.search.focus_sidebar = true;
            }
            Command::FindNext => self.find_result(false),
            Command::FindPrevious => self.find_result(true),
            Command::SearchEnter(previous) => {
                if self.search.needle().is_empty() {
                    return;
                }
                self.show_search(context);
                if self.search.submitted != self.search.needle()
                    || matches!(
                        self.search.status,
                        SearchStatus::Idle | SearchStatus::Stopped | SearchStatus::Invalid(_)
                    )
                {
                    self.start_search();
                } else {
                    self.find_result(previous);
                }
            }
            Command::GoTo => {
                self.mode(WorkspaceMode::Read);
                self.focus_page = true;
                self.search.focus_sidebar = false;
            }
            Command::Sidebar | Command::Outline => {
                self.mode(WorkspaceMode::Read);
                let narrow = super::workspace::single_panel(context);
                let visible = self.view.sidebar_open
                    && !(narrow && self.prefer_tools && self.view.tools_open);
                self.view.sidebar_open = command != Command::Sidebar || !visible;
                if narrow {
                    self.view.tools_open = false;
                }
                self.prefer_tools = false;
                if command == Command::Outline {
                    self.select_navigation(SidebarView::Outline);
                }
                self.focus_page = false;
                self.reveal_page = true;
                self.outline_nav.reveal = true;
            }
            Command::First => self.go(0, true),
            Command::Last => self.go(self.pages.len() - 1, true),
            Command::NextPage => self.next_page(false),
            Command::PreviousPage => self.next_page(true),
            Command::ZoomIn => self.manual_zoom(self.scale * 1.2),
            Command::ZoomOut => self.manual_zoom(self.scale / 1.2),
            Command::ActualSize => self.manual_zoom(BASE_SCALE),
            Command::FitWidth => self.view.fit = FitMode::Width,
            Command::FitPage => {
                self.view.fit = FitMode::Page;
                self.pending_anchor = Some(
                    ReadingAnchor {
                        page: self.current_page,
                        ..Default::default()
                    }
                    .into(),
                );
            }
            Command::ToggleFit => {
                self.view.fit = if self.view.fit == FitMode::Width {
                    FitMode::Page
                } else {
                    FitMode::Width
                }
            }
            Command::Rotate(delta) => self.rotate(delta),
            Command::Back => {
                if let Some(previous) = self.history.back(self.snapshot()) {
                    self.restore_navigation(previous);
                }
            }
            Command::Forward => {
                if let Some(next) = self.history.forward(self.snapshot()) {
                    self.restore_navigation(next);
                }
            }
            Command::Scroll(x, y) => {
                if self.view.mode == ReadingMode::Paginated && x != 0.0 {
                    self.next_page(x < 0.0);
                } else {
                    self.scroll_by(Vec2::new(x, y));
                }
            }
            Command::Screen(direction) => {
                if self.view.mode == ReadingMode::Paginated {
                    self.next_page(direction < 0.0);
                } else {
                    self.scroll_by(Vec2::new(0.0, self.viewport.y * 0.9 * direction));
                }
            }
            Command::SelectAll => {
                if self.copy_allowed {
                    self.select_all = true;
                    self.selection = None;
                }
            }
            Command::Copy => self.copy(context),
            Command::Hand => self.hand = true,
            Command::Text => self.hand = false,
            Command::Escape if self.page_error.is_some() => {
                self.page_error = None;
                self.refresh_page_input();
            }
            Command::Escape => {
                self.hand = false;
                self.selection = None;
                self.select_all = false;
                self.drag_text = Default::default();
                if self.copying.is_some() {
                    self.worker.stop_copy(self.id);
                    self.copying = None;
                    self.copy_progress = None;
                } else if self.search.status == SearchStatus::Running {
                    self.stop_search();
                } else if self.view.tools_open {
                    self.hide_tools();
                }
                context.memory_mut(|m| {
                    for field in [SearchField::Dock, SearchField::Sidebar] {
                        m.surrender_focus(field.id(self.id));
                    }
                });
            }
            _ => {}
        }
    }
    fn copy(&mut self, context: &egui::Context) {
        if !self.copy_allowed || self.copying.is_some() {
            return;
        }
        let range = if self.select_all {
            None
        } else if let Some(range) = self.selection {
            if let Some(s) = range.single_page()
                && let Some(Ok(text)) = self.cache.get(&s.page).map(|c| &c.text)
            {
                context.copy_text(text.selected_text(s.anchor, s.focus));
                return;
            }
            Some(range)
        } else {
            return;
        };
        self.copying = Some(self.worker.copy_text(self.id, range));
        self.copy_progress = Some((0, range.map_or(self.pages.len(), |r| r.pages().count())));
    }
    fn navigate(&mut self, target: impl Into<ViewTarget>, record: bool) {
        if record {
            self.history.record(self.snapshot());
        }
        let target = match target.into() {
            ViewTarget::Origin(mut anchor) => {
                anchor.page = anchor.page.min(self.pages.len().saturating_sub(1));
                ViewTarget::Origin(anchor)
            }
            hit => hit,
        };
        self.current_page = match target {
            ViewTarget::Origin(anchor) => anchor.page,
            ViewTarget::Author(target) => target.page,
            ViewTarget::Match { page, .. } => page,
        };
        self.pending_anchor = Some(target);
        self.refresh_page_input();
        self.page_error = None;
        self.selection = None;
        self.select_all = false;
        self.reveal_page = true;
        self.outline_nav.reveal = true;
    }
    pub(in crate::app) fn can_go_back(&self) -> bool {
        !self.history.back.is_empty()
    }
    fn go(&mut self, page: usize, record: bool) {
        self.navigate(
            ReadingAnchor {
                page,
                ..Default::default()
            },
            record,
        );
    }
    fn next_page(&mut self, previous: bool) {
        let group = reading::spread(
            self.current_page,
            self.pages.len(),
            if self.view.mode == ReadingMode::Scroll {
                PageLayout::Single
            } else {
                self.view.layout
            },
            self.view.cover,
        );
        let target = if previous {
            group[0].saturating_sub(1)
        } else {
            (group[group.len() - 1] + 1).min(self.pages.len() - 1)
        };
        self.go(target, false);
    }
    fn scroll_by(&mut self, delta: Vec2) {
        self.pending_scroll = Some(self.scroll + delta);
        self.scroll_requested = true;
    }
    fn manual_zoom(&mut self, scale: f32) {
        self.view.fit = FitMode::Custom;
        self.change_scale(scale, self.viewport * 0.5);
        self.view.percentage = self.scale / BASE_SCALE * 100.0;
    }
    fn change_scale(&mut self, new: f32, pointer: Vec2) {
        let new = if self.view.fit == FitMode::Custom {
            new.clamp(BASE_SCALE * 0.01, BASE_SCALE * 4.0)
        } else {
            new.clamp(0.0001, BASE_SCALE * 4.0)
        };
        if (new - self.scale).abs() < 0.001 {
            return;
        }
        if self.layout.pages.is_empty() {
            self.scale = new;
            return;
        }
        let anchor = self.layout.anchor(
            [self.scroll.x + pointer.x, self.scroll.y + pointer.y],
            self.current_page,
        );
        let next = reading::canvas_layout(
            &self.pages,
            &self.view,
            new,
            self.viewport.into(),
            self.current_page,
        );
        let offset = if self.view.mode == ReadingMode::Scroll && self.view.rotation == 0 {
            crate::model::zoom_scroll(
                &self.pages,
                self.scale,
                new,
                self.scroll.into(),
                pointer.into(),
                self.viewport.into(),
            )
        } else {
            next.offset(anchor, pointer.into(), self.viewport.into())
        };
        self.pending_scroll = Some(offset.into());
        self.scale = new;
        if !self.cache.is_empty() {
            self.raster_settle_at = Some(Instant::now() + Duration::from_millis(140));
            self.worker.render(self.id, &[]);
            self.last_plan.clear();
        }
    }
    fn rotate(&mut self, delta: i8) {
        let mut anchor = self.anchor();
        let point = reading::rotate_point([anchor.x, anchor.y], (4 - self.view.rotation) % 4);
        self.view.rotation = (self.view.rotation as i8 + delta).rem_euclid(4) as u8;
        let [x, y] = reading::rotate_point(point, self.view.rotation);
        anchor.x = x;
        anchor.y = y;
        self.pending_anchor = Some(anchor.into());
    }
    fn change_mode(&mut self, mode: ReadingMode, layout: PageLayout) {
        let anchor = self.anchor();
        self.view.mode = mode;
        self.view.layout = layout;
        self.pending_anchor = Some(anchor.into());
    }
    fn discard_search_results(&mut self) {
        if self.search.status == SearchStatus::Running {
            self.worker.stop_search(self.id);
        }
        if matches!(self.pending_anchor, Some(ViewTarget::Match { .. })) {
            self.pending_anchor = None;
        }
        self.search.matches.clear();
        self.search.active = None;
        self.search.submitted.clear();
        self.search.status = SearchStatus::Idle;
        self.search.scanned = 0;
        self.search.failed = 0;
        self.search.without_text = 0;
    }
    fn start_search(&mut self) {
        let query = self.search.needle().to_string();
        self.discard_search_results();
        if query.is_empty() {
            return;
        }
        self.search.generation += 1;
        self.search.submitted = query.clone();
        self.search.status = SearchStatus::Running;
        self.search.total = self.pages.len();
        let request = SearchRequest {
            id: self.id,
            generation: self.search.generation,
            query,
            case_sensitive: self.search.case,
            whole_word: self.search.word,
        };
        if self.search.regex {
            self.worker.search_regex(request);
        } else {
            self.worker.search(request);
        }
    }
    fn stop_search(&mut self) {
        self.worker.stop_search(self.id);
        self.search.status = SearchStatus::Stopped;
    }
    fn find_result(&mut self, previous: bool) {
        let count = self.search.matches.len();
        if count == 0 {
            if !self.search.needle().is_empty() && self.search.status != SearchStatus::Running {
                self.start_search();
            }
            return;
        }
        let index = match self.search.active {
            Some(i) => {
                if previous {
                    (i + count - 1) % count
                } else {
                    (i + 1) % count
                }
            }
            None => {
                if previous {
                    count - 1
                } else {
                    0
                }
            }
        };
        self.show_result(index);
    }

    fn show_result(&mut self, index: usize) {
        self.search.active = Some(index);
        self.navigate(ViewTarget::search(&self.search.matches[index]), true);
    }
}
fn raster_width(page: PageSize, scale: f32, pixels_per_point: f32) -> u32 {
    let aspect = page.height / page.width;
    (page.width * scale * pixels_per_point)
        .min(4096.0)
        .min(8192.0 / aspect)
        .min((12_000_000.0 / aspect).sqrt())
        .max(1.0)
        .round() as u32
}

#[cfg(test)]
mod interaction_tests;

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn tab() -> ReaderTab {
        let mut tab = fresh_tab();
        tab.restore(ViewPreferences::default());
        tab
    }
    fn fresh_tab() -> ReaderTab {
        let mut tab = ReaderTab::new(1, PathBuf::from("fixture.pdf"), PdfRequests::detached());
        tab.handle(
            WorkerEvent::Opened {
                id: 1,
                path: PathBuf::from("fixture.pdf"),
                pages: vec![
                    PageSize {
                        width: 600.0,
                        height: 800.0
                    };
                    5
                ],
                elapsed_ms: 0,
                copy_allowed: true,
            },
            &egui::Context::default(),
        );
        tab
    }
    #[test]
    fn empty_outline_only_selects_pages_on_first_open_without_a_choice() {
        let ctx = egui::Context::default();
        let receive = |t: &mut ReaderTab| {
            t.handle(
                WorkerEvent::Outline {
                    id: t.id,
                    entries: vec![],
                },
                &ctx,
            );
        };
        let mut first = fresh_tab();
        assert_eq!(first.view.sidebar, SidebarView::Outline);
        first.show_tools(ToolView::Search);
        receive(&mut first);
        assert_eq!(first.view.sidebar, SidebarView::Pages);
        assert!(first.prefer_tools && first.view.tools_open);

        let mut restored = tab();
        receive(&mut restored);
        assert_eq!(restored.view.sidebar, SidebarView::Outline);
        for choice in [SidebarView::Outline, SidebarView::Bookmarks] {
            let mut manual = fresh_tab();
            manual.select_navigation(choice);
            receive(&mut manual);
            assert_eq!(manual.view.sidebar, choice);
        }
    }
    #[test]
    fn navigation_history_and_view_commands_change_real_tab_state() {
        let context = egui::Context::default();
        let mut tab = tab();
        tab.navigate(
            ReadingAnchor {
                page: 2,
                x: 0.2,
                y: 0.4,
            },
            false,
        );
        tab.command(Command::Last, &context);
        assert_eq!(tab.current_page, 4);
        tab.command(Command::Back, &context);
        assert_eq!(
            tab.anchor(),
            ReadingAnchor {
                page: 2,
                x: 0.2,
                y: 0.4
            }
        );
        tab.command(Command::Forward, &context);
        assert_eq!(tab.current_page, 4);
        tab.command(Command::Rotate(1), &context);
        assert_eq!(tab.view.rotation, 1);
        tab.command(Command::FitPage, &context);
        assert_eq!(tab.view.fit, FitMode::Page);
        tab.command(Command::ActualSize, &context);
        assert_eq!(tab.view.fit, FitMode::Custom);
        assert!((tab.scale - BASE_SCALE).abs() < 0.001);
        tab.command(Command::Find, &context);
        assert!(tab.view.tools_open);
        assert_eq!(tab.view.tools, ToolView::Search);
        tab.command(Command::SelectAll, &context);
        assert!(tab.select_all);
        tab.command(Command::Escape, &context);
        assert!(!tab.select_all);
    }
    #[test]
    fn stale_search_results_do_not_replace_a_new_query_or_mark_partial_as_complete() {
        let context = egui::Context::default();
        let mut tab = tab();
        tab.search.query = "中文".into();
        tab.start_search();
        tab.handle(
            WorkerEvent::SearchProgress {
                id: 1,
                generation: 0,
                matches: Vec::new(),
                scanned: 5,
                total: 5,
                finished: true,
                failed_pages: 0,
                without_text: 0,
            },
            &context,
        );
        assert!(tab.search.status == SearchStatus::Running);
        assert_eq!(tab.search.scanned, 0);
        tab.stop_search();
        assert!(tab.search.status == SearchStatus::Stopped);
        tab.handle(
            WorkerEvent::SearchProgress {
                id: 1,
                generation: 1,
                matches: Vec::new(),
                scanned: 5,
                total: 5,
                finished: true,
                failed_pages: 0,
                without_text: 0,
            },
            &context,
        );
        assert!(tab.search.status == SearchStatus::Stopped);
    }
    #[test]
    fn password_prompt_only_reports_an_error_after_a_failed_attempt() {
        let context = egui::Context::default();
        let mut tab = ReaderTab::new(1, PathBuf::from("encrypted.pdf"), PdfRequests::detached());
        let failed = || WorkerEvent::OpenFailed {
            id: 1,
            message: "native password error".into(),
            password_required: true,
        };
        tab.handle(failed(), &context);
        assert!(tab.password_required);
        assert!(tab.error.is_none());
        tab.password = "incorrect test password".into();
        tab.retry_password();
        assert!(tab.password.is_empty());
        tab.handle(failed(), &context);
        assert_eq!(tab.error.as_deref(), Some("密码不正确，请重试。"));
    }
    #[test]
    fn exact_search_limit_is_complete_only_when_the_worker_finished() {
        let context = egui::Context::default();
        let mut tab = tab();
        tab.search.query = "test".into();
        for finished in [true, false] {
            tab.start_search();
            tab.handle(
                WorkerEvent::SearchProgress {
                    id: 1,
                    generation: tab.search.generation,
                    matches: vec![
                        SearchMatch {
                            page: 0,
                            start: 0,
                            end: 0,
                            excerpt: "test".into(),
                            bounds: Vec::new(),
                        };
                        10_000
                    ],
                    scanned: if finished { 5 } else { 4 },
                    total: 5,
                    finished,
                    failed_pages: 0,
                    without_text: 0,
                },
                &context,
            );
            assert!(
                tab.search.status
                    == if finished {
                        SearchStatus::Complete
                    } else {
                        SearchStatus::Limited
                    }
            );
            assert_eq!(tab.search.matches.len(), 10_000);
        }
    }
    #[test]
    fn actual_reader_canvas_applies_ctrl_wheel_once_across_layout_passes() {
        let context = egui::Context::default();
        appearance::install(&context);
        let mut tab = tab();
        tab.view.fit = FitMode::Custom;
        tab.pending_anchor = None;
        let mut passes = 0;
        for frame in 0..2 {
            let mut events = vec![egui::Event::PointerMoved(Pos2::new(500.0, 350.0))];
            if frame == 1 {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, 60.0),
                    modifiers: egui::Modifiers::CTRL,
                    source: egui::MouseWheelSource::Unknown,
                    phase: egui::TouchPhase::Move,
                });
            }
            let mut result = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 760.0))),
                    events,
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| tab.canvas(ui));
                    if frame == 1 {
                        passes += 1;
                        if passes == 1 {
                            ui.ctx().request_discard("force second layout pass");
                        }
                    }
                },
            );
            result.textures_delta.clear();
        }
        assert!(passes > 1);
        assert!((tab.scale / BASE_SCALE - (60.0f32 * 0.0015).exp()).abs() < 0.0001);
    }
    #[test]
    fn hand_and_space_panning_follow_each_pointer_frame_without_recoil() {
        for (temporary, repass) in [(false, false), (true, false), (false, true), (true, true)] {
            let context = egui::Context::default();
            appearance::install(&context);
            let mut tab = tab();
            tab.view.fit = FitMode::Custom;
            tab.view.percentage = 150.0;
            tab.scale = 2.0;
            tab.hand = !temporary;
            tab.pending_anchor = None;
            let initial = Vec2::new(100.0, 500.0);
            tab.scroll = initial;
            tab.pending_scroll = Some(initial);
            let positions = [
                Pos2::new(600.0, 620.0),
                Pos2::new(600.0, 620.0),
                Pos2::new(570.0, 600.0),
                Pos2::new(565.0, 596.0),
                Pos2::new(510.0, 550.0),
                Pos2::new(525.0, 560.0),
                Pos2::new(525.0, 560.0),
                Pos2::new(525.0, 560.0),
            ];
            for (frame, point) in positions.into_iter().enumerate() {
                let mut events = vec![egui::Event::PointerMoved(point)];
                if temporary && (frame == 0 || frame == 7) {
                    events.push(egui::Event::Key {
                        key: egui::Key::Space,
                        physical_key: None,
                        pressed: frame == 0,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                if frame == 1 || frame == 7 {
                    events.push(egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed: frame == 1,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let mut passes = 0;
                let mut output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            Pos2::ZERO,
                            Vec2::new(1000.0, 760.0),
                        )),
                        events,
                        time: Some(frame as f64 / 60.0),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(ui, |ui| tab.canvas(ui));
                        passes += 1;
                        if repass && (2..6).contains(&frame) && passes == 1 {
                            ui.ctx().request_discard("pan layout repass");
                        }
                    },
                );
                output.textures_delta.clear();
                let expected = initial + (positions[0] - point);
                assert!(
                    (tab.scroll - expected).length() < 0.1,
                    "temporary={temporary}, repass={repass}, frame={frame}, scroll={:?}, expected={expected:?}",
                    tab.scroll
                );
                if frame >= 2 {
                    assert!(
                        tab.pending_scroll.is_none(),
                        "drag must be applied before painting"
                    );
                }
            }
            assert!(!context.input(|i| i.key_down(egui::Key::Space)));
        }
    }
    #[test]
    fn fit_page_keeps_both_pages_inside_a_narrow_canvas_and_toolbar_does_not_override_it() {
        let context = egui::Context::default();
        appearance::install(&context);
        let mut tab = tab();
        tab.view.mode = ReadingMode::Paginated;
        tab.view.layout = PageLayout::Double;
        tab.view.fit = FitMode::Page;
        tab.current_page = 2;
        tab.pending_anchor = None;
        for frame in 0..3 {
            let mut result = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0))),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    egui::Panel::top("toolbar-test").show(ui, |ui| {
                        ui.horizontal(|ui| tab.zoom_controls(ui));
                    });
                    egui::Panel::left("sidebar-test")
                        .exact_size(232.0)
                        .show(ui, |_| {});
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| tab.canvas(ui));
                },
            );
            result.textures_delta.clear();
            assert_eq!(tab.view.fit, FitMode::Page);
            assert_eq!(tab.layout.pages.len(), 2);
            assert!(tab.layout.size[0] <= tab.viewport.x + 0.01);
            for p in &tab.layout.pages {
                assert!(
                    p.rect[0] >= 0.0
                        && p.rect[2] <= tab.viewport.x + 0.01
                        && p.rect[3] <= tab.viewport.y + 0.01
                );
            }
        }
        assert!(tab.scale / BASE_SCALE * 100.0 < 25.0);
    }
}
