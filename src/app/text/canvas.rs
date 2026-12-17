//! Continuous reading in source coordinates. Only shape paragraphs that can
//! be seen, including the one under the leading edge of the viewport.
mod layout;
mod pictures;
#[cfg(test)]
mod tests;
mod typeset;

use super::{Content, TextStyle};
use crate::flow::{Block, Book, Pos};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

struct Paper {
    background: Color32,
    ink: Color32,
    link: Color32,
    hit: Color32,
    selection: Color32,
}

impl Paper {
    fn new(paper: u8) -> Self {
        if paper == 2 {
            Self {
                background: Color32::from_rgb(33, 36, 40),
                ink: Color32::from_rgb(231, 230, 224),
                link: Color32::from_rgb(168, 204, 245),
                hit: Color32::from_rgb(112, 83, 30),
                selection: Color32::from_rgb(54, 82, 116),
            }
        } else {
            let warm = paper == 1;
            Self {
                background: if warm {
                    Color32::from_rgb(248, 242, 228)
                } else {
                    Color32::WHITE
                },
                ink: if warm {
                    Color32::from_rgb(55, 45, 34)
                } else {
                    Color32::from_rgb(28, 31, 35)
                },
                link: Color32::from_rgb(40, 78, 123),
                hit: Color32::from_rgb(255, 224, 136),
                selection: Color32::from_rgb(193, 219, 242),
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Action {
    Link(Pos),
    Note,
    Copy,
}

#[derive(Default)]
pub(super) struct Canvas {
    /// An exact target (even mid-line) until the reader scrolls. The actual
    /// visible row can start earlier because of wrapping or EOF backfill.
    pub(super) top: Pos,
    pub(super) selection: Option<(Pos, Pos)>,
    first: Option<(Pos, f32)>,
    layout: Option<(Vec2, TextStyle, f32)>,
    pending: f32,
    drag: Option<Pos>,
    // A restored note also has a selection; only a fresh drag needs a menu.
    pub(super) show_actions: bool,
    grab: f32,
    pictures: pictures::Pictures,
}

impl Canvas {
    pub(super) fn jump(&mut self, pos: Pos) {
        self.top = pos;
        self.first = None;
        self.selection = None;
        self.show_actions = false;
        self.pending = 0.;
        self.drag = None;
    }

    pub(super) fn scroll(&mut self, points: f32) {
        self.pending += points;
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        doc: &Content,
        style: &TextStyle,
        hit: Option<(Pos, Pos)>,
    ) -> Option<Action> {
        let paper = Paper::new(style.paper);
        let rect = ui.available_rect_before_wrap();
        let book = &doc.book;
        ui.painter().rect_filled(rect, 0., paper.background);
        if book.blocks.is_empty() || rect.height() < 90. || rect.width() < 60. {
            return None;
        }
        let margin = (rect.width() * 0.065).clamp(18., 54.);
        let width = style.width.min(rect.width() - 2. * margin);
        let viewport = Rect::from_min_max(
            pos2(rect.center().x - width * 0.5, rect.top() + 20.),
            pos2(rect.center().x + width * 0.5, rect.bottom() - 60.),
        );
        let mut content = rect;
        content.max.x -= 12.;
        let response = ui.allocate_rect(content, Sense::click_and_drag());
        if response.contains_pointer() {
            self.scroll(ui.input_mut(|i| {
                if i.modifiers.ctrl || i.modifiers.command {
                    return 0.;
                }
                -std::mem::take(&mut i.smooth_scroll_delta.y)
            }));
        }
        let typesetter = typeset::Typesetter::new(ui, style, viewport.size(), &paper);
        let delta = std::mem::take(&mut self.pending);
        let scale = ui.pixels_per_point();
        // Reflow from the exact source target. Reusing the old row offset
        // would lose a line when the reader reduces the font size.
        if self.layout.as_ref().is_none_or(|(size, last, ppp)| {
            *size != viewport.size() || last != style || *ppp != scale
        }) {
            self.first = None;
            self.layout = Some((viewport.size(), style.clone(), scale));
        }
        let (anchor, offset) = self.first.unwrap_or((self.top, 0.));
        let page = layout::Page::layout(ui, book, &typesetter, anchor, offset + delta);
        self.first = Some(page.first);
        if delta > 0. && page.at_end && page.first.0 != Pos::default() {
            self.top = doc.at(1.);
        } else if delta != 0. {
            self.top = page.first.0;
        }
        let mut action = self.gestures(ui, &response, book, viewport, &page);
        self.pictures.prepare(ui.ctx(), &page);
        let painter = ui.painter().with_clip_rect(viewport.expand2(vec2(6., 0.)));
        let mut selected = None;
        for item in &page.items {
            if let Some(image) = &book.blocks[item.index].image {
                let position = pos2(
                    viewport.center().x - item.image_size.x * 0.5,
                    viewport.top() + item.y,
                );
                self.pictures.paint(
                    &painter,
                    item.index,
                    image,
                    Rect::from_min_size(position, item.image_size),
                    paper.ink,
                );
            } else if let Some(last) =
                item.paint(&painter, viewport.min, &paper, hit, self.selection)
            {
                selected = Some(last);
            }
        }
        self.scrollbar(ui, rect, doc, &page, paper.ink);
        if self.selection.is_some() {
            response.context_menu(|ui| {
                if let Some(choice) = selection_actions(ui) {
                    action = Some(choice);
                    ui.close();
                }
            });
            if let Some(last) = selected
                && self.show_actions
                && !response.context_menu_opened()
                && self.drag.is_none()
            {
                let y = if last.bottom() + 52. <= viewport.bottom() {
                    last.bottom() + 5.
                } else {
                    last.top() - 52.
                };
                let pos = pos2(last.center().x - 68., y);
                let choice = egui::Area::new(ui.make_persistent_id("passage-actions"))
                    .fixed_pos(pos)
                    .constrain_to(content)
                    .order(egui::Order::Foreground)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style())
                            .show(ui, |ui| ui.horizontal(selection_actions).inner)
                            .inner
                    })
                    .inner;
                action = choice.or(action);
            }
        }
        action
    }

    fn gestures(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        book: &Book,
        viewport: Rect,
        page: &layout::Page,
    ) -> Option<Action> {
        let cursor = |p: Pos2| page.cursor(book, p - viewport.min);
        if let Some(point) = response.hover_pos()
            && viewport.contains(point)
        {
            ui.ctx().set_cursor_icon(if cursor(point).1.is_some() {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::Text
            });
        }
        if response.clicked() {
            self.selection = None;
            return response
                .interact_pointer_pos()
                .and_then(|p| cursor(p).1)
                .map(Action::Link);
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.show_actions = true;
            self.drag = ui.input(|i| i.pointer.press_origin()).map(|p| cursor(p).0);
            self.selection = None;
        }
        if let Some(start) = self.drag
            && let Some(p) = response.interact_pointer_pos()
        {
            let end = cursor(p).0;
            self.selection = (start != end).then(|| (start.min(end), start.max(end)));
            if response.dragged() && (p.y < viewport.top() || p.y > viewport.bottom()) {
                let dy = p.y - p.y.clamp(viewport.top(), viewport.bottom());
                self.scroll(dy.clamp(-18., 18.));
                ui.ctx().request_repaint();
            }
        }
        if !response.dragged() {
            self.drag = None;
        }
        None
    }

    // The track uses source offsets; no paragraph is shaped to estimate
    // scroll range. Hovering only changes thumb width, not the text column.
    fn scrollbar(&mut self, ui: &Ui, rect: Rect, doc: &Content, page: &layout::Page, ink: Color32) {
        let start = doc.progress(page.first.0);
        let end = if page.at_end {
            1.
        } else {
            doc.progress(page.end)
        };
        if page.at_end && page.first.0 == Pos::default() && page.first.1 < 0.01 {
            return;
        }
        let span = (end - start).clamp(0., 0.96);
        let track = Rect::from_min_max(
            pos2(rect.right() - 12., rect.top() + 2.),
            rect.right_bottom() - vec2(0., 2.),
        );
        let response = ui.interact(
            track,
            ui.make_persistent_id("chapter-scroll"),
            Sense::click_and_drag(),
        );
        let active = response.hovered() || response.dragged();
        let h = (track.height() * span).max(24.);
        let range = track.height() - h;
        let y = track.top()
            + range
                * if page.at_end {
                    1.
                } else {
                    (start / (1. - span)).min(1.)
                };
        let width = if active { 8. } else { 4. };
        let thumb = Rect::from_min_size(pos2(track.right() - width - 2., y), vec2(width, h));
        ui.painter().rect_filled(
            thumb,
            4.,
            ink.gamma_multiply(if active { 0.55 } else { 0.28 }),
        );
        if response.drag_started() || response.clicked() {
            self.grab = ui
                .input(|i| i.pointer.press_origin())
                .filter(|p| (y..=y + h).contains(&p.y))
                .map_or(h * 0.5, |p| p.y - y);
        }
        if (response.dragged() || response.clicked())
            && let Some(p) = response.interact_pointer_pos()
        {
            let ratio = ((p.y - track.top() - self.grab) / range).clamp(0., 1.);
            self.jump(doc.at(if ratio == 1. { 1. } else { ratio * (1. - span) }));
            ui.ctx().request_repaint();
        }
    }
}

fn selection_actions(ui: &mut Ui) -> Option<Action> {
    if ui.button("复制").clicked() {
        Some(Action::Copy)
    } else if ui.button("记笔记").clicked() {
        Some(Action::Note)
    } else {
        None
    }
}
