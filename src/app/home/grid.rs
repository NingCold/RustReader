//! Shared by the personal shelf and the folder index. The only work that
//! needs textures is for the tiles intersecting the current viewport.
use super::*;
use egui::{Color32, pos2};

const HEIGHT: f32 = 274.;
const COVER: Vec2 = Vec2::new(130., 180.);

pub(super) fn view_button(ui: &mut egui::Ui, grid: &mut bool) {
    let label = if *grid {
        "列表视图"
    } else {
        "网格视图"
    };
    let button = ui.add_sized([38., 32.], egui::Button::new(""));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    let center = button.rect.center();
    let color = appearance::ink(ui);
    if *grid {
        for dy in [-6., 0., 6.] {
            let p = center + vec2(-7., dy);
            ui.painter().circle_filled(p, 1.5, color);
            ui.painter().line_segment(
                [p + vec2(5., 0.), p + vec2(15., 0.)],
                Stroke::new(1.7, color),
            );
        }
    } else {
        for dx in [-4.5, 4.5] {
            for dy in [-4.5, 4.5] {
                let square = Rect::from_center_size(center + vec2(dx, dy), Vec2::splat(6.5));
                ui.painter().rect_stroke(
                    square,
                    1.,
                    Stroke::new(1.5, color),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
    if button.on_hover_text(label).clicked() {
        *grid = !*grid;
    }
}

#[derive(Clone)]
struct Anchor {
    path: PathBuf,
    columns: usize,
    height: f32,
}

// A list offset in pixels has no meaning for a grid. Use the book at the
// top of the viewport when switching layouts or reflowing to a new width.
pub(super) fn viewport<R>(
    ui: &mut egui::Ui,
    page: Page,
    paths: &[&Path],
    columns: usize,
    height: f32,
    draw: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>) -> R,
) -> R {
    let id = egui::Id::unique(("shelf-anchor", page));
    let previous = ui.data(|d| d.get_temp::<Anchor>(id));
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(("documents", page))
        .animated(false)
        .auto_shrink([false, true]);
    let pitch = height + ui.spacing().item_spacing.y;
    if let Some(a) = &previous
        && (a.columns != columns || a.height != height)
    {
        let i = paths.iter().position(|&p| p == a.path).unwrap_or_default();
        scroll = scroll.vertical_scroll_offset((i / columns) as f32 * pitch);
    }
    let out = scroll.show_rows(ui, height, paths.len().div_ceil(columns), draw);
    let top = (out.state.clamped_offset().y / pitch).floor() as usize * columns;
    if let Some(&first) = paths.get(top) {
        // If the list book landed in the middle of a grid row, preserve its
        // identity on the return trip instead of jumping to the first column.
        let visible = &paths[top..(top + columns).min(paths.len())];
        let path = previous
            .filter(|a| visible.contains(&a.path.as_path()))
            .map_or_else(|| first.to_owned(), |a| a.path);
        ui.data_mut(|d| {
            d.insert_temp(
                id,
                Anchor {
                    path,
                    columns,
                    height,
                },
            )
        });
    }
    out.inner
}

// Stable bookcloth colors in both themes; use the title rather than a path
// or a list position so reordering and folder moves never change the cover.
fn paper(title: &str) -> (Color32, Color32) {
    const PALETTE: [([u8; 3], [u8; 3]); 6] = [
        ([203, 218, 230], [35, 64, 93]),
        ([208, 225, 219], [33, 72, 72]),
        ([233, 222, 206], [92, 64, 45]),
        ([218, 217, 229], [60, 55, 86]),
        ([218, 223, 208], [58, 74, 54]),
        ([220, 225, 228], [46, 64, 75]),
    ];
    let index = title
        .chars()
        .take(64)
        .fold(0, |i, c| (i * 5 + c as usize) % PALETTE.len());
    let ([r, g, b], [x, y, z]) = PALETTE[index];
    (Color32::from_rgb(r, g, b), Color32::from_rgb(x, y, z))
}

fn title_lines(
    ui: &egui::Ui,
    area: Rect,
    title: &str,
    size: f32,
    lines: usize,
    ink: Color32,
) -> f32 {
    let mut font = egui::TextStyle::Heading.resolve(ui.style());
    font.size = size;
    let mut job = egui::text::LayoutJob::default();
    job.append(title, 0., egui::TextFormat::simple(font, ink));
    job.wrap.max_width = area.width().max(1.);
    job.wrap.max_rows = lines;
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let bottom = (area.top() + galley.size().y).min(area.bottom());
    ui.painter()
        .with_clip_rect(area)
        .galley(area.min, galley, ink);
    bottom
}

pub(super) fn fallback(ui: &egui::Ui, slot: Rect, title: &str, format: &str) {
    let (paper, ink) = paper(title);
    let painter = ui.painter().with_clip_rect(slot);
    painter.rect_filled(slot, 2., paper);
    let small = slot.width() < 85.;
    let margin = (slot.width() * 0.11).round();
    let label = slot.width() >= 46.;
    let y = slot.bottom() - if small { 19. } else { 36. };
    let area = Rect::from_min_max(
        slot.min + vec2(margin, slot.height() * 0.145),
        pos2(
            slot.right() - margin,
            if label {
                y - 4.
            } else {
                slot.bottom() - margin
            },
        ),
    );
    let bottom = title_lines(
        ui,
        area,
        title,
        if small { 13. } else { 24. },
        if small { 2 } else { 4 },
        ink,
    );
    let rule = bottom + margin;
    if rule < area.bottom() {
        painter.hline(
            area.left()..=area.left() + area.width() * 0.29,
            rule,
            Stroke::new(if small { 1. } else { 1.7 }, ink),
        );
    }
    if label {
        painter.text(
            pos2(area.left(), y),
            Align2::LEFT_TOP,
            format,
            egui::FontId::proportional(if small { 12. } else { 14. }),
            ink,
        );
    }
}

pub(super) fn list(
    ui: &mut egui::Ui,
    rows: &mut rows::Documents<'_>,
    paths: &[&Path],
) -> Option<Action> {
    viewport(ui, rows.page, paths, 1, rows::HEIGHT, |ui, visible| {
        let mut result = None;
        for &path in &paths[visible.clone()] {
            if let Some(action) = rows.show(ui, path, paths) {
                result = Some(action);
            }
        }
        favorites::arrange(ui, rows, paths, visible, 1, rows::HEIGHT).or(result)
    })
}

pub(super) fn show(
    ui: &mut egui::Ui,
    rows: &mut rows::Documents<'_>,
    paths: &[&Path],
) -> Option<Action> {
    let width = ui.available_width() - ui.spacing().scroll.allocated_width();
    let columns = (width / (COVER.x + 16.)).floor().max(1.) as usize;
    viewport(ui, rows.page, paths, columns, HEIGHT, |ui, visible| {
        let mut result = None;
        for row in visible.clone() {
            let (_, strip) = ui.allocate_space(vec2(ui.available_width(), HEIGHT));
            let pitch = strip.width() / columns as f32;
            for (column, &path) in paths.iter().skip(row * columns).take(columns).enumerate() {
                let center = strip.left_center() + vec2((column as f32 + 0.5) * pitch, 0.);
                let cell = Rect::from_center_size(
                    center,
                    vec2(pitch.min(COVER.x + 22.) - 2., HEIGHT - 6.),
                );
                if ui.is_rect_visible(cell)
                    && let Some(action) = tile(ui, rows, paths, path, cell)
                {
                    result = Some(action);
                }
            }
        }
        favorites::arrange(ui, rows, paths, visible, columns, HEIGHT).or(result)
    })
}

fn tile(
    ui: &mut egui::Ui,
    rows: &mut rows::Documents<'_>,
    paths: &[&Path],
    path: &Path,
    cell: Rect,
) -> Option<Action> {
    let (position, progress) = rows::position(rows.library, path);
    let id = row_id(path);
    let name = if position.is_empty() {
        path.display().to_string()
    } else {
        format!("{}，{position}", path.display())
    };
    let r = rows::click_row(ui, cell, id, name).on_hover_text(path.display().to_string());
    let personal = rows.library.personal();
    let (book, author, _) = rows.catalog.details(path, personal);
    let file = path.file_stem().unwrap_or_default().to_string_lossy();
    let title = if book.is_empty() { file.as_ref() } else { book };
    let format = catalog::format(path).unwrap_or("PDF");
    let width = COVER.x.min(cell.width() - 12.);
    let slot = Rect::from_center_size(
        cell.center_top() + vec2(0., COVER.y * 0.5 + 8.),
        vec2(width, COVER.y),
    );
    if let Some(texture) = rows.covers.get(path, ui.ctx()) {
        rows::paint_cover(ui, slot, texture);
    } else {
        fallback(ui, slot, title, format);
    }
    if let Some(done) = progress {
        let start = slot.left_bottom() + vec2(0., 5.);
        ui.painter().rect_filled(
            Rect::from_min_size(start, vec2(width, 3.)),
            1.5,
            appearance::border(ui),
        );
        if done > 0. {
            ui.painter().rect_filled(
                Rect::from_min_size(start, vec2((width * done).max(1.), 3.)),
                1.5,
                appearance::accent(ui),
            );
        }
    }

    let mut left = slot.left_bottom() + vec2(0., 14.);
    if rows.opened.contains(path) {
        ui.painter()
            .circle_filled(left + vec2(3., 10.), 3., appearance::accent(ui));
        left.x += 12.;
    }
    let text = Rect::from_min_max(left, pos2(slot.right(), cell.bottom() - 24.));
    let bottom = title_lines(ui, text, title, 16., 2, appearance::ink(ui));
    let caption = if author.is_empty() { format } else { author };
    let mut subtitle = caption.to_owned();
    if paths.iter().any(|&p| {
        p != path
            && (p.file_stem() == path.file_stem()
                || (!book.is_empty() && rows.catalog.details(p, personal).0 == book))
    }) && let Some(folder) =
        rows::folder_label(path, paths).filter(|p| !p.as_os_str().is_empty())
    {
        subtitle = format!("{} · {caption}", folder.display());
    }
    appearance::line(
        ui,
        pos2(slot.left(), bottom + 13.),
        width,
        RichText::new(subtitle)
            .size(14.)
            .color(appearance::muted(ui)),
    );

    if rows.selection.active {
        return rows.controls(ui, path, &r, slot.right_top() + vec2(-22., 22.), None);
    }
    let hot = ui.rect_contains_pointer(cell)
        || r.has_focus()
        || r.secondary_clicked()
        || egui::Popup::is_id_open(ui.ctx(), id.with("actions"))
        || ui.memory(|m| {
            ["更多操作", "收藏", "取消收藏"]
                .iter()
                .any(|name| m.has_focus(id.with(name)))
        });
    if hot {
        let right = slot.right_top() + vec2(-22., 22.);
        let panel = Rect::from_center_size(right - vec2(17., 0.), vec2(70., 36.));
        ui.painter().rect_filled(panel, 8., appearance::surface(ui));
        ui.painter().rect_stroke(
            panel,
            8.,
            Stroke::new(1., appearance::border(ui)),
            egui::StrokeKind::Outside,
        );
        return rows.controls(ui, path, &r, right, Some(right - vec2(34., 0.)));
    }
    r.clicked().then(|| Action::Open(path.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_layouts_retains_the_top_book_and_only_renders_visible_rows() {
        let ctx = egui::Context::default();
        let books = (0..1000)
            .map(|i| PathBuf::from(format!("{i}.txt")))
            .collect::<Vec<_>>();
        let paths = books.iter().map(PathBuf::as_path).collect::<Vec<_>>();
        let id = egui::Id::unique(("shelf-anchor", Page::Favorites));
        ctx.data_mut(|d| {
            d.insert_temp(
                id,
                Anchor {
                    path: books[19].clone(),
                    columns: 1,
                    height: 88.,
                },
            )
        });
        for (columns, height) in [(4, HEIGHT), (3, HEIGHT), (1, 88.)] {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(680., 400.))),
                    ..Default::default()
                },
                |ui| {
                    viewport(
                        ui,
                        Page::Favorites,
                        &paths,
                        columns,
                        height,
                        |ui, visible| {
                            assert_eq!(visible.start, 19 / columns);
                            assert!(visible.len() <= 7);
                            for _ in visible {
                                ui.allocate_space(vec2(300., height));
                            }
                        },
                    );
                },
            );
            output.textures_delta.clear();
            assert_eq!(
                ctx.data(|d| d.get_temp::<Anchor>(id)).unwrap().path,
                books[19]
            );
        }
    }

    #[test]
    fn generated_covers_use_the_title_and_keep_text_within_the_slot() {
        let title = "写给晨雾中的小镇：旧港、远帆和黎明";
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        for size in [COVER, vec2(56., 76.), vec2(39., 52.)] {
            let slot = Rect::from_min_size(pos2(20., 20.), size);
            let mut output = ctx.run_ui(Default::default(), |ui| fallback(ui, slot, title, "TXT"));
            output.textures_delta.clear();
            let shapes: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t, s.clip_rect)),
                    _ => None,
                })
                .collect();
            assert_eq!(shapes.len(), if size.x < 46. { 1 } else { 2 });
            assert_eq!(shapes[0].0.galley.text(), title);
            assert!(shapes.iter().all(|(_, clip)| slot.contains_rect(*clip)));
        }
    }
}
