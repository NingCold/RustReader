//! Quiet reading surfaces. PDF pages and thumbnails keep their source colors.

use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
mod fonts;
pub(super) use fonts::{ActiveFonts, FontChoice, UiFonts};

const INK: Color32 = Color32::from_rgb(24, 26, 28);
const MUTED: Color32 = Color32::from_rgb(80, 85, 92);
const ACCENT: Color32 = Color32::from_rgb(40, 78, 123);
const SELECTED: Color32 = Color32::from_rgb(228, 235, 242);
const BORDER: Color32 = Color32::from_rgb(217, 220, 223);
const CHROME: Color32 = Color32::from_rgb(244, 245, 246);
const CANVAS: Color32 = Color32::from_rgb(248, 249, 250);

pub(super) fn install(context: &egui::Context) {
    context.set_theme(egui::ThemePreference::System);
    context.all_styles_mut(|style| {
        style.animation_time = 0.0;
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.interact_size.y = 32.0;
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.window_margin = egui::Margin::same(16);
        // Keep egui's expanding thumb, but reserve its entire hit area plus
        // a gap. Hovering a bar must never cover or steal clicks from a row.
        let scroll = &mut style.spacing.scroll;
        scroll.floating = true;
        scroll.foreground_color = true;
        scroll.floating_width = 4.;
        scroll.bar_width = 8.;
        scroll.floating_allocated_width = scroll.bar_width + 4.;
        scroll.handle_min_length = 24.;
        scroll.dormant_handle_opacity = 0.28;
        scroll.active_handle_opacity = 0.48;
        scroll.interact_handle_opacity = 0.68;
        for (role, size) in [
            (egui::TextStyle::Body, 14.0),
            (egui::TextStyle::Button, 14.0),
            (egui::TextStyle::Small, 13.0),
            (egui::TextStyle::Heading, 22.0),
        ] {
            style
                .text_styles
                .insert(role, egui::FontId::proportional(size));
        }
    });
    context.all_styles_mut(|style| {
        let v = &mut style.visuals;
        let dark = v.dark_mode;
        let (ink, muted, accent, selected, border, chrome, surface, control, field, hover) = if dark
        {
            (
                Color32::from_rgb(240, 241, 242),
                Color32::from_rgb(185, 190, 195),
                Color32::from_rgb(174, 203, 240),
                Color32::from_rgb(54, 75, 100),
                Color32::from_rgb(67, 77, 91),
                Color32::from_rgb(40, 44, 48),
                Color32::from_rgb(33, 36, 40),
                Color32::from_rgb(48, 52, 58),
                Color32::from_rgb(26, 29, 32),
                Color32::from_rgb(58, 64, 71),
            )
        } else {
            (
                INK,
                MUTED,
                ACCENT,
                SELECTED,
                BORDER,
                CHROME,
                Color32::WHITE,
                Color32::from_rgb(240, 241, 242),
                Color32::from_rgb(242, 243, 244),
                Color32::from_rgb(230, 232, 235),
            )
        };
        v.override_text_color = Some(ink);
        v.weak_text_color = Some(muted);
        v.panel_fill = surface;
        v.window_fill = surface;
        v.faint_bg_color = chrome;
        v.extreme_bg_color = field;
        v.text_edit_bg_color = Some(field);
        v.hyperlink_color = accent;
        v.selection.bg_fill = selected;
        v.selection.stroke = Stroke::new(1., accent);
        v.window_corner_radius = 12.into();
        v.menu_corner_radius = 9.into();
        v.window_stroke = Stroke::new(1., border);
        v.window_highlight_topmost = false;
        v.indent_has_left_vline = false;
        v.popup_shadow = egui::epaint::Shadow {
            offset: [0, 3],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(if dark { 72 } else { 24 }),
        };
        v.window_shadow = egui::epaint::Shadow {
            offset: [0, 6],
            blur: 22,
            ..v.popup_shadow
        };
        v.widgets.noninteractive.bg_stroke = Stroke::new(1., border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1., muted);
        v.widgets.noninteractive.bg_fill = control;
        // Quiet at rest, but never erase the ring used by keyboard focus.
        for (widget, fill, fg, outline) in [
            (&mut v.widgets.inactive, control, ink, Stroke::NONE),
            (&mut v.widgets.hovered, hover, ink, Stroke::NONE),
            (
                &mut v.widgets.active,
                selected,
                ink,
                Stroke::new(1.5, accent),
            ),
            (&mut v.widgets.open, selected, accent, Stroke::NONE),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_fill = fill;
            widget.fg_stroke = Stroke::new(1.5, fg);
            widget.bg_stroke = outline;
            widget.corner_radius = 7.into();
            widget.expansion = 0.;
        }
        // Checkbox wells and slider tracks need more contrast than a text button.
        // Buttons use weak_bg_fill; leave their quiet resting surface alone.
        v.widgets.inactive.bg_fill = if dark {
            Color32::from_rgb(81, 94, 111)
        } else {
            Color32::from_rgb(200, 209, 220)
        };
    });
}

pub(super) fn ink(ui: &egui::Ui) -> Color32 {
    ui.visuals().text_color()
}
/// Use the selected family's heading weight, not RichText::strong (a color).
pub(super) fn emphasis(ui: &egui::Ui, text: impl Into<String>, size: f32) -> egui::RichText {
    egui::RichText::new(text)
        .font(egui::TextStyle::Heading.resolve(ui.style()))
        .size(size)
}
pub(super) fn muted(ui: &egui::Ui) -> Color32 {
    ui.visuals().widgets.noninteractive.fg_stroke.color
}
pub(super) fn accent(ui: &egui::Ui) -> Color32 {
    ui.visuals().selection.stroke.color
}
pub(super) fn selected(ui: &egui::Ui) -> Color32 {
    ui.visuals().selection.bg_fill
}
pub(super) fn border(ui: &egui::Ui) -> Color32 {
    ui.visuals().widgets.noninteractive.bg_stroke.color
}
pub(super) fn chrome(ui: &egui::Ui) -> Color32 {
    ui.visuals().faint_bg_color
}
pub(super) fn canvas(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(24, 26, 29)
    } else {
        CANVAS
    }
}
pub(super) fn surface(ui: &egui::Ui) -> Color32 {
    ui.visuals().panel_fill
}

pub(super) fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/rustreader.png"))
        .expect("embedded RustReader app icon")
}

pub(super) fn app_mark(ui: &mut egui::Ui, size: f32) {
    let id = egui::Id::unique("rustreader-app-mark");
    let texture = ui
        .data(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let icon = app_icon();
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            let texture =
                ui.ctx()
                    .load_texture("rustreader-app-icon", image, egui::TextureOptions::LINEAR);
            ui.data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    ui.add(egui::Image::new(&texture).fit_to_exact_size(Vec2::splat(size)));
}

pub(super) fn line(ui: &egui::Ui, pos: egui::Pos2, width: f32, text: egui::RichText) {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width.max(1.),
        egui::TextStyle::Body,
    );
    ui.painter()
        .galley(pos - egui::vec2(0., galley.size().y * 0.5), galley, ink(ui));
}

pub(super) fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, 24.0), egui::Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top() + 3.0),
            Pos2::new(rect.center().x, rect.bottom() - 3.0),
        ],
        Stroke::new(1.0, border(ui)),
    );
}

pub(super) fn named_button(
    ui: &mut egui::Ui,
    symbol: &str,
    name: &str,
    enabled: bool,
) -> egui::Response {
    let response = ui.add_enabled(enabled, egui::Button::new(symbol));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    response.on_hover_text(name)
}

pub(super) fn set_theme(ctx: &egui::Context, value: &str) {
    ctx.set_theme(match value {
        "light" => egui::ThemePreference::Light,
        "dark" => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lists_leave_the_full_scroll_hit_area_clear_even_on_hover() {
        let ctx = egui::Context::default();
        install(&ctx);
        let draw = |height, pointer: Option<Pos2>| {
            let mut row = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(204., 300.))),
                    events: pointer.into_iter().map(egui::Event::PointerMoved).collect(),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                row = ui.allocate_space(Vec2::new(ui.available_width(), height)).1;
                            });
                        });
                },
            );
            output.textures_delta.clear();
            (row, output.shapes)
        };
        assert_eq!(draw(48., None).0.width(), 204.);
        draw(900., None); // egui measures overflow before reserving the gutter.
        let (rest, _) = draw(900., None);
        let (hover, shapes) = draw(900., Some(Pos2::new(201., 36.)));
        assert_eq!(rest, hover);
        let thumb = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if (r.rect.height() - 100.).abs() < 1. => Some(r.rect),
                _ => None,
            })
            .expect("expanded scrollbar thumb");
        assert!(
            thumb.width() >= 8. && thumb.left() - hover.right() >= 4.,
            "{thumb:?} vs {hover:?}"
        );
    }

    #[test]
    fn primary_and_secondary_text_stay_readable_on_lists_and_selection() {
        let ctx = egui::Context::default();
        install(&ctx);
        let luminance = |color: Color32| {
            let rgb = egui::Rgba::from(color);
            0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b()
        };
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let style = ctx.style_of(theme);
            let v = &style.visuals;
            for background in [v.panel_fill, v.faint_bg_color, v.selection.bg_fill] {
                let bg = luminance(background);
                for (fg, threshold) in [(v.text_color(), 7.), (v.weak_text_color(), 4.5)] {
                    let fg = luminance(fg);
                    let contrast = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
                    assert!(
                        contrast >= threshold,
                        "{theme:?} {background:?}: {contrast}"
                    );
                }
            }
        }
    }
}
