//! One print/export workflow per document. Pickers and the Windows preview
//! run off the UI thread; the worker alone sees the live PDF.
use super::*;
#[cfg(test)]
mod tests;
use crate::{
    editing::parse_pages,
    pdf::output::{
        self as engine, ImageFormat, OutputEvent, OutputHandle, OutputKind, OutputRequest,
        OutputResult,
    },
    printing::{self, PrintOutcome, PrintScale},
};
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Format {
    #[default]
    Png,
    Jpeg,
    Text,
    Word,
}
impl Format {
    fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Text => "TXT",
            Self::Word => "Word（.docx）",
        }
    }
    fn file_type(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Text => Some(("UTF-8 文本", "txt")),
            Self::Word => Some(("Word 文档", "docx")),
            Self::Png | Self::Jpeg => None,
        }
    }
}
#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Scope {
    #[default]
    All,
    Current,
    Custom,
}

#[derive(Clone)]
struct Settings {
    print: bool,
    format: Format,
    scope: Scope,
    range: String,
    annotations: bool,
    dpi: u16,
    folder: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            print: false,
            format: Format::Png,
            scope: Scope::All,
            range: String::new(),
            annotations: true,
            dpi: 150,
            folder: String::new(),
        }
    }
}
impl Settings {
    fn preview_title(&self, name: String, actual_dpi: u16) -> String {
        if actual_dpi < self.dpi {
            format!("文档权限限制为 {actual_dpi} DPI · {name}")
        } else {
            name
        }
    }
    fn pages(&self, count: usize, current: usize) -> Result<Vec<usize>, String> {
        match self.scope {
            Scope::All => Ok((0..count).collect()),
            Scope::Current => Ok(vec![current]),
            Scope::Custom => parse_pages(&self.range, count),
        }
    }
    fn images(&self) -> bool {
        !self.print && self.format.file_type().is_none()
    }
    fn folder_name(&self) -> Result<&str, String> {
        let name = self.folder.trim();
        if name.is_empty()
            || Path::new(name).file_name() != Some(std::ffi::OsStr::new(name))
            || name.ends_with('.')
            || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
            || name.chars().any(char::is_control)
        {
            Err("请输入新文件夹名称，不要填写路径。".into())
        } else {
            Ok(name)
        }
    }
    fn export_to(&self, path: PathBuf) -> Result<OutputKind, String> {
        if let Some((_, extension)) = self.format.file_type() {
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
            {
                return Err(format!("请选择扩展名为 .{extension} 的新文件。"));
            }
            return Ok(if self.format == Format::Word {
                OutputKind::Word { path }
            } else {
                OutputKind::Text { path }
            });
        }
        Ok(OutputKind::Images {
            directory: path.join(self.folder_name()?),
            format: if self.format == Format::Png {
                ImageFormat::Png
            } else {
                ImageFormat::Jpeg
            },
            dpi: self.dpi,
            annotations: self.annotations,
        })
    }
}
enum Job {
    Picking {
        pages: Vec<usize>,
        reply: Receiver<Result<Option<OutputKind>, String>>,
    },
    Working {
        handle: OutputHandle,
        done: usize,
        total: usize,
        cancelling: bool,
    },
    Preview(Receiver<Result<PrintOutcome, String>>),
}
struct Notice {
    text: String,
    failed: bool,
    path: Option<PathBuf>,
}
#[derive(Default)]
pub(super) struct OutputUi {
    pub(super) form_open: bool,
    settings: Settings,
    job: Option<Job>,
    notice: Option<Notice>,
}
impl OutputUi {
    pub(super) fn locks_revision(&self) -> bool {
        matches!(self.job, Some(Job::Picking { .. } | Job::Working { .. }))
    }
    fn note(&mut self, text: impl Into<String>, failed: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            failed,
            path: None,
        });
    }
}
impl ReaderTab {
    pub(super) fn show_output(&mut self, print: bool) {
        if !self.can_start_document_job() {
            return;
        }
        self.flush_comment();
        self.output.settings.print = print;
        if self.output.settings.folder.is_empty() {
            self.output.settings.folder = self.default_output_folder();
        }
        self.output.form_open = true;
        self.output.notice = None;
    }
    fn default_output_folder(&self) -> String {
        format!(
            "{}-{}",
            self.path.file_stem().unwrap_or_default().to_string_lossy(),
            self.output.settings.format.label()
        )
    }
    pub(in crate::app) fn has_output_job(&self) -> bool {
        self.output.job.is_some()
    }
    pub(in crate::app) fn dismiss_output_form(&mut self) {
        self.output.form_open = false;
    }
    pub(in crate::app) fn has_output_form(&self) -> bool {
        self.output.form_open
    }
    pub(in crate::app) fn has_output_feedback(&self) -> bool {
        self.has_output_job() || self.output.notice.is_some()
    }

    pub(in crate::app) fn output_overlay(&mut self, ctx: &egui::Context) {
        if !self.output.form_open {
            return;
        }
        let mut accept = None;
        let mut close = false;
        let print = self.output.settings.print;
        let name = self.label();
        let current = self.reading_page_caption(self.current_page);
        let ready = !self.edit_busy() && !self.has_unapplied_comment();
        let unconfirmed = self.has_unconfirmed_input();
        egui::Modal::new(egui::Id::unique(("document-output", self.id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 52.0).clamp(200.0, 432.0));
            ui.heading(if print { "打印" } else { "导出" });
            ui.add(egui::Label::new(name).truncate())
                .on_hover_text(self.path.display().to_string());
            ui.add_space(12.0);
            let form = &mut self.output.settings;
            if !print {
                ui.horizontal_wrapped(|ui| {
                    ui.label("格式");
                    for format in [Format::Png, Format::Jpeg, Format::Text, Format::Word] {
                        if ui
                            .selectable_value(&mut form.format, format, format.label())
                            .changed()
                            && format.file_type().is_none()
                        {
                            form.folder = format!(
                                "{}-{}",
                                self.path.file_stem().unwrap_or_default().to_string_lossy(),
                                format.label()
                            );
                        }
                    }
                });
                ui.add_space(8.0);
            }
            ui.label(egui::RichText::new("文件页范围").strong());
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(
                    &mut form.scope,
                    Scope::All,
                    format!("全部 {} 页", self.pages.len()),
                );
                ui.radio_value(&mut form.scope, Scope::Current, "当前页")
                    .on_hover_text(&current);
                ui.radio_value(&mut form.scope, Scope::Custom, "指定页");
            });
            if form.scope == Scope::Custom {
                let entry = ui.add(
                    egui::TextEdit::singleline(&mut form.range)
                        .hint_text("例如 1–3, 5")
                        .desired_width(f32::INFINITY),
                );
                entry.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "文件页范围")
                });
            } else if form.scope == Scope::Current {
                ui.label(&current);
            }
            ui.add_space(8.0);
            if print || form.images() {
                ui.horizontal_wrapped(|ui| {
                    ui.label("分辨率");
                    for dpi in [150, 300] {
                        ui.selectable_value(&mut form.dpi, dpi, format!("{dpi} DPI"));
                    }
                });
                ui.checkbox(&mut form.annotations, "包含 PDF 批注");
            }
            if form.images() {
                ui.label("新文件夹名称");
                ui.add(egui::TextEdit::singleline(&mut form.folder).desired_width(f32::INFINITY));
            }
            let pages = form.pages(self.pages.len(), self.current_page);
            let ready = ready && (print || form.format != Format::Word || !unconfirmed);
            let error = if !print && !self.copy_allowed {
                Some("此 PDF 的权限不允许导出内容。".into())
            } else if form.images() {
                form.folder_name().err()
            } else {
                None
            };
            let error = error.or_else(|| {
                pages
                    .as_ref()
                    .err()
                    .filter(|_| !form.range.trim().is_empty())
                    .cloned()
            });
            if let Some(message) = &error {
                ui.colored_label(ui.visuals().error_fg_color, message);
            }
            if !ready {
                ui.label(if self.edit.pending > 0 {
                    "正在应用修改…"
                } else {
                    "请先返回文档处理未应用的修改。"
                });
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let label = if print {
                    "打开打印预览"
                } else if form.images() {
                    "选择上级文件夹…"
                } else if form.format == Format::Word {
                    "另存 Word 文档…"
                } else {
                    "另存 UTF-8 文本…"
                };
                if ui
                    .add_enabled(
                        ready && error.is_none() && pages.is_ok(),
                        egui::Button::new(label),
                    )
                    .clicked()
                {
                    accept = pages.ok();
                }
                if ui.button("取消").clicked() {
                    close = true;
                }
            });
        });
        if let Some(pages) = accept {
            self.output.form_open = false;
            self.prepare_output(pages, ctx);
        } else if close {
            self.output.form_open = false;
        }
    }
    fn prepare_output(&mut self, pages: Vec<usize>, ctx: &egui::Context) {
        let settings = self.output.settings.clone();
        if settings.print {
            self.run_output(
                pages,
                OutputKind::Print {
                    dpi: settings.dpi,
                    annotations: settings.annotations,
                },
            );
            return;
        }
        let path = self.path.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let launch = thread::Builder::new()
            .name("export-picker".into())
            .spawn(move || {
                let picker =
                    rfd::FileDialog::new().set_directory(path.parent().unwrap_or(Path::new(".")));
                let target = if let Some((file_type, ext)) = settings.format.file_type() {
                    picker
                        .set_title(if settings.format == Format::Word {
                            "导出到新 Word 文档"
                        } else {
                            "导出到新 TXT 文件"
                        })
                        .add_filter(file_type, &[ext])
                        .set_file_name(format!(
                            "{}.{ext}",
                            path.file_stem().unwrap_or_default().to_string_lossy()
                        ))
                        .save_file()
                } else {
                    picker
                        .set_title("选择上级文件夹，新建图像文件夹")
                        .pick_folder()
                };
                let result = target.map(|target| settings.export_to(target)).transpose();
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        match launch {
            Ok(_) => self.output.job = Some(Job::Picking { pages, reply: rx }),
            Err(e) => self
                .output
                .note(format!("无法打开目标位置选择窗口：{e}"), true),
        }
    }
    fn run_output(&mut self, pages: Vec<usize>, kind: OutputKind) {
        let total = pages.len();
        let handle = self.worker.output(self.id, OutputRequest { pages, kind });
        self.output.job = Some(Job::Working {
            handle,
            done: 0,
            total,
            cancelling: false,
        });
    }
    pub(in crate::app) fn poll_output(&mut self, ctx: &egui::Context) {
        let Some(job) = self.output.job.take() else {
            return;
        };
        match job {
            Job::Picking { pages, reply } => match reply.try_recv() {
                Ok(Ok(Some(OutputKind::Word { .. }))) if self.has_unapplied_input() => {
                    self.output
                        .note("请先应用或放弃当前输入，再导出 Word 文档。", true);
                }
                Ok(Ok(Some(kind))) => self.run_output(pages, kind),
                Ok(Ok(None)) => self.output.note("已取消导出。", false),
                Ok(Err(e)) => self.output.note(e, true),
                Err(TryRecvError::Disconnected) => self
                    .output
                    .note("目标位置选择窗口已中断，请重新选择。", true),
                Err(TryRecvError::Empty) => self.output.job = Some(Job::Picking { pages, reply }),
            },
            Job::Working {
                handle,
                mut done,
                mut total,
                cancelling,
            } => loop {
                match handle.events.try_recv() {
                    Ok(OutputEvent::Progress { done: n, total: t }) => {
                        done = n;
                        total = t;
                    }
                    Ok(OutputEvent::Finished(result)) => {
                        match result {
                            // Prepared pages are private temporary assets, not a printed job.
                            // A late cancellation must still prevent the native window opening.
                            Ok(OutputResult::Print(_)) if cancelling => {
                                self.output.note("已取消打印。", false);
                            }
                            Ok(OutputResult::Print(prepared)) => {
                                let title = self
                                    .output
                                    .settings
                                    .preview_title(self.label(), prepared.dpi);
                                let (tx, rx) = mpsc::channel();
                                let ctx = ctx.clone();
                                match thread::Builder::new()
                                    .name("windows-print-preview".into())
                                    .spawn(move || {
                                        let result = printing::preview_and_print(
                                            &title,
                                            &prepared.pages,
                                            PrintScale::Fit,
                                        );
                                        // Capture the entire snapshot, not just its pages:
                                        // its TempDir owns the rasters used by the helper.
                                        drop(prepared);
                                        let _ = tx.send(result);
                                        ctx.request_repaint();
                                    }) {
                                    Ok(_) => self.output.job = Some(Job::Preview(rx)),
                                    Err(e) => {
                                        self.output.note(format!("无法打开打印预览：{e}"), true)
                                    }
                                }
                            }
                            Ok(OutputResult::Files {
                                path,
                                pages,
                                without_text,
                            }) => {
                                let word = self.output.settings.format == Format::Word;
                                let detail = if word && without_text > 0 {
                                    format!("（保留 {without_text} 张空白页）")
                                } else if without_text > 0 {
                                    format!("（其中 {without_text} 页无文字层）")
                                } else {
                                    String::new()
                                };
                                self.output.notice = Some(Notice {
                                    text: if word {
                                        format!("已导出 Word 文档，共 {pages} 页{detail}")
                                    } else {
                                        format!("已导出 {pages} 页{detail}")
                                    },
                                    failed: false,
                                    path: Some(path),
                                });
                            }
                            Err(e) if e == engine::CANCELLED => {
                                self.output.note("已取消输出。", false)
                            }
                            Err(e) => self.output.note(e, true),
                        }
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.output.note("输出任务已中断，请重新设置。", true);
                        break;
                    }
                    Err(TryRecvError::Empty) => {
                        self.output.job = Some(Job::Working {
                            handle,
                            done,
                            total,
                            cancelling,
                        });
                        break;
                    }
                }
            },
            Job::Preview(rx) => match rx.try_recv() {
                Ok(Ok(PrintOutcome::Submitted)) => {
                    self.output.note("已提交到 Windows 打印队列。", false)
                }
                Ok(Ok(PrintOutcome::Cancelled)) => self.output.note("已取消打印。", false),
                Ok(Err(e)) => self.output.note(e, true),
                Err(TryRecvError::Disconnected) => {
                    self.output.note("打印预览已中断，请重试。", true)
                }
                Err(TryRecvError::Empty) => self.output.job = Some(Job::Preview(rx)),
            },
        }
    }
    pub(in crate::app) fn output_job_status(&mut self, ui: &mut egui::Ui) {
        match &mut self.output.job {
            Some(Job::Picking { .. }) => {
                ui.label("请在文件窗口选择目标位置或取消。");
            }
            Some(Job::Preview(_)) => {
                ui.label("请在 Windows 打印预览中打印或取消。");
            }
            Some(Job::Working {
                handle,
                done,
                total,
                cancelling,
            }) => {
                ui.label(if *cancelling {
                    "正在取消输出…".into()
                } else {
                    format!(
                        "{}　{done}/{total} 页",
                        if self.output.settings.print {
                            "正在准备打印预览"
                        } else {
                            "正在导出"
                        }
                    )
                });
                if ui
                    .add_enabled(!*cancelling, egui::Button::new("取消输出"))
                    .clicked()
                {
                    handle.cancel();
                    *cancelling = true;
                }
            }
            None => {}
        }
    }
    pub(in crate::app) fn output_feedback(&mut self, ui: &mut egui::Ui) {
        if self.has_output_job() {
            ui.horizontal_wrapped(|ui| self.output_job_status(ui));
            return;
        }
        if self.output.notice.is_none() {
            return;
        }
        let mut retry = false;
        let mut dismiss = false;
        ui.horizontal_wrapped(|ui| {
            let Some(n) = self.output.notice.as_ref() else {
                return;
            };
            let offer_ocr = n.failed && n.text.ends_with(engine::NO_WORD_TEXT);
            let failed = n.failed;
            if n.failed {
                ui.colored_label(ui.visuals().error_fg_color, &n.text);
            } else {
                ui.label(&n.text);
            }
            if let Some(path) = &n.path {
                let path = path.to_string_lossy();
                ui.add(egui::Label::new(path.as_ref()).truncate())
                    .on_hover_text(path.as_ref());
                if ui.button("复制路径").clicked() {
                    ui.ctx().copy_text(path.into_owned());
                }
            }
            if offer_ocr && self.ocr_entry(ui, "识别扫描文字…") {
                dismiss = true;
            }
            if failed && ui.button("重新设置…").clicked() {
                retry = true;
            }
            if ui.button("关闭提示").clicked() {
                dismiss = true;
            }
        });
        if dismiss {
            self.output.notice = None;
        }
        if retry {
            self.show_output(self.output.settings.print);
        }
    }
}
