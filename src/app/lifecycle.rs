use super::*;
use std::path::Path;

#[derive(Default)]
pub(super) struct TabSession {
    // Only paths, never document bytes, unsaved revisions, credentials or drafts.
    closed: Vec<PathBuf>,
    batch: Option<CloseBatch>,
    pub(super) file_error: Option<String>,
}

struct CloseBatch {
    survivor: u64,
    remaining: std::collections::VecDeque<u64>,
}

impl TabSession {
    pub(super) fn reveal_path(&mut self, path: &std::path::Path) {
        self.file_error = std::path::absolute(path)
            .and_then(|path| {
                let windows = std::env::var_os("SystemRoot")
                    .ok_or_else(|| std::io::Error::other("未找到 Windows 目录"))?;
                std::process::Command::new(PathBuf::from(windows).join("explorer.exe"))
                    .arg("/select,")
                    .arg(path)
                    .spawn()
                    .map(|_| ())
            })
            .err()
            .map(|e| format!("无法在文件夹中显示：{e}"));
    }

    pub(super) fn copy_path(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        match std::path::absolute(path) {
            Ok(path) => ctx.copy_text(path.display().to_string()),
            Err(e) => self.file_error = Some(format!("无法复制路径：{e}")),
        }
    }

    pub(super) fn opened(&mut self, path: &Path) {
        self.closed.retain(|p| p != path);
    }
    pub(super) fn closed(&mut self, path: &Path) {
        self.opened(path);
        self.closed.push(path.to_owned());
    }
    pub(super) fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }
    pub(super) fn survivor(&self, tabs: &[Tab]) -> Option<usize> {
        let id = self.batch.as_ref()?.survivor;
        tabs.iter().position(|t| t.id() == id)
    }
}

impl RustReaderApp {
    pub(super) fn move_tab(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        // Independent of activate(): reordering is not a new visit.
        let selected = self.active.map(|i| self.tabs[i].id());
        let moved = self.tabs.remove(from);
        self.tabs.insert(to, moved);
        self.active = selected.and_then(|id| self.tabs.iter().position(|t| t.id() == id));
        self.reveal_tab = true;
    }
    pub(super) fn reopen_tab(&mut self) {
        if let Some(path) = self.tab_session.closed.pop() {
            self.open(path);
        }
    }
    pub(super) fn close_group(&mut self, keep: usize, right_only: bool) {
        if self.pending_close.is_some() || self.exit_requested {
            return;
        }
        let targets = |i| if right_only { i > keep } else { i != keep };
        let survivor = self.active.filter(|&i| !targets(i)).unwrap_or(keep);
        self.tab_session.batch = Some(CloseBatch {
            survivor: self.tabs[survivor].id(),
            remaining: self
                .tabs
                .iter()
                .enumerate()
                .filter(|(i, _)| targets(*i))
                .map(|(_, t)| t.id())
                .collect(),
        });
        self.advance_batch();
    }
    fn advance_batch(&mut self) {
        // IDs target only the original documents. An async export or recovery
        // may add a new tab while a save or draft discard is pending.
        while self.pending_close.is_none() {
            let Some(batch) = self.tab_session.batch.as_mut() else {
                break;
            };
            let Some(id) = batch.remaining.pop_front() else {
                self.tab_session.batch = None;
                break;
            };
            if let Some(i) = self.tabs.iter().position(|t| t.id() == id) {
                self.close(i);
            }
        }
    }
    fn pause_for_fill(&mut self, index: usize) {
        self.tab_session.batch = None;
        self.exit_requested = false;
        self.allow_exit = false;
        self.pending_close = None;
        self.close_after_save = false;
        self.recovery.fill_close_notice = Some(self.tabs[index].id());
        self.activate(index);
        if let Some(pdf) = self.tabs[index].pdf_mut() {
            pdf.reveal_unplaced_overlay();
        }
    }
    pub(super) fn close(&mut self, index: usize) {
        if self.pending_close.is_some() {
            return;
        }
        let Some(tab) = self.tabs[index].pdf_mut() else {
            self.close_immediately(index);
            return;
        };
        if tab.has_unconfirmed_input() {
            self.pause_for_fill(index);
            return;
        }
        tab.dismiss_output_form();
        tab.flush_comment();
        if tab.needs_close_confirmation() {
            // Only outcomes delivered during the confirmation belong to it.
            tab.edit.save_outcome = None;
            self.pending_close = Some(tab.id);
            // The confirmation names its document; a background tab closed
            // from Home does not have to take over the workspace.
            if self.active.is_some() {
                self.activate(index);
            }
        } else {
            self.close_immediately(index);
        }
    }
    pub(super) fn lifecycle(&mut self, context: &egui::Context) {
        if context.input(|i| i.viewport().close_requested()) {
            self.tab_session.batch = None;
        } else {
            self.advance_batch();
        }
        let mut paused = false;
        if context.input(|i| i.viewport().close_requested())
            && let Some(i) = self
                .tabs
                .iter()
                .position(|t| t.pdf().is_some_and(ReaderTab::has_unconfirmed_input))
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pause_for_fill(i);
            paused = true;
        }
        if let Some(id) = self.recovery.fill_close_notice {
            if self.active.is_some_and(|i| {
                self.tabs[i]
                    .pdf()
                    .is_some_and(|t| t.id == id && t.has_unconfirmed_input())
            }) {
                // A second modal would cover the field editor and prevent
                // applying or cancelling it. Keep that original editor usable.
                egui::Area::new(egui::Id::unique("close-unapplied-field"))
                    .order(egui::Order::Tooltip)
                    .interactable(false)
                    .anchor(egui::Align2::CENTER_BOTTOM, [0., -36.])
                    .show(context, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.label("先应用或放弃当前输入，再关闭文档。");
                        });
                    });
            } else {
                self.recovery.fill_close_notice = None;
            }
        }
        if paused {
            return;
        }
        if context.input(|i| i.viewport().close_requested()) && self.recovery.busy() {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            return;
        }
        if context.input(|i| i.viewport().close_requested())
            && self.creation.has_draft()
            && !self.allow_exit
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.creation.exit_prompt = true;
        }
        if self.creation.exit_prompt {
            egui::Modal::new(egui::Id::unique("exit-creation")).show(context, |ui| {
                if self.creation.active_work() {
                    ui.heading("创建操作尚未结束");
                    if ui.button("返回创建").clicked() {
                        self.creation.exit_prompt = false;
                    }
                } else {
                    ui.heading("放弃这次组装并退出？");
                    ui.horizontal(|ui| {
                        if ui.button("继续制作").clicked() {
                            self.creation.exit_prompt = false;
                        }
                        if ui.button("放弃组装并退出").clicked() {
                            self.creation = Default::default();
                            self.exit_requested = true;
                        }
                    });
                }
            });
            return;
        }
        if context.input(|i| i.viewport().close_requested()) && !self.allow_exit {
            if self.tabs.iter().any(Tab::needs_close_confirmation) {
                context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.exit_requested = true;
            } else {
                self.allow_exit = true;
            }
        }
        if self.exit_requested && self.pending_close.is_none() {
            if let Some(i) = self.tabs.iter().position(Tab::needs_close_confirmation) {
                self.close(i);
            } else {
                self.allow_exit = true;
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        let Some(id) = self.pending_close else { return };
        let Some(i) = self.tabs.iter().position(|t| t.id() == id) else {
            self.pending_close = None;
            self.tab_session.batch = None;
            self.close_after_save = false;
            return;
        };
        let duplicate = self.tabs.iter().any(|other| {
            other.id() != id && other.path().file_name() == self.tabs[i].path().file_name()
        });
        let Some(tab) = self.tabs[i].pdf_mut() else {
            return;
        };
        // An asset picker can finish while the busy document is waiting.
        if tab.has_unconfirmed_input() {
            self.pause_for_fill(i);
            context.request_repaint();
            return;
        }
        if let Some(ok) = tab.edit.save_outcome.take() {
            let requested = std::mem::take(&mut self.close_after_save);
            if requested && ok && !tab.dirty() {
                self.pending_close = None;
                self.close_immediately(i);
                self.advance_batch();
                context.request_repaint();
                return;
            }
            // A failed or cancelled save never means "continue closing".
            if !ok || tab.dirty() {
                self.tab_session.batch = None;
            }
        }
        let mut discard = false;
        let mut close = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("unsaved-close")).show(context, |ui| {
            ui.set_width(360.0);
            ui.heading("关闭文档？");
            if duplicate {
                ui.label(tab.path.display().to_string());
            } else {
                ui.label(tab.label())
                    .on_hover_text(tab.path.display().to_string());
            }
            if self.recovery.discarding(id) {
                ui.label("正在清除本地草稿…");
                return;
            } else if tab.has_output_job() {
                ui.horizontal_wrapped(|ui| tab.output_job_status(ui));
            } else if tab.ocr_busy() {
                tab.ocr_feedback(ui);
            } else if tab.edit_busy() {
                ui.spinner();
                ui.label("正在处理文档，请稍候。取消可继续阅读。");
            } else if tab.dirty() {
                if let Some(error) = &tab.edit.failure {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                if let Some(reason) = self.recovery.discard_error(id) {
                    ui.label(format!("草稿未能清除：{reason}"));
                    if ui.button("保留草稿并关闭").clicked() {
                        close = true;
                    }
                }
                ui.label("未保存的修改需要保存吗？");
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(tab.can_request_save(), egui::Button::new("保存并关闭"))
                        .clicked()
                    {
                        self.close_after_save = true;
                        tab.request_save(false);
                    }
                    if ui.button("不保存").clicked() {
                        discard = true;
                    }
                });
            } else if ui.button("关闭").clicked() {
                close = true;
            }
            if ui.button("取消").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
        });
        if cancel {
            self.tab_session.batch = None;
            self.pending_close = None;
            self.close_after_save = false;
            self.exit_requested = false;
        } else if discard {
            self.discard_for_close(id);
        } else if close {
            self.pending_close = None;
            self.close_after_save = false;
            self.close_immediately(i);
            self.advance_batch();
            context.request_repaint();
        }
    }
}
