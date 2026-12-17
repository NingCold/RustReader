//! Plain application data. No native PDF handles cross this boundary.

use serde::{Deserialize, Serialize};

pub(crate) const PAGE_MARGIN: f32 = 24.0;
pub(crate) const PAGE_GAP: f32 = 20.0;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Glyph {
    pub character: char,
    /// Normalized displayed-page coordinates, top-left origin, after crop/rotation.
    pub bounds: Option<[f32; 4]>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PageText {
    pub glyphs: Vec<Glyph>,
}

impl PageText {
    pub fn selected_text(&self, anchor: usize, focus: usize) -> String {
        let start = anchor.min(focus);
        let end = anchor.max(focus).saturating_add(1).min(self.glyphs.len());
        self.glyphs
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .map(|glyph| glyph.character)
            .collect::<String>()
            .replace("\r\n", "\n")
    }

    pub fn nearest_character(&self, x: f32, y: f32) -> Option<(usize, f32)> {
        self.glyphs
            .iter()
            .enumerate()
            .filter_map(|(index, glyph)| {
                let [left, top, right, bottom] = glyph.bounds?;
                if right <= left || bottom <= top || glyph.character.is_control() {
                    return None;
                }
                let dx = (left - x).max(0.0).max(x - right);
                let dy = (top - y).max(0.0).max(y - bottom);
                Some((index, dx * dx + dy * dy))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct RenderKey {
    pub page: usize,
    pub width: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Selection {
    pub page: usize,
    pub anchor: usize,
    pub focus: usize,
}

/// The pointer can reach a new page before its pixels or text have arrived.
/// Store its page-local coordinates so subsequent rendering and copying agree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextCursor {
    Glyph(usize),
    Nearest([f32; 2]),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextPosition {
    pub page: usize,
    pub cursor: TextCursor,
}
impl TextPosition {
    pub fn glyph(page: usize, index: usize) -> Self {
        Self {
            page,
            cursor: TextCursor::Glyph(index),
        }
    }
    fn index(self, text: &PageText) -> Result<usize, &'static str> {
        match self.cursor {
            TextCursor::Glyph(i) if i < text.glyphs.len() => Ok(i),
            TextCursor::Glyph(_) => Err("选区已不在当前文字层中。"),
            TextCursor::Nearest([x, y]) => text
                .nearest_character(x, y)
                .map(|(i, _)| i)
                .ok_or("无法定位选区端点。"),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextRange {
    pub anchor: TextPosition,
    pub focus: TextPosition,
}
impl TextRange {
    pub fn pages(self) -> std::ops::RangeInclusive<usize> {
        self.anchor.page.min(self.focus.page)..=self.anchor.page.max(self.focus.page)
    }
    /// Both the highlight and the clipboard use this exact document-ordered slice.
    pub fn glyphs(
        self,
        page: usize,
        text: &PageText,
    ) -> Result<std::ops::Range<usize>, &'static str> {
        let len = text.glyphs.len();
        if len == 0 || !self.pages().contains(&page) {
            return Ok(0..0);
        }
        let (first, last) = if self.anchor.page <= self.focus.page {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        };
        let start = if page == first.page {
            first.index(text)?
        } else {
            0
        };
        let end = if page == last.page {
            last.index(text)?
        } else {
            len - 1
        };
        Ok(start.min(end)..start.max(end) + 1)
    }
    pub fn single_page(self) -> Option<Selection> {
        match (self.anchor.cursor, self.focus.cursor) {
            (TextCursor::Glyph(anchor), TextCursor::Glyph(focus))
                if self.anchor.page == self.focus.page =>
            {
                Some(Selection {
                    page: self.anchor.page,
                    anchor,
                    focus,
                })
            }
            _ => None,
        }
    }
}

/// Raw wheel input is consumed once per rendered frame, not once per egui
/// layout pass. Smoothed zoom_delta() can advance on discarded layout passes.
#[derive(Default)]
pub(crate) struct ZoomInput {
    last_frame: Option<u64>,
}

impl ZoomInput {
    pub fn delta(
        &mut self,
        frame: u64,
        events: &[eframe::egui::Event],
        viewport_height: f32,
    ) -> f32 {
        use eframe::egui::{Event, MouseWheelUnit};
        if self.last_frame == Some(frame) {
            return 1.0;
        }
        self.last_frame = Some(frame);
        let mut logarithm = 0.0;
        for event in events {
            match event {
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    ..
                } if modifiers.ctrl || modifiers.command => {
                    let points = delta.y
                        * match unit {
                            MouseWheelUnit::Point => 1.0,
                            MouseWheelUnit::Line => 40.0,
                            MouseWheelUnit::Page => viewport_height,
                        };
                    logarithm += points * 0.0015;
                }
                Event::Zoom(factor) if *factor > 0.0 => logarithm += factor.ln(),
                _ => {}
            }
        }
        logarithm.clamp(-2.0, 2.0).exp()
    }
}

/// Keep the same page-local point, accounting for fixed inter-page gaps.
pub(crate) fn zoom_scroll(
    pages: &[PageSize],
    old: f32,
    new: f32,
    scroll: [f32; 2],
    anchor: [f32; 2],
    viewport: [f32; 2],
) -> [f32; 2] {
    let ratio = new / old;
    let mut old_top = PAGE_MARGIN;
    let mut new_top = PAGE_MARGIN;
    let widest = pages.iter().map(|page| page.width).fold(1.0, f32::max);
    for (index, page) in pages.iter().enumerate() {
        if scroll[1] + anchor[1] <= old_top + page.height * old || index + 1 == pages.len() {
            let old_left =
                ((widest * old + PAGE_MARGIN * 2.0).max(viewport[0]) - page.width * old) * 0.5;
            let new_left =
                ((widest * new + PAGE_MARGIN * 2.0).max(viewport[0]) - page.width * new) * 0.5;
            let max_x = (widest * new + PAGE_MARGIN * 2.0 - viewport[0]).max(0.0);
            let total_height = PAGE_MARGIN
                + pages
                    .iter()
                    .map(|page| page.height * new + PAGE_GAP)
                    .sum::<f32>();
            let max_y = (total_height - viewport[1]).max(0.0);
            return [
                (new_left + (scroll[0] + anchor[0] - old_left) * ratio - anchor[0])
                    .clamp(0.0, max_x),
                (new_top + (scroll[1] + anchor[1] - old_top) * ratio - anchor[1]).clamp(0.0, max_y),
            ];
        }
        old_top += page.height * old + PAGE_GAP;
        new_top += page.height * new + PAGE_GAP;
    }
    scroll
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_anchor_without_scaling_gaps() {
        let pages = [PageSize {
            width: 600.0,
            height: 600.0,
        }; 3];
        assert_eq!(
            zoom_scroll(
                &pages,
                1.0,
                2.0,
                [0.0, 700.0],
                [500.0, 100.0],
                [1000.0, 700.0]
            ),
            [124.0, 1456.0]
        );
    }

    #[test]
    fn zoom_anchor_matches_actual_scroll_area_layout() {
        use eframe::egui::{self, Pos2, Rect, Vec2};
        let context = egui::Context::default();
        context.all_styles_mut(|style| {
            style.spacing.scroll.floating = true;
            style.spacing.scroll.floating_allocated_width = 0.0;
        });
        let pages = [
            PageSize {
                width: 600.0,
                height: 800.0,
            },
            PageSize {
                width: 842.0,
                height: 595.0,
            },
        ];
        let mut scale = 2.0;
        let mut scroll = Vec2::new(280.0, 200.0);
        let anchor = Vec2::new(500.0, 350.0);
        let mut previous = None;
        for index in 0..40 {
            let new_scale = if index < 3 {
                scale
            } else if index < 22 {
                scale * 1.015
            } else {
                scale / 1.015
            };
            let mut at_pointer = Vec2::ZERO;
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 760.0))),
                    time: Some(index as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let width = ui.available_width();
                        let pending = zoom_scroll(
                            &pages,
                            scale,
                            new_scale,
                            [scroll.x, scroll.y],
                            [anchor.x, anchor.y],
                            [width, ui.available_height()],
                        );
                        let viewport_min = ui.max_rect().min;
                        let content_width = (842.0 * new_scale + PAGE_MARGIN * 2.0).max(width);
                        let result = egui::ScrollArea::both()
                            .scroll_offset(Vec2::from(pending))
                            .auto_shrink([false, false])
                            .content_margin(egui::Margin::ZERO)
                            .animated(false)
                            .show_viewport(ui, |ui, _| {
                                let origin = ui.min_rect().min;
                                ui.set_min_size(Vec2::new(content_width, 2000.0 * new_scale));
                                let left = origin.x + (content_width - 600.0 * new_scale) * 0.5;
                                at_pointer = Vec2::new(
                                    (viewport_min.x + anchor.x - left) / new_scale,
                                    (viewport_min.y + anchor.y - origin.y - PAGE_MARGIN)
                                        / new_scale,
                                );
                            });
                        scroll = result.state.clamped_offset();
                    });
                },
            );
            output.textures_delta.clear();
            if index >= 3
                && let Some(old) = previous
            {
                assert!(
                    (at_pointer - old).length() < 1.1,
                    "frame {index}: anchor {old:?} -> {at_pointer:?}"
                );
            }
            previous = Some(at_pointer);
            scale = new_scale;
        }
    }

    #[test]
    fn ctrl_wheel_is_exposed_as_document_zoom() {
        use eframe::egui;
        let context = egui::Context::default();
        let mut factor = 1.0;
        let input = egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 60.0),
                    modifiers: egui::Modifiers::CTRL,
                    source: egui::MouseWheelSource::Unknown,
                    phase: egui::TouchPhase::Move,
                },
            ],
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| {
            factor = ui.input(|input| input.zoom_delta());
        });
        output.textures_delta.clear();
        assert!(factor > 1.0);
    }

    #[test]
    fn zoom_input_is_applied_once_even_during_layout_repass() {
        use eframe::egui;
        let context = egui::Context::default();
        let mut factors = Vec::new();
        let mut input = ZoomInput::default();
        let mut output = context.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, 60.0),
                        modifiers: egui::Modifiers::CTRL,
                        source: egui::MouseWheelSource::Unknown,
                        phase: egui::TouchPhase::Move,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                let frame = context.cumulative_frame_nr();
                factors.push(ui.input(|i| input.delta(frame, &i.events, 760.0)));
                if factors.len() == 1 {
                    ui.ctx().request_discard("probe layout second pass");
                }
            },
        );
        output.textures_delta.clear();
        assert!(factors.len() > 1);
        assert!((factors.iter().product::<f32>() - (60.0f32 * 0.0015).exp()).abs() < 0.0001);
        assert_eq!(
            factors.iter().filter(|f| (**f - 1.0).abs() > 0.001).count(),
            1
        );
    }

    #[test]
    fn zoom_out_clamps_before_drawing_instead_of_snapping_next_frame() {
        let pages = [PageSize {
            width: 600.0,
            height: 800.0,
        }];
        let offset = zoom_scroll(
            &pages,
            2.0,
            0.5,
            [248.0, 924.0],
            [940.0, 600.0],
            [1000.0, 700.0],
        );
        assert_eq!(offset, [0.0, 0.0]);
    }

    #[test]
    fn chinese_selection_is_unicode_and_direction_independent() {
        let text = PageText {
            glyphs: "中文选择\r\n复制，PDF 123。"
                .chars()
                .map(|character| Glyph {
                    character,
                    bounds: None,
                })
                .collect(),
        };
        assert_eq!(text.selected_text(7, 0), "中文选择\n复制");
        assert_eq!(text.selected_text(0, 7), "中文选择\n复制");
        assert_eq!(text.selected_text(100, 110), "");
    }

    #[test]
    fn hit_test_uses_geometry_not_utf8_byte_offsets() {
        let text = PageText {
            glyphs: vec![
                Glyph {
                    character: '中',
                    bounds: Some([0.1, 0.2, 0.2, 0.3]),
                },
                Glyph {
                    character: '文',
                    bounds: Some([0.2, 0.2, 0.3, 0.3]),
                },
                Glyph {
                    character: '\n',
                    bounds: None,
                },
            ],
        };
        assert_eq!(text.nearest_character(0.25, 0.25), Some((1, 0.0)));
        assert_eq!(text.selected_text(0, 1), "中文");
    }
}
