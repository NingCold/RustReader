//! Shared reading chrome. Visibility is independent of both the document viewport and F11.
use super::{appearance, sidebar_frame};
use crate::storage::ReadingControls;
use eframe::egui::{self, Align, Context, Id, Rect, Response, Ui, pos2, vec2};
use std::time::Duration;

const MIN_CANVAS: f32 = 340.;
const HIDE_DELAY: f64 = 2.4;
const PANEL_LIMIT: &str = "reading-single-panel";

#[derive(Default)]
pub(in crate::app) struct ReadingUi {
    pub(in crate::app) preferences: ReadingControls,
    active: Option<u64>,
    deadline: f64,
    dock: Option<(Rect, egui::LayerId)>,
    focus: bool,
    dragging: bool,
    held: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum Side {
    Left,
    Right,
}

pub(in crate::app) struct Panels {
    pub left: bool,
    pub right: bool,
    width: f32,
}

pub(in crate::app) fn single_panel(ctx: &Context) -> bool {
    let width = ctx.content_rect().width();
    width
        < ctx
            .data_mut(|d| d.get_temp::<f32>(Id::unique(PANEL_LIMIT)))
            .unwrap_or(900.)
}

impl ReadingUi {
    fn threshold(&self) -> f32 {
        (self.preferences.left + self.preferences.right + MIN_CANVAS).clamp(900., 1200.)
    }
    pub(in crate::app) fn prepare(&self, ctx: &Context) {
        ctx.data_mut(|d| d.insert_temp(Id::unique(PANEL_LIMIT), self.threshold()));
    }
    pub(in crate::app) fn layout(
        &self,
        width: f32,
        left: bool,
        right: bool,
        prefer_right: bool,
    ) -> Panels {
        let one = left && right && width < self.threshold();
        Panels {
            left: left && !(one && prefer_right),
            right: right && (!one || prefer_right),
            width,
        }
    }
    pub(in crate::app) fn panel(
        &mut self,
        ui: &mut Ui,
        side: Side,
        panels: &Panels,
        content: impl FnOnce(&mut Ui),
    ) {
        let left = side == Side::Left;
        let both = panels.left && panels.right;
        let budget = (panels.width - MIN_CANVAS).max(0.);
        let (panel, requested, min, other, reset) = if left {
            (
                egui::Panel::left("navigation"),
                &mut self.preferences.left,
                200.,
                self.preferences.right,
                260.,
            )
        } else {
            (
                egui::Panel::right("reading-tools"),
                &mut self.preferences.right,
                240.,
                self.preferences.left,
                320.,
            )
        };
        // Constraining a narrow window must not save its temporary width.
        let max = if both {
            (budget - other).max((*requested).min(budget * 0.5))
        } else {
            budget
        };
        let max = max.clamp(min, 450.);
        let width = requested.clamp(min, max);
        let bounds = ui.available_rect_before_wrap();
        let x = if left {
            bounds.left() + width
        } else {
            bounds.right() - width
        };
        let grip = Rect::from_center_size(pos2(x, bounds.center().y), vec2(7., bounds.height()));
        let handle = ui
            .interact(
                grip,
                ui.scope_id().with(("reading-resize", side)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if handle.double_clicked() {
            *requested = reset;
        } else if handle.dragged()
            && let Some(p) = handle.interact_pointer_pos()
        {
            *requested = (if left {
                p.x - bounds.left()
            } else {
                bounds.right() - p.x
            })
            .round()
            .clamp(min, max);
        }
        let width = requested.clamp(min, max);
        let r = panel
            .exact_size(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(sidebar_frame(ui))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                content(ui);
            })
            .response
            .rect;
        let x = if left { r.right() } else { r.left() };
        let stroke = if handle.hovered() || handle.dragged() {
            egui::Stroke::new(2., appearance::accent(ui))
        } else {
            egui::Stroke::new(1., appearance::border(ui))
        };
        ui.painter().vline(x, r.y_range(), stroke);
    }
    pub(in crate::app) fn reset(&mut self) {
        *self = Self {
            preferences: self.preferences,
            ..Self::default()
        };
    }
    pub(in crate::app) fn focus_dock(&mut self) {
        self.focus = true;
    }
    pub(in crate::app) fn reveal(&mut self) {
        self.active = None;
    }

    pub(in crate::app) fn visible(
        &mut self,
        ctx: &Context,
        rect: Rect,
        tab: u64,
        chrome: bool,
        task: bool,
    ) -> bool {
        if !chrome {
            self.active = None;
            self.dock = None;
            return false;
        }
        let (now, pointer) = ctx.input(|i| (i.time, i.pointer.hover_pos()));
        let opened = self.active.replace(tab) != Some(tab);
        if opened {
            self.dock = None;
            self.dragging = false;
        }
        let over = pointer.is_some_and(|p| {
            rect.contains(p)
                && (rect.bottom() - p.y <= 38.
                    || self.dock.is_some_and(|(r, _)| r.expand(4.).contains(p)))
        });
        let focused = self.dock.is_some_and(|(_, layer)| {
            ctx.memory(|m| m.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|r| r.layer_id == layer)
        });
        let held = self.preferences.pinned
            || task
            || self.focus
            || over
            || focused
            || self.dragging
            || self.dock.is_some() && egui::Popup::is_any_open(ctx);
        let was_held = std::mem::replace(&mut self.held, held);
        if opened || was_held {
            self.deadline = now + HIDE_DELAY;
        }
        if held {
            return true;
        }
        if now < self.deadline {
            ctx.request_repaint_after(Duration::from_secs_f64(self.deadline - now));
            true
        } else {
            self.dock = None;
            false
        }
    }
    pub(in crate::app) fn finish(&mut self, r: &Response) {
        self.dock = Some((r.rect, r.layer_id));
        self.dragging = r.dragged();
    }
    pub(in crate::app) fn pin(&mut self, ui: &mut Ui) {
        let selected = self.preferences.pinned;
        let (rect, r) = ui.allocate_exact_size(vec2(28., 30.), egui::Sense::click());
        let name = if selected {
            "恢复自动隐藏"
        } else {
            "固定显示"
        };
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name)
        });
        if self.focus {
            r.request_focus();
            self.focus = false;
        }
        if r.clicked() {
            self.preferences.pinned = !selected;
        }
        let color = if selected {
            appearance::accent(ui)
        } else {
            appearance::muted(ui)
        };
        if selected || r.hovered() || r.has_focus() {
            ui.painter().rect_filled(rect, 6., appearance::selected(ui));
        }
        if r.has_focus() {
            ui.painter().rect_stroke(
                rect,
                6.,
                egui::Stroke::new(1., color),
                egui::StrokeKind::Inside,
            );
        }
        let c = rect.center();
        let rot = egui::emath::Rot2::from_angle(if selected { 0. } else { 0.62 });
        let p = |x, y| c + rot * vec2(x, y);
        let stroke = egui::Stroke::new(1.4, color);
        ui.painter().add(egui::Shape::closed_line(
            vec![
                p(-4., -7.),
                p(4., -7.),
                p(3., -1.),
                p(5.5, 2.),
                p(-5.5, 2.),
                p(-3., -1.),
            ],
            stroke,
        ));
        ui.painter().line_segment([p(0., 2.), p(0., 7.)], stroke);
        r.on_hover_text(name)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
    }
}

fn sidebar_button(ui: &mut Ui, side: Side, open: bool) -> bool {
    let name = match (side, open) {
        (Side::Left, true) => "收起导航",
        (Side::Left, false) => "展开导航",
        _ => "收起工具",
    };
    let (rect, r) = ui.allocate_exact_size(vec2(28., 30.), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let stroke = egui::Stroke::new(1.4, appearance::ink(ui));
    let fill = if r.hovered() || r.has_focus() {
        appearance::selected(ui)
    } else {
        appearance::surface(ui)
    };
    ui.painter().rect_filled(rect, 6., fill);
    if r.has_focus() {
        ui.painter()
            .rect_stroke(rect, 6., stroke, egui::StrokeKind::Inside);
    }
    let p = rect.center();
    let d = if side == Side::Left { -1. } else { 1. };
    let b = Rect::from_center_size(p, vec2(17., 14.));
    ui.painter()
        .rect_stroke(b, 2., stroke, egui::StrokeKind::Inside);
    ui.painter().vline(p.x + d * 2.5, b.y_range(), stroke);
    let c = p - vec2(d * 3., 0.);
    let dir = if open { d } else { -d };
    ui.painter().add(egui::Shape::line(
        vec![
            c + vec2(-1.5 * dir, -2.5),
            c + vec2(1. * dir, 0.),
            c + vec2(-1.5 * dir, 2.5),
        ],
        stroke,
    ));
    r.on_hover_text(name)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(in crate::app) fn collapse(ui: &mut Ui, side: Side) -> bool {
    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
        sidebar_button(ui, side, true)
    })
    .inner
}
pub(in crate::app) fn expand_navigation(ctx: &Context, rect: Rect) -> bool {
    egui::Area::new(Id::unique("show-navigation"))
        .fixed_pos(rect.min + vec2(8., 7.))
        .default_width(28.)
        .constrain_to(rect)
        .show(ctx, |ui| sidebar_button(ui, Side::Left, false))
        .inner
}

pub(in crate::app) fn bookmark_button(ui: &mut Ui, saved: bool, enabled: bool) -> bool {
    let name = if saved {
        "移除当前位置书签"
    } else {
        "添加当前位置书签"
    };
    let (rect, r) = ui.allocate_exact_size(
        vec2(28., 30.),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, saved, name));
    if r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect, 6., appearance::selected(ui));
    }
    let c = rect.center();
    let color = if saved {
        appearance::accent(ui)
    } else {
        appearance::muted(ui)
    };
    let color = if enabled {
        color
    } else {
        color.gamma_multiply(0.45)
    };
    let stroke = egui::Stroke::new(1.5, color);
    let p = |x, y| c + vec2(x, y);
    if saved {
        ui.painter()
            .rect_filled(Rect::from_min_max(p(-6., -8.), p(6., 3.)), 0., color);
        for x in [-6., 6.] {
            ui.painter().add(egui::Shape::convex_polygon(
                vec![p(x, 3.), p(x, 8.), p(0., 3.)],
                color,
                egui::Stroke::NONE,
            ));
        }
    }
    ui.painter().add(egui::Shape::closed_line(
        vec![p(-6., -8.), p(6., -8.), p(6., 8.), p(0., 3.), p(-6., 8.)],
        stroke,
    ));
    if r.has_focus() {
        ui.painter()
            .rect_stroke(rect, 6., stroke, egui::StrokeKind::Inside);
    }
    enabled
        && r.on_hover_text(format!("{name} · Ctrl+D"))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2};

    #[test]
    fn dock_times_out_only_after_leaving_and_never_resizes_the_page() {
        let ctx = Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        let mut controls = ReadingUi::default();
        let mut frame = |time, y, pinned, chrome, task| {
            let mut is_visible = false;
            controls.preferences.pinned = pinned;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    time: Some(time),
                    events: vec![Event::PointerMoved(pos2(400., y))],
                    ..Default::default()
                },
                |ui| {
                    is_visible = controls.visible(ui.ctx(), rect, 1, chrome, task);
                    assert_eq!(ui.available_rect_before_wrap(), rect);
                },
            );
            out.textures_delta.clear();
            is_visible
        };
        assert!(frame(0., 40., false, true, false));
        assert!(!frame(3., 40., false, true, false));
        assert!(frame(4., 589., false, true, false));
        assert!(frame(30., 100., false, true, false));
        assert!(!frame(33., 100., false, true, false));
        assert!(frame(40., 100., true, true, false));
        assert!(!frame(50., 100., true, false, false));
        assert!(frame(51., 100., false, true, false));
        assert!(frame(62., 100., false, true, true));
    }
    #[test]
    fn only_explicit_navigation_buttons_toggle_the_sidebar() {
        let ctx = Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        let mut controls = ReadingUi::default();
        let mut open = false;
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let layout = controls.layout(800., open, false, false);
                    if open {
                        controls.panel(ui, Side::Left, &layout, |ui| {
                            ui.horizontal(|ui| {
                                if collapse(ui, Side::Left) {
                                    open = false;
                                }
                            });
                        });
                    } else if expand_navigation(ui.ctx(), rect) {
                        open = true;
                    }
                },
            );
            out.textures_delta.clear();
            (open, controls.preferences.left)
        };
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for (x, y, want) in [
            (7., 399., false),
            (794., 220., false),
            (21., 22., true),
            (255., 300., true),
            (237., 20., false),
        ] {
            frame(vec![]);
            let p = pos2(x, y);
            frame(vec![Event::PointerMoved(p), press(p, true)]);
            assert_eq!(frame(vec![press(p, false)]).0, want, "at {p:?}");
        }
    }
    #[test]
    fn panel_preference_only_decides_visibility_when_space_is_tight() {
        let controls = ReadingUi::default();
        for tools in [true, false] {
            let small = controls.layout(900., true, true, tools);
            assert_eq!((small.left, small.right), (!tools, tools));
            let large = controls.layout(1200., true, true, tools);
            assert!(large.left && large.right);
        }
    }
}
