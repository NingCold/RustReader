//! File and library pickers share one pending slot. Let Windows remember its
//! last location and run the native shell outside the UI and document workers.
use super::RustReaderApp;
use eframe::egui;
use std::{path::PathBuf, sync::mpsc, thread, time::Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Picker {
    Files,
    Folder,
    Replacement(&'static str),
}

pub(super) enum Picked {
    Files(Vec<PathBuf>),
    Folder(PathBuf),
    Replacement(PathBuf),
}

pub(super) struct OpenDialog {
    picker: Picker,
    result: mpsc::Receiver<Option<Picked>>,
}

impl OpenDialog {
    pub(super) fn channel(picker: Picker) -> (mpsc::Sender<Option<Picked>>, Self) {
        let (sender, result) = mpsc::channel();
        (sender, Self { picker, result })
    }
}

impl RustReaderApp {
    pub(super) fn picker_caption(&self, picker: Picker, idle: &'static str) -> &'static str {
        if self.dialog.as_ref().is_some_and(|d| d.picker == picker) {
            "正在打开…"
        } else {
            idle
        }
    }

    pub(super) fn choose(&mut self, picker: Picker, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let requested = Instant::now();
        let (sender, dialog) = OpenDialog::channel(picker);
        self.dialog = Some(dialog);
        ctx.request_repaint();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let dialog = rfd::FileDialog::new();
            let dialog = match picker {
                Picker::Files => dialog
                    .add_filter("阅读文件", &["pdf", "txt", "epub"])
                    .add_filter("PDF 文档", &["pdf"])
                    .add_filter("纯文本", &["txt"])
                    .add_filter("EPUB 电子书", &["epub"]),
                Picker::Folder => dialog.set_title("选择书库文件夹"),
                Picker::Replacement(kind) => dialog
                    .set_title("重新定位原件")
                    .add_filter(format!("{kind} 文档"), &[kind]),
            };
            // Measures app dispatch only, excluding the user's time in the dialog.
            tracing::debug!(
                ?picker,
                dispatch_us = requested.elapsed().as_micros(),
                "Calling native picker"
            );
            let selection = match picker {
                Picker::Files => dialog.pick_files().map(Picked::Files),
                Picker::Folder => dialog.pick_folder().map(Picked::Folder),
                Picker::Replacement(_) => dialog.pick_file().map(Picked::Replacement),
            };
            if sender.send(selection).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    pub(super) fn poll_dialog(&mut self) -> Option<Picked> {
        let result = self.dialog.as_ref()?.result.try_recv();
        match result {
            Err(mpsc::TryRecvError::Empty) => None,
            ready => {
                self.dialog = None;
                let picked = ready.ok().flatten();
                if picked.is_none() {
                    self.cancel_location_picker();
                }
                picked
            }
        }
    }
}
