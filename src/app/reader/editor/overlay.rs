use super::image_input;
use super::*;
use crate::editing::overlay::{OverlayContent as Content, Placement};

enum Input {
    Text(String),
    Ink(Vec<Vec<Pos2>>),
}
struct Stage {
    content: Content,
    texture: Option<egui::TextureHandle>,
    aspect: f32,
    width: f32, // PDF points, independent of zoom
    pinned: Option<(usize, [f32; 2])>,
    pinned_id: Option<u32>,
    file_page: usize,
    percent: [f32; 2],
}
impl Stage {
    fn bounds(&self, size: PageSize, point: [f32; 2]) -> [f32; 4] {
        let w = self
            .width
            .min(size.width)
            .min(size.height * self.aspect)
            .max(f32::MIN_POSITIVE);
        let (rw, rh) = (
            (w / size.width).min(1.),
            (w / (self.aspect * size.height)).min(1.),
        );
        let l = point[0].clamp(0., 1. - rw);
        let t = point[1].clamp(0., 1. - rh);
        [l, t, (l + rw).min(1.), (t + rh).min(1.)]
    }
}
#[derive(Default)]
pub(super) struct OverlayUi {
    input: Option<Input>,
    picking: Option<(bool, image_input::Reply)>,
    stage: Option<Stage>,
    committing: bool,
}
impl OverlayUi {
    pub(super) fn picking(&self) -> bool {
        self.picking.is_some()
    }
    pub(super) fn dialog_open(&self) -> bool {
        self.input.is_some() || self.picking()
    }
    pub(super) fn staged_label(&self) -> Option<&'static str> {
        self.stage.as_ref().map(|s| s.content.label())
    }
    pub(super) fn resume(&mut self, current_page: usize) -> bool {
        let Some(s) = &mut self.stage else {
            return false;
        };
        if s.pinned.is_none() {
            s.file_page = current_page + 1;
        }
        true
    }
    pub(in crate::app::reader) fn cancel_stage(&mut self) -> bool {
        !self.committing && self.stage.take().is_some()
    }
    pub(in crate::app) fn has_unconfirmed(&self) -> bool {
        self.stage.is_some()
            || match &self.input {
                Some(Input::Text(value)) => !value.trim().is_empty(),
                Some(Input::Ink(lines)) => lines.iter().any(|line| !line.is_empty()),
                None => false,
            }
    }
    pub(super) fn finished(&mut self, result: &Result<EditSnapshot, String>, changed: bool) {
        if changed
            && let Ok(next) = result
            && let Some(s) = &mut self.stage
        {
            s.file_page = s.file_page.min(next.pages.len()).max(1);
            if let Some((_, p)) = s.pinned {
                s.pinned = s
                    .pinned_id
                    .and_then(|id| next.page_ids.iter().position(|v| *v == id))
                    .map(|index| (index, p));
                if let Some((index, _)) = s.pinned {
                    s.file_page = index + 1;
                }
            }
        }
        if self.committing {
            self.committing = false;
            if changed && result.is_ok() {
                self.stage = None;
            }
        }
    }
}
impl ReaderTab {
    pub(in crate::app) fn reveal_unplaced_overlay(&mut self) {
        if self.edit.mode != WorkspaceMode::Fill
            && self.edit.overlay.stage.is_some()
            && !self.has_edit_dialog()
        {
            self.mode(WorkspaceMode::Fill);
        }
    }
    fn stage_overlay(
        &mut self,
        content: Content,
        preview: Option<egui::TextureHandle>,
        aspect: f32,
        width: f32,
    ) {
        self.hand = false;
        self.selection = None;
        self.select_all = false;
        self.drag_text = Default::default();
        self.edit.failure = None;
        self.edit.overlay.stage = Some(Stage {
            content,
            texture: preview,
            aspect: aspect.max(0.001),
            width: width.max(1.0),
            pinned: None,
            pinned_id: None,
            file_page: self.current_page + 1,
            percent: [10., 15.],
        });
    }
    pub(super) fn overlay_toolbar(&mut self, ui: &mut egui::Ui) {
        if let Some(reason) = self
            .edit
            .snapshot
            .as_ref()
            .and_then(|s| s.forms.restriction.as_ref())
        {
            ui.label(reason);
            return;
        }
        let editable = self.editable();
        if self.edit.overlay.picking() {
            ui.spinner();
            ui.label("正在读取图片…");
            return;
        }
        if let Some(s) = self.edit.overlay.stage.as_mut() {
            let mut submit = None;
            let mut reveal = None;
            let mut cancel = false;
            ui.add_enabled_ui(editable && !self.edit.overlay.committing, |ui| {
                ui.label(format!("{} · 宽", s.content.label()));
                let page = s.pinned.map_or(self.current_page, |p| p.0);
                let size = self.pages[page];
                ui.add(
                    egui::DragValue::new(&mut s.width)
                        .range(1.0..=size.width.min(size.height * s.aspect).max(1.0))
                        .suffix(" pt"),
                );
                ui.menu_button("定位", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("文件页");
                        ui.add(egui::DragValue::new(&mut s.file_page).range(1..=self.pages.len()));
                    });
                    for (v, label) in s.percent.iter_mut().zip(["距左", "距顶"]) {
                        ui.horizontal(|ui| {
                            ui.label(label);
                            ui.add(egui::DragValue::new(v).range(0.0..=100.).suffix("%"));
                        });
                    }
                    if ui.button("预览此位置").clicked() {
                        let index = s.file_page - 1;
                        let point = s.percent.map(|n| n / 100.);
                        s.pinned = Some((index, point));
                        s.pinned_id = self
                            .edit
                            .snapshot
                            .as_ref()
                            .and_then(|s| s.page_ids.get(index))
                            .copied();
                        let b = s.bounds(self.pages[index], point);
                        reveal = Some(ViewTarget::Match {
                            page: index,
                            first: b,
                            extent: b,
                        });
                        ui.close();
                    }
                });
                if let Some((page, point)) = s.pinned {
                    if ui.button(format!("放置到第 {} 页", page + 1)).clicked() {
                        submit = Some(Placement {
                            page,
                            bounds: s.bounds(self.pages[page], point),
                            content: s.content.clone(),
                        });
                    }
                } else {
                    ui.label("点击页面定位");
                }
                cancel = ui.button("取消").clicked();
            });
            if cancel {
                self.edit.overlay.stage = None;
            }
            if let Some(t) = reveal {
                self.navigate(t, false);
            }
            if let Some(p) = submit {
                self.submit_edit(EditAction::PlaceOverlay(p));
                self.edit.overlay.committing = true;
            }
            return;
        }
        ui.add_enabled_ui(editable, |ui| {
            if ui.button("添加文字").clicked() {
                self.edit.overlay.input = Some(Input::Text(String::new()));
            }
            if ui.button("勾选").clicked() {
                self.stage_overlay(Content::Check, None, 1., 16.);
            }
            if ui.button("图片").clicked() {
                self.pick_overlay(ui.ctx(), false);
            }
            ui.menu_button("可视签名", |ui| {
                if ui.button("手写签名…").clicked() {
                    self.edit.overlay.input = Some(Input::Ink(Vec::new()));
                    ui.close();
                }
                if ui.button("图片签名…").clicked() {
                    self.pick_overlay(ui.ctx(), true);
                    ui.close();
                }
            });
        });
    }
    fn pick_overlay(&mut self, ctx: &egui::Context, signature: bool) {
        match image_input::pick(
            ctx,
            self.path.parent(),
            if signature {
                "选择签名图片"
            } else {
                "选择图片"
            },
        ) {
            Ok(rx) => self.edit.overlay.picking = Some((signature, rx)),
            Err(e) => self.edit.failure = Some(format!("无法选择图片：{e}")),
        }
    }
    pub(super) fn poll_overlay(&mut self, ctx: &egui::Context) {
        let Some(reply) = self
            .edit
            .overlay
            .picking
            .as_ref()
            .map(|(_, rx)| rx.try_recv())
        else {
            return;
        };
        if matches!(reply, Err(mpsc::TryRecvError::Empty)) {
            return;
        }
        let (signature, _) = self.edit.overlay.picking.take().unwrap();
        match reply {
            Ok(Ok(Some(item))) => {
                let aspect = item.width as f32 / item.height as f32;
                let pt = if signature { 110. } else { 150. };
                let content = Content::Image {
                    width: item.width,
                    height: item.height,
                    rgba: item.rgba,
                    signature,
                };
                let tex = ctx.load_texture(
                    format!("placement-image-{}", self.id),
                    item.preview,
                    egui::TextureOptions::LINEAR,
                );
                self.stage_overlay(content, Some(tex), aspect, pt);
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => self.edit.failure = Some(format!("无法使用图片：{e}")),
            Err(_) => self.edit.failure = Some("图片读取任务已结束，请重新选择。".into()),
        }
    }
    pub(super) fn overlay_dialog(&mut self, ctx: &egui::Context) {
        let Some(input) = self.edit.overlay.input.as_mut() else {
            return;
        };
        let mut cancel = false;
        let mut make = None;
        egui::Modal::new(egui::Id::unique(("fill-overlay", self.id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 66.).clamp(260., 460.));
            match input {
                Input::Text(value) => {
                    ui.heading("添加文字");
                    super::parts::text_box(ui, value, "输入要放在页面上的文字", "填写文字");
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!value.trim().is_empty(), egui::Button::new("预览位置"))
                            .clicked()
                        {
                            let g = ui.painter().layout_no_wrap(
                                value.to_owned(),
                                egui::FontId::proportional(16.),
                                Color32::BLACK,
                            );
                            make = Some((
                                Content::Text(value.to_owned()),
                                (g.size().x / g.size().y).max(0.1),
                                g.size().x,
                            ));
                        }
                        cancel = ui.button("取消").clicked();
                    });
                }
                Input::Ink(lines) => {
                    ui.heading("手写可视签名");
                    ui.label("在下方签写");
                    let (rect, r) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 150.),
                        Sense::click_and_drag(),
                    );
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "签名板"));
                    ui.painter().rect_filled(rect, 4., Color32::WHITE);
                    ui.painter().rect_stroke(
                        rect,
                        4.,
                        egui::Stroke::new(1., Color32::from_gray(174)),
                        egui::StrokeKind::Inside,
                    );
                    if r.drag_started()
                        && let Some(p) = ui.input(|i| i.pointer.press_origin())
                    {
                        lines.push(vec![(rect.clamp(p) - rect.min).to_pos2()]);
                    }
                    if (r.dragged() || r.drag_stopped())
                        && let Some(line) = lines.last_mut()
                        && let Some(p) = r.interact_pointer_pos()
                    {
                        let q = (rect.clamp(p) - rect.min).to_pos2();
                        if line.last().is_none_or(|v| v.distance(q) > 0.45) {
                            line.push(q);
                        }
                    }
                    if r.clicked()
                        && let Some(p) = r.interact_pointer_pos()
                    {
                        let q = (rect.clamp(p) - rect.min).to_pos2();
                        lines.push(vec![q, q + Vec2::new(0.05, 0.05)]);
                    }
                    let painter = ui.painter().with_clip_rect(rect);
                    for line in lines.iter() {
                        painter.add(egui::Shape::line(
                            line.iter().map(|p| rect.min + p.to_vec2()).collect(),
                            egui::Stroke::new(2.2, ink_color()),
                        ));
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(!lines.is_empty(), egui::Button::new("撤销一笔"))
                            .clicked()
                        {
                            lines.pop();
                        }
                        if ui
                            .add_enabled(!lines.is_empty(), egui::Button::new("清空"))
                            .clicked()
                        {
                            lines.clear();
                        }
                        if ui
                            .add_enabled(
                                lines.iter().any(|s| s.len() > 1),
                                egui::Button::new("使用签名"),
                            )
                            .clicked()
                            && let Some((ink, aspect)) = crop_ink(lines)
                        {
                            make = Some((ink, aspect, 110.));
                        }
                        cancel = ui.button("取消").clicked();
                    });
                }
            }
        });
        cancel |= ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if let Some((asset, aspect, width)) = make {
            self.edit.overlay.input = None;
            self.stage_overlay(asset, None, aspect, width);
        } else if cancel {
            self.edit.overlay.input = None;
        }
    }
    pub(in crate::app::reader) fn overlay_canvas(
        &mut self,
        ui: &egui::Ui,
        page: usize,
        rect: Rect,
        response: &egui::Response,
        hand: bool,
    ) -> bool {
        if self.edit.mode != WorkspaceMode::Fill {
            return false;
        }
        let Some(s) = self.edit.overlay.stage.as_mut() else {
            return false;
        };
        let rot = self.view.rotation;
        if !hand
            && !self.edit.overlay.committing
            && response.clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            let point = crate::app::reader::canvas::page_point(p, rect, rot);
            s.pinned = Some((page, point));
            s.pinned_id = self
                .edit
                .snapshot
                .as_ref()
                .and_then(|s| s.page_ids.get(page))
                .copied();
            s.file_page = page + 1;
            s.percent = point.map(|n| n * 100.);
        }
        let hover = (!hand)
            .then(|| response.hover_pos())
            .flatten()
            .map(|p| crate::app::reader::canvas::page_point(p, rect, rot));
        if hover.is_some() {
            response
                .clone()
                .on_hover_cursor(egui::CursorIcon::Crosshair);
        }
        let point = match s.pinned {
            Some((i, p)) if i == page => Some(p),
            None => hover,
            _ => None,
        };
        if let Some(point) = point {
            let bounds = s.bounds(self.pages[page], point);
            paint_stage(ui, rect, rot, bounds, s);
        }
        true
    }
}
fn ink_color() -> Color32 {
    Color32::from_rgb(20, 31, 43)
}
fn crop_ink(lines: &[Vec<Pos2>]) -> Option<(Content, f32)> {
    let mut bounds = Rect::NOTHING;
    for p in lines.iter().filter(|s| s.len() > 1).flatten() {
        bounds.extend_with(*p);
    }
    if !bounds.is_positive() && !bounds.is_finite() {
        return None;
    }
    let bounds = bounds.expand(3.);
    let aspect = bounds.width() / bounds.height();
    let strokes = lines
        .iter()
        .filter(|s| s.len() > 1)
        .map(|line| {
            line.iter()
                .map(|p| {
                    let v = (*p - bounds.min) / bounds.size();
                    [v.x, v.y]
                })
                .collect()
        })
        .collect();
    Some((Content::Ink { aspect, strokes }, aspect))
}
fn paint_stage(ui: &egui::Ui, page: Rect, rot: u8, b: [f32; 4], s: &Stage) {
    let map = |nd: [f32; 2]| {
        let [x, y] = reading::rotate_point(
            [b[0] + (b[2] - b[0]) * nd[0], b[1] + (b[3] - b[1]) * nd[1]],
            rot,
        );
        page.min + Vec2::new(x * page.width(), y * page.height())
    };
    let p0 = map([0., 0.]);
    let right = map([1., 0.]);
    let down = map([0., 1.]);
    let rect = Rect::from_two_pos(p0, map([1., 1.]));
    let height = down.distance(p0);
    match &s.content {
        Content::Image { .. } => {
            if let Some(tex) = &s.texture {
                crate::app::reader::canvas::paint_texture(ui, tex.id(), rect, rot);
            }
        }
        Content::Check => {
            ui.painter().add(egui::Shape::line(
                vec![map([0.09, 0.53]), map([0.37, 0.84]), map([0.91, 0.15])],
                egui::Stroke::new(height * 0.10, ink_color()),
            ));
        }
        Content::Ink { strokes, .. } => {
            for line in strokes {
                ui.painter().add(egui::Shape::line(
                    line.iter().map(|p| map(*p)).collect(),
                    egui::Stroke::new(height * 0.035, ink_color()),
                ));
            }
        }
        Content::Text(value) => {
            let measure = |pt| {
                ui.painter().layout_no_wrap(
                    value.clone(),
                    egui::FontId::proportional(pt),
                    Color32::BLACK,
                )
            };
            let initial = measure(16.);
            let size = (right.distance(p0) / initial.size().x).min(height / initial.size().y) * 16.;
            // Keep the preview at its actual physical size without allocating
            // enormous font-atlas glyphs when a large label is viewed at 400%.
            let g = measure(size.clamp(1., 96.));
            let scale = (right.distance(p0) / g.size().x).min(height / g.size().y);
            let mut shape = egui::epaint::TextShape::new(Pos2::ZERO, g, Color32::BLACK)
                .with_angle(f32::from(rot) * std::f32::consts::FRAC_PI_2);
            shape.transform(egui::emath::TSTransform {
                translation: p0.to_vec2(),
                scaling: scale,
            });
            ui.painter().add(shape);
        }
    }
    ui.painter().rect_stroke(
        rect.expand(1.5),
        1.,
        egui::Stroke::new(1., appearance::accent(ui)),
        egui::StrokeKind::Outside,
    );
}

#[cfg(test)]
mod staged_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::reader::{
        interaction_tests::{button, frame},
        tests::tab,
    };
    #[test]
    fn visible_page_click_pins_without_writing_and_preserves_file_coordinates_after_view_rotation()
    {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut tab = tab();
        tab.pages = Arc::new(vec![PageSize {
            width: 400.,
            height: 300.,
        }]);
        tab.view.rotation = 1;
        tab.view.fit = FitMode::Custom;
        tab.scale = 1.;
        tab.edit.mode = WorkspaceMode::Fill;
        tab.edit.requested = true;
        tab.edit.snapshot = Some(EditSnapshot {
            pages: tab.pages.to_vec(),
            page_ids: vec![55],
            ..Default::default()
        });
        tab.cache.insert(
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
                text: Err("没有文字".into()),
                links: Default::default(),
                bytes: 4,
                touched: 0,
            },
        );
        tab.stage_overlay(Content::Check, None, 1., 24.);
        frame(&ctx, &mut tab, vec![], false);
        let [l, t, r, b] = tab.layout.pages[0].rect;
        let [x, y] = reading::rotate_point([0.25, 0.4], 1);
        let pt = Pos2::new(l + (r - l) * x, t + (b - t) * y) - tab.scroll;
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(pt)], false);
        frame(&ctx, &mut tab, vec![button(pt, true)], false);
        frame(&ctx, &mut tab, vec![button(pt, false)], false);
        let s = tab.edit.overlay.stage.as_ref().unwrap();
        let (i, p) = s.pinned.unwrap();
        assert_eq!(i, 0);
        assert_eq!(s.pinned_id, Some(55));
        assert!((p[0] - 0.25).abs() < 0.01 && (p[1] - 0.4).abs() < 0.01);
        assert_eq!(tab.edit.pending, 0);
        assert!(!tab.dirty());
        assert!(tab.edit.overlay.has_unconfirmed());
        assert!(tab.edit.overlay.cancel_stage());
        assert!(!tab.edit.overlay.has_unconfirmed());
    }
    #[test]
    fn ink_crop_preserves_lifts_and_page_edge_clamping_preserves_aspect() {
        let (ink, aspect) = crop_ink(&[
            vec![Pos2::new(30., 30.), Pos2::new(45., 45.)],
            vec![Pos2::new(65., 65.), Pos2::new(87., 54.)],
        ])
        .unwrap();
        assert!(ink.validate().is_ok());
        let Content::Ink { strokes, .. } = &ink else {
            panic!()
        };
        assert_eq!(strokes.len(), 2);
        assert!(
            strokes
                .iter()
                .flatten()
                .flatten()
                .all(|n| (0.0..=1.0).contains(n))
        );
        let mut reader = tab();
        reader.stage_overlay(ink, None, aspect, 85.);
        let s = reader.edit.overlay.stage.as_ref().unwrap();
        let [l, t, r, b] = s.bounds(
            PageSize {
                width: 100.,
                height: 40.,
            },
            [0.98, 0.88],
        );
        assert!((r - 1.).abs() < 0.0001 && (b - 1.).abs() < 0.0001);
        assert!(((r - l) * 100. / ((b - t) * 40.) - aspect).abs() < 0.001);
    }
}
