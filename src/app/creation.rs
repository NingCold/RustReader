//! A local source list becomes an immutable PDF proof before any file is saved.
use super::{Tab, appearance};
use crate::pdf::{
    creation::{CreationPreview, CreationSource as Source},
    worker::PdfRequests,
};
use eframe::egui::{self, ColorImage, TextureHandle, Vec2};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
};

type Reply<T> = Receiver<Result<T, String>>;
enum Pick {
    Add(Vec<Source>),
    Save(Option<PathBuf>),
}
#[derive(Default)]
pub(super) struct CreationUi {
    pub visible: bool,
    sources: Vec<Source>,
    selected: usize,
    picker: Option<Reply<Pick>>,
    prepare: Option<Reply<CreationPreview>>,
    stop_prepare: Arc<AtomicBool>,
    publish: Option<Reply<PathBuf>>,
    proof: Option<CreationPreview>,
    page: usize,
    page_reply: Option<Reply<ColorImage>>,
    texture: Option<TextureHandle>,
    image_error: Option<String>,
    error: Option<String>,
    pub exit_prompt: bool,
}
fn label(source: &Source) -> String {
    match source {
        Source::Blank { .. } => "空白页".into(),
        Source::Clipboard { .. } => "剪贴板图片".into(),
        Source::Image { path } | Source::Pdf { path, .. } => path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
    }
}
fn source_file(path: PathBuf) -> Result<Source, String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Ok(Source::Pdf {
            path,
            range: String::new(),
        }),
        "png" | "jpg" | "jpeg" => Ok(Source::Image { path }),
        _ => Err(format!(
            "无法添加“{}”：请选择 PDF、PNG 或 JPEG。",
            path.file_name().unwrap_or_default().to_string_lossy()
        )),
    }
}
fn receive<T>(slot: &mut Option<Reply<T>>) -> Option<Result<T, String>> {
    let r = match slot.as_ref()?.try_recv() {
        Ok(r) => r,
        Err(mpsc::TryRecvError::Empty) => return None,
        Err(mpsc::TryRecvError::Disconnected) => Err("操作已中断，请重试。".into()),
    };
    *slot = None;
    Some(r)
}
impl CreationUi {
    pub fn open(&mut self) {
        self.visible = true;
    }
    pub fn active_work(&self) -> bool {
        self.picker.is_some() || self.prepare.is_some() || self.publish.is_some()
    }
    pub fn has_draft(&self) -> bool {
        !self.sources.is_empty() || self.active_work()
    }
    fn add(&mut self, items: Vec<Source>) {
        if items.is_empty() {
            return;
        }
        self.selected = self.sources.len();
        self.sources.extend(items);
        self.edit_sources();
    }
    fn edit_sources(&mut self) {
        self.proof = None;
        self.texture = None;
        self.page_reply = None;
        self.image_error = None;
        self.error = None;
        self.page = 0;
    }
    pub fn add_files(&mut self, paths: Vec<PathBuf>) {
        if self.active_work() || self.proof.is_some() {
            return;
        }
        match paths
            .into_iter()
            .map(source_file)
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(v) => self.add(v),
            Err(e) => self.error = Some(e),
        }
    }
    fn pick(
        &mut self,
        ctx: &egui::Context,
        f: impl FnOnce() -> Result<Pick, String> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("creation-input".into())
            .spawn(move || {
                let _ = tx.send(f());
                ctx.request_repaint();
            }) {
            Ok(_) => self.picker = Some(rx),
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    fn clipboard(&mut self, ctx: &egui::Context) {
        self.pick(ctx, || {
            let mut clip = arboard::Clipboard::new().map_err(|e| format!("无法访问剪贴板：{e}"))?;
            let image = clip.get_image().map_err(|e| match e {
                arboard::Error::ContentNotAvailable => {
                    "剪贴板中没有图片。请先复制图片，再重试。".to_owned()
                }
                _ => format!("无法读取剪贴板图片：{e}"),
            })?;
            Ok(Pick::Add(vec![Source::Clipboard {
                width: image.width.try_into().map_err(|_| "图片过宽")?,
                height: image.height.try_into().map_err(|_| "图片过高")?,
                rgba: image.bytes.into_owned().into(),
            }]))
        });
    }
    fn browse(&mut self, ctx: &egui::Context, pdf: bool) {
        self.pick(ctx, move || {
            let picker = rfd::FileDialog::new();
            let paths = if pdf {
                picker
                    .set_title("添加要组装的 PDF")
                    .add_filter("PDF", &["pdf"])
            } else {
                picker
                    .set_title("添加图片")
                    .add_filter("PNG / JPEG", &["png", "jpg", "jpeg"])
            }
            .pick_files()
            .unwrap_or_default();
            Ok(Pick::Add(
                paths
                    .into_iter()
                    .map(source_file)
                    .collect::<Result<_, _>>()?,
            ))
        });
    }
    fn choose_save(&mut self, ctx: &egui::Context) {
        self.pick(ctx, || {
            let path = rfd::FileDialog::new()
                .set_title("创建到新的 PDF 文件")
                .add_filter("PDF", &["pdf"])
                .set_file_name("新文档.pdf")
                .save_file();
            if path.as_ref().is_some_and(|p| {
                !p.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            }) {
                return Err("请使用 .pdf 扩展名。".into());
            }
            Ok(Pick::Save(path))
        });
    }
    fn preview_page(&mut self, worker: &PdfRequests, n: usize) {
        let Some(proof) = &self.proof else {
            return;
        };
        if n >= proof.pages.len() {
            return;
        }
        self.page = n;
        self.texture = None;
        self.image_error = None;
        self.page_reply = Some(worker.creation_thumbnail(proof, n));
    }
    pub fn poll(&mut self, ctx: &egui::Context, worker: &PdfRequests) -> Option<PathBuf> {
        if let Some(result) = receive(&mut self.picker) {
            match result {
                Ok(Pick::Add(v)) => self.add(v),
                Ok(Pick::Save(Some(p))) => {
                    if let Some(proof) = &self.proof {
                        self.error = None;
                        self.publish = Some(worker.publish_creation(proof, p))
                    }
                }
                Ok(Pick::Save(None)) => (),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(result) = receive(&mut self.prepare) {
            if self.stop_prepare.swap(false, Ordering::AcqRel) {
                self.edit_sources();
            } else {
                match result {
                    Ok(p) => {
                        self.proof = Some(p);
                        self.preview_page(worker, 0);
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
        if let Some(result) = receive(&mut self.page_reply) {
            match result {
                Ok(img) => {
                    self.texture =
                        Some(ctx.load_texture("creation-proof", img, egui::TextureOptions::LINEAR))
                }
                Err(e) => self.image_error = Some(e),
            }
        }
        if let Some(result) = receive(&mut self.publish) {
            match result {
                Ok(path) => {
                    *self = Self::default();
                    return Some(path);
                }
                Err(e) => self.error = Some(e),
            }
        }
        None
    }
    pub fn show(&mut self, ctx: &egui::Context, worker: &PdfRequests, tabs: &[Tab]) {
        if self.exit_prompt {
            return;
        }
        let proof = self.proof.is_some();
        let busy = self.active_work();
        let unsaved = (!busy && !proof)
            .then(|| unsaved_source(&self.sources, tabs))
            .flatten();
        egui::Modal::new(egui::Id::unique("creation-workbench")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 66.).clamp(270., 630.));
            ui.heading(if proof {
                "预览新 PDF"
            } else {
                "创建与合并 PDF"
            });
            ui.add_space(8.);
            ui.add_enabled_ui(!busy, |ui| {
                if proof {
                    self.proof_controls(ui, worker);
                } else {
                    self.source_controls(ui);
                }
            });
            if let Some(e) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            if let Some(name) = &unsaved {
                ui.label(format!(
                    "“{name}”有未保存的修改。预览将使用磁盘版本；要包含修改，请先返回文档保存。"
                ));
            }
            ui.separator();
            if busy {
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.label(if self.publish.is_some() {
                        "正在创建 PDF…"
                    } else if self.prepare.is_some() {
                        if self.stop_prepare.load(Ordering::Acquire) {
                            "正在取消预览…"
                        } else {
                            "正在组装并检查页面…"
                        }
                    } else {
                        "等待输入…"
                    });
                    if self.prepare.is_some()
                        && !self.stop_prepare.load(Ordering::Acquire)
                        && ui.button("取消预览").clicked()
                    {
                        self.stop_prepare.store(true, Ordering::Release);
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    if proof {
                        if ui.button("返回调整来源").clicked() {
                            self.edit_sources();
                        }
                        if ui
                            .add_enabled(
                                self.texture.is_some(),
                                egui::Button::new("创建 PDF…").fill(appearance::selected(ui)),
                            )
                            .clicked()
                        {
                            self.choose_save(ctx);
                        }
                    } else if ui
                        .add_enabled(
                            !self.sources.is_empty(),
                            egui::Button::new(if unsaved.is_some() {
                                "按磁盘版本预览"
                            } else {
                                "预览组合结果"
                            })
                            .fill(appearance::selected(ui)),
                        )
                        .clicked()
                    {
                        self.error = None;
                        self.stop_prepare = Arc::new(AtomicBool::new(false));
                        self.prepare = Some(worker.prepare_creation_cancellable(
                            self.sources.clone(),
                            self.stop_prepare.clone(),
                        ));
                    }
                    if unsaved.is_some() && ui.button("返回文档").clicked() {
                        self.visible = false;
                    }
                    if ui.button("取消").clicked()
                        || ctx.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        *self = Self::default();
                    }
                });
            }
        });
    }
    fn source_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("添加 PDF…").clicked() {
                self.browse(ui.ctx(), true);
            }
            if ui.button("添加图片…").clicked() {
                self.browse(ui.ctx(), false);
            }
            if ui.button("剪贴板图片").clicked() {
                self.clipboard(ui.ctx());
            }
            if ui.button("添加空白页").clicked() {
                self.add(vec![Source::Blank {
                    width_pt: 595.276,
                    height_pt: 841.89,
                }]);
            }
        });
        ui.add_space(6.);
        if self.sources.is_empty() {
            ui.add_space(12.);
            ui.label("选择来源，或将 PDF、PNG、JPEG 拖到这里。");
            ui.add_space(12.);
            return;
        }
        ui.label(egui::RichText::new(format!("来源顺序 · {} 项", self.sources.len())).strong());
        egui::ScrollArea::vertical()
            .id_salt("creation-list")
            .max_height((ui.ctx().content_rect().height() * 0.24).clamp(65., 205.))
            .show(ui, |ui| {
                for (i, s) in self.sources.iter().enumerate() {
                    let caption = format!("{}　{}", i + 1, label(s));
                    let span = match s {
                        Source::Pdf { range, .. } if range.trim().is_empty() => "全部页",
                        Source::Pdf { range, .. } => range.trim(),
                        _ => "1 页",
                    };
                    let response = ui.add_sized(
                        [ui.available_width(), 28.],
                        egui::Button::selectable(self.selected == i, caption)
                            .right_text(span)
                            .truncate(),
                    );
                    if response.clicked() {
                        self.selected = i;
                    }
                    if let Source::Pdf { path, .. } | Source::Image { path } = s {
                        response.on_hover_text(path.display().to_string());
                    }
                }
            });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.selected > 0, egui::Button::new("上移"))
                .clicked()
            {
                self.sources.swap(self.selected - 1, self.selected);
                self.selected -= 1;
                self.error = None;
            }
            if ui
                .add_enabled(
                    self.selected + 1 < self.sources.len(),
                    egui::Button::new("下移"),
                )
                .clicked()
            {
                self.sources.swap(self.selected + 1, self.selected);
                self.selected += 1;
                self.error = None;
            }
            if ui.button("移除").clicked() {
                self.sources.remove(self.selected);
                self.selected = self.selected.min(self.sources.len().saturating_sub(1));
                self.error = None;
            }
        });
        if let Some(s) = self.sources.get_mut(self.selected) {
            match s {
                Source::Blank {
                    width_pt,
                    height_pt,
                } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("纸张");
                        let horizontal = *width_pt > *height_pt;
                        let a4 = width_pt.min(*height_pt) < 600.;
                        for (v, title) in [(true, "A4"), (false, "Letter")] {
                            if ui.selectable_label(a4 == v, title).clicked() {
                                let (w, h) = if v { (595.276, 841.89) } else { (612., 792.) };
                                (*width_pt, *height_pt) = if horizontal { (h, w) } else { (w, h) };
                            }
                        }
                        let portrait = ui.selectable_label(!horizontal, "纵向").clicked();
                        let landscape = ui.selectable_label(horizontal, "横向").clicked();
                        if portrait && horizontal || landscape && !horizontal {
                            std::mem::swap(width_pt, height_pt);
                        }
                    })
                    .response
                }
                Source::Pdf { range, .. } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("文件页范围");
                        let r = ui.add(
                            egui::TextEdit::singleline(range).hint_text("全部页，或输入 1–3, 5"),
                        );
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "来源文件页范围")
                        });
                        if r.changed() {
                            self.error = None;
                        }
                    })
                    .response
                }
                Source::Clipboard { width, height, .. } => {
                    ui.label(format!("图片尺寸　{width} × {height} px"))
                }
                Source::Image { .. } => return,
            };
        }
    }
    fn proof_controls(&mut self, ui: &mut egui::Ui, worker: &PdfRequests) {
        let p = self.proof.as_ref().expect("proof view");
        let n = p.pages.len();
        let Some(pg) = p.pages.get(self.page) else {
            return;
        };
        let source = pg.source;
        let source_page = pg.source_page;
        let mut jump = None;
        ui.horizontal_wrapped(|ui| {
            if self.sources.len() > 1 {
                egui::ComboBox::from_id_salt("proof-source")
                    .selected_text(label(&self.sources[source]))
                    .width(ui.available_width().min(275.))
                    .show_ui(ui, |ui| {
                        for (i, s) in self.sources.iter().enumerate() {
                            if ui
                                .selectable_label(i == source, format!("{}　{}", i + 1, label(s)))
                                .clicked()
                            {
                                jump = Some(p.pages.partition_point(|pg| pg.source < i));
                            }
                        }
                    });
            } else {
                ui.add(egui::Label::new(label(&self.sources[source])).truncate());
            }
            ui.label(format!("来源第 {} 页", source_page + 1));
        });
        let size = Vec2::new(
            ui.available_width(),
            (ui.ctx().content_rect().height() * 0.34).clamp(110., 260.),
        );
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().rect_filled(rect, 4., appearance::canvas(ui));
        if let Some(tex) = &self.texture {
            let size = tex.size_vec2();
            let k = ((rect.width() - 16.) / size.x).min((rect.height() - 16.) / size.y);
            let r = egui::Rect::from_center_size(rect.center(), size * k);
            ui.put(r, egui::Image::new(tex).fit_to_exact_size(r.size()));
        } else if self.image_error.is_none() {
            ui.put(
                egui::Rect::from_center_size(rect.center(), Vec2::splat(24.)),
                egui::Spinner::new(),
            );
        }
        if let Some(e) = &self.image_error {
            ui.colored_label(ui.visuals().error_fg_color, e);
            if ui.button("重试预览").clicked() {
                jump = Some(self.page);
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.page > 0, egui::Button::new("上一页"))
                .clicked()
            {
                jump = Some(self.page - 1);
            }
            ui.label("成品页");
            let mut one = self.page + 1;
            if ui
                .add(egui::DragValue::new(&mut one).range(1..=n))
                .changed()
            {
                jump = Some(one - 1);
            }
            ui.label(format!("/ {n}"));
            if ui
                .add_enabled(self.page + 1 < n, egui::Button::new("下一页"))
                .clicked()
            {
                jump = Some(self.page + 1);
            }
        });
        if !p.notices.is_empty() {
            egui::ScrollArea::vertical()
                .id_salt("creation-impact")
                .max_height(74.)
                .show(ui, |ui| {
                    for note in &p.notices {
                        ui.label(note);
                    }
                });
        }
        if let Some(page) = jump {
            self.preview_page(worker, page);
        }
    }
}
fn unsaved_source(sources: &[Source], tabs: &[Tab]) -> Option<String> {
    tabs.iter()
        .find(|t| {
            t.dirty()
                && sources.iter().any(|s| match s {
                    Source::Pdf { path, .. } => {
                        path == t.path()
                            || path
                                .to_string_lossy()
                                .eq_ignore_ascii_case(&t.path().to_string_lossy())
                    }
                    _ => false,
                })
        })
        .map(Tab::label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_picker_is_atomic_and_recoverable() {
        let mut ui = CreationUi::default();
        ui.open();
        ui.add_files(vec!["a.PDF".into(), "b.JpEg".into()]);
        assert_eq!((ui.selected, ui.sources.len()), (0, 2));
        ui.add_files(vec!["third.PNG".into(), "unsupported.docx".into()]);
        assert_eq!(ui.sources.len(), 2);
        assert!(ui.error.as_ref().unwrap().contains("unsupported.docx"));
        ui.add_files(vec!["third.PNG".into()]);
        assert_eq!((ui.selected, ui.sources.len()), (2, 3));
        assert!(ui.error.is_none());
        let (tx, rx) = mpsc::channel();
        ui.picker = Some(rx);
        tx.send(Ok(Pick::Add(vec![]))).unwrap();
        ui.poll(&egui::Context::default(), &PdfRequests::detached());
        assert_eq!(ui.sources.len(), 3);
        assert!(!ui.active_work());
        assert!(ui.has_draft());
    }

    #[test]
    fn preview_error_keeps_order_ranges_and_does_not_publish() {
        let mut ui = CreationUi::default();
        ui.open();
        ui.add(vec![Source::Pdf {
            path: "first.pdf".into(),
            range: "2–4".into(),
        }]);
        let (tx, rx) = mpsc::channel();
        ui.prepare = Some(rx);
        tx.send(Err("受保护的来源".into())).unwrap();
        assert!(
            ui.poll(&egui::Context::default(), &PdfRequests::detached())
                .is_none()
        );
        assert!(matches!(&ui.sources[..],[Source::Pdf{range,..}] if range=="2–4"));
        assert!(ui.proof.is_none() && ui.publish.is_none() && ui.visible);
        assert_eq!(ui.error.as_deref(), Some("受保护的来源"));
    }
}
