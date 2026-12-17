//! Match the text reader's header: named tabs, then a dedicated collapse button.
use crate::app::workspace::{self, Side};
use crate::reading::{SidebarView, ToolView};
use eframe::egui::Ui;

pub(super) fn navigation(ui: &mut Ui, active: SidebarView) -> (Option<SidebarView>, bool) {
    switch(
        ui,
        Side::Left,
        active,
        [
            (SidebarView::Outline, "目录"),
            (SidebarView::Pages, "页面"),
            (SidebarView::Bookmarks, "书签"),
        ],
    )
}

pub(super) fn tools(ui: &mut Ui, active: ToolView) -> (Option<ToolView>, bool) {
    switch(
        ui,
        Side::Right,
        active,
        [
            (ToolView::Search, "搜索"),
            (ToolView::Notes, "笔记"),
            (ToolView::Annotations, "批注"),
        ],
    )
}

fn switch<T: Copy + PartialEq>(
    ui: &mut Ui,
    side: Side,
    active: T,
    tabs: [(T, &str); 3],
) -> (Option<T>, bool) {
    let result = ui
        .horizontal(|ui| {
            if ui.available_width() < 208. {
                ui.spacing_mut().button_padding.x = 5.;
                ui.spacing_mut().item_spacing.x = 3.;
            }
            let mut clicked = None;
            for (kind, title) in tabs {
                if ui.selectable_label(active == kind, title).clicked() {
                    clicked = Some(kind);
                }
            }
            (clicked, workspace::collapse(ui, side))
        })
        .inner;
    ui.separator();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{appearance, reader::interaction_tests::button};
    use eframe::egui::{self, Event, Pos2, Rect, vec2};

    #[test]
    fn top_labels_fit_narrow_panels_and_switch_in_reading_order() {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let frame = |events| {
            let mut clicked = (None, None);
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(176., 128.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    clicked.0 = navigation(ui, SidebarView::Outline).0;
                    clicked.1 = tools(ui, ToolView::Notes).0;
                    assert!(ui.min_rect().width() <= 177.);
                },
            );
            out.textures_delta.clear();
            (clicked, out)
        };
        let (_, out) = frame(vec![]);
        let label = |title: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == title => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {title}"))
        };
        for row in [["目录", "页面", "书签"], ["搜索", "笔记", "批注"]] {
            assert!(label(row[0]).x < label(row[1]).x && label(row[1]).x < label(row[2]).x);
        }
        for (name, expected) in [
            ("目录", (Some(SidebarView::Outline), None)),
            ("页面", (Some(SidebarView::Pages), None)),
            ("书签", (Some(SidebarView::Bookmarks), None)),
            ("搜索", (None, Some(ToolView::Search))),
            ("笔记", (None, Some(ToolView::Notes))),
            ("批注", (None, Some(ToolView::Annotations))),
        ] {
            let pos = label(name);
            frame(vec![Event::PointerMoved(pos), button(pos, true)]);
            assert_eq!(frame(vec![button(pos, false)]).0, expected);
        }
    }
}
