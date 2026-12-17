//! Monochrome vectors keep the command bar independent of font glyph coverage.
use super::{BarColors, Vec2, egui};
use egui::{Color32, Rect, Response, Stroke, Ui, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Glyph {
    Home,
    Menu,
    Settings,
    Plus,
    TabList,
    TabClose,
    Minimize,
    Maximize,
    Restore,
    WindowClose,
}

fn paint(ui: &Ui, glyph: Glyph, response: &Response, open: bool, caption: bool) {
    let p = ui.painter();
    let rect = response.rect;
    let close = glyph == Glyph::WindowClose;
    let colors = BarColors::for_ui(ui);
    let close_hot = close && (response.hovered() || response.is_pointer_button_down_on());
    let color = if close_hot {
        Color32::WHITE
    } else if response.hovered() || open {
        colors.ink
    } else {
        colors.secondary
    };
    let bounds = if caption { rect } else { rect.shrink(1.) };
    let radius = if caption { 0. } else { 7. };
    if response.is_pointer_button_down_on() || open {
        p.rect_filled(
            bounds,
            radius,
            if close {
                Color32::from_rgb(160, 48, 47)
            } else {
                colors.tab
            },
        );
    } else if response.hovered() {
        p.rect_filled(
            bounds,
            radius,
            if close {
                Color32::from_rgb(190, 53, 51)
            } else {
                colors.hover
            },
        );
    }
    if response.has_focus() {
        p.rect_stroke(
            bounds.shrink(1.),
            radius,
            Stroke::new(
                1.5,
                if close_hot {
                    Color32::WHITE
                } else {
                    colors.focus
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    let c = rect.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    let stroke = Stroke::new(if caption { 1.25 } else { 1.65 }, color);
    let line = |a, b, x, y| {
        p.line_segment([at(a, b), at(x, y)], stroke);
    };
    let path = |points: &[(f32, f32)], closed: bool| {
        let pts = points.iter().map(|&(x, y)| at(x, y)).collect();
        p.add(if closed {
            egui::Shape::closed_line(pts, stroke)
        } else {
            egui::Shape::line(pts, stroke)
        });
    };
    match glyph {
        Glyph::Home => {
            path(&[(-8., -1.5), (0., -8.), (8., -1.5)], false);
            path(
                &[
                    (-6., -3.),
                    (-6., 7.),
                    (-1.8, 7.),
                    (-1.8, 1.),
                    (1.8, 1.),
                    (1.8, 7.),
                    (6., 7.),
                    (6., -3.),
                ],
                false,
            );
        }
        Glyph::Menu => {
            for y in [-5., 0., 5.] {
                line(-7.5, y, 7.5, y);
            }
        }
        Glyph::Settings => {
            let mut teeth = Vec::with_capacity(32);
            for tooth in 0..8 {
                for (step, r) in [(-0.38, 5.7), (-0.21, 7.6), (0.21, 7.6), (0.38, 5.7)] {
                    let a = (tooth as f32 + step) * std::f32::consts::FRAC_PI_4;
                    teeth.push(c + vec2(a.cos() * r, a.sin() * r));
                }
            }
            p.add(egui::Shape::closed_line(teeth, stroke));
            p.circle_stroke(c, 2.45, stroke);
        }
        Glyph::TabClose | Glyph::WindowClose => {
            let r = if caption { 4.5 } else { 3.4 };
            line(-r, -r, r, r);
            line(-r, r, r, -r);
        }
        Glyph::Plus => {
            line(-5.6, 0., 5.6, 0.);
            line(0., -5.6, 0., 5.6);
        }
        Glyph::TabList => path(&[(-5., -2.), (0., 3.), (5., -2.)], false),
        Glyph::Minimize => line(-5., 0., 5., 0.),
        Glyph::Maximize => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::splat(9.5)),
                0.,
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        Glyph::Restore => {
            path(
                &[(-2.7, -3.), (-2.7, -5.), (5., -5.), (5., 2.7), (3., 2.7)],
                false,
            );
            p.rect_stroke(
                Rect::from_min_max(at(-5., -2.5), at(2.5, 5.)),
                0.,
                stroke,
                egui::StrokeKind::Middle,
            );
        }
    }
}

fn identify(ui: &Ui, response: Response, name: &str) -> Response {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    response.on_hover_text(name)
}

pub(super) fn icon_button(ui: &mut Ui, icon: Glyph, name: &str, size: Vec2) -> Response {
    let r = ui.add_sized(size, egui::Button::new("").frame(false));
    paint(ui, icon, &r, false, false);
    identify(ui, r, name)
}

pub(super) fn home_button(ui: &mut Ui, selected: bool) -> Response {
    let r = ui.add_sized(Vec2::splat(34.), egui::Button::new("").frame(false));
    paint(ui, Glyph::Home, &r, selected, false);
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, "主页")
    });
    r.on_hover_text("主页 · Alt+Home")
}

pub(super) fn icon_menu(
    ui: &mut Ui,
    icon: Glyph,
    name: &str,
    body: impl FnOnce(&mut Ui),
) -> Response {
    let (r, popup) = egui::containers::menu::MenuButton::from_button(
        egui::Button::new("")
            .min_size(Vec2::splat(34.))
            .frame(false),
    )
    .ui(ui, body);
    // Only paint the trigger. The popup keeps the user's real light/dark theme.
    paint(ui, icon, &r, popup.is_some(), false);
    identify(ui, r, name)
}

pub(super) fn caption_button(ui: &mut Ui, rect: Rect, icon: Glyph, name: &str) -> Response {
    let r = ui.place(
        rect,
        egui::Button::new("").min_size(rect.size()).frame(false),
    );
    paint(ui, icon, &r, false, true);
    identify(ui, r, name)
}
