//! Apply authored PDF views to the final canvas, after the sidebar has taken its space.
use super::*;
use crate::{
    model::PAGE_MARGIN,
    reading::{DestinationView, FitAxis},
};

#[derive(Clone, Copy)]
pub(super) struct AuthorTarget {
    pub(super) page: usize,
    view: DestinationView,
    // Missing coordinates retain the previous viewport origin in display points.
    retained: [f32; 2],
    previous_scale: f32,
}
fn rotate_point(p: [Option<f32>; 2], r: u8) -> [Option<f32>; 2] {
    let [x, y] = p;
    let invert = |v: f32| 1. - v;
    match r % 4 {
        1 => [y.map(invert), x],
        2 => [x.map(invert), y.map(invert)],
        3 => [y, x.map(invert)],
        _ => p,
    }
}
impl ReaderTab {
    pub(super) fn go_to_destination(&mut self, page: usize, view: Option<DestinationView>) {
        if page >= self.pages.len() {
            return;
        }
        let Some(view) = view else {
            self.go(page, true);
            return;
        };
        let a = self.anchor();
        let size = reading::rotated_size(self.pages[a.page], self.view.rotation);
        self.navigate(
            ViewTarget::Author(AuthorTarget {
                page,
                view,
                retained: [a.x * size.width, a.y * size.height],
                previous_scale: self.scale,
            }),
            true,
        );
    }
    pub(super) fn restore_navigation(&mut self, previous: ViewPreferences) {
        self.view.mode = previous.mode;
        self.view.layout = previous.layout;
        self.view.cover = previous.cover;
        self.view.rotation = previous.rotation;
        self.view.fit = previous.fit;
        self.view.percentage = previous.percentage;
        if self.view.fit == FitMode::Custom {
            self.change_scale(BASE_SCALE * previous.percentage / 100., Vec2::ZERO);
        }
        self.navigate(previous.anchor, false);
    }
}
impl AuthorTarget {
    fn size(self, tab: &ReaderTab) -> Vec2 {
        let s = reading::rotated_size(tab.pages[self.page], tab.view.rotation);
        Vec2::new(s.width, s.height)
    }
    fn scale(self, tab: &ReaderTab) -> f32 {
        let scale = match self.view {
            DestinationView::Xyz { zoom, .. } => {
                zoom.map_or(self.previous_scale, |z| z * BASE_SCALE)
            }
            DestinationView::Fit { bounds, axis, .. } => {
                let [l, t, r, b] = reading::rotate_bounds(bounds, tab.view.rotation);
                let size = self.size(tab) * Vec2::new(r - l, b - t);
                let usable = (tab.viewport - Vec2::splat(2. * PAGE_MARGIN)).max(Vec2::splat(1.));
                let fit = usable / size;
                match axis {
                    FitAxis::Both => fit.x.min(fit.y),
                    FitAxis::Width => fit.x,
                    FitAxis::Height => fit.y,
                }
            }
        };
        scale.clamp(BASE_SCALE * 0.01, BASE_SCALE * 4.)
    }
    pub(super) fn apply_zoom(self, tab: &mut ReaderTab) {
        let scale = self.scale(tab);
        tab.view.fit = FitMode::Custom;
        tab.change_scale(scale, Vec2::ZERO);
        tab.view.percentage = scale / BASE_SCALE * 100.;
    }
    pub(super) fn origin(self, tab: &ReaderTab) -> ReadingAnchor {
        let size = self.size(tab);
        let retained = Vec2::from(self.retained) / size;
        let (mut origin, point) = match self.view {
            DestinationView::Xyz { point, .. } => (retained, point),
            DestinationView::Fit {
                bounds,
                axis,
                point,
            } => {
                let [l, t, r, b] = reading::rotate_bounds(bounds, tab.view.rotation);
                let visible = tab.viewport / (size * self.scale(tab));
                let center = (Vec2::new(l + r, t + b) - visible) * 0.5;
                let origin = match axis {
                    FitAxis::Both => center,
                    FitAxis::Width => Vec2::new(center.x, retained.y),
                    FitAxis::Height => Vec2::new(retained.x, center.y),
                };
                (origin, point)
            }
        };
        let [x, y] = rotate_point(point, tab.view.rotation);
        origin.x = x.unwrap_or(origin.x);
        origin.y = y.unwrap_or(origin.y);
        ReadingAnchor {
            page: self.page,
            x: origin.x,
            y: origin.y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(ctx: &egui::Context, tab: &mut ReaderTab) {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(500., 320.))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| tab.canvas(ui));
            },
        );
        output.textures_delta.clear();
    }
    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.004, "{a} != {b}");
    }
    #[test]
    fn authored_xyz_and_back_restore_both_position_and_magnification_on_canvas() {
        let ctx = egui::Context::default();
        let mut tab = super::super::tests::tab();
        let initial = ViewPreferences {
            fit: FitMode::Custom,
            percentage: 120.,
            anchor: ReadingAnchor {
                page: 1,
                x: 0.12,
                y: 0.38,
            },
            ..Default::default()
        };
        tab.restored = false;
        tab.restore(initial);
        frame(&ctx, &mut tab);
        let before = tab.anchor();
        tab.go_to_destination(
            2,
            Some(DestinationView::Xyz {
                point: [Some(0.15), Some(0.62)],
                zoom: Some(1.5),
            }),
        );
        frame(&ctx, &mut tab);
        assert_eq!(tab.current_page, 2);
        near(tab.scale, 1.5 * BASE_SCALE);
        near(tab.anchor().x, 0.15);
        near(tab.anchor().y, 0.62);
        tab.command(Command::Back, &ctx);
        frame(&ctx, &mut tab);
        assert_eq!(tab.current_page, before.page);
        near(tab.scale, 1.2 * BASE_SCALE);
        near(tab.anchor().x, before.x);
        near(tab.anchor().y, before.y);
        tab.command(Command::Forward, &ctx);
        frame(&ctx, &mut tab);
        assert_eq!(tab.current_page, 2);
        near(tab.scale, 1.5 * BASE_SCALE);
        near(tab.anchor().y, 0.62);
    }
    #[test]
    fn authored_fit_rectangle_centers_after_view_rotation_and_null_xyz_retains_scale() {
        let ctx = egui::Context::default();
        let mut tab = super::super::tests::tab();
        tab.view.rotation = 1;
        frame(&ctx, &mut tab);
        let rect = [0.3, 0.24, 0.62, 0.67];
        tab.go_to_destination(
            2,
            Some(DestinationView::Fit {
                bounds: rect,
                axis: FitAxis::Both,
                point: [None; 2],
            }),
        );
        frame(&ctx, &mut tab);
        let [l, t, r, b] = reading::rotate_bounds(rect, 1);
        let expected = ((tab.viewport.x - 2. * PAGE_MARGIN) / ((r - l) * 800.))
            .min((tab.viewport.y - 2. * PAGE_MARGIN) / ((b - t) * 600.));
        near(tab.scale, expected);
        let anchor = tab.anchor();
        near(
            anchor.x + tab.viewport.x / (2. * 800. * tab.scale),
            (l + r) / 2.,
        );
        near(
            anchor.y + tab.viewport.y / (2. * 600. * tab.scale),
            (t + b) / 2.,
        );
        tab.go_to_destination(
            3,
            Some(DestinationView::Xyz {
                point: [Some(0.55), None],
                zoom: None,
            }),
        );
        frame(&ctx, &mut tab);
        near(tab.scale, expected);
        near(tab.anchor().x, anchor.x);
        near(tab.anchor().y, 0.55);
    }
}
