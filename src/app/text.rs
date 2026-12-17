//! A read-only, reflowable document session. Channels belong to one load or
//! search: a replacement or closed tab cannot receive a stale result.
mod canvas;
mod chapters;
mod content;
mod outline;
mod panels;
use super::{Command, RustReaderApp, Tab, appearance, workspace};
use crate::{
    flow::{self, Pos},
    storage::{
        Changes, PersonalEdit, ReadingLibrary, TextMark, TextNavigation, TextRecord, TextStyle,
    },
};
use canvas::{Action, Canvas};
use content::{Content, Hit};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub(super) fn supports(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("txt") || s.eq_ignore_ascii_case("epub"))
}

#[derive(PartialEq, Clone, Copy)]
enum Right {
    Search,
    Notes,
}

#[derive(Default)]
struct Search {
    query: String,
    submitted: String,
    results: Vec<Hit>,
    current: Option<usize>,
    focus: bool,
    reveal: bool,
    due: Option<Instant>,
    task: Option<SearchTask>,
}
struct SearchTask {
    rx: mpsc::Receiver<Vec<Hit>>,
    cancelled: Arc<AtomicBool>,
    jump: bool,
}
impl Drop for SearchTask {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}
impl Search {
    fn clear_results(&mut self) {
        self.task = None;
        self.results.clear();
        self.current = None;
        self.due = None;
        self.submitted.clear();
    }
    fn run(&mut self, ctx: &egui::Context, doc: &Arc<Content>, jump: bool) {
        self.clear_results();
        if self.query.is_empty() {
            return;
        }
        self.submitted.clone_from(&self.query);
        let (tx, rx) = mpsc::channel();
        let needle = self.query.clone();
        let ctx = ctx.clone();
        let doc = doc.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.task = Some(SearchTask {
            rx,
            cancelled: cancelled.clone(),
            jump,
        });
        thread::spawn(move || {
            let hits = doc.search(&needle, &cancelled);
            if tx.send(hits).is_ok() {
                ctx.request_repaint();
            }
        });
    }
}

pub(super) struct TextTab {
    pub id: u64,
    pub path: PathBuf,
    started: bool,
    loader: Option<mpsc::Receiver<Result<Content, String>>>,
    doc: Option<Arc<Content>>,
    error: Option<String>,
    notice: Option<String>,
    detached: bool,
    canvas: Canvas,
    style: TextStyle,
    encoding: String,
    last_style: TextStyle,
    last_pos: Option<Pos>,
    last_navigation: TextNavigation,
    outline: flow::TxtOutline,
    reindex: Option<flow::TxtOutline>,
    outline_dialog: Option<outline::Dialog>,
    chapters: chapters::ChapterList,
    left: bool,
    bookmarks: bool,
    right: Option<Right>,
    prefer_right: bool,
    search: Search,
    back: Vec<Pos>,
    forward: Vec<Pos>,
    note: Option<(String, TextMark)>,
    delete_note: bool,
    focus_note: bool,
    changes: Vec<PersonalEdit>,
    jump_percent: Option<f32>,
    preview_percent: f32,
    viewport: f32,
}

impl TextTab {
    pub fn new(id: u64, path: PathBuf) -> Self {
        Self {
            id,
            path,
            started: false,
            loader: None,
            doc: None,
            error: None,
            notice: None,
            detached: false,
            canvas: Default::default(),
            style: Default::default(),
            encoding: "自动".into(),
            last_style: Default::default(),
            last_pos: None,
            outline: Default::default(),
            reindex: None,
            outline_dialog: None,
            chapters: Default::default(),
            last_navigation: TextNavigation {
                open: true,
                bookmarks: false,
            },
            left: true,
            bookmarks: false,
            right: None,
            prefer_right: false,
            search: Default::default(),
            back: vec![],
            forward: vec![],
            note: None,
            delete_note: false,
            focus_note: false,
            changes: vec![],
            jump_percent: None,
            preview_percent: 0.,
            viewport: 480.,
        }
    }
    pub fn ready(&self) -> bool {
        self.doc.is_some() && !self.loading()
    }
    pub fn jumping(&self) -> bool {
        self.jump_percent.is_some() || self.outline_dialog.is_some()
    }
    pub fn loading(&self) -> bool {
        !self.started || self.loader.is_some()
    }
    fn load(&mut self, ctx: &egui::Context) {
        let path = self.path.clone();
        let encoding = self.encoding.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.started = true;
        self.error = None;
        let outline = self.reindex.as_ref().unwrap_or(&self.outline).clone();
        let reindexing = self.reindex.is_some();
        if !reindexing {
            self.search = Default::default();
        }
        self.loader = Some(rx);
        thread::spawn(move || {
            let mut job = None;
            let result = flow::read_body(&path, &encoding).and_then(|(book, task)| {
                let mut doc = Content::new(book)?;
                if let Err(e) = outline.apply(&mut doc.book, doc.revision) {
                    if reindexing {
                        return Err(e.into());
                    }
                    doc.book.warnings.push(format!("{e} 已使用智能识别。"));
                }
                job = task.map(|task| (task, doc.navigation.clone()));
                Ok(doc)
            });
            if tx.send(result).is_ok() {
                ctx.request_repaint();
                if let Some((task, navigation)) = job {
                    let _ = navigation.set(task());
                    ctx.request_repaint();
                }
            }
        });
    }
    pub fn poll(&mut self, ctx: &egui::Context, library: &ReadingLibrary) -> bool {
        let record = library.personal().text.get(&self.path);
        if !self.started {
            if let Some(saved) = record {
                self.outline.clone_from(&saved.outline);
                if let Some(navigation) = saved.navigation {
                    self.last_navigation = navigation;
                    self.left = navigation.open;
                    self.bookmarks = navigation.bookmarks;
                }
                self.style = saved.style.clone();
                self.style.size = self.style.size.clamp(14., 40.);
                self.style.spacing = self.style.spacing.clamp(1.2, 2.2);
                self.style.width = self.style.width.clamp(380., 1100.);
                if !matches!(
                    self.style.font.as_str(),
                    "simsun" | "yahei-ui" | "simhei" | "dengxian"
                ) {
                    self.style.font = "simsun".into();
                }
                self.last_style = self.style.clone();
                if !saved.encoding.is_empty() {
                    self.encoding.clone_from(&saved.encoding);
                }
            }
            self.load(ctx);
        }
        if let Some(rx) = &self.loader {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => Err("文档读取中断。".into()),
            };
            self.loader = None;
            // Rebuilding the outline must never replace the text under an
            // open note, active selection or live search.
            if let Some(outline) = self.reindex.take() {
                match result {
                    Ok(doc)
                        if self
                            .doc
                            .as_ref()
                            .is_some_and(|old| old.revision == doc.revision) =>
                    {
                        self.doc = Some(Arc::new(doc));
                        self.chapters = Default::default();
                        self.changes.push(PersonalEdit::Outline(outline.clone()));
                        self.outline = outline;
                        self.last_pos = None;
                        self.notice = None;
                    }
                    Ok(_) => self.notice = Some("正文已变化，请重新打开文件后更新目录。".into()),
                    Err(e) => self.notice = Some(e),
                }
                return true;
            }
            match result {
                Ok(doc) => {
                    let previous = record.and_then(|r| doc.resolve(&r.position));
                    // A manual decoding is also a new source if it changes the text.
                    // Do not replace progress until the reader accepts that version.
                    self.detached = previous.is_none()
                        && record.is_some_and(|r| {
                            r.progress > 0.
                                || !r.notes.is_empty()
                                || !r.bookmarks.is_empty()
                                || self.doc.is_none()
                        });
                    self.canvas = Canvas::default();
                    if let Some(p) = previous {
                        self.canvas.jump(p);
                    }
                    self.last_pos =
                        previous.filter(|_| record.is_some_and(|r| r.encoding == self.encoding));
                    self.back.clear();
                    self.forward.clear();
                    self.note = None;
                    self.notice = doc.book.warnings.first().cloned();
                    self.doc = Some(Arc::new(doc));
                    self.chapters = Default::default();
                    return true;
                }
                Err(e) => {
                    self.error = Some(e);
                    self.doc = None;
                }
            }
        }
        if let Some(doc) = &self.doc {
            if let Some(when) = self.search.due {
                let remaining = when.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    self.search.run(ctx, doc, false);
                } else {
                    ctx.request_repaint_after(remaining);
                }
            }
            if let Some(task) = &self.search.task
                && let Ok(results) = task.rx.try_recv()
            {
                let jump = task.jump;
                self.search.results = results;
                self.search.task = None;
                if jump && !self.search.results.is_empty() {
                    self.result(0);
                }
            }
        }
        false
    }

    pub fn remember(&mut self, library: &mut ReadingLibrary, pending: &mut Changes) -> bool {
        let Some(doc) = &self.doc else { return false };
        // The menu already shows the requested encoding; the old canvas must
        // not publish that preference until decoding has succeeded.
        if self.loading() {
            return false;
        }
        let pos = self.canvas.top;
        let moved = Some(pos) != self.last_pos && !self.detached;
        let navigation = TextNavigation {
            open: self.left,
            bookmarks: self.bookmarks,
        };
        if navigation != self.last_navigation {
            self.changes.push(PersonalEdit::Navigation(navigation));
            self.last_navigation = navigation;
        }
        let changed = moved || self.style != self.last_style || !self.changes.is_empty();
        if moved {
            let next = TextRecord {
                position: doc.anchor(pos),
                progress: doc.progress(pos),
                chapter: doc.chapter(pos).into(),
                encoding: self.encoding.clone(),
                title: doc.book.title.clone(),
                author: doc.book.author.clone(),
                categories: doc.book.categories.clone(),
                ..Default::default()
            };
            pending.edit_personal(library, &self.path, PersonalEdit::Progress(Box::new(next)));
            self.last_pos = Some(pos);
        }
        if self.style != self.last_style {
            pending.edit_personal(library, &self.path, PersonalEdit::Style(self.style.clone()));
            self.last_style.clone_from(&self.style);
        }
        for edit in self.changes.drain(..) {
            pending.edit_personal(library, &self.path, edit);
        }
        changed
    }
    fn jump(&mut self, p: Pos) {
        if p != self.canvas.top {
            self.back.push(self.canvas.top);
            self.forward.clear();
        }
        self.canvas.jump(p);
        self.chapters.reveal = true;
    }
    fn navigate(&mut self, forward: bool) {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        if let Some(p) = from.pop() {
            to.push(self.canvas.top);
            self.canvas.jump(p);
            self.chapters.reveal = true;
            self.search.current = None;
        }
    }
    fn show_right(&mut self, right: Right) {
        self.right = Some(right);
        self.prefer_right = true;
    }
    fn show_search(&mut self) {
        self.show_right(Right::Search);
        self.search.focus = true;
    }
    fn result(&mut self, i: usize) {
        self.jump(self.search.results[i].0);
        self.search.current = Some(i);
        self.search.reveal = true;
    }
    fn next_result(&mut self, ctx: &egui::Context, previous: bool) {
        self.show_right(Right::Search);
        if let Some(doc) = &self.doc {
            if self.search.query != self.search.submitted {
                self.search.run(ctx, doc, true);
            } else if let Some(task) = self.search.task.as_mut() {
                task.jump = true;
            } else if !self.search.results.is_empty() {
                let n = self.search.results.len();
                let i = match (self.search.current, previous) {
                    (Some(i), true) => (i + n - 1) % n,
                    (Some(i), false) => (i + 1) % n,
                    (None, true) => n - 1,
                    _ => 0,
                };
                self.result(i);
            }
        }
    }
    fn search_id(&self) -> egui::Id {
        egui::Id::unique(("text-search", self.id))
    }
    pub fn keyboard_context(&self, ctx: &egui::Context) -> (bool, bool) {
        (
            ctx.text_edit_focused(),
            ctx.memory(|m| m.has_focus(self.search_id()))
                && !ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Ime(_)))),
        )
    }
    pub fn escape(&mut self) -> bool {
        if self.outline_dialog.take().is_some() || self.jump_percent.take().is_some() {
            return true;
        }
        if self.canvas.selection.take().is_some() {
            return true;
        }
        if self.right.take().is_some() {
            return true;
        }
        if self.left {
            self.left = false;
            return true;
        }
        false
    }
    pub fn command(&mut self, cmd: Command, ctx: &egui::Context) {
        let Some(doc) = self.doc.clone() else { return };
        match cmd {
            Command::Find => self.show_search(),
            Command::FindNext => self.next_result(ctx, false),
            Command::FindPrevious => self.next_result(ctx, true),
            Command::SearchEnter(previous) => self.next_result(ctx, previous),
            Command::Outline | Command::Sidebar => {
                self.left = cmd == Command::Outline
                    || !self.left
                    || (self.prefer_right && self.right.is_some() && workspace::single_panel(ctx));
                if cmd == Command::Outline {
                    self.bookmarks = false;
                    self.chapters.locate();
                }
                self.prefer_right = false;
            }
            Command::Back => self.navigate(false),
            Command::Forward => self.navigate(true),
            Command::GoTo => self.jump_percent = Some(100. * doc.progress(self.canvas.top)),
            Command::First => self.jump(Pos::default()),
            Command::Last => self.jump(doc.at(1.)),
            Command::ZoomIn => self.resize(1.),
            Command::ZoomOut => self.resize(-1.),
            Command::ActualSize => self.style.size = TextStyle::default().size,
            Command::Scroll(x, y) => self.canvas.scroll(if y == 0. {
                x.signum() * self.viewport * 0.85
            } else {
                y
            }),
            Command::Screen(n) => self.canvas.scroll(n * self.viewport * 0.85),
            Command::NextPage => self.canvas.scroll(self.viewport * 0.85),
            Command::PreviousPage => self.canvas.scroll(-self.viewport * 0.85),
            Command::SelectAll => self.canvas.selection = Some((Pos::default(), doc.at(1.))),
            Command::Copy => {
                if let Some(range) = self.canvas.selection {
                    ctx.copy_text(doc.slice(range));
                }
            }
            // Editing, saving and PDF-only commands stop at this tab.
            _ => {}
        }
    }
    fn resize(&mut self, delta: f32) {
        self.style.size = (self.style.size + delta).clamp(14., 40.);
    }
    pub fn info(&self, ui: &mut egui::Ui) {
        if let Some(doc) = &self.doc {
            ui.label(&doc.book.title);
            if !doc.book.author.is_empty() {
                ui.label(&doc.book.author);
            }
            if !doc.book.encoding.is_empty() {
                ui.label(&doc.book.encoding);
            }
            ui.label(doc.chapter(self.canvas.top));
            for notice in &doc.book.warnings {
                ui.label(notice);
            }
        }
    }
}

#[cfg(test)]
mod tests;
