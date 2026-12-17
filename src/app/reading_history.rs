use super::{RustReaderApp, Tab};
use crate::reading::ViewPreferences;
use crate::storage::{Changes, ReadingLibrary};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

struct Observed {
    path: PathBuf,
    view: Option<ViewPreferences>,
    // Capture the activation, not the time a slow open finishes.
    visit: Option<SystemTime>,
}

impl Observed {
    fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            view: None,
            visit: Some(SystemTime::now()),
        }
    }
}

/// One observation per open tab. MRU eviction is not a local view change.
#[derive(Default)]
pub(super) struct TabHistory {
    seen: HashMap<u64, Observed>,
    pub(super) pending: Changes,
}
impl TabHistory {
    pub(super) fn forget(&mut self, id: u64) {
        self.seen.remove(&id);
    }
    pub(super) fn observe(
        &mut self,
        tab: &mut Tab,
        library: &mut ReadingLibrary,
        activate: bool,
    ) -> bool {
        let seen = self
            .seen
            .entry(tab.id())
            .or_insert_with(|| Observed::new(tab.path()));
        if seen.path != tab.path() {
            *seen = Observed::new(tab.path());
        } else if activate {
            seen.visit = Some(SystemTime::now());
        }
        let changed = match tab {
            Tab::Text(text) if text.ready() => text.remember(library, &mut self.pending),
            Tab::Pdf(pdf) if pdf.opened && pdf.restored => {
                let view = pdf.snapshot();
                let previous = seen.view.as_ref();
                if previous == Some(&view) {
                    false
                } else {
                    // First open measures only the page count. Don't write a
                    // restored (possibly stale) anchor over another window.
                    let before = seen.view.get_or_insert_with(|| ViewPreferences {
                        page_count: library.view_ref(&pdf.path).and_then(|v| v.page_count),
                        ..view.clone()
                    });
                    self.pending
                        .update_view(library, &pdf.path, before, view.clone());
                    *before = view;
                    true
                }
            }
            _ => return false,
        };
        if let Some(at) = seen.visit.take() {
            self.pending.visit(library, tab.path(), at);
            return true;
        }
        changed
    }
    pub(super) fn observe_all(
        &mut self,
        tabs: &mut [Tab],
        active: Option<usize>,
        library: &mut ReadingLibrary,
    ) -> bool {
        let mut changed = false;
        for (i, tab) in tabs.iter_mut().enumerate() {
            if active != Some(i) {
                changed |= self.observe(tab, library, false);
            }
        }
        if let Some(tab) = active.and_then(|i| tabs.get_mut(i)) {
            // A slow background load must not overtake the document being read.
            changed |= self.observe(tab, library, false);
            if changed
                && library
                    .recent()
                    .next()
                    .is_some_and(|(path, _)| path != tab.path())
            {
                self.pending.promote(library, tab.path());
            }
        }
        changed
    }
}

impl RustReaderApp {
    pub(super) fn remove_recent(&mut self, path: &Path) {
        if !self.storage_loaded {
            return;
        }
        // Removing a row while its tab is still loading also consumes that
        // opening. No idle tab or delayed load should recreate a removed row.
        if let Some(tab) = self.tabs.iter().find(|tab| tab.path() == path) {
            self.history
                .seen
                .entry(tab.id())
                .or_insert_with(|| Observed::new(path))
                .visit = None;
        }
        self.history.pending.remove_recent(&mut self.library, path);
        self.flush_reading();
    }
}
#[cfg(test)]
mod tests;
