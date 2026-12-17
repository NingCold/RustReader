use super::*;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct DragText {
    pub active: bool,
    turn: Option<(bool, f64)>,
}

impl ReaderTab {
    /// Scroll before painting. Once a drag starts on text, the canvas owns its
    /// endpoint even after the originating page has been scrolled out of view.
    pub(super) fn pan_text_drag(&mut self, ui: &egui::Ui, frame: u64, hand: bool) {
        if !self.drag_text.active {
            return;
        }
        if hand
            || self.selection.is_none()
            || !ui
                .input(|i| i.focused && (i.pointer.primary_down() || i.pointer.primary_released()))
        {
            self.drag_text = Default::default();
            return;
        }
        if self.motion_frame == Some(frame) || !ui.input(|i| i.pointer.primary_down()) {
            return;
        }
        self.motion_frame = Some(frame);
        let Some(p) = ui.input(|i| i.pointer.interact_pos()) else {
            return;
        };
        let rect = ui.max_rect();
        let edge = |p: f32, low: f32, high: f32| {
            let band = ((high - low) * 0.12).clamp(1.0, 40.0);
            ((p - high + band) / band).clamp(0.0, 1.0) - ((low + band - p) / band).clamp(0.0, 1.0)
        };
        let direction = Vec2::new(
            edge(p.x, rect.left(), rect.right()),
            edge(p.y, rect.top(), rect.bottom()),
        );
        let max = (Vec2::from(self.layout.size) - self.viewport).max(Vec2::ZERO);
        let dt = ui.input(|i| i.stable_dt.min(0.05));
        let offset = (self.scroll + direction * (dt * 900.0)).clamp(Vec2::ZERO, max);
        if (offset - self.scroll).length_sq() > 0.001 {
            self.pending_scroll = Some(offset);
            self.scroll_requested = true;
            self.drag_text.turn = None;
            ui.ctx().request_repaint();
        } else if self.view.mode == ReadingMode::Paginated && direction.y.abs() > 0.5 {
            // Pause before advancing a whole spread; a small movement near its
            // edge should still let the reader select the last line.
            let previous = direction.y < 0.0;
            let group = reading::spread(
                self.current_page,
                self.pages.len(),
                self.view.layout,
                self.view.cover,
            );
            let next = if previous {
                group[0].checked_sub(1)
            } else {
                (group[group.len() - 1] + 1 < self.pages.len())
                    .then_some(group[group.len() - 1] + 1)
            };
            if let Some(page) = next {
                let now = ui.input(|i| i.time);
                let since = self
                    .drag_text
                    .turn
                    .filter(|t| t.0 == previous)
                    .map_or(now, |t| t.1);
                if now - since >= 0.45 {
                    let selection = self.selection;
                    self.navigate(
                        ReadingAnchor {
                            page,
                            x: 0.0,
                            y: if previous { 1.0 } else { 0.0 },
                        },
                        false,
                    );
                    self.selection = selection;
                    self.drag_text.turn = Some((previous, now));
                    ui.ctx().request_repaint();
                } else {
                    self.drag_text.turn = Some((previous, since));
                    ui.ctx().request_repaint_after(Duration::from_secs_f64(
                        (0.45 - (now - since)).max(0.0),
                    ));
                }
            }
        } else {
            self.drag_text.turn = None;
        }
    }

    pub(super) fn track_text_drag(&mut self, ui: &egui::Ui, origin: Pos2, viewport: Rect) {
        if !self.drag_text.active {
            return;
        }
        if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
            let content = viewport.clamp(pointer - origin.to_vec2());
            let closest = self
                .layout
                .pages
                .iter()
                .map(|p| {
                    let [l, t, r, b] = p.rect;
                    (p.page, Rect::from_min_max(Pos2::new(l, t), Pos2::new(r, b)))
                })
                .min_by(|(_, a), (_, b)| {
                    a.distance_sq_to_pos(content)
                        .total_cmp(&b.distance_sq_to_pos(content))
                });
            if let Some((page, rect)) = closest {
                let [x, y] =
                    super::canvas::page_point(rect.clamp(content), rect, self.view.rotation);
                let cursor = self
                    .cache
                    .get(&page)
                    .and_then(|c| c.text.as_ref().ok())
                    .and_then(|t| t.nearest_character(x, y))
                    .map_or(TextCursor::Nearest([x, y]), |(i, _)| TextCursor::Glyph(i));
                let focus = TextPosition { page, cursor };
                if let Some(s) = &mut self.selection
                    && s.focus != focus
                {
                    s.focus = focus;
                    ui.ctx().request_repaint();
                }
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.drag_text = Default::default();
            if self.edit.mode == WorkspaceMode::Annotate
                && let Some(kind) = self
                    .edit
                    .tool
                    .filter(|k| *k != crate::editing::AnnotationKind::Note)
            {
                self.mark_selection(kind);
            }
        }
    }
}
