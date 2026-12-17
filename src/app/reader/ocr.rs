//! Local OCR creates an independent file. Its picker, worker and report stay
//! with the source tab; a report never selects the finished copy for the user.
use super::{
    new_pdf::{NewPdfChoice, pick_new_pdf},
    *,
};
use crate::{
    editing::parse_pages,
    pdf::ocr::{OcrEvent, OcrHandle, OcrLanguage, OcrSummary},
};
use std::sync::mpsc::TryRecvError;
#[cfg(test)]
mod tests;

#[derive(Default, PartialEq)]
enum Scope {
    Current,
    #[default]
    All,
    Custom,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Form(Option<String>),
    Picking {
        pages: Vec<usize>,
        reply: NewPdfChoice,
    },
    Running {
        handle: OcrHandle,
        done: usize,
        total: usize,
        page: Option<usize>,
        cancelling: bool,
    },
    Done(OcrSummary),
    Stopped(String),
}
pub(super) struct OcrUi {
    phase: Phase,
    scope: Scope,
    range: String,
    current: usize,
    language: OcrLanguage,
    open_copy: Option<PathBuf>,
}
impl Default for OcrUi {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            scope: Scope::All,
            range: String::new(),
            current: 0,
            language: OcrLanguage::Chinese,
            open_copy: None,
        }
    }
}
impl OcrUi {
    pub(super) fn form_open(&self) -> bool {
        matches!(self.phase, Phase::Form(_))
    }
    pub(super) fn busy(&self) -> bool {
        matches!(self.phase, Phase::Picking { .. } | Phase::Running { .. })
    }
    fn pages(&self, count: usize) -> Result<Vec<usize>, String> {
        match self.scope {
            Scope::All => Ok((0..count).collect()),
            Scope::Current => Ok(vec![self.current]),
            Scope::Custom => parse_pages(&self.range, count),
        }
    }
}
impl ReaderTab {
    pub(in crate::app) fn ocr_busy(&self) -> bool {
        self.ocr.busy()
    }
    pub(in crate::app) fn ocr_form_open(&self) -> bool {
        self.ocr.form_open()
    }
    pub(in crate::app) fn has_ocr_feedback(&self) -> bool {
        !matches!(self.ocr.phase, Phase::Idle | Phase::Form(_))
    }
    pub(in crate::app) fn take_ocr_copy(&mut self) -> Option<PathBuf> {
        self.ocr.open_copy.take()
    }
    fn ocr_block(&self) -> Option<&str> {
        self.applied_job_block()
            .or_else(|| (!self.copy_allowed).then_some("此 PDF 的权限不允许提取内容。"))
            .or_else(|| self.known_document_restriction())
    }
    pub(in crate::app) fn ocr_menu(&mut self, ui: &mut egui::Ui) {
        if self.ocr_entry(ui, "识别扫描文字（OCR）…") {
            ui.close();
        }
    }
    pub(super) fn ocr_entry(&mut self, ui: &mut egui::Ui, label: &str) -> bool {
        let blocked = self.ocr_block();
        if ui
            .add_enabled(blocked.is_none(), egui::Button::new(label))
            .on_disabled_hover_text(blocked.unwrap_or_default())
            .clicked()
        {
            self.ocr.current = self.current_page;
            self.ocr.phase = Phase::Form(None);
            return true;
        }
        false
    }
    pub(in crate::app) fn ocr_dialog(&mut self, ctx: &egui::Context) {
        let Phase::Form(notice) = &self.ocr.phase else {
            return;
        };
        let notice = notice.clone();
        let mut close = false;
        let mut pick = None;
        let modal = egui::Modal::new(egui::Id::unique(("local-ocr", self.id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 56.).clamp(240., 460.));
            ui.heading("识别扫描文字");
            ui.add(egui::Label::new(self.label()).truncate())
                .on_hover_text(self.path.display().to_string());
            ui.add_space(12.);
            ui.strong("文件页范围");
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(
                    &mut self.ocr.scope,
                    Scope::All,
                    format!("全部 {} 页", self.pages.len()),
                );
                ui.radio_value(
                    &mut self.ocr.scope,
                    Scope::Current,
                    format!("当前页（{}）", self.ocr.current + 1),
                );
                ui.radio_value(&mut self.ocr.scope, Scope::Custom, "指定页");
            });
            if self.ocr.scope == Scope::Custom {
                ui.add(
                    egui::TextEdit::singleline(&mut self.ocr.range)
                        .desired_width(f32::INFINITY)
                        .hint_text("例如 1–3, 5"),
                )
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "文件页范围")
                });
            }
            let pages = self.ocr.pages(self.pages.len());
            if let Err(e) = &pages
                && !self.ocr.range.trim().is_empty()
            {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.add_space(8.);
            ui.strong("识别语言");
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(
                    &mut self.ocr.language,
                    OcrLanguage::Chinese,
                    "简体中文（含英文）",
                );
                ui.radio_value(&mut self.ocr.language, OcrLanguage::English, "英文");
            });
            ui.add_space(8.);
            ui.label("在本机识别；已有文字的页会跳过。");
            if self.dirty() {
                ui.label("副本包含已应用的修改，原标签仍保留未保存状态。");
            }
            if let Some(text) = &notice {
                ui.label(text);
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(pages.is_ok(), egui::Button::new("另存可搜索 PDF…"))
                    .clicked()
                {
                    pick = pages.ok();
                }
                close = ui.button("取消").clicked();
            });
        });
        close |= modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if close {
            self.ocr.phase = Phase::Idle;
        } else if let Some(pages) = pick {
            self.ocr.phase = match pick_new_pdf(ctx, &self.path, "保存新的可搜索 PDF", "可搜索")
            {
                Ok(reply) => Phase::Picking { pages, reply },
                Err(e) => Phase::Form(Some(format!("无法选择保存位置：{e}"))),
            };
        }
    }
    pub(in crate::app) fn poll_ocr(&mut self) {
        if !self.ocr.busy() {
            return;
        }
        self.ocr.phase = match std::mem::take(&mut self.ocr.phase) {
            Phase::Picking { pages, reply } => match reply.try_recv() {
                Err(TryRecvError::Empty) => Phase::Picking { pages, reply },
                Ok(Ok(Some(path))) => {
                    if let Some(blocked) = self.ocr_block() {
                        Phase::Stopped(blocked.into())
                    } else {
                        let total = pages.len();
                        let handle = self.worker.ocr(self.id, pages, self.ocr.language, path);
                        Phase::Running {
                            handle,
                            done: 0,
                            total,
                            page: None,
                            cancelling: false,
                        }
                    }
                }
                Ok(Ok(None)) => Phase::Form(Some("未选择保存位置，尚未开始识别。".into())),
                Ok(Err(e)) => Phase::Form(Some(e)),
                Err(TryRecvError::Disconnected) => {
                    Phase::Form(Some("文件窗口已关闭，请重新选择。".into()))
                }
            },
            Phase::Running {
                handle,
                mut done,
                mut total,
                mut page,
                cancelling,
            } => loop {
                match handle.events.try_recv() {
                    Ok(OcrEvent::Progress {
                        done: n,
                        total: t,
                        page: p,
                    }) => {
                        done = n;
                        total = t;
                        page = Some(p);
                    }
                    Ok(OcrEvent::Finished(Ok(summary))) => break Phase::Done(summary),
                    Ok(OcrEvent::Finished(Err(e))) => break Phase::Stopped(e),
                    Err(TryRecvError::Empty) => {
                        break Phase::Running {
                            handle,
                            done,
                            total,
                            page,
                            cancelling,
                        };
                    }
                    Err(TryRecvError::Disconnected) => {
                        break Phase::Stopped("识别任务已中断。".into());
                    }
                }
            },
            phase => phase,
        }
    }
    pub(in crate::app) fn ocr_feedback(&mut self, ui: &mut egui::Ui) {
        let mut dismiss = false;
        let mut retry = false;
        let mut open = None;
        let blocked = if matches!(self.ocr.phase, Phase::Stopped(_)) {
            self.ocr_block().map(str::to_owned)
        } else {
            None
        };
        ui.horizontal_wrapped(|ui| match &mut self.ocr.phase {
            Phase::Idle | Phase::Form(_) => {}
            Phase::Picking { .. } => {
                ui.label("OCR：请在文件窗口选择新副本的位置或取消。");
            }
            Phase::Running {
                handle,
                done,
                total,
                page,
                cancelling,
            } => {
                ui.strong(if *cancelling {
                    "正在取消识别"
                } else {
                    "本地 OCR"
                });
                ui.add(
                    egui::ProgressBar::new(*done as f32 / (*total).max(1) as f32)
                        .desired_width(128.)
                        .text(format!("{done} / {total} 页")),
                );
                if let Some(p) = page {
                    ui.label(format!("文件页 {}", *p + 1));
                }
                if ui
                    .add_enabled(!*cancelling, egui::Button::new("取消识别"))
                    .clicked()
                {
                    *cancelling = true;
                    handle.cancel();
                }
            }
            Phase::Done(summary) => {
                if let Some(path) = &summary.path {
                    ui.strong("已生成可搜索 PDF")
                        .on_hover_text(path.display().to_string());
                } else {
                    ui.strong("未生成新副本");
                }
                ui.label(format!(
                    "已识别 {} 页 · 已有文字 {} 页 · 未识别出文字 {} 页",
                    summary.recognized, summary.skipped_text, summary.empty
                ));
                if let Some(path) = &summary.path
                    && ui
                        .button("打开可搜索副本")
                        .on_hover_text(path.display().to_string())
                        .clicked()
                {
                    open = Some(path.clone());
                    dismiss = true;
                }
                dismiss |= ui.button("完成").clicked();
            }
            Phase::Stopped(message) => {
                ui.strong("OCR 未完成");
                ui.label(&*message);
                retry = ui
                    .add_enabled(blocked.is_none(), egui::Button::new("重新识别…"))
                    .on_disabled_hover_text(blocked.as_deref().unwrap_or_default())
                    .clicked();
                dismiss = ui.button("关闭提示").clicked();
            }
        });
        if let Some(path) = open {
            self.ocr.open_copy = Some(path);
        }
        if dismiss {
            self.ocr.phase = Phase::Idle;
        } else if retry {
            self.ocr.phase = Phase::Form(None);
        }
    }
}
