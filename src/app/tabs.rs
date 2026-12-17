//! Only PDF tabs own an editing session. A text tab never gets a PDF request handle.
use super::{ReaderTab, RustReaderApp, egui, text::TextTab};
use crate::storage::PersonalEdit;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

pub(super) enum Tab {
    Pdf(Box<ReaderTab>),
    Text(Box<TextTab>),
}

impl Tab {
    pub(super) fn pdf(&self) -> Option<&ReaderTab> {
        if let Self::Pdf(t) = self {
            Some(t)
        } else {
            None
        }
    }
    pub(super) fn pdf_mut(&mut self) -> Option<&mut ReaderTab> {
        if let Self::Pdf(t) = self {
            Some(t)
        } else {
            None
        }
    }
    pub(super) fn id(&self) -> u64 {
        match self {
            Self::Pdf(t) => t.id,
            Self::Text(t) => t.id,
        }
    }
    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Pdf(t) => &t.path,
            Self::Text(t) => &t.path,
        }
    }
    pub(super) fn label(&self) -> String {
        self.path()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    pub(super) fn loading(&self) -> bool {
        match self {
            Self::Pdf(t) => t.loading,
            Self::Text(t) => t.loading(),
        }
    }
    pub(super) fn command(&mut self, cmd: super::Command, context: &egui::Context) {
        match self {
            Self::Pdf(t) => t.command(cmd, context),
            Self::Text(t) => t.command(cmd, context),
        }
    }
    pub(super) fn keyboard_context(&mut self, ctx: &egui::Context) -> (bool, bool) {
        match self {
            Self::Pdf(t) => t.keyboard_context(ctx),
            Self::Text(t) => t.keyboard_context(ctx),
        }
    }
    pub(super) fn activate(&mut self) {
        if let Self::Pdf(t) = self {
            t.activate()
        }
    }
    pub(super) fn dirty(&self) -> bool {
        self.pdf().is_some_and(ReaderTab::dirty)
    }
    pub(super) fn needs_close_confirmation(&self) -> bool {
        self.pdf().is_some_and(ReaderTab::needs_close_confirmation)
    }
}

impl RustReaderApp {
    pub(super) fn open_note(&mut self, path: PathBuf, note_id: String) {
        self.open(path);
        if let Some(i) = self.active {
            self.pending_notes.insert(self.tabs[i].id(), note_id);
            self.fullscreen_navigation = true;
            self.tools_visible = true;
        }
    }

    pub(super) fn follow_notes(&mut self, ctx: &egui::Context) {
        if self.pending_notes.is_empty() {
            return;
        }
        for tab in &mut self.tabs {
            // Password prompts and missing files can still succeed on retry.
            let ready = match tab {
                Tab::Pdf(pdf) => pdf.restored && !pdf.loading,
                Tab::Text(text) => text.ready(),
            };
            if !ready {
                continue;
            }
            let Some(key) = self.pending_notes.remove(&tab.id()) else {
                continue;
            };
            match tab {
                Tab::Pdf(pdf) => {
                    if let Ok(page) = key.parse::<usize>() {
                        pdf.open_personal_note(ctx, page);
                    }
                }
                Tab::Text(text) => text.open_note(&key, &self.library),
            }
        }
    }

    fn personalize(&mut self, path: PathBuf, edit: PersonalEdit) {
        if !self.storage_loaded {
            return;
        }
        self.history
            .pending
            .edit_personal(&mut self.library, &path, edit);
        self.dirty_since.get_or_insert_with(Instant::now);
    }
    pub(super) fn set_favorite(&mut self, path: PathBuf, on: bool) {
        self.personalize(path, PersonalEdit::Favorite(on));
    }
    pub(super) fn set_category(&mut self, path: PathBuf, category: String) {
        self.personalize(path, PersonalEdit::Category(category.trim().to_owned()));
    }
    pub(super) fn set_folder(&mut self, path: PathBuf, on: bool) {
        self.personalize(path, PersonalEdit::Folder(on));
    }
}
