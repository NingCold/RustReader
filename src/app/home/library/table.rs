use super::*;
use appearance::line;

const ROW: f32 = 72.;
const TITLE_INSET: f32 = 61.;
const ACTIONS: f32 = 78.;

// One set of coordinates for a fixed column header and the virtualized rows.
// The thumb can appear between frames: reserve its lane for the header too.
struct Columns {
    title: f32,
    author: f32,
    format: f32,
    progress: f32,
    end: f32,
}

impl Columns {
    fn new(area: Rect) -> Self {
        let end = area.right() - ACTIONS - 10.;
        let progress = end - (area.width() * 0.14).clamp(96., 142.);
        let format = progress - (area.width() * 0.12).clamp(68., 118.);
        let author = format - (area.width() * 0.18).clamp(76., 196.);
        Self {
            title: area.left() + TITLE_INSET,
            author,
            format,
            progress,
            end,
        }
    }

    fn header(&self, ui: &mut egui::Ui, order: &mut Order, descending: &mut bool) {
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 36.));
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 1.,
            Stroke::new(1., appearance::border(ui)),
        );
        for (key, label, left, right) in [
            (Order::Title, "书名", self.title, self.author),
            (Order::Author, "作者", self.author, self.format),
            (Order::Format, "格式", self.format, self.progress),
            (Order::Progress, "进度", self.progress, self.end),
        ] {
            let hit = Rect::from_min_max(
                egui::pos2(left - 8., rect.top()),
                egui::pos2(right - 10., rect.bottom() - 3.),
            );
            let r = ui.interact(hit, ui.scope_id().with(label), egui::Sense::click());
            let selected = *order == key;
            r.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    ui.is_enabled(),
                    selected,
                    key.label(),
                )
            });
            if r.hovered() || r.has_focus() {
                ui.painter().rect_filled(hit, 6., appearance::chrome(ui));
            }
            if r.has_focus() {
                ui.painter().rect_stroke(
                    hit,
                    6.,
                    Stroke::new(1., appearance::accent(ui)),
                    egui::StrokeKind::Inside,
                );
            }
            let color = if selected {
                appearance::accent(ui)
            } else {
                appearance::muted(ui)
            };
            let title = ui.painter().text(
                hit.left_center() + vec2(8., 0.),
                Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(14.),
                color,
            );
            if selected {
                let y = if *descending { 2. } else { -2. };
                let center = title.right_center() + vec2(10., 0.);
                ui.painter().add(egui::Shape::line(
                    vec![
                        center + vec2(-4., -y),
                        center + vec2(0., y),
                        center + vec2(4., -y),
                    ],
                    Stroke::new(1.5, color),
                ));
            }
            let direction = if selected && !*descending {
                "降序"
            } else {
                "升序"
            };
            if r.on_hover_text(format!("{} · {direction}", key.label()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *descending = selected && !*descending;
                *order = key;
                ui.ctx().request_repaint();
            }
        }
    }

    fn row(
        &self,
        ui: &mut egui::Ui,
        rows: &mut rows::Documents<'_>,
        path: &Path,
    ) -> Option<Action> {
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
        let mut main = rect.shrink2(vec2(0., 2.));
        main.max.x -= ACTIONS;
        let (label, fraction) = rows::position(rows.library, path);
        let name = path.display().to_string();
        let response =
            rows::click_row(ui, main, row_id(path), format!("{name} {label}")).on_hover_text(name);
        let personal = rows.library.personal();
        let (title, author, _) = rows.catalog.details(path, personal);
        let file = rows::filename(path);
        let title = if title.is_empty() {
            file.as_ref()
        } else {
            title
        };
        let kind = catalog::format(path).unwrap_or_default();
        let slot = Rect::from_center_size(rect.left_center() + vec2(29., 0.), vec2(39., 52.));
        if let Some(image) = rows.covers.get(path, ui.ctx()) {
            rows::paint_cover(ui, slot, image);
        } else {
            grid::fallback(ui, slot, title, kind);
        }
        let center = rect.center().y;
        let open = rows.opened.contains(path);
        let mut start = egui::pos2(self.title, center - 11.);
        if open {
            ui.painter()
                .circle_filled(start + vec2(3., 0.), 3.5, appearance::accent(ui));
            start.x += 13.;
        }
        line(
            ui,
            start,
            self.author - start.x - 14.,
            appearance::emphasis(ui, title, 16.),
        );
        let muted = appearance::muted(ui);
        if let Some(folder) = rows::indexed_folder(path, &personal.folders) {
            line(
                ui,
                egui::pos2(self.title, center + 12.),
                self.author - self.title - 14.,
                RichText::new(folder.display().to_string()).color(muted),
            );
        }
        line(
            ui,
            egui::pos2(self.author, center),
            self.format - self.author - 12.,
            RichText::new(if author.is_empty() { "—" } else { author }),
        );
        line(
            ui,
            egui::pos2(self.format, center),
            self.progress - self.format - 10.,
            RichText::new(kind).color(muted),
        );
        let x = self.progress;
        let width = self.end - x;
        if label.is_empty() {
            line(
                ui,
                egui::pos2(x, center),
                width,
                RichText::new("—").color(muted),
            );
        } else {
            let y = if fraction.is_some() {
                center - 7.
            } else {
                center
            };
            line(
                ui,
                egui::pos2(x, y),
                width,
                RichText::new(label).color(appearance::accent(ui)),
            );
            if let Some(value) = fraction {
                let stroke = |color| Stroke::new(3., color);
                ui.painter()
                    .hline(x..=self.end, center + 10., stroke(appearance::border(ui)));
                if value > 0. {
                    ui.painter().hline(
                        x..=(x + width * value),
                        center + 10.,
                        stroke(appearance::accent(ui)),
                    );
                }
            }
        }
        rows.controls(
            ui,
            path,
            &response,
            rect.right_center() - vec2(21., 0.),
            Some(rect.right_center() - vec2(57., 0.)),
        )
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    rows: &mut rows::Documents<'_>,
    paths: &[&Path],
    order: &mut Order,
    descending: &mut bool,
) -> Option<Action> {
    let mut area = ui.available_rect_before_wrap();
    area.max.x -= ui.spacing().scroll.allocated_width();
    let columns = Columns::new(area);
    columns.header(ui, order, descending);
    grid::viewport(ui, Page::Library, paths, 1, ROW, |ui, visible| {
        let mut action = None;
        for path in &paths[visible] {
            if let Some(item) = columns.row(ui, rows, path) {
                action = Some(item);
            }
        }
        action
    })
}
