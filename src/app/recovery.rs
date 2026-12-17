use super::*;
use crate::pdf::recovery::{Draft, Notice};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(super) struct RecoveryUi {
    pub(super) fill_close_notice: Option<u64>,
    started: bool,
    inbox: Option<mpsc::Receiver<Notice>>,
    initial: bool,
    visible: bool,
    list: Vec<Draft>,
    selected: Option<String>,
    status: Option<String>,
    confirm: bool,
    running: bool,
    picker: Option<(String, mpsc::Receiver<Option<PathBuf>>)>,
    discard: Option<(u64, mpsc::Receiver<Result<(), String>>)>,
    discard_error: Option<(u64, String)>,
}
impl RecoveryUi {
    pub(super) fn open(&self) -> bool {
        self.visible
    }
    pub(super) fn busy(&self) -> bool {
        self.running || self.picker.is_some()
    }
    pub(super) fn discarding(&self, id: u64) -> bool {
        self.discard.as_ref().is_some_and(|(i, _)| *i == id)
    }
    pub(super) fn discard_error(&self, id: u64) -> Option<&str> {
        self.discard_error
            .as_ref()
            .and_then(|(i, e)| (*i == id).then_some(e.as_str()))
    }
}
impl RustReaderApp {
    pub(super) fn show_recovery(&mut self) {
        self.recovery.visible = true;
        self.recovery.confirm = false;
        self.worker.requests().scan_drafts();
    }
    pub(super) fn discard_for_close(&mut self, id: u64) {
        self.recovery.discard_error = None;
        self.recovery.discard = Some((id, self.worker.requests().discard_draft(id)));
    }
    pub(super) fn poll_recovery(&mut self, ctx: &egui::Context) {
        if !self.recovery.started {
            self.recovery.started = true;
            match crate::storage::state_path() {
                Ok(p) => {
                    self.recovery.initial = true;
                    self.recovery.inbox = Some(
                        self.worker
                            .requests()
                            .enable_drafts(p.with_file_name("drafts-v1")),
                    );
                }
                Err(e) => {
                    self.recovery.status = Some(format!("本地草稿未启用：{e}"));
                    self.recovery.visible = true;
                }
            }
        }
        while let Some(n) = self.recovery.inbox.as_ref().and_then(|r| r.try_recv().ok()) {
            match n {
                Notice::List(Ok(list)) => {
                    if self.recovery.initial && !list.is_empty() {
                        self.recovery.visible = true;
                    }
                    self.recovery.initial = false;
                    if !list
                        .iter()
                        .any(|d| Some(&d.key) == self.recovery.selected.as_ref())
                    {
                        self.recovery.selected = list.first().map(|d| d.key.clone());
                    }
                    self.recovery.list = list;
                }
                Notice::List(Err(e)) | Notice::Warning(e) => {
                    self.recovery.status = Some(e);
                    self.recovery.visible = true;
                }
                Notice::Deleted(r) => {
                    self.recovery.running = false;
                    self.recovery.confirm = false;
                    self.recovery.status = Some(match r {
                        Ok(()) => "已删除所选草稿。".into(),
                        Err(e) => format!("未删除：{e}"),
                    });
                    self.worker.requests().scan_drafts();
                }
                Notice::Restored(r) => {
                    self.recovery.running = false;
                    match r {
                        Ok((path, warning)) => {
                            self.recovery.status = warning;
                            self.recovery.visible = self.recovery.status.is_some();
                            self.worker.requests().scan_drafts();
                            self.open(path);
                        }
                        Err(e) => {
                            self.recovery.status = Some(format!("未恢复，草稿已保留：{e}"));
                            self.recovery.visible = true;
                        }
                    }
                }
            }
        }
        if let Some(reply) = self.recovery.picker.as_ref().map(|(_, r)| r.try_recv())
            && !matches!(reply, Err(mpsc::TryRecvError::Empty))
        {
            let (key, _) = self.recovery.picker.take().unwrap();
            match reply {
                Ok(Some(path)) => {
                    self.recovery.running = true;
                    self.worker.requests().recover_draft(key, path);
                }
                Ok(None) => {}
                Err(_) => self.recovery.status = Some("文件选择器已退出，草稿仍保留。".into()),
            }
        }
        if let Some((id, rx)) = &self.recovery.discard {
            let id = *id;
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("草稿服务已退出。".into())),
            };
            if let Some(r) = result {
                self.recovery.discard = None;
                match r {
                    Ok(()) => {
                        self.pending_close = None;
                        self.close_after_save = false;
                        if let Some(i) = self.tabs.iter().position(|t| t.id() == id) {
                            self.close_immediately(i);
                        }
                    }
                    Err(e) => self.recovery.discard_error = Some((id, e)),
                }
            }
        }
        if self.unavailable && self.recovery.visible {
            self.recovery.status =
                Some("PDF 运行库不可用，草稿仍留在本机。请修复运行库后重新打开。".into());
        }
        let _ = ctx;
    }
    pub(super) fn recovery_overlay(&mut self, ctx: &egui::Context) {
        if !self.recovery.visible {
            return;
        }
        let mut save = None;
        let mut delete = None;
        let state = &mut self.recovery;
        let busy = state.busy();
        let draw = |ui: &mut egui::Ui| {
            ui.set_width(440.);
            ui.heading("本地未保存草稿");
            if let Some(e) = &state.status {
                ui.label(e);
            }
            if !state.list.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(180.)
                    .show(ui, |ui| {
                        for d in &state.list {
                            let label = d
                                .source
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| "无法读取的草稿".into());
                            let caption = if d.problem.is_none() {
                                format!("{label}    {} 页 · {}", d.pages, age(d.modified))
                            } else {
                                label
                            };
                            if ui
                                .add_enabled(
                                    !busy,
                                    egui::Button::selectable(
                                        state.selected.as_ref() == Some(&d.key),
                                        caption,
                                    ),
                                )
                                .clicked()
                            {
                                state.selected = Some(d.key.clone());
                                state.confirm = false;
                                state.status = None;
                            }
                        }
                    });
                ui.separator();
                if let Some(d) = state
                    .list
                    .iter()
                    .find(|d| Some(&d.key) == state.selected.as_ref())
                {
                    if let Some(path) = &d.source {
                        ui.label(path.display().to_string());
                    }
                    if let Some(e) = &d.problem {
                        ui.colored_label(ui.visuals().error_fg_color, format!("草稿损坏：{e}"));
                    }
                    if state.confirm {
                        ui.label("永久删除这份未保存草稿？");
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!busy, egui::Button::new("确认删除"))
                                .clicked()
                            {
                                delete = Some(d.key.clone());
                            }
                            if ui.add_enabled(!busy, egui::Button::new("返回")).clicked() {
                                state.confirm = false;
                            }
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(
                                    !busy && d.problem.is_none(),
                                    egui::Button::new("恢复为新 PDF…"),
                                )
                                .clicked()
                            {
                                save = Some(d.clone());
                            }
                            if ui
                                .add_enabled(!busy, egui::Button::new("删除草稿…"))
                                .clicked()
                            {
                                state.confirm = true;
                            }
                            if ui
                                .add_enabled(!busy, egui::Button::new("稍后处理"))
                                .clicked()
                            {
                                state.visible = false;
                            }
                        });
                    }
                }
            } else {
                if !state.initial {
                    ui.label("没有待恢复的草稿。");
                }
                if ui.button("关闭").clicked() {
                    state.visible = false;
                }
            }
            if busy {
                ui.spinner();
            }
        };
        egui::Modal::new(egui::Id::unique("draft-recovery")).show(ctx, draw);
        if let Some(key) = delete {
            self.recovery.running = true;
            self.worker.requests().delete_draft(key);
        }
        if let Some(draft) = save {
            self.recovery.status = None;
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            let source = draft.source.unwrap_or_default();
            match thread::Builder::new()
                .name("recovery-picker".into())
                .spawn(move || {
                    let mut picker = rfd::FileDialog::new()
                        .add_filter("PDF 文档", &["pdf"])
                        .set_title("保存独立的恢复副本")
                        .set_file_name(format!(
                            "{}-恢复.pdf",
                            source.file_stem().unwrap_or_default().to_string_lossy()
                        ));
                    if let Some(p) = source.parent().filter(|p| p.is_dir()) {
                        picker = picker.set_directory(p);
                    }
                    let _ = tx.send(picker.save_file());
                    ctx.request_repaint();
                }) {
                Ok(_) => self.recovery.picker = Some((draft.key, rx)),
                Err(e) => self.recovery.status = Some(e.to_string()),
            }
        }
    }
}
fn age(t: u64) -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(t);
    match seconds {
        0..60 => "刚刚".into(),
        60..3600 => format!("{} 分钟前", seconds / 60),
        3600..86400 => format!("{} 小时前", seconds / 3600),
        _ => format!("{} 天前", seconds / 86400),
    }
}
