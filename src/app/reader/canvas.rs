use super::*;

impl ReaderTab {
    pub(in crate::app) fn canvas(&mut self, ui: &mut egui::Ui) {
        if !self.opened {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.3).max(0.0));
                if self.loading {
                    ui.spinner();
                    ui.label("正在打开 PDF…");
                } else if self.password_required {
                    ui.label("此文档需要密码。");
                } else {
                    ui.label("文档未打开，可关闭此标签后重新选择文件。");
                }
            });
            return;
        }
        self.quick_annotation(ui);
        // Fit and zoom use the same viewport even as either scrollbar appears.
        // Otherwise a new bar changes the fit scale and the cursor's page anchor.
        let gutter = ui.spacing().scroll.allocated_width();
        let outer = ui.available_rect_before_wrap();
        self.viewport = (outer.size() - Vec2::splat(gutter)).max(Vec2::splat(1.));
        let paper_view = Rect::from_min_size(outer.min, self.viewport);
        let frame = ui.ctx().cumulative_frame_nr();
        let hand = self.hand
            || ui.input(|i| i.key_down(egui::Key::Space)) && !ui.ctx().egui_wants_keyboard_input();
        self.pan_text_drag(ui, frame, hand);
        if let Some(ViewTarget::Author(target)) = self.pending_anchor {
            target.apply_zoom(self);
        }
        let target_scale = reading::fit_scale(
            &self.pages,
            &self.view,
            self.viewport.into(),
            self.current_page,
        );
        if self.view.fit != FitMode::Custom {
            self.change_scale(target_scale, Vec2::ZERO);
        }
        let zoom = ui.input(|i| self.zoom_input.delta(frame, &i.events, self.viewport.y));
        if ui.rect_contains_pointer(paper_view) && (zoom - 1.0).abs() > 0.001 {
            let pointer = ui
                .input(|i| i.pointer.hover_pos())
                .map(|p| p - paper_view.min)
                .unwrap_or_default();
            self.view.fit = FitMode::Custom;
            self.change_scale(self.scale * zoom, pointer);
            self.view.percentage = self.scale / BASE_SCALE * 100.0;
        }
        self.layout = reading::canvas_layout(
            &self.pages,
            &self.view,
            self.scale,
            self.viewport.into(),
            self.current_page,
        );
        let programmatic = self.pending_scroll.is_some() || self.pending_anchor.is_some();
        if let Some(target) = self.pending_anchor.take() {
            // ScrollArea's kinetic step uses the *previous* layout limits. A
            // deliberate jump at a new scale is not a drag past the old edge.
            let kinetic = &mut ui.spacing_mut().scroll.kinetic;
            kinetic.rubber_band = false;
            kinetic.decay_time = 0.;
            let anchor = target.origin(self);
            self.pending_scroll = Some(
                self.layout
                    .offset(anchor, [0.0, 0.0], self.viewport.into())
                    .into(),
            );
        }
        let pan = ui.interact(
            paper_view,
            ui.scope_id().with(("pan", self.id)),
            if hand { Sense::drag() } else { Sense::hover() },
        );
        if hand {
            pan.clone().on_hover_cursor(if pan.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        if pan.dragged() && self.motion_frame != Some(frame) {
            self.motion_frame = Some(frame);
            // Apply to the effective offset BEFORE ScrollArea lays out/paints.
            // Deferring from inside its closure used the previous frame's base,
            // making variable-speed drags alternately advance and recoil.
            self.pending_scroll =
                Some(self.pending_scroll.unwrap_or(self.scroll) - ui.input(|i| i.pointer.delta()));
            self.scroll_requested = true;
        }
        let manual = std::mem::take(&mut self.scroll_requested);
        let max = Vec2::from(self.layout.size) - self.viewport;
        // We already know this frame's overflow. Give egui the gutter only on
        // enabled axes; leave unused gutters blank instead of painting a bar.
        let horizontal = max.x > 0.5;
        let vertical = max.y > 0.5;
        let mut area = egui::ScrollArea::new([horizontal, vertical])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .max_width(if vertical {
                outer.width()
            } else {
                self.viewport.x
            })
            .max_height(if horizontal {
                outer.height()
            } else {
                self.viewport.y
            })
            .id_salt(("pdf-canvas", self.id))
            .auto_shrink([false, false])
            .content_margin(egui::Margin::ZERO)
            .animated(false)
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..Default::default()
            });
        if let Some(offset) = self.pending_scroll.take() {
            area = area.scroll_offset(Vec2::new(
                offset.x.clamp(0.0, max.x.max(0.0)),
                offset.y.clamp(0.0, max.y.max(0.0)),
            ));
        }
        let placements = self.layout.pages.clone();
        let size = self.layout.size;
        let mut plan = Vec::new();
        let mut clicked_link = None;
        let output = area.show_viewport(ui, |ui, viewport| {
            ui.shrink_clip_rect(paper_view);
            let origin = ui.min_rect().min;
            ui.set_min_size(size.into());
            for placement in &placements {
                let index = placement.page;
                let [left, top, right, bottom] = placement.rect;
                if bottom < viewport.top() - 300.0 || top > viewport.bottom() + 300.0 {
                    continue;
                }
                let rect = Rect::from_min_max(
                    origin + Vec2::new(left, top),
                    origin + Vec2::new(right, bottom),
                );
                let key = RenderKey {
                    page: index,
                    width: raster_width(self.pages[index], self.scale, ui.ctx().pixels_per_point()),
                };
                ui.painter().rect_filled(
                    rect.translate(Vec2::new(0.0, 2.0)).expand(1.0),
                    1.0,
                    Color32::from_black_alpha(12),
                );
                ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
                if let Some(cached) = self.cache.get_mut(&index) {
                    cached.touched = self.frame;
                    paint_texture(ui, cached.texture.id(), rect, self.view.rotation);
                }
                if !self.cache.get(&index).is_some_and(|c| c.key == key)
                    && !self.failures.contains_key(&key)
                {
                    plan.push(key);
                }
                if let Some(message) = self.failures.get(&key).cloned() {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(20.0)), |ui| {
                        ui.label(format!("第 {} 页渲染失败：{message}", index + 1));
                        if ui.button("重试此页").clicked() {
                            self.failures.remove(&key);
                            self.last_plan.clear();
                        }
                    });
                } else if !self.cache.contains_key(&index) {
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        format!("第 {} 页 · 正在渲染…", index + 1),
                        egui::FontId::proportional(14.0),
                        appearance::muted(ui),
                    );
                }
                let response = ui.interact(
                    rect,
                    ui.scope_id().with(("page", self.id, index)),
                    if hand {
                        Sense::hover()
                    } else {
                        Sense::click_and_drag()
                    },
                );
                let Some(cached) = self.cache.get(&index) else {
                    continue;
                };
                let text = cached.text.clone();
                let links = cached.links.clone();
                if self.original_canvas(ui, index, rect, &response, hand) {
                    continue;
                }
                if self.overlay_canvas(ui, index, rect, &response, hand) {
                    continue;
                }
                // Links are real keyboard/accessibility controls, not just hit boxes.
                if !hand {
                    for (link_index, link) in links.iter().enumerate() {
                        let link_rect = bounds_rect(rect, link.bounds, self.view.rotation);
                        if !link_rect.intersects(ui.clip_rect()) {
                            continue;
                        }
                        let label = match &link.target {
                            LinkTarget::Page(page) | LinkTarget::Destination(page, _) => {
                                format!("跳转至第 {} 页", page + 1)
                            }
                            LinkTarget::Uri(uri) => format!("打开链接 {uri}"),
                        };
                        let link_response = ui
                            .interact(
                                link_rect,
                                ui.scope_id().with(("link", self.id, index, link_index)),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(&label);
                        link_response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Link, true, &label)
                        });
                        if link_response.has_focus() {
                            ui.painter().rect_stroke(
                                link_rect,
                                2.0,
                                egui::Stroke::new(1.0, appearance::accent(ui)),
                                egui::StrokeKind::Outside,
                            );
                        }
                        if link_response.clicked()
                            || link_response.has_focus()
                                && ui.input_mut(|i| {
                                    i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                })
                        {
                            clicked_link = Some(link.target.clone());
                        }
                    }
                }
                if let Some(bounds) = self.selected_annotation_bounds(index) {
                    ui.painter().rect_stroke(
                        bounds_rect(rect, bounds, self.view.rotation).expand(2.0),
                        1.0,
                        egui::Stroke::new(1.0, appearance::accent(ui)),
                        egui::StrokeKind::Outside,
                    );
                }
                // Paint-only search and selection overlays never modify PDF annotations.
                for (match_index, item) in self
                    .search
                    .matches
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.page == index)
                {
                    let color = if self.search.active == Some(match_index) {
                        Color32::from_rgba_unmultiplied(235, 154, 44, 110)
                    } else {
                        Color32::from_rgba_unmultiplied(247, 209, 75, 85)
                    };
                    for bounds in &item.bounds {
                        paint_bounds(ui, rect, *bounds, self.view.rotation, color);
                    }
                }
                if text.is_err()
                    && response.clicked()
                    && let Some(point) = response.interact_pointer_pos()
                {
                    self.canvas_annotation_click(
                        index,
                        page_point(point, rect, self.view.rotation),
                    );
                }
                if let Ok(text) = &text {
                    if !hand
                        && response.drag_started()
                        && let Some(point) = ui.input(|i| i.pointer.press_origin())
                    {
                        let [x, y] = page_point(point, rect, self.view.rotation);
                        self.select_all = false;
                        self.selection = text
                            .nearest_character(x, y)
                            .filter(|(_, d)| *d < 0.0009)
                            .map(|(anchor, _)| TextRange {
                                anchor: TextPosition::glyph(index, anchor),
                                focus: TextPosition::glyph(index, anchor),
                            });
                        self.drag_text.active = self.selection.is_some();
                        if self.drag_text.active {
                            ui.ctx().request_repaint();
                        }
                    }
                    if response.double_clicked()
                        && let Some(point) = response.interact_pointer_pos()
                    {
                        let [x, y] = page_point(point, rect, self.view.rotation);
                        if let Some((character, _)) = text.nearest_character(x, y) {
                            let mut start = character;
                            let mut end = character;
                            while start > 0 && text.glyphs[start - 1].character.is_alphanumeric() {
                                start -= 1;
                            }
                            while end + 1 < text.glyphs.len()
                                && text.glyphs[end + 1].character.is_alphanumeric()
                            {
                                end += 1;
                            }
                            self.select_all = false;
                            self.selection = Some(TextRange {
                                anchor: TextPosition::glyph(index, start),
                                focus: TextPosition::glyph(index, end),
                            });
                        }
                    } else if response.clicked() {
                        if let Some(point) = response.interact_pointer_pos()
                            && self.canvas_annotation_click(
                                index,
                                page_point(point, rect, self.view.rotation),
                            )
                        {
                            continue;
                        }

                        self.selection = None;
                        self.select_all = false;
                        if let Some(point) = response.interact_pointer_pos() {
                            let [x, y] = page_point(point, rect, self.view.rotation);
                            clicked_link = links
                                .iter()
                                .find(|link| {
                                    x >= link.bounds[0]
                                        && x <= link.bounds[2]
                                        && y >= link.bounds[1]
                                        && y <= link.bounds[3]
                                })
                                .map(|l| l.target.clone());
                        }
                    }
                    let selected = if self.select_all {
                        Some(0..text.glyphs.len())
                    } else {
                        self.selection.and_then(|s| s.glyphs(index, text).ok())
                    };
                    if let Some(selected) = selected {
                        for glyph in &text.glyphs[selected] {
                            if let Some(bounds) = glyph.bounds {
                                paint_bounds(
                                    ui,
                                    rect,
                                    bounds,
                                    self.view.rotation,
                                    Color32::from_rgba_unmultiplied(45, 111, 190, 75),
                                );
                            }
                        }
                    }
                    if !hand {
                        response.clone().on_hover_cursor(egui::CursorIcon::Text);
                    }
                } else {
                    response
                        .clone()
                        .on_hover_text("此页文字提取失败，仍可阅读页面。");
                }
                if !hand && let Some(point) = response.hover_pos() {
                    let [x, y] = page_point(point, rect, self.view.rotation);
                    if let Some(link) = links.iter().find(|l| {
                        x >= l.bounds[0] && x <= l.bounds[2] && y >= l.bounds[1] && y <= l.bounds[3]
                    }) {
                        response
                            .clone()
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(match &link.target {
                                LinkTarget::Page(p) | LinkTarget::Destination(p, _) => {
                                    format!("跳转至第 {} 页", p + 1)
                                }
                                LinkTarget::Uri(uri) => uri.clone(),
                            });
                    }
                }
                response.context_menu(|ui| {
                    if ui
                        .add_enabled(
                            self.copy_allowed && (self.selection.is_some() || self.select_all),
                            egui::Button::new("复制  Ctrl+C"),
                        )
                        .clicked()
                    {
                        self.copy(ui.ctx());
                        ui.close();
                    }
                    if ui
                        .add_enabled(self.copy_allowed, egui::Button::new("全选文档文字  Ctrl+A"))
                        .clicked()
                    {
                        self.select_all = true;
                        self.selection = None;
                        ui.close();
                    }
                    if ui.button("适合整页  Ctrl+0").clicked() {
                        self.command(Command::FitPage, ui.ctx());
                        ui.close();
                    }
                    if ui.button("适合宽度  Ctrl+2").clicked() {
                        self.command(Command::FitWidth, ui.ctx());
                        ui.close();
                    }
                });
            }
            self.track_text_drag(ui, origin, viewport);
        });
        let next_scroll = output.state.clamped_offset();
        if self.view.mode == ReadingMode::Scroll
            && (manual || !programmatic && (next_scroll - self.scroll).length() > 0.5)
        {
            let previous = self.current_page;
            self.current_page = self
                .layout
                .pages
                .partition_point(|p| p.rect[1] <= next_scroll.y + 40.0)
                .saturating_sub(1)
                .min(self.pages.len() - 1);
            if previous != self.current_page {
                self.reveal_page = true;
                if !ui
                    .ctx()
                    .memory(|m| m.has_focus(egui::Id::unique(("page-number", self.id))))
                {
                    self.refresh_page_input();
                }
            }
        }
        self.scroll = next_scroll;
        if let Some(target) = clicked_link {
            match target {
                LinkTarget::Page(p) if p < self.pages.len() => self.go(p, true),
                LinkTarget::Destination(p, view) => self.go_to_destination(p, Some(view)),
                LinkTarget::Uri(uri) => {
                    if uri.starts_with("https://") || uri.starts_with("http://") {
                        self.external_url = Some(uri);
                    } else {
                        self.error = Some("此链接不是 HTTP/HTTPS 地址，未执行外部动作。".into());
                    }
                }
                _ => {}
            }
        }
        plan.sort_by_key(|k| k.page.abs_diff(self.current_page));
        if let Some(delay) = self
            .raster_settle_at
            .and_then(|t| t.checked_duration_since(Instant::now()))
        {
            ui.ctx().request_repaint_after(delay);
        } else if plan != self.last_plan {
            self.worker.render(self.id, &plan);
            self.last_plan = plan;
        }
        if self.pending_scroll.is_some() || programmatic {
            ui.ctx().request_repaint();
        }
    }
    pub(in crate::app) fn copy_status(&self) -> Option<String> {
        self.copy_progress
            .map(|(done, total)| format!("正在复制文字 {done}/{total} 页 · Esc 取消"))
    }
    pub(in crate::app) fn cache_bytes(&self) -> usize {
        self.cache.values().map(|p| p.bytes).sum::<usize>()
            + self.thumbnails.values().map(|p| p.bytes).sum::<usize>()
    }
    pub(in crate::app) fn oldest_cache(&self, active: bool) -> Option<(u64, usize, bool)> {
        let pages = self
            .cache
            .iter()
            .filter(|(p, _)| !active || **p != self.current_page)
            .map(|(p, c)| (c.touched, *p, false));
        pages
            .chain(self.thumbnails.iter().map(|(p, c)| (c.touched, *p, true)))
            .min_by_key(|c| c.0)
    }
    pub(in crate::app) fn evict(&mut self, page: usize, thumbnail: bool) {
        if thumbnail {
            self.thumbnails.remove(&page);
            self.thumb_plan.clear();
        } else {
            self.cache.remove(&page);
            self.last_plan.clear();
        }
    }
}
pub(super) fn page_point(point: Pos2, rect: Rect, rotation: u8) -> [f32; 2] {
    let p = (point - rect.min) / rect.size();
    reading::rotate_point([p.x, p.y], (4 - rotation) % 4)
}
pub(super) fn paint_texture(ui: &egui::Ui, texture: egui::TextureId, rect: Rect, rotation: u8) {
    let mut mesh = egui::Mesh::with_texture(texture);
    for ([x, y], position) in [
        ([0.0, 0.0], rect.left_top()),
        ([1.0, 0.0], rect.right_top()),
        ([1.0, 1.0], rect.right_bottom()),
        ([0.0, 1.0], rect.left_bottom()),
    ] {
        let [u, v] = reading::rotate_point([x, y], (4 - rotation) % 4);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: position,
            uv: Pos2::new(u, v),
            color: Color32::WHITE,
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    ui.painter().add(mesh);
}
fn paint_bounds(ui: &egui::Ui, page: Rect, bounds: [f32; 4], rotation: u8, color: Color32) {
    ui.painter().rect_filled(
        bounds_rect(page, bounds, rotation).intersect(page),
        0.0,
        color,
    );
}
fn bounds_rect(page: Rect, bounds: [f32; 4], rotation: u8) -> Rect {
    let [l, t, r, b] = reading::rotate_bounds(bounds, rotation);
    Rect::from_min_max(
        page.min + Vec2::new(l * page.width(), t * page.height()),
        page.min + Vec2::new(r * page.width(), b * page.height()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::reader::{interaction_tests::frame, tests::tab};

    #[test]
    fn scrollbar_gutters_are_outside_the_page_and_do_not_change_zoom_anchors() {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut tab = tab();
        let outer = Vec2::new(740., 660.);
        let scroll = ctx.style_of(egui::Theme::Light).spacing.scroll;
        let inner = outer - Vec2::splat(scroll.allocated_width());
        assert!(scroll.allocated_width() > scroll.bar_width);
        let pointer = Pos2::new(300., 260.);
        for (fit, zoom, horizontal, vertical) in [
            (FitMode::Width, 1., false, true),
            (FitMode::Width, 1.5, true, true),
            (FitMode::Width, 1., false, true),
            (FitMode::Page, 1., false, false),
        ] {
            tab.view.fit = fit;
            if fit == FitMode::Page {
                tab.view.mode = ReadingMode::Paginated;
            }
            let before = tab
                .layout
                .anchor((tab.scroll + pointer.to_vec2()).into(), 0);
            for pass in 0..3 {
                let mut events = vec![egui::Event::PointerMoved(pointer)];
                if pass == 0 && zoom > 1. {
                    events.push(egui::Event::Zoom(zoom));
                }
                let out = frame(&ctx, &mut tab, events, false);
                assert_eq!(tab.viewport, inner);
                if zoom > 1. {
                    let after = tab
                        .layout
                        .anchor((tab.scroll + pointer.to_vec2()).into(), 0);
                    assert!((before.x - after.x).abs() < 0.001);
                    assert!((before.y - after.y).abs() < 0.001);
                }
                let mut bars = (false, false);
                let mut painted = false;
                for shape in out.shapes {
                    if let egui::Shape::Rect(r) = shape.shape {
                        if r.fill == Color32::WHITE && r.rect.width() > 100. {
                            assert!(shape.clip_rect.max.x <= inner.x);
                            assert!(shape.clip_rect.max.y <= inner.y);
                            painted = true;
                        }
                        bars.0 |= r.rect.top() > inner.y && r.rect.bottom() == outer.y;
                        bars.1 |= r.rect.left() > inner.x && r.rect.right() == outer.x;
                    }
                }
                assert!(painted);
                assert_eq!(bars, (horizontal, vertical), "pass {pass}, {fit:?}, {zoom}");
            }
        }
    }
}
