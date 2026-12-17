//! Folder scans and file checks stay off both the UI and PDF worker. Dropping
//! an old scan disconnects its private channel; its results cannot repopulate a
//! folder that the reader has just removed.
use super::browse::Order;
use crate::{editing::FileStamp, pdf::worker::PdfRequests, storage::PersonalLibrary};
use eframe::egui;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub(super) fn format(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    ["PDF", "TXT", "EPUB"]
        .into_iter()
        .find(|s| ext.eq_ignore_ascii_case(s))
}

#[derive(Default)]
pub(super) struct Publication {
    pub title: String,
    pub author: String,
    pub categories: Vec<String>,
}

impl From<crate::flow::Metadata> for Publication {
    fn from(value: crate::flow::Metadata) -> Self {
        Self {
            title: value.title,
            author: value.author,
            categories: value.categories,
        }
    }
}

#[derive(Default)]
struct Batch {
    books: Vec<(PathBuf, Publication)>,
    inaccessible: Option<PathBuf>,
    skipped: usize,
}

fn link(entry: &fs::Metadata) -> bool {
    // Windows directory junctions are not always reported as symbolic links.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        entry.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    entry.is_symlink()
}

fn scan(roots: BTreeSet<PathBuf>, mut emit: impl FnMut(Batch) -> bool) {
    let mut stack: Vec<_> = roots.into_iter().rev().collect();
    let mut visited = BTreeSet::new();
    let mut batch = Batch::default();
    let mut last_flush = Instant::now();
    let skip = |batch: &mut Batch, path: &Path| {
        batch.skipped += 1;
        if batch.inaccessible.is_none() {
            batch.inaccessible = Some(path.to_owned());
        }
    };
    while let Some(dir) = stack.pop() {
        if !visited.insert(dir.clone()) {
            continue;
        }
        let Ok(children) = fs::read_dir(&dir) else {
            skip(&mut batch, &dir);
            continue;
        };
        for child in children {
            if batch.books.len() >= 256 || last_flush.elapsed() >= Duration::from_millis(120) {
                if !emit(std::mem::take(&mut batch)) {
                    return;
                }
                last_flush = Instant::now();
            }
            let Ok(child) = child else {
                skip(&mut batch, &dir);
                continue;
            };
            let path = child.path();
            let Ok(meta) = child.metadata() else {
                skip(&mut batch, &path);
                continue;
            };
            if link(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file()
                && let Some(kind) = format(&path)
            {
                let publication = if kind == "EPUB" {
                    crate::flow::catalog_metadata(&path)
                        .map(Publication::from)
                        .unwrap_or_default()
                } else {
                    Publication::default()
                };
                batch.books.push((path, publication));
            }
        }
    }
    emit(batch);
}

#[derive(Default)]
pub(super) struct Catalog {
    roots: BTreeSet<PathBuf>,
    pub books: BTreeMap<PathBuf, Publication>,
    pub authors: BTreeSet<String>,
    pub categories: BTreeSet<String>,
    pub skipped: usize,
    pub first_error: Option<PathBuf>,
    // A generation's sort order is reused across scroll and search frames.
    order: Order,
    sorted: Vec<PathBuf>,
    // A starred EPUB may have never been opened and no longer be in a library.
    favorites: BTreeMap<PathBuf, Publication>,
    loading_favorites: Option<mpsc::Receiver<(PathBuf, Publication)>>,
    batches: Option<mpsc::Receiver<Batch>>,
}

impl Catalog {
    pub fn prepare_order(&mut self, order: Order) {
        if order != self.order || (order != Order::Path && self.sorted.len() != self.books.len()) {
            self.order = order;
            self.sorted.clear();
            if order != Order::Path {
                let mut books: Vec<_> = self.books.iter().collect();
                books.sort_by_cached_key(|(path, book)| order.key(path, book));
                self.sorted
                    .extend(books.into_iter().map(|(path, _)| path.clone()));
            }
        }
    }

    pub fn ordered(&self) -> Box<dyn Iterator<Item = (&Path, &Publication)> + '_> {
        if self.order == Order::Path {
            Box::new(self.books.iter().map(|(p, book)| (p.as_path(), book)))
        } else {
            Box::new(self.sorted.iter().map(|p| (p.as_path(), &self.books[p])))
        }
    }

    pub fn details<'a>(
        &'a self,
        path: &Path,
        personal: &'a PersonalLibrary,
    ) -> (&'a str, &'a str, &'a [String]) {
        if let Some(meta) = self.books.get(path).filter(|m| !m.title.is_empty()) {
            (&meta.title, &meta.author, &meta.categories)
        } else if let Some(data) = personal.text.get(path).filter(|m| !m.title.is_empty()) {
            (&data.title, &data.author, &data.categories)
        } else if let Some(meta) = self.favorites.get(path) {
            (&meta.title, &meta.author, &meta.categories)
        } else {
            ("", "", &[])
        }
    }

    pub fn loading_favorites(&self) -> bool {
        self.loading_favorites.is_some()
    }

    /// Read just the named EPUBs, never their parent directories. The normal
    /// paths (already read, or still indexed) require no additional disk I/O.
    pub fn poll_favorites(&mut self, personal: &PersonalLibrary, ctx: &egui::Context) {
        if let Some(rx) = &self.loading_favorites {
            loop {
                match rx.try_recv() {
                    Ok((path, book)) => {
                        self.favorites.insert(path, book);
                    }
                    Err(mpsc::TryRecvError::Empty) => return,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                }
            }
            self.loading_favorites = None;
        }
        self.favorites
            .retain(|path, _| personal.favorites.contains(path));
        let missing: Vec<_> = personal
            .favorites
            .iter()
            .filter(|p| {
                format(p) == Some("EPUB")
                    && !self.books.contains_key(*p)
                    && !self.favorites.contains_key(*p)
                    && personal.text.get(*p).is_none_or(|t| t.title.is_empty())
            })
            .cloned()
            .collect();
        if missing.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(16);
        self.loading_favorites = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            for path in missing {
                let book = crate::flow::catalog_metadata(&path)
                    .map(Publication::from)
                    .unwrap_or_default();
                if tx.send((path, book)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            drop(tx);
            ctx.request_repaint();
        });
    }

    pub fn refresh(&mut self, roots: &BTreeSet<PathBuf>, ctx: &egui::Context) {
        *self = Self::default();
        if roots.is_empty() {
            return;
        }
        self.roots.clone_from(roots);
        let ctx = ctx.clone();
        let roots = roots.clone();
        let (tx, rx) = mpsc::sync_channel(4);
        self.batches = Some(rx);
        thread::spawn(move || {
            scan(roots, |batch| {
                if tx.send(batch).is_err() {
                    return false;
                }
                ctx.request_repaint();
                true
            });
            drop(tx);
            ctx.request_repaint();
        });
    }

    pub fn scanning(&self) -> bool {
        self.batches.is_some()
    }

    pub fn poll(&mut self, roots: &BTreeSet<PathBuf>, ctx: &egui::Context) {
        if &self.roots != roots {
            self.refresh(roots, ctx);
            return;
        }
        let Some(rx) = &self.batches else {
            return;
        };
        let mut changed = false;
        for _ in 0..4 {
            let batch = match rx.try_recv() {
                Ok(batch) => batch,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.batches = None;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            };
            changed = true;
            self.skipped += batch.skipped;
            if self.first_error.is_none() {
                self.first_error = batch.inaccessible;
            }
            for (path, book) in batch.books {
                if !book.author.is_empty() {
                    self.authors.insert(book.author.clone());
                }
                self.categories.extend(book.categories.iter().cloned());
                self.books.insert(path, book);
            }
        }
        if changed {
            ctx.request_repaint();
        }
    }
}

/// Only visible books get thumbnails. Neither the size of a folder nor the
/// number of favorites determines how much texture memory the shelf consumes.
#[derive(Default)]
pub(super) struct Covers {
    pdf: Option<PdfRequests>,
    queue: VecDeque<Cover>,
    pending: BTreeMap<PathBuf, mpsc::Receiver<Preview>>,
    last_frame: u64,
}

struct Cover {
    path: PathBuf,
    stamp: Option<FileStamp>,
    texture: Option<egui::TextureHandle>,
    checked: Option<Instant>,
}

enum Preview {
    Unchanged,
    New(Option<FileStamp>, Option<egui::ColorImage>),
}

fn preview(path: &Path, previous: Option<FileStamp>, pdf: &PdfRequests) -> Preview {
    let Some(stamp) = FileStamp::read(path).ok().flatten() else {
        return Preview::New(None, None);
    };
    if previous.as_ref() == Some(&stamp) {
        return Preview::Unchanged;
    }
    let image = match format(path) {
        // Wait on this I/O thread, not the UI. PDFium and its handles remain
        // on the existing single owner, behind all reading and editing work.
        Some("PDF") => pdf.cover(path.to_owned()).recv().ok().flatten(),
        Some("EPUB") => crate::flow::metadata(path)
            .ok()
            .and_then(|m| m.cover)
            .and_then(|data| image::load_from_memory(&data).ok())
            .map(|image| {
                let small = image.thumbnail(260, 360).to_rgba8();
                egui::ColorImage::from_rgba_unmultiplied(
                    [small.width() as usize, small.height() as usize],
                    &small,
                )
            }),
        _ => None,
    };
    Preview::New(Some(stamp), image)
}

impl Covers {
    pub fn poll(&mut self, ctx: &egui::Context, pdf: PdfRequests) {
        self.pdf = Some(pdf);
        self.pending.retain(|path, receiver| {
            let (stamp, image) = match receiver.try_recv() {
                Ok(Preview::Unchanged) => {
                    if let Some(entry) = self.queue.iter_mut().find(|c| c.path == *path) {
                        entry.checked = Some(Instant::now());
                    }
                    return false;
                }
                Ok(Preview::New(stamp, image)) => (stamp, image),
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => (None, None),
            };
            self.queue.retain(|c| c.path != *path);
            if self.queue.len() >= 64 {
                self.queue.pop_front();
            }
            self.queue.push_back(Cover {
                path: path.clone(),
                stamp,
                texture: image
                    .map(|im| ctx.load_texture("book-cover", im, egui::TextureOptions::LINEAR)),
                checked: Some(Instant::now()),
            });
            false
        });
        // On returning from a document, even a queued result may predate a
        // save. Recheck visible files only; no timer wakes the idle shelf.
        let frame = ctx.cumulative_frame_nr();
        if frame.saturating_sub(self.last_frame) > 1 {
            for entry in &mut self.queue {
                entry.checked = None;
            }
        }
        self.last_frame = frame;
    }

    pub fn get(&mut self, path: &Path, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        if !matches!(format(path), Some("EPUB" | "PDF")) {
            return None;
        }
        let cached = if let Some(index) = self.queue.iter().position(|c| c.path == path) {
            let entry = self.queue.remove(index)?;
            self.queue.push_back(entry);
            self.queue.back()
        } else {
            None
        };
        if self.pending.len() < 2
            && !self.pending.contains_key(path)
            && cached
                .and_then(|c| c.checked)
                .is_none_or(|t| t.elapsed() > Duration::from_secs(30))
            && let Some(pdf) = self.pdf.clone()
        {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            let path = path.to_owned();
            let previous = cached.and_then(|c| c.stamp.clone());
            self.pending.insert(path.clone(), rx);
            thread::spawn(move || {
                if tx.send(preview(&path, previous, &pdf)).is_ok() {
                    ctx.request_repaint();
                }
            });
        }
        cached.and_then(|c| c.texture.as_ref())
    }
}

#[cfg(test)]
mod covers;

// Keep the scan channel open after a real first batch, without a timing race
// against the file system. The integration test controls completion.
#[cfg(test)]
impl super::Shelf {
    pub(in crate::app) fn hold_scan(&mut self, root: &Path) -> impl FnOnce() + use<> {
        let roots = BTreeSet::from([root.to_owned()]);
        let (tx, rx) = mpsc::channel();
        self.catalog = Catalog {
            roots: roots.clone(),
            batches: Some(rx),
            ..Default::default()
        };
        scan(roots, |batch| tx.send(batch).is_ok());
        move || {
            assert!(tx.send(Batch::default()).is_ok());
        }
    }
}
