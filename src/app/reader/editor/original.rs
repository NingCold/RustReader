//! Inspect real draw occurrences. Only an explicit Apply submits a mutation;
//! a new revision invalidates the selected operation and every outstanding reply.
use super::*;
use crate::editing::original::{
    ImageData, OriginalEdit, OriginalId, OriginalKind, OriginalObject, OriginalPage,
};
use std::path::Path;

type ScanReply = mpsc::Receiver<Result<OriginalPage, String>>;
#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Text,
    Image,
}
impl Filter {
    fn includes(self, k: &OriginalKind) -> bool {
        matches!(
            (self, k),
            (Self::All, _)
                | (Self::Text, OriginalKind::Text(_))
                | (Self::Image, OriginalKind::Image { .. })
        )
    }
}
struct ReplacementImage {
    data: ImageData,
    name: String,
    texture: egui::TextureHandle,
}
enum Change {
    Text {
        before: String,
        after: String,
    },
    Image {
        size: [u32; 2],
        new: Option<ReplacementImage>,
    },
    Delete {
        caption: String,
    },
}
struct Form {
    id: OriginalId,
    change: Change,
    error: Option<String>,
    pending: bool,
    focus: bool,
}
impl Form {
    fn changed(&self) -> bool {
        match &self.change {
            Change::Text { before, after } => before != after,
            Change::Image { new, .. } => new.is_some(),
            Change::Delete { .. } => true,
        }
    }
    fn action(&self) -> Option<OriginalEdit> {
        if !self.changed() {
            return None;
        }
        Some(match &self.change {
            Change::Text { after, .. } if !after.trim().is_empty() => OriginalEdit::ReplaceText {
                id: self.id,
                text: after.clone(),
            },
            Change::Image { new: Some(img), .. } => OriginalEdit::ReplaceImage {
                id: self.id,
                image: img.data.clone(),
            },
            Change::Delete { .. } => OriginalEdit::Delete { id: self.id },
            _ => return None,
        })
    }
}
#[derive(Default)]
pub(super) struct OriginalUi {
    key: Option<(u64, usize)>,
    scan: Option<ScanReply>,
    page: Option<OriginalPage>,
    error: Option<String>,
    selected: Option<OriginalId>,
    filter: Filter,
    hit_after_scan: Option<(usize, [f32; 2])>,
    form: Option<Form>,
    picker: Option<(OriginalId, image_input::Reply)>,
    notice: Option<String>,
}
impl OriginalUi {
    fn selected(&self) -> Option<&OriginalObject> {
        let id = self.selected?;
        self.page.as_ref()?.objects.iter().find(|o| o.id == id)
    }
    fn hit(&self, point: [f32; 2]) -> Option<OriginalId> {
        let [x, y] = point;
        self.page
            .as_ref()?
            .objects
            .iter()
            .rev()
            .filter(|o| self.filter.includes(&o.kind))
            .find(|o| {
                o.bounds
                    .is_some_and(|[l, t, r, b]| x >= l && x <= r && y >= t && y <= b)
            })
            .map(|o| o.id)
    }
    pub(super) fn dialog_open(&self) -> bool {
        self.form.is_some() || self.picking()
    }
    pub(super) fn has_unconfirmed(&self) -> bool {
        self.form.as_ref().is_some_and(Form::changed)
    }
    pub(super) fn picking(&self) -> bool {
        self.picker.is_some()
    }
    pub(super) fn finished(
        &mut self,
        result: &Result<EditSnapshot, String>,
        changed: bool,
    ) -> bool {
        let submitted = self.form.as_ref().is_some_and(|f| f.pending);
        if let Err(error) = result
            && submitted
        {
            let f = self.form.as_mut().unwrap();
            f.pending = false;
            f.error = Some(error.clone());
            return true;
        }
        if changed && result.is_ok() {
            if submitted {
                self.notice = Some(
                    if matches!(self.form.as_ref().unwrap().change, Change::Delete { .. }) {
                        "已删除对象 · 可撤销"
                    } else {
                        "已应用替换 · 可撤销"
                    }
                    .into(),
                );
            } else if self.key.is_some() {
                self.notice = None;
            }
            self.key = None;
            self.scan = None;
            self.selected = None;
            self.page = None;
            self.form = None;
            self.picker = None;
            self.hit_after_scan = None;
            self.error = None;
        }
        false
    }
    pub(super) fn saved(&mut self, path: &Path) {
        self.notice = Some(format!(
            "已保存：{}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    fn begin(&mut self, delete: bool) -> bool {
        if self.dialog_open() || self.page.as_ref().is_none_or(|p| p.restriction.is_some()) {
            return false;
        }
        let Some(o) = self.selected() else {
            return false;
        };
        if o.restriction.is_some() {
            return false;
        }
        let change = if delete {
            Change::Delete {
                caption: caption(&o.kind),
            }
        } else {
            match &o.kind {
                OriginalKind::Text(s) => Change::Text {
                    before: s.clone(),
                    after: s.clone(),
                },
                OriginalKind::Image { width, height } => Change::Image {
                    size: [*width, *height],
                    new: None,
                },
            }
        };
        self.form = Some(Form {
            id: o.id,
            change,
            error: None,
            pending: false,
            focus: true,
        });
        true
    }
    fn receive(&mut self, result: Result<OriginalPage, String>) {
        self.scan = None;
        match result {
            Ok(p) if self.key.is_some_and(|k| k.1 == p.page) => {
                self.page = Some(p);
                if let Some((page, point)) = self.hit_after_scan.take()
                    && Some(page) == self.key.map(|k| k.1)
                {
                    self.selected = self.hit(point);
                }
            }
            Ok(_) => self.error = Some("对象列表已过期，请重新读取。".into()),
            Err(e) => self.error = Some(e),
        }
    }
}
fn caption(k: &OriginalKind) -> String {
    match k {
        OriginalKind::Text(text) => {
            let text = text.trim();
            if text.is_empty() {
                "空白文字".into()
            } else {
                let mut chars = text.chars();
                let mut s = chars
                    .by_ref()
                    .take(72)
                    .collect::<String>()
                    .replace(['\n', '\r'], " ");
                if chars.next().is_some() {
                    s.push('…')
                }
                s
            }
        }
        OriginalKind::Image { width, height } => format!("图片 · {width} × {height}"),
    }
}
fn object_row(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label)
    });
    if selected || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            4.,
            if selected {
                ui.visuals().selection.bg_fill
            } else {
                ui.visuals().widgets.hovered.weak_bg_fill
            },
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            4.,
            egui::Stroke::new(1., appearance::accent(ui)),
            egui::StrokeKind::Inside,
        );
    }
    let ink = if selected {
        appearance::accent(ui)
    } else {
        appearance::ink(ui)
    };
    let mut job = egui::text::LayoutJob::simple(
        label.into(),
        egui::TextStyle::Body.resolve(ui.style()),
        ink,
        (rect.width() - 16.).max(1.),
    );
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let text = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(
        egui::pos2(rect.left() + 8., rect.center().y - text.size().y / 2.),
        text,
        ink,
    );
    response.on_hover_text(label)
}
impl ReaderTab {
    pub(in crate::app) fn has_original_dialog(&self) -> bool {
        self.edit.original.dialog_open()
    }
    pub(super) fn poll_original(&mut self, ctx: &egui::Context) {
        if self.edit.mode != WorkspaceMode::Original {
            return;
        }
        let state = &mut self.edit.original;
        if let Some((id, reply)) = &state.picker {
            let id = *id;
            if let Some(result) = match reply.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err("选择图片的窗口已退出。".into())),
            } {
                state.picker = None;
                if let Some(f) = state.form.as_mut()
                    && f.id == id
                    && let Change::Image { new, .. } = &mut f.change
                {
                    match result {
                        Ok(Some(p)) => {
                            *new = Some(ReplacementImage {
                                data: ImageData {
                                    width: p.width,
                                    height: p.height,
                                    rgba: p.rgba,
                                },
                                name: p.filename,
                                texture: ctx.load_texture(
                                    format!("original-image-{}", self.id),
                                    p.preview,
                                    egui::TextureOptions::LINEAR,
                                ),
                            });
                            f.error = None;
                        }
                        Ok(None) => {}
                        Err(e) => f.error = Some(e),
                    }
                }
            }
        }
        let Some(s) = self.edit.snapshot.as_ref() else {
            return;
        };
        if s.read_only.is_some() || self.loading || self.edit.pending > 0 {
            return;
        }
        let target = state.form.as_ref().map_or(self.current_page, |f| f.id.page);
        let key = (s.revision, target);
        if state.key != Some(key) {
            state.key = Some(key);
            state.scan = Some(self.worker.original_objects(self.id, target));
            state.page = None;
            state.selected = None;
            state.error = None;
            state.filter = Filter::All;
        }
        if let Some(rx) = &state.scan {
            match rx.try_recv() {
                Ok(r) => state.receive(r),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(_) => state.receive(Err("读取原内容的任务已结束。".into())),
            }
        }
    }
    pub(super) fn original_toolbar(&mut self, ui: &mut egui::Ui) {
        let page = self.current_page;
        if ui
            .add_enabled(page > 0, egui::Button::new("上一页"))
            .clicked()
        {
            self.go(page - 1, true);
        }
        ui.label("文件页");
        let mut num = page + 1;
        let r = ui.add(egui::DragValue::new(&mut num).range(1..=self.pages.len()));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "编辑内容文件页"));
        if r.changed() {
            self.go(num - 1, true);
        }
        ui.label(format!("/ {}", self.pages.len()));
        if ui
            .add_enabled(page + 1 < self.pages.len(), egui::Button::new("下一页"))
            .clicked()
        {
            self.go(page + 1, true);
        }
    }
    pub(in crate::app) fn original_panel(&mut self, ui: &mut egui::Ui) {
        let editable = self.editable();
        let state = &mut self.edit.original;
        ui.heading("本页内容");
        if let Some(s) = &self.edit.snapshot
            && s.read_only.is_some()
        {
            ui.label("此文档只读");
            return;
        }
        if let Some(err) = &state.error {
            ui.colored_label(ui.visuals().error_fg_color, err);
            if ui.button("重新读取").clicked() {
                state.key = None;
            }
            return;
        }
        if let Some(message) = &state.notice {
            ui.label(egui::RichText::new(message).color(appearance::accent(ui)));
        }
        let Some(p) = &state.page else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在读取页面对象…");
            });
            return;
        };
        let texts = p
            .objects
            .iter()
            .filter(|o| matches!(o.kind, OriginalKind::Text(_)))
            .count();
        let images = p.objects.len() - texts;
        if texts > 0 && images > 0 {
            ui.horizontal_wrapped(|ui| {
                for (f, label) in [
                    (Filter::All, "全部".into()),
                    (Filter::Text, format!("文字 {texts}")),
                    (Filter::Image, format!("图片 {images}")),
                ] {
                    if ui.selectable_value(&mut state.filter, f, label).changed() {
                        state.selected = None;
                    }
                }
            });
        } else {
            ui.label(format!(
                "文件页 {} · {} 个对象",
                p.page + 1,
                p.objects.len()
            ));
        }
        if let Some(reason) = &p.restriction {
            ui.colored_label(ui.visuals().warn_fg_color, reason);
        }
        if p.objects.is_empty() {
            ui.label("没有可直接选择的原文字或图片。");
        }
        if !p.notices.is_empty() {
            ui.collapsing("页面限制", |ui| {
                for n in &p.notices {
                    ui.label(n);
                }
            });
        }
        let mut select = None;
        let visible = p
            .objects
            .iter()
            .filter(|o| state.filter.includes(&o.kind))
            .collect::<Vec<_>>();
        let available = ui.available_height().min(ui.clip_rect().height());
        let reserve = if state.selected.is_some() {
            (available * 0.45).clamp(135., 205.)
        } else {
            0.
        };
        egui::ScrollArea::vertical()
            .id_salt(("original-list", self.id))
            .max_height((available - reserve).max(44.))
            .show_rows(ui, 32., visible.len(), |ui, range| {
                for i in range {
                    let o = visible[i];
                    let mut label = caption(&o.kind);
                    if o.restriction.is_some() {
                        label = format!("只读 · {label}");
                    }
                    if object_row(ui, &label, state.selected == Some(o.id)).clicked() {
                        select = Some((o.id, o.bounds));
                    }
                }
            });
        if let Some((id, _)) = select {
            state.selected = Some(id);
        }
        let mut reveal = select.and_then(|(_, b)| b);
        let mut begin = None;
        if let Some(obj) = state.selected() {
            ui.separator();
            ui.strong(match &obj.kind {
                OriginalKind::Text(_) => "原文字",
                OriginalKind::Image { .. } => "原图片",
            });
            ui.label(caption(&obj.kind));
            if let Some(r) = &obj.restriction {
                ui.label(r);
            }
            let can_edit = editable
                && obj.restriction.is_none()
                && state.page.as_ref().unwrap().restriction.is_none();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        can_edit,
                        egui::Button::new(match obj.kind {
                            OriginalKind::Text(_) => "替换文字…",
                            OriginalKind::Image { .. } => "替换图片…",
                        }),
                    )
                    .clicked()
                {
                    begin = Some(false);
                }
                if ui
                    .add_enabled(can_edit, egui::Button::new("删除…"))
                    .clicked()
                {
                    begin = Some(true);
                }
                if obj.bounds.is_some() && ui.button("定位").clicked() {
                    reveal = obj.bounds;
                }
            });
        }
        let page = state.page.as_ref().unwrap().page;
        if let Some(delete) = begin {
            state.begin(delete);
        }
        if let Some(b) = reveal {
            self.navigate(
                ViewTarget::Match {
                    page,
                    first: b,
                    extent: b,
                },
                false,
            );
        }
    }
    pub(in crate::app::reader) fn original_canvas(
        &mut self,
        ui: &egui::Ui,
        index: usize,
        rect: Rect,
        response: &egui::Response,
        hand: bool,
    ) -> bool {
        if self.edit.mode != WorkspaceMode::Original {
            return false;
        }
        let state = &mut self.edit.original;
        let rot = self.view.rotation;
        let pos = |p| crate::app::reader::canvas::page_point(p, rect, rot);
        let active = state.page.as_ref().is_some_and(|p| p.page == index);
        if !hand
            && !state.dialog_open()
            && response.clicked()
            && let Some(point) = response.interact_pointer_pos().map(pos)
        {
            if active {
                state.selected = state.hit(point);
            } else {
                state.hit_after_scan = Some((index, point));
            }
            if index != self.current_page {
                self.current_page = index;
                self.refresh_page_input();
                ui.ctx().request_repaint();
            }
        }
        let state = &self.edit.original;
        if !active {
            return true;
        }
        let hovered = if hand {
            None
        } else {
            response.hover_pos().map(pos).and_then(|p| state.hit(p))
        };
        if hovered.is_some() {
            response
                .clone()
                .on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        for (id, selected) in [(hovered, false), (state.selected, true)] {
            let Some(b) = id.and_then(|id| {
                state
                    .page
                    .as_ref()?
                    .objects
                    .iter()
                    .find(|o| o.id == id)?
                    .bounds
            }) else {
                continue;
            };
            let [l, t, r, b] = reading::rotate_bounds(b, rot);
            let target = Rect::from_min_max(
                rect.min + rect.size() * Vec2::new(l, t),
                rect.min + rect.size() * Vec2::new(r, b),
            );
            if selected {
                painter.rect_filled(target, 1., appearance::accent(ui).gamma_multiply(0.10));
            }
            painter.rect_stroke(
                target.expand(1.),
                1.,
                egui::Stroke::new(if selected { 2. } else { 1. }, appearance::accent(ui)),
                egui::StrokeKind::Inside,
            );
        }
        true
    }
    pub(in crate::app::reader) fn original_handles_command(
        &mut self,
        cmd: Command,
        ctx: &egui::Context,
    ) -> bool {
        if self.edit.mode != WorkspaceMode::Original {
            return false;
        }
        if self.edit.original.dialog_open() {
            return true;
        }
        match cmd {
            Command::Delete => {
                if self.editable() {
                    self.edit.original.begin(true);
                }
                true
            }
            Command::Escape if self.edit.original.selected.is_some() => {
                self.edit.original.selected = None;
                true
            }
            Command::SelectAll => true,
            Command::Copy => {
                if self.copy_allowed
                    && let Some(OriginalObject {
                        kind: OriginalKind::Text(s),
                        ..
                    }) = self.edit.original.selected()
                {
                    ctx.copy_text(s.clone());
                }
                true
            }
            _ => false,
        }
    }
    pub(super) fn original_dialog(&mut self, ctx: &egui::Context) {
        let editable = self.editable();
        let state = &mut self.edit.original;
        let picking = state.picking();
        let Some(form) = state.form.as_mut() else {
            return;
        };
        let mut pick = false;
        let mut close = false;
        let mut apply = None;
        let modal =
            egui::Modal::new(egui::Id::unique(("original-confirm", self.id))).show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 72.).clamp(266., 458.));
                ui.heading(match &form.change {
                    Change::Text { .. } => "替换原文字",
                    Change::Image { .. } => "替换原图片",
                    Change::Delete { .. } => "删除原内容？",
                });
                ui.label(format!("文件页 {}", form.id.page + 1));
                ui.separator();
                ui.add_enabled_ui(!form.pending && !picking, |ui| match &mut form.change {
                    Change::Text { before, after } => {
                        ui.label("原文字");
                        egui::ScrollArea::vertical()
                            .id_salt("original-before")
                            .max_height(68.)
                            .show(ui, |ui| {
                                ui.label(before.as_str());
                            });
                        ui.label("替换为");
                        let r =
                            ui.add(egui::TextEdit::singleline(after).desired_width(f32::INFINITY));
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "替换为")
                        });
                        if form.focus {
                            r.request_focus();
                            form.focus = false;
                        }
                        if after.trim().is_empty() {
                            ui.label("要移除整段，请使用「删除」。");
                        }
                    }
                    Change::Image { size: [w, h], new } => {
                        ui.label(format!("原图尺寸　{w} × {h} px"));
                        if let Some(img) = new {
                            ui.add(
                                egui::Image::from_texture(&img.texture)
                                    .max_size(Vec2::new(ui.available_width(), 130.))
                                    .shrink_to_fit(),
                            );
                            ui.label(format!(
                                "{}　·　{} × {} px",
                                img.name, img.data.width, img.data.height
                            ));
                            ui.label("保留原图的位置与方向；新图缩放到原图框。");
                        }
                        pick = ui
                            .button(if new.is_some() {
                                "重新选择图片…"
                            } else {
                                "选择替换图片…"
                            })
                            .clicked();
                    }
                    Change::Delete { caption } => {
                        ui.label(caption.as_str());
                        ui.label("只移除本页选中的这处内容，其他位置保持不变。可撤销。");
                    }
                });
                if let Some(error) = &form.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                if picking {
                    ui.label("等待选择图片…");
                }
                ui.separator();
                ui.horizontal(|ui| {
                let ready = editable
                    && !form.pending
                    && form.changed()
                    && !matches!(&form.change,Change::Text{after,..} if after.trim().is_empty());
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new(if matches!(form.change, Change::Delete { .. }) {
                            "确认删除"
                        } else {
                            "应用替换"
                        }),
                    )
                    .clicked()
                {
                    apply = form.action();
                }
                close = ui
                    .add_enabled(
                        !picking && !form.pending,
                        egui::Button::new(
                            if form.changed() && !matches!(form.change, Change::Delete { .. }) {
                                "放弃替换"
                            } else {
                                "取消"
                            },
                        ),
                    )
                    .clicked();
            });
            });
        close |= !picking
            && !form.pending
            && !self.ime_active
            && modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if pick {
            match image_input::pick(ctx, self.path.parent(), "选择替换原图的 PNG 或 JPEG") {
                Ok(rx) => state.picker = Some((form.id, rx)),
                Err(e) => form.error = Some(e.to_string()),
            }
        }
        if close {
            state.form = None;
        }
        if let Some(action) = apply {
            state.form.as_mut().unwrap().pending = true;
            self.submit_edit(EditAction::Original(action));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::reader::{
        interaction_tests::{button, frame},
        tests::tab,
    };
    use eframe::egui::Event;
    fn oid(op: usize) -> OriginalId {
        OriginalId {
            page: 0,
            session: 3,
            revision: 7,
            op,
        }
    }
    fn setup() -> (egui::Context, ReaderTab) {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut t = tab();
        t.edit.mode = WorkspaceMode::Original;
        t.edit.requested = true;
        t.pages = Arc::new(vec![PageSize {
            width: 400.,
            height: 300.,
        }]);
        t.view.fit = FitMode::Custom;
        t.scale = 1.;
        t.view.rotation = 1;
        t.cache.insert(
            0,
            CachedPage {
                key: RenderKey {
                    page: 0,
                    width: 400,
                },
                texture: ctx.load_texture(
                    "paper",
                    egui::ColorImage::filled([1, 1], Color32::WHITE),
                    Default::default(),
                ),
                text: Err("fixture".into()),
                links: Default::default(),
                bytes: 4,
                touched: 0,
            },
        );
        t.edit.snapshot = Some(EditSnapshot {
            revision: 7,
            pages: t.pages.to_vec(),
            page_ids: vec![42],
            ..Default::default()
        });
        t.edit.original.key = Some((7, 0));
        t.edit.original.receive(Ok(OriginalPage {
            page: 0,
            objects: vec![
                OriginalObject {
                    id: oid(2),
                    kind: OriginalKind::Image {
                        width: 200,
                        height: 100,
                    },
                    bounds: Some([0.04, 0.1, 0.9, 0.8]),
                    restriction: None,
                },
                OriginalObject {
                    id: oid(4),
                    kind: OriginalKind::Text("Harbor".into()),
                    bounds: Some([0.24, 0.3, 0.45, 0.43]),
                    restriction: None,
                },
                OriginalObject {
                    id: oid(6),
                    kind: OriginalKind::Text("Locked".into()),
                    bounds: None,
                    restriction: Some("只读字体".into()),
                },
            ],
            restriction: None,
            notices: vec![],
        }));
        (ctx, t)
    }
    fn modal(ctx: &egui::Context, t: &mut ReaderTab, events: Vec<Event>) -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 570.))),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| t.original_panel(ui));
                t.original_dialog(ui.ctx());
            },
        );
        out.textures_delta.clear();
        out
    }
    fn locate(output: &egui::FullOutput, name: &str) -> Pos2 {
        output
            .shapes
            .iter()
            .find_map(|p| match &p.shape {
                egui::Shape::Text(s) if s.galley.text() == name => {
                    Some(s.pos + s.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {name}"))
    }
    fn click(ctx: &egui::Context, t: &mut ReaderTab, pt: Pos2) {
        modal(ctx, t, vec![Event::PointerMoved(pt)]);
        modal(ctx, t, vec![button(pt, true)]);
        modal(ctx, t, vec![button(pt, false)]);
    }
    #[test]
    fn unselected_inspector_shows_all_nine_rows_left_aligned_at_desktop_size() {
        let (ctx, mut t) = setup();
        let names = [
            "Longer first row",
            "Two",
            "Third",
            "Four",
            "Five",
            "Six",
            "Seven",
            "Eight",
            "Last ninth row",
        ];
        t.edit.original.page.as_mut().unwrap().objects = names
            .iter()
            .enumerate()
            .map(|(i, n)| OriginalObject {
                id: oid(i),
                kind: OriginalKind::Text(n.to_string()),
                bounds: None,
                restriction: None,
            })
            .collect();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040., 746.))),
                ..Default::default()
            },
            |ui| {
                egui::Panel::top("test-toolbar")
                    .exact_size(110.)
                    .show(ui, |_| {});
                egui::Panel::right("test-inspector")
                    .exact_size(225.)
                    .show(ui, |ui| t.original_panel(ui));
            },
        );
        out.textures_delta.clear();
        let mut xs = Vec::new();
        for name in names {
            let (row, clip) = out
                .shapes
                .iter()
                .find_map(|p| match &p.shape {
                    egui::Shape::Text(s) if s.galley.text() == name => Some((s, p.clip_rect)),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("row not visible: {name}"));
            assert!(clip.contains(row.pos + row.galley.size() * 0.5));
            xs.push(row.pos.x);
        }
        assert!(xs.iter().all(|x| (*x - xs[0]).abs() < 0.5));
    }
    #[test]
    fn rotated_canvas_selects_front_draw_occurrence_and_delete_requires_confirmation() {
        let (ctx, mut t) = setup();
        frame(&ctx, &mut t, vec![], false);
        let [l, top, r, b] = t.layout.pages[0].rect;
        let [x, y] = reading::rotate_point([0.30, 0.37], 1);
        let p = Pos2::new(l + (r - l) * x, top + (b - top) * y) - t.scroll;
        frame(&ctx, &mut t, vec![Event::PointerMoved(p)], false);
        frame(&ctx, &mut t, vec![button(p, true)], false);
        frame(&ctx, &mut t, vec![button(p, false)], false);
        assert_eq!(t.edit.original.selected, Some(oid(4)));
        t.command(Command::Delete, &ctx);
        assert!(
            t.edit
                .original
                .form
                .as_ref()
                .is_some_and(|f| matches!(f.change, Change::Delete { .. }))
        );
        assert_eq!(t.edit.pending, 0);
        assert!(!t.dirty());
        assert!(t.has_unconfirmed_input());
        modal(&ctx, &mut t, vec![]);
        let out = modal(&ctx, &mut t, vec![]);
        click(&ctx, &mut t, locate(&out, "取消"));
        assert!(!t.has_unconfirmed_input());
        assert_eq!(t.edit.pending, 0);
        t.command(Command::Escape, &ctx);
        assert_eq!(t.edit.original.selected, None);
        t.edit.original.selected = Some(oid(6));
        t.command(Command::Delete, &ctx);
        assert!(!t.edit.original.dialog_open());
    }
    #[test]
    fn edit_from_inspector_only_applies_after_confirmation_and_errors_keep_the_draft() {
        let (ctx, mut t) = setup();
        t.edit.original.selected = Some(oid(4));
        modal(&ctx, &mut t, vec![]);
        let out = modal(&ctx, &mut t, vec![]);
        click(&ctx, &mut t, locate(&out, "替换文字…"));
        modal(&ctx, &mut t, vec![]);
        modal(&ctx, &mut t, vec![Event::Text(" pier".into())]);
        let form = t.edit.original.form.as_ref().unwrap();
        assert!(matches!(&form.change,Change::Text{after,..} if after.contains(" pier")));
        assert_ne!(
            t.edit
                .original
                .form
                .as_ref()
                .unwrap()
                .action()
                .unwrap()
                .id(),
            oid(2)
        );
        assert!(t.has_unconfirmed_input());
        assert!(!t.dirty());
        t.command(Command::Undo, &ctx);
        t.command(Command::Save, &ctx);
        assert_eq!(t.edit.pending, 0);
        assert!(t.edit.save == SavePhase::Idle);
        let out = modal(&ctx, &mut t, vec![]);
        click(&ctx, &mut t, locate(&out, "应用替换"));
        assert_eq!(t.edit.pending, 1);
        assert!(t.edit.original.form.as_ref().unwrap().pending);
        t.edit_result(Err("原字体不含此字符".into()), false);
        let f = t.edit.original.form.as_ref().unwrap();
        assert_eq!(f.error.as_deref(), Some("原字体不含此字符"));
        assert!(f.changed());
        assert!(!f.pending);
        let out = modal(&ctx, &mut t, vec![]);
        click(&ctx, &mut t, locate(&out, "放弃替换"));
        assert!(!t.has_unconfirmed_input());
        assert!(!t.dirty());
        t.edit_result(
            Ok(EditSnapshot {
                revision: 8,
                pages: t.pages.to_vec(),
                page_ids: vec![42],
                dirty: true,
                ..Default::default()
            }),
            true,
        );
        assert!(t.edit.original.page.is_none());
        assert!(t.edit.original.selected.is_none());
    }
}
