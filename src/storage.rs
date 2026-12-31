//! Personal reading state only. All disk access stays on this worker thread.

use crate::editing::FileStamp;
use crate::reading::{
    FitMode, PageLayout, ReadingAnchor, ReadingMode, SidebarView, ToolView, ViewPreferences,
};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, SystemTime},
};

const RECENT_LIMIT: usize = 30;
const STATE_VERSION: u32 = 3;

mod organize;
mod personal;
mod relocation;
pub use organize::ReadingStatus;
pub use personal::{
    PersonalEdit, PersonalLibrary, TextAnchor, TextMark, TextNavigation, TextRecord, TextStyle,
};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RecentDocument {
    pub path: PathBuf,
    pub view: ViewPreferences,
}
/// Personal, zero-based file pages; independent of PDF outlines and annotations.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersonalMarks {
    pub bookmarks: BTreeSet<usize>,
    pub notes: BTreeMap<usize, String>,
}
impl PersonalMarks {
    fn is_empty(&self) -> bool {
        self.bookmarks.is_empty() && self.notes.is_empty()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingControls {
    pub pinned: bool,
    pub left: f32,
    pub right: f32,
}
impl Default for ReadingControls {
    fn default() -> Self {
        Self {
            pinned: false,
            left: 260.,
            right: 320.,
        }
    }
}

/// Stable shelf choices, separate from per-session search terms and scroll offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShelfPreferences {
    pub library_order: u8,
    pub favorites_order: u8,
    pub favorites_grid: bool,
    pub library_grid: bool,
}
impl Default for ShelfPreferences {
    fn default() -> Self {
        Self {
            library_order: 0,
            favorites_order: 0,
            favorites_grid: true,
            library_grid: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StoredLibrary")]
pub struct ReadingLibrary {
    version: u32,
    pub controls: ReadingControls,
    pub shelf: ShelfPreferences,
    pub theme: String,
    pub latin_font: String,
    pub chinese_font: String,
    personal: Box<PersonalLibrary>,
    // Only the ordering is bounded; each path has a single persistent view.
    recent: Vec<PathBuf>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    last_read: BTreeMap<PathBuf, SystemTime>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    removed_at: BTreeMap<PathBuf, SystemTime>,
    views: BTreeMap<PathBuf, ViewPreferences>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    marks: BTreeMap<PathBuf, PersonalMarks>,
}
impl Default for ReadingLibrary {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            controls: ReadingControls::default(),
            shelf: ShelfPreferences::default(),
            personal: Default::default(),
            theme: "system".into(),
            latin_font: "segoe-ui".into(),
            chinese_font: "simsun".into(),
            recent: Vec::new(),
            last_read: BTreeMap::new(),
            removed_at: BTreeMap::new(),
            views: BTreeMap::new(),
            marks: BTreeMap::new(),
        }
    }
}
impl ReadingLibrary {
    pub fn recent(&self) -> impl ExactSizeIterator<Item = (&PathBuf, Option<&ViewPreferences>)> {
        self.recent.iter().map(|path| (path, self.view_ref(path)))
    }
    pub fn last_read(&self, path: &Path) -> Option<SystemTime> {
        self.last_read.get(path).copied()
    }
    pub fn favorited_at(&self, path: &Path) -> Option<SystemTime> {
        self.personal.favorited_at.get(path).copied()
    }
    pub fn personal(&self) -> &PersonalLibrary {
        &self.personal
    }
    pub fn all_marks(&self) -> impl Iterator<Item = (&PathBuf, &PersonalMarks)> {
        self.marks.iter()
    }
    pub fn view_ref(&self, path: &Path) -> Option<&ViewPreferences> {
        self.views.get(path)
    }
    fn touch(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        // A delayed write or an older tab's promotion must not get in
        // front of a more recent visit from another window.
        let at = self.last_read(path);
        let index = self
            .recent
            .iter()
            .take_while(|p| self.last_read(p) > at)
            .count();
        self.recent.insert(index, path.to_owned());
        // Visit dates also order favorites outside of the recent list.
        self.recent.truncate(RECENT_LIMIT);
    }
    #[cfg(test)]
    pub fn remember(&mut self, path: PathBuf, view: ViewPreferences) {
        self.touch(&path);
        self.views.insert(path, view);
    }
    pub fn view(&self, path: &Path) -> Option<ViewPreferences> {
        self.views.get(path).cloned()
    }
    pub fn marks(&self, path: &Path) -> Option<&PersonalMarks> {
        self.marks.get(path)
    }
}

// Decode all supported formats before handing the library to the UI or merging a write.
// Opening a v1 file alone must never trigger a rewrite.
#[derive(Deserialize)]
#[serde(default)]
struct StoredLibrary {
    controls: ReadingControls,
    shelf: ShelfPreferences,
    personal: Option<PersonalLibrary>,
    version: u32,
    theme: String,
    latin_font: String,
    chinese_font: String,
    marks: BTreeMap<PathBuf, PersonalMarks>,
    documents: Vec<RecentDocument>, // v1 (also used before versioning)
    recent: Option<Vec<PathBuf>>,
    last_read: BTreeMap<PathBuf, SystemTime>,
    removed_at: BTreeMap<PathBuf, SystemTime>,
    views: Option<BTreeMap<PathBuf, ViewPreferences>>,
}
impl Default for StoredLibrary {
    fn default() -> Self {
        let defaults = ReadingLibrary::default();
        Self {
            version: 1,
            controls: defaults.controls,
            shelf: defaults.shelf,
            personal: None,
            theme: defaults.theme,
            latin_font: defaults.latin_font,
            chinese_font: defaults.chinese_font,
            marks: defaults.marks,
            documents: Vec::new(),
            recent: None,
            last_read: BTreeMap::new(),
            removed_at: BTreeMap::new(),
            views: None,
        }
    }
}
impl TryFrom<StoredLibrary> for ReadingLibrary {
    type Error = String;
    fn try_from(file: StoredLibrary) -> Result<Self, Self::Error> {
        let mut personal = match (file.version, file.personal) {
            (1 | 2, None) => PersonalLibrary::default(),
            (STATE_VERSION, Some(personal)) => personal,
            (1 | 2 | STATE_VERSION, _) => return Err("个人记录与版本不符".into()),
            (version, _) => return Err(format!("不支持阅读记录版本 {version}")),
        };
        personal.restore_order();
        let (recent, mut views) = match (file.version, file.recent, file.views) {
            (1, None, None) => {
                let mut recent = Vec::new();
                let mut views = BTreeMap::new();
                for document in file.documents {
                    if recent.len() < RECENT_LIMIT {
                        recent.push(document.path.clone());
                    }
                    if views.insert(document.path, document.view).is_some() {
                        return Err("旧版记录包含重复路径".into());
                    }
                }
                (recent, views)
            }
            (2 | STATE_VERSION, Some(recent), Some(views)) if file.documents.is_empty() => {
                if recent.len() > RECENT_LIMIT
                    || recent
                        .iter()
                        .any(|p| !views.contains_key(p) && !personal.text.contains_key(p))
                    || recent.iter().collect::<BTreeSet<_>>().len() != recent.len()
                {
                    return Err("最近列表与阅读记录不一致".into());
                }
                (recent, views)
            }
            _ => return Err("阅读记录格式与版本不符".into()),
        };
        for view in views.values_mut() {
            view.migrate_sidebars();
        }
        Ok(Self {
            version: STATE_VERSION,
            controls: file.controls,
            shelf: file.shelf,
            personal: Box::new(personal),
            theme: file.theme,
            latin_font: file.latin_font,
            chinese_font: file.chinese_font,
            marks: file.marks,
            last_read: file.last_read,
            recent,
            removed_at: file.removed_at,
            views,
        })
    }
}

/// Only these locally changed fields may overwrite another window's view.
/// A pure MRU touch carries a fallback view for a previously unseen path.
macro_rules! view_patch {
    ($($field:ident : $ty:ty),+ $(,)?) => {
        #[derive(Default)]
        struct ViewPatch { $($field: Option<$ty>,)+ zoom: Option<(FitMode,f32)> }
        impl ViewPatch {
            fn changed(before: &ViewPreferences, after: &ViewPreferences) -> Self {
                Self {
                    $($field: (before.$field != after.$field).then_some(after.$field),)+
                    zoom: ((before.fit,before.percentage) != (after.fit,after.percentage))
                        .then_some((after.fit,after.percentage)),
                }
            }
            fn append(&mut self, newer: Self) {
                $(self.$field = newer.$field.or(self.$field);)+
                self.zoom = newer.zoom.or(self.zoom);
            }
            fn apply(&self, view: &mut ViewPreferences) {
                $(if let Some(v) = self.$field { view.$field = v; })+
                if let Some((fit, scale)) = self.zoom { view.fit = fit; view.percentage = scale; }
            }
        }
    };
}
view_patch! {
    anchor: ReadingAnchor, mode: ReadingMode, layout: PageLayout, cover: bool,
    rotation: u8, sidebar: SidebarView, sidebar_open: bool, tools: ToolView, tools_open: bool,
    book_start: Option<usize>, page_count: Option<usize>,
}

struct DocumentChange {
    latest: RecentDocument,
    patch: ViewPatch,
}

/// Each page's bookmark and note are independent edits. A stale window
/// changing either one must not put back another window's deleted marks.
#[derive(Default)]
struct MarksPatch {
    bookmarks: BTreeMap<usize, bool>,
    notes: BTreeMap<usize, Option<String>>,
}
impl MarksPatch {
    fn record(&mut self, before: &PersonalMarks, after: &PersonalMarks) {
        for &page in before.bookmarks.symmetric_difference(&after.bookmarks) {
            self.bookmarks.insert(page, after.bookmarks.contains(&page));
        }
        for (&page, note) in &after.notes {
            if before.notes.get(&page) != Some(note) {
                self.notes.insert(page, Some(note.clone()));
            }
        }
        for &page in before.notes.keys() {
            if !after.notes.contains_key(&page) {
                self.notes.insert(page, None);
            }
        }
    }
    fn apply(&self, marks: &mut PersonalMarks) {
        for (&page, &set) in &self.bookmarks {
            if set {
                marks.bookmarks.insert(page);
            } else {
                marks.bookmarks.remove(&page);
            }
        }
        for (&page, note) in &self.notes {
            if let Some(note) = note {
                marks.notes.insert(page, note.clone());
            } else {
                marks.notes.remove(&page);
            }
        }
    }
}

// Merging a slow window's queued visit after a removal must not undo it.
// Compare the user actions, not the order in which the JSON lock was won.
#[derive(Clone, Copy)]
enum RecentEdit {
    Visit(SystemTime),
    Remove(SystemTime),
    Promote,
}
impl RecentEdit {
    fn apply(self, library: &mut ReadingLibrary, path: &Path) {
        match self {
            Self::Visit(at) => {
                if library
                    .removed_at
                    .get(path)
                    .is_some_and(|removed| *removed > at)
                {
                    return;
                }
                // A late write from another window cannot backdate a newer visit.
                if library.last_read(path).is_some_and(|read| read > at) {
                    return;
                }
                library.last_read.insert(path.to_owned(), at);
                library.removed_at.remove(path);
                library.touch(path);
            }
            Self::Remove(at) => {
                if library.last_read(path).is_some_and(|read| read > at) {
                    return;
                }
                library.recent.retain(|p| p != path);
                let removed = library.removed_at.entry(path.to_owned()).or_insert(at);
                *removed = (*removed).max(at);
            }
            Self::Promote => {
                if library.recent.iter().any(|p| p == path) {
                    library.touch(path);
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Changes {
    library_order: Option<u8>,
    favorites_order: Option<u8>,
    favorites_grid: Option<bool>,
    library_grid: Option<bool>,
    pinned: Option<bool>,
    left_width: Option<f32>,
    right_width: Option<f32>,
    documents: Vec<DocumentChange>,
    recent: Vec<(PathBuf, RecentEdit)>, // oldest action first, shared across formats
    personal: personal::Edits,
    marks: BTreeMap<PathBuf, MarksPatch>,
    theme: Option<String>,
    latin_font: Option<String>,
    chinese_font: Option<String>,
}
impl Changes {
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
            && self.library_order.is_none()
            && self.favorites_order.is_none()
            && self.favorites_grid.is_none()
            && self.library_grid.is_none()
            && self.pinned.is_none()
            && self.left_width.is_none()
            && self.right_width.is_none()
            && self.personal.is_empty()
            && self.recent.is_empty()
            && self.marks.is_empty()
            && self.theme.is_none()
            && self.latin_font.is_none()
            && self.chinese_font.is_none()
    }
    pub fn theme(&mut self, theme: &str) {
        self.theme = Some(theme.into());
    }
    pub fn update_shelf(&mut self, library: &mut ReadingLibrary, next: ShelfPreferences) -> bool {
        let old = std::mem::replace(&mut library.shelf, next);
        if old.library_grid != next.library_grid {
            self.library_grid = Some(next.library_grid);
        }
        if old.favorites_grid != next.favorites_grid {
            self.favorites_grid = Some(next.favorites_grid);
        }
        if old.favorites_order != next.favorites_order {
            self.favorites_order = Some(next.favorites_order);
        }
        if old.library_order != next.library_order {
            self.library_order = Some(next.library_order);
        }
        old != next
    }
    pub fn update_controls(&mut self, library: &mut ReadingLibrary, next: ReadingControls) -> bool {
        let old = std::mem::replace(&mut library.controls, next);
        if old.pinned != next.pinned {
            self.pinned = Some(next.pinned);
        }
        if old.left != next.left {
            self.left_width = Some(next.left);
        }
        if old.right != next.right {
            self.right_width = Some(next.right);
        }
        old != next
    }
    pub fn chosen_theme(&self) -> Option<&str> {
        self.theme.as_deref()
    }
    pub fn set_latin_font(&mut self, font: &str) {
        self.latin_font = Some(font.into());
    }
    pub fn set_chinese_font(&mut self, font: &str) {
        self.chinese_font = Some(font.into());
    }
    pub fn chosen_latin_font(&self) -> Option<&str> {
        self.latin_font.as_deref()
    }
    pub fn chosen_chinese_font(&self) -> Option<&str> {
        self.chinese_font.as_deref()
    }
    pub fn update_marks(
        &mut self,
        library: &mut ReadingLibrary,
        path: &Path,
        after: PersonalMarks,
    ) -> bool {
        let empty = PersonalMarks::default();
        let before = library.marks(path).unwrap_or(&empty);
        if before == &after {
            return false;
        }
        self.marks
            .entry(path.to_owned())
            .or_default()
            .record(before, &after);
        if after.is_empty() {
            library.marks.remove(path);
        } else {
            library.marks.insert(path.to_owned(), after);
        }
        true
    }
    #[cfg(test)]
    pub fn record(
        &mut self,
        path: PathBuf,
        before: Option<&ViewPreferences>,
        view: ViewPreferences,
    ) {
        self.recent
            .push((path.clone(), RecentEdit::Visit(SystemTime::now())));
        self.record_view(path, before, view);
    }
    pub fn update_view(
        &mut self,
        library: &mut ReadingLibrary,
        path: &Path,
        before: &ViewPreferences,
        view: ViewPreferences,
    ) {
        library.views.insert(path.to_owned(), view.clone());
        self.record_view(path.to_owned(), Some(before), view);
    }
    fn record_view(
        &mut self,
        path: PathBuf,
        before: Option<&ViewPreferences>,
        view: ViewPreferences,
    ) {
        let patch = before
            .map(|v| ViewPatch::changed(v, &view))
            .unwrap_or_default();
        self.push(DocumentChange {
            latest: RecentDocument { path, view },
            patch,
        });
    }
    fn edit_recent(&mut self, library: &mut ReadingLibrary, path: &Path, edit: RecentEdit) {
        edit.apply(library, path);
        self.recent.push((path.to_owned(), edit));
    }
    pub fn visit(&mut self, library: &mut ReadingLibrary, path: &Path, at: SystemTime) {
        self.edit_recent(library, path, RecentEdit::Visit(at));
    }
    pub fn remove_recent(&mut self, library: &mut ReadingLibrary, path: &Path) {
        self.edit_recent(library, path, RecentEdit::Remove(SystemTime::now()));
    }
    pub fn promote(&mut self, library: &mut ReadingLibrary, path: &Path) {
        self.edit_recent(library, path, RecentEdit::Promote);
    }
    fn push(&mut self, mut change: DocumentChange) {
        if let Some(index) = self
            .documents
            .iter()
            .position(|d| d.latest.path == change.latest.path)
        {
            let mut prior = self.documents.remove(index).patch;
            prior.append(change.patch);
            change.patch = prior;
        }
        self.documents.push(change);
    }
    fn append(&mut self, newer: Self) {
        self.personal.append(newer.personal);
        self.library_grid = newer.library_grid.or(self.library_grid);
        self.favorites_grid = newer.favorites_grid.or(self.favorites_grid);
        self.favorites_order = newer.favorites_order.or(self.favorites_order);
        self.library_order = newer.library_order.or(self.library_order);
        self.pinned = newer.pinned.or(self.pinned);
        self.left_width = newer.left_width.or(self.left_width);
        self.right_width = newer.right_width.or(self.right_width);
        self.recent.extend(newer.recent);
        self.theme = newer.theme.or(self.theme.take());
        self.latin_font = newer.latin_font.or(self.latin_font.take());
        self.chinese_font = newer.chinese_font.or(self.chinese_font.take());
        for (path, edits) in newer.marks {
            let patch = self.marks.entry(path).or_default();
            patch.bookmarks.extend(edits.bookmarks);
            patch.notes.extend(edits.notes);
        }
        for change in newer.documents {
            self.push(change);
        }
    }
    fn apply(&self, library: &mut ReadingLibrary) {
        if let Some(value) = self.library_grid {
            library.shelf.library_grid = value;
        }
        if let Some(value) = self.favorites_grid {
            library.shelf.favorites_grid = value;
        }
        if let Some(value) = self.favorites_order {
            library.shelf.favorites_order = value;
        }
        if let Some(value) = self.library_order {
            library.shelf.library_order = value;
        }
        if let Some(value) = self.pinned {
            library.controls.pinned = value;
        }
        if let Some(value) = self.left_width {
            library.controls.left = value;
        }
        if let Some(value) = self.right_width {
            library.controls.right = value;
        }
        if let Some(theme) = &self.theme {
            library.theme.clone_from(theme);
        }
        if let Some(font) = &self.latin_font {
            library.latin_font.clone_from(font);
        }
        if let Some(font) = &self.chinese_font {
            library.chinese_font.clone_from(font);
        }
        for (path, edits) in &self.marks {
            let marks = library.marks.entry(path.clone()).or_default();
            edits.apply(marks);
            if marks.is_empty() {
                library.marks.remove(path);
            }
        }
        for change in &self.documents {
            let d = &change.latest;
            let mut view = library.view(&d.path).unwrap_or_else(|| d.view.clone());
            change.patch.apply(&mut view);
            library.views.insert(d.path.clone(), view);
        }
        self.personal.apply(&mut library.personal);
        for (path, edit) in &self.recent {
            edit.apply(library, path);
        }
    }
}
pub enum StorageEvent {
    Loaded(Result<ReadingLibrary, String>),
    Saved,
    Failed(String),
    Relocated {
        from: PathBuf,
        to: PathBuf,
        result: Result<(), String>,
    },
}

enum Request {
    Save(u64, Box<Changes>),
    Relocate(PathBuf, PathBuf),
    Refresh(u64),
}

// Keep at most one refresh while the UI is busy. A snapshot predating a
// submitted batch cannot replace that batch's not-yet-acknowledged changes.
type RecentInbox = Arc<Mutex<Option<(u64, ReadingLibrary)>>>;

pub struct StorageWorker {
    pub events: mpsc::Receiver<StorageEvent>,
    sender: Option<mpsc::Sender<Request>>,
    thread: Option<thread::JoinHandle<()>>,
    recent: RecentInbox,
    submitted: Cell<u64>,
    relocating: Cell<bool>,
}
impl StorageWorker {
    pub fn start(context: egui::Context) -> Self {
        Self::start_at(context, state_path())
    }
    fn start_at(context: egui::Context, path: Result<PathBuf, String>) -> Self {
        let (sender, requests) = mpsc::channel();
        let (events_sender, events) = mpsc::channel();
        let recent = RecentInbox::default();
        let inbox = recent.clone();
        let thread = thread::Builder::new()
            .name("reading-state".into())
            .spawn(move || {
                // Sample before reading: a concurrent atomic replacement then
                // causes another check rather than hiding the newer version.
                let mut stamp = path
                    .as_ref()
                    .ok()
                    .and_then(|p| FileStamp::read(p).ok().flatten());
                let loaded = path.as_ref().map_err(Clone::clone).and_then(|p| load(p));
                let writable = loaded.is_ok();
                let _ = events_sender.send(StorageEvent::Loaded(loaded));
                context.request_repaint();
                // File reads for identity checks have their own ordered queue.
                // A relocation is a barrier between coalesced state writes.
                let (files, verifier) =
                    relocation::start(path.clone(), events_sender.clone(), context.clone());
                let mut pending = Changes::default();
                let mut deferred = None;
                let mut serial = 0;
                loop {
                    let request = match deferred
                        .take()
                        .map(Ok)
                        .unwrap_or_else(|| requests.recv_timeout(Duration::from_millis(400)))
                    {
                        Ok(request) => request,
                        Err(mpsc::RecvTimeoutError::Timeout) => Request::Refresh(serial),
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    match request {
                        Request::Refresh(id) => {
                            let force = serial != id;
                            serial = id;
                            if writable
                                && let Ok(p) = &path
                                && let Ok(Some(next)) = FileStamp::read(p)
                                && (force || stamp.as_ref() != Some(&next))
                                && let Ok(mut snapshot) = load(p)
                            {
                                stamp = Some(next);
                                // Retain any batch awaiting a retry on this worker.
                                pending.apply(&mut snapshot);
                                *inbox.lock().unwrap() = Some((serial, snapshot));
                                context.request_repaint();
                            }
                            continue;
                        }
                        Request::Save(id, batch) => {
                            serial = id;
                            pending.append(*batch);
                        }
                        Request::Relocate(from, to) => {
                            if writable && pending.is_empty() {
                                let _ = files.send(relocation::Job::Relocate(from, to));
                            } else {
                                let _ = events_sender.send(StorageEvent::Relocated {
                                    from,
                                    to,
                                    result: Err("请先解决阅读记录保存错误，再重新定位。".into()),
                                });
                                context.request_repaint();
                            }
                            continue;
                        }
                    }
                    while let Ok(next) = requests.try_recv() {
                        match next {
                            Request::Save(id, new) => {
                                serial = id;
                                pending.append(*new);
                            }
                            other => {
                                deferred = Some(other);
                                break;
                            }
                        }
                    }
                    if !writable {
                        continue;
                    }
                    if pending.is_empty() {
                        continue;
                    }
                    let event = match path
                        .as_ref()
                        .map_err(Clone::clone)
                        .and_then(|p| merge_and_save(p, &pending))
                    {
                        Ok(committed) => {
                            // The merge may have picked up another window's
                            // edits before the next metadata check.
                            stamp = committed.stamp;
                            *inbox.lock().unwrap() = Some((serial, committed.library));
                            let paths = pending.capture_paths();
                            if !paths.is_empty() {
                                let _ = files.send(relocation::Job::Capture(paths));
                            }
                            pending = Changes::default();
                            StorageEvent::Saved
                        }
                        Err(e) => StorageEvent::Failed(e),
                    };
                    let _ = events_sender.send(event);
                    context.request_repaint();
                }
                drop(files);
                let _ = verifier.join();
            })
            .expect("could not start reading state worker");
        Self {
            events,
            sender: Some(sender),
            thread: Some(thread),
            recent,
            submitted: Cell::new(0),
            relocating: Cell::new(false),
        }
    }
    /// Called after draining storage events, outside the relocation dialog.
    pub fn refresh_recent(&self, library: &mut ReadingLibrary, pending: &Changes) {
        // The file verifier commits moves independently. Reject snapshots
        // queued before its result, including those from the pre-move flush.
        if self.relocating.replace(false) {
            self.submitted.set(self.submitted.get() + 1);
            if let Some(sender) = &self.sender {
                let _ = sender.send(Request::Refresh(self.submitted.get()));
            }
            return;
        }
        let Some((serial, mut snapshot)) = self.recent.lock().unwrap().take() else {
            return;
        };
        if serial != self.submitted.get() {
            return;
        }
        // Reapply edits made since the last flush. Do not restore window
        // settings, re-activate a tab or enqueue another save on refresh.
        pending.apply(&mut snapshot);
        library.recent = snapshot.recent;
        library.last_read = snapshot.last_read;
        library.removed_at = snapshot.removed_at;
        for path in &library.recent {
            if let Some(view) = snapshot.views.remove(path) {
                library.views.insert(path.clone(), view);
            }
            if let Some(record) = snapshot.personal.text.remove(path) {
                library.personal.text.insert(path.clone(), record);
            }
        }
    }
    pub fn save(&self, changes: Changes) {
        if let Some(sender) = &self.sender {
            if !changes.is_empty() {
                self.submitted.set(self.submitted.get() + 1);
            }
            let _ = sender.send(Request::Save(self.submitted.get(), Box::new(changes)));
        }
    }
    pub fn relocate(&self, from: PathBuf, to: PathBuf) {
        if let Some(sender) = &self.sender {
            self.relocating.set(true);
            let _ = sender.send(Request::Relocate(from, to));
        }
    }
}
impl Drop for StorageWorker {
    fn drop(&mut self) {
        // The window is already closing: finish the last small atomic state write.
        // Dropping the sender lets the worker drain and exit without a polling loop.
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
pub(crate) fn state_path() -> Result<PathBuf, String> {
    let directory = std::env::var_os("RUSTREADER_STATE_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("RustReader")))
        .ok_or_else(|| "无法定位 LocalAppData；本次无法保存阅读记录、书签和笔记。".to_string())?;
    Ok(directory.join("reading-state.json"))
}
fn load(path: &std::path::Path) -> Result<ReadingLibrary, String> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ReadingLibrary::default()),
        Err(e) => return Err(format!("无法读取阅读记录 {}：{e}", path.display())),
    };
    serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "阅读记录格式错误 {}：{e}。原文件未覆盖，请修复或移走后重启。",
            path.display()
        )
    })
}
fn save(path: &std::path::Path, library: &ReadingLibrary) -> Result<(), String> {
    let attempt = || -> Result<(), Box<dyn std::error::Error>> {
        let directory = path.parent().ok_or("reading state path has no parent")?;
        std::fs::create_dir_all(directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        temporary.write_all(&serde_json::to_vec_pretty(library)?)?;
        temporary.as_file().sync_all()?;
        temporary.persist(path).map_err(|e| e.error)?;
        Ok(())
    };
    attempt().map_err(|e| format!("阅读记录保存失败：{e}。请在退出前从菜单中重试保存阅读记录。"))
}
struct Committed {
    library: ReadingLibrary,
    stamp: Option<FileStamp>,
}
fn merge_and_save(path: &Path, changes: &Changes) -> Result<Committed, String> {
    locked_update(path, |library| {
        changes.apply(library);
        Ok(())
    })
}
fn locked_update(
    path: &Path,
    update: impl FnOnce(&mut ReadingLibrary) -> Result<(), String>,
) -> Result<Committed, String> {
    use std::{
        fs::{OpenOptions, TryLockError},
        time::{Duration, Instant},
    };
    // The sidecar is never renamed or unlinked. Replacing the JSON atomically
    // while holding a lock on the JSON itself would lock the wrong file.
    let directory = path.parent().ok_or("阅读记录缺少父目录。")?;
    let lock = (|| -> std::io::Result<_> {
        std::fs::create_dir_all(directory)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(2) => {
                    thread::sleep(Duration::from_millis(15))
                }
                Err(e) => return Err(e.into()),
            }
        }
    })()
    .map_err(|e| format!("无法锁定阅读记录：{e}。可从菜单中重试。"))?;
    let previous = load(path)?;
    let mut library = previous.clone();
    update(&mut library)?;
    if library != previous {
        save(path, &library)?;
    }
    // Check while the sidecar lock is still held. A later writer must
    // be observed even if it replaces the file immediately on unlock.
    let stamp = FileStamp::read(path).ok().flatten();
    drop(lock);
    Ok(Committed { library, stamp })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::{FitMode, PageLayout, ReadingAnchor, ReadingMode};
    #[test]
    fn independent_shelf_preferences_preserve_defaults_and_merge_by_field() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state.json");
        std::fs::write(&state, br#"{"version":1,"shelf":{"library_order":1}}"#).unwrap();
        let mut a = load(&state).unwrap();
        let mut b = a.clone();
        assert!(a.shelf.favorites_grid && !a.shelf.library_grid);
        let mut shelf_a = a.shelf;
        shelf_a.favorites_grid = false;
        shelf_a.favorites_order = 2;
        let mut shelf_b = b.shelf;
        shelf_b.library_grid = true;
        let mut first = Changes::default();
        let mut second = Changes::default();
        first.update_shelf(&mut a, shelf_a);
        second.update_shelf(&mut b, shelf_b);
        merge_and_save(&state, &first).unwrap();
        merge_and_save(&state, &second).unwrap();
        assert_eq!(
            load(&state).unwrap().shelf,
            ShelfPreferences {
                library_grid: true,
                ..shelf_a
            }
        );
    }
    #[test]
    fn favorite_and_read_dates_survive_eviction_and_refresh_independently() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state.json");
        let book = Path::new("old.pdf");
        let mut library = ReadingLibrary::default();
        let mut edits = Changes::default();
        edits.record(book.to_owned(), None, Default::default());
        edits.edit_personal(&mut library, book, PersonalEdit::Favorite(true));
        let added = library.favorited_at(book).unwrap();
        merge_and_save(&state, &edits).unwrap();
        let first = load(&state).unwrap();
        let visited = first.last_read(book).unwrap();
        let mut more = Changes::default();
        for i in 0..RECENT_LIMIT {
            more.record(format!("{i}.pdf").into(), None, Default::default());
        }
        merge_and_save(&state, &more).unwrap();
        let mut ejected = load(&state).unwrap();
        assert!(ejected.recent().all(|(p, _)| p != book));
        assert_eq!(ejected.last_read(book), Some(visited));
        assert_eq!(ejected.favorited_at(book), Some(added));
        let mut remove = Changes::default();
        remove.edit_personal(&mut ejected, book, PersonalEdit::Favorite(false));
        merge_and_save(&state, &remove).unwrap();
        let final_state = load(&state).unwrap();
        assert_eq!(final_state.favorited_at(book), None);
        assert_eq!(final_state.last_read(book), Some(visited));
    }
    #[test]
    fn shelf_order_migrates_and_survives_other_window_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, br#"{"version":1,"documents":[]}"#).unwrap();
        let mut library = load(&path).unwrap();
        assert_eq!(library.shelf.library_order, 0);
        let mut edited = library.shelf;
        edited.library_order = 2;
        let mut first = Changes::default();
        assert!(first.update_shelf(&mut library, edited));
        assert!(!first.is_empty());
        let mut merged = Changes::default();
        merged.append(first);
        merge_and_save(&path, &merged).unwrap();
        let mut theme = Changes::default();
        theme.theme("dark");
        merge_and_save(&path, &theme).unwrap();
        assert_eq!(load(&path).unwrap().shelf.library_order, 2);
        let mut reset = Changes::default();
        reset.update_shelf(&mut library, ShelfPreferences::default());
        merge_and_save(&path, &reset).unwrap();
        assert_eq!(load(&path).unwrap().shelf.library_order, 0);
    }
    #[test]
    fn reading_controls_merge_independently_and_old_versions_start_unpinned() {
        let mut a =
            serde_json::from_str::<ReadingLibrary>(r#"{"version":1,"documents":[]}"#).unwrap();
        assert_eq!(a.controls, ReadingControls::default());
        let mut b = a.clone();
        let mut pin = Changes::default();
        let mut resize = Changes::default();
        pin.update_controls(
            &mut a,
            ReadingControls {
                pinned: true,
                ..Default::default()
            },
        );
        resize.update_controls(
            &mut b,
            ReadingControls {
                left: 352.,
                right: 279.,
                ..Default::default()
            },
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reading-state.json");
        merge_and_save(&path, &pin).unwrap();
        merge_and_save(&path, &resize).unwrap();
        assert_eq!(
            load(&path).unwrap().controls,
            ReadingControls {
                pinned: true,
                left: 352.,
                right: 279.
            }
        );
    }
    #[test]
    fn history_dates_follow_visits_not_promotions_and_survive_merge() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state.json");
        let path = Path::new("known.pdf");
        let mut library = ReadingLibrary::default();
        library.remember(path.to_owned(), ViewPreferences::default());
        save(&state, &library).unwrap();
        assert!(load(&state).unwrap().last_read(path).is_none());
        let now = SystemTime::now();
        let mut writes = Changes::default();
        writes.visit(&mut library, path, now);
        writes.promote(&mut library, path);
        merge_and_save(&state, &writes).unwrap();
        let mut stale = Changes::default();
        stale.visit(&mut library, path, SystemTime::UNIX_EPOCH);
        merge_and_save(&state, &stale).unwrap();
        assert_eq!(load(&state).unwrap().last_read(path), Some(now));
        let mut remove = Changes::default();
        remove.remove_recent(&mut library, path);
        merge_and_save(&state, &remove).unwrap();
        let saved = load(&state).unwrap();
        assert_eq!(saved.last_read(path), Some(now));
        assert_eq!(saved.recent().len(), 0);
        assert!(saved.view_ref(path).is_some());
    }
    #[test]
    fn independent_views_survive_an_atomic_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut library = ReadingLibrary::default();
        let view = ViewPreferences {
            anchor: ReadingAnchor {
                page: 42,
                x: 0.1,
                y: 0.6,
            },
            mode: ReadingMode::Paginated,
            layout: PageLayout::Double,
            fit: FitMode::Custom,
            percentage: 175.0,
            rotation: 1,
            ..Default::default()
        };
        library.remember(PathBuf::from("中文 A.pdf"), view.clone());
        library.remember(PathBuf::from("B.pdf"), ViewPreferences::default());
        save(&path, &library).unwrap();
        let restored = load(&path).unwrap();
        assert_eq!(
            restored.view(std::path::Path::new("中文 A.pdf")),
            Some(view)
        );
        library.remember(
            PathBuf::from("B.pdf"),
            ViewPreferences {
                percentage: 125.0,
                ..Default::default()
            },
        );
        save(&path, &library).unwrap();
        assert_eq!(load(&path).unwrap().recent().len(), 2);
    }
    #[test]
    fn malformed_or_future_state_is_reported_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, "{broken}").unwrap();
        assert!(load(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken}");
        std::fs::write(&path, r#"{"version":999,"documents":[]}"#).unwrap();
        assert!(load(&path).is_err());
    }
}
#[cfg(test)]
mod worker_tests;
