//! Keep shell actions on the native event loop, including the ordinary close request.
use super::{Glyph, egui, glyphs};
use egui::{PointerButton, Rect, Ui, ViewportCommand};

const BUTTON_WIDTH: f32 = 44.;
pub(super) const BUTTONS_WIDTH: f32 = 3. * BUTTON_WIDTH;

pub(super) fn caption_drag(ui: &mut Ui, rect: Rect) {
    let drag = ui.interact(
        rect,
        ui.scope_id().with("caption-drag"),
        egui::Sense::CLICK | egui::Sense::DRAG,
    );
    if drag.double_clicked_by(PointerButton::Primary) {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if drag.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

pub(super) fn caption_buttons(ui: &mut Ui, rect: Rect) {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    for (i, (glyph, name, command)) in [
        (Glyph::Minimize, "最小化", ViewportCommand::Minimized(true)),
        (
            if maximized {
                Glyph::Restore
            } else {
                Glyph::Maximize
            },
            if maximized {
                "还原窗口"
            } else {
                "最大化"
            },
            ViewportCommand::Maximized(!maximized),
        ),
        (Glyph::WindowClose, "关闭窗口", ViewportCommand::Close),
    ]
    .into_iter()
    .enumerate()
    {
        let x = rect.left() + i as f32 * BUTTON_WIDTH;
        let slot = Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2(x + BUTTON_WIDTH, rect.bottom()),
        );
        if glyphs::caption_button(ui, slot, glyph, name).clicked() {
            ui.ctx().send_viewport_cmd(command);
        }
    }
}

#[cfg(windows)]
impl super::RustReaderApp {
    pub(in crate::app) fn window_resize_edges(ui: &mut Ui) {
        use egui::{CursorIcon as C, viewport::ResizeDirection as D};
        if ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let screen = ui.ctx().content_rect();
        let (x, y, r, b) = (screen.left(), screen.top(), screen.right(), screen.bottom());
        let edge = 4.;
        let corner = 7.;
        for (direction, cursor, x1, y1, x2, y2) in [
            (D::NorthWest, C::ResizeNwSe, x, y, x + corner, y + corner),
            (D::NorthEast, C::ResizeNeSw, r - corner, y, r, y + corner),
            (D::SouthWest, C::ResizeNeSw, x, b - corner, x + corner, b),
            (D::SouthEast, C::ResizeNwSe, r - corner, b - corner, r, b),
            (
                D::North,
                C::ResizeVertical,
                x + corner,
                y,
                r - corner,
                y + edge,
            ),
            (
                D::South,
                C::ResizeVertical,
                x + corner,
                b - edge,
                r - corner,
                b,
            ),
            (
                D::West,
                C::ResizeHorizontal,
                x,
                y + corner,
                x + edge,
                b - corner,
            ),
            (
                D::East,
                C::ResizeHorizontal,
                r - edge,
                y + corner,
                r,
                b - corner,
            ),
        ] {
            let id = ui.scope_id().with(("window-edge", direction as u8));
            let rect = Rect::from_min_max(egui::pos2(x1, y1), egui::pos2(x2, y2));
            let response = ui
                .interact(rect, id, egui::Sense::DRAG)
                .on_hover_cursor(cursor);
            if response.drag_started_by(PointerButton::Primary) {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::BeginResize(direction));
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use egui::{Event, Pos2, RawInput, Vec2, ViewportId, pos2};

    fn frame(ctx: &egui::Context, maximized: bool, events: Vec<Event>) -> Vec<ViewportCommand> {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(640., 480.));
        let mut input = RawInput {
            screen_rect: Some(rect),
            events,
            ..Default::default()
        };
        input
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .maximized = Some(maximized);
        let mut result = ctx.run_ui(input, |ui| {
            egui::Panel::top("caption-test")
                .exact_size(48.)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    let bar = ui.max_rect();
                    caption_drag(ui, bar);
                    caption_buttons(ui, bar.split_left_right_at_x(bar.right() - BUTTONS_WIDTH).1);
                });
            super::super::RustReaderApp::window_resize_edges(ui);
        });
        result.textures_delta.clear();
        result.viewport_output[&ViewportId::ROOT].commands.clone()
    }
    fn press(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn narrow_window_caption_routes_native_commands_without_stealing_double_clicks() {
        for (x, maximized, expected) in [
            (530., false, ViewportCommand::Minimized(true)),
            (574., false, ViewportCommand::Maximized(true)),
            (574., true, ViewportCommand::Maximized(false)),
            (619., false, ViewportCommand::Close),
        ] {
            let ctx = egui::Context::default();
            let p = pos2(x, 24.);
            frame(&ctx, maximized, vec![]);
            frame(
                &ctx,
                maximized,
                vec![Event::PointerMoved(p), press(p, true)],
            );
            assert!(
                frame(&ctx, maximized, vec![press(p, false)]).contains(&expected),
                "at {p:?}: expected {expected:?}"
            );
        }
        let ctx = egui::Context::default();
        let p = pos2(320., 24.);
        frame(&ctx, false, vec![]);
        for _ in 0..2 {
            frame(&ctx, false, vec![Event::PointerMoved(p), press(p, true)]);
            let cmds = frame(&ctx, false, vec![press(p, false)]);
            if cmds.contains(&ViewportCommand::Maximized(true)) {
                return;
            }
        }
        panic!("double click on free caption did not maximize");
    }

    #[test]
    fn custom_caption_drags_and_only_restored_edges_resize() {
        let ctx = egui::Context::default();
        let p = pos2(320., 24.);
        frame(&ctx, false, vec![]);
        frame(&ctx, false, vec![Event::PointerMoved(p), press(p, true)]);
        assert!(
            frame(
                &ctx,
                false,
                vec![Event::PointerMoved(p + Vec2::new(28., 0.))]
            )
            .contains(&ViewportCommand::StartDrag)
        );
        for max in [false, true] {
            let ctx = egui::Context::default();
            let p = pos2(638., 478.);
            frame(&ctx, max, vec![]);
            let cmds = frame(&ctx, max, vec![Event::PointerMoved(p), press(p, true)]);
            assert_eq!(
                cmds.contains(&ViewportCommand::BeginResize(
                    egui::viewport::ResizeDirection::SouthEast
                )),
                !max
            );
        }
    }
}
