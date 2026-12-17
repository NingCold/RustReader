//! The library works from the indexed books. Switching the presentation or the
//! scope never reopens files, starts another scan, or changes reading history.
use super::*;
use crate::storage::ShelfPreferences;
use browse::Order;

mod sidebar;
mod table;
#[cfg(test)]
mod tests;

const DESCENDING: u8 = 0x80;
const TWO_COLUMNS: f32 = 816.;

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) grid: bool,
    pub(super) pending: String,
    descending: bool,
    collapsed: bool,
    scope: sidebar::Scope,
}

impl Navigation {
    pub(super) fn clear_scope(&mut self) {
        self.scope = sidebar::Scope::All;
    }

    pub(super) fn restore(&mut self, filters: &mut Filters, preferences: ShelfPreferences) {
        self.grid = preferences.library_grid;
        filters.order = Order::from_code(preferences.library_order & !DESCENDING);
        self.descending = preferences.library_order & DESCENDING != 0;
    }

    pub(super) fn preferences(&self, filters: &Filters, preferences: &mut ShelfPreferences) {
        preferences.library_grid = self.grid;
        preferences.library_order =
            filters.order.code() | if self.descending { DESCENDING } else { 0 };
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        rows: &mut rows::Documents<'_>,
        filters: &mut Filters,
    ) -> Option<Action> {
        let wide = ui.available_width() >= TWO_COLUMNS;
        let mut action = self.toolbar(ui, rows, filters, wide);
        let (_, mut area) = ui.allocate_space(ui.available_size());
        if wide && !self.collapsed {
            let width = (area.width() * 0.21).clamp(192., 242.);
            let (side, body) = area.split_left_right_at_x(area.left() + width);
            let mut nav = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("book-scopes")
                    .max_rect(side.shrink2(vec2(0., 2.))),
            );
            action = self.sidebar(&mut nav, rows, filters, false);
            ui.painter().vline(
                body.left() + 9.,
                area.y_range(),
                Stroke::new(1., appearance::border(ui)),
            );
            area.min.x = body.left() + 20.;
        }
        let ui = &mut ui.new_child(
            egui::UiBuilder::new()
                .id_salt("book-results")
                .max_rect(area),
        );
        let paths = self.paths(rows.catalog, rows.library, filters);
        rows.selection.restrict(&paths);
        ui.horizontal(|ui| {
            let scan = if rows.catalog.scanning() {
                "正在扫描 · "
            } else {
                ""
            };
            ui.label(
                RichText::new(format!("{scan}{} 份文档", paths.len())).color(appearance::muted(ui)),
            );
            if wide
                && self.collapsed
                && (filters.folder.is_some() || self.scope != sidebar::Scope::All)
            {
                let name = self.scope_name(filters, rows.library);
                ui.add_sized([222., 32.], egui::Label::new(&name).truncate())
                    .on_hover_text(&name);
                if appearance::named_button(ui, "×", "清除导航范围", true).clicked() {
                    self.clear_scope();
                    filters.folder = None;
                    ui.ctx().request_repaint();
                }
            }
            if let Some(path) = &rows.catalog.first_error {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("{} 个位置不可用", rows.catalog.skipped),
                )
                .on_hover_text(path.display().to_string());
            }
        });
        if paths.is_empty() {
            if !rows.catalog.scanning() {
                empty(
                    ui,
                    if rows.catalog.books.is_empty() {
                        "文件夹中没有可阅读的文档"
                    } else {
                        "没有匹配的文档"
                    },
                );
            }
            return action;
        }
        ui.spacing_mut().item_spacing.y = 0.;
        let doc = if self.grid {
            grid::show(ui, rows, &paths)
        } else {
            table::show(ui, rows, &paths, &mut filters.order, &mut self.descending)
        };
        action.or(doc)
    }

    fn paths<'a>(
        &self,
        catalog: &'a Catalog,
        library: &ReadingLibrary,
        filters: &Filters,
    ) -> Vec<&'a Path> {
        let query = filters.query.trim().to_lowercase();
        let mut paths: Vec<_> = catalog
            .ordered()
            .filter(|(path, book)| {
                let explicit = library.personal().categories.get(*path);
                filters.matches(path, book, explicit, &query)
                    && self.scope.matches(library, path, book, explicit)
            })
            .map(|(path, _)| path)
            .collect();
        if filters.order == Order::Progress {
            // Progress changes independently of scans. Rank only the filtered
            // set; no progress is different from a known position of 0%.
            paths.sort_by_cached_key(|p| {
                let progress = rows::fraction(library, p);
                let key = progress.unwrap_or_default().to_bits();
                (progress.is_none(), if self.descending { !key } else { key })
            });
        } else if self.descending {
            paths.reverse();
        }
        paths
    }

    fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        rows: &rows::Documents<'_>,
        filters: &mut Filters,
        wide: bool,
    ) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            let nav_width = if wide { 102. } else { 132. };
            let controls = nav_width + 76. + 118. + 38. + ui.spacing().item_spacing.x * 4.;
            let available = ui.available_width() - controls;
            let width = available.min(520.);
            search(
                ui,
                Page::Library.search_id(),
                &mut filters.query,
                "搜索书名、作者或文件名",
                width,
            );
            if available > width {
                ui.add_space(available - width);
            }
            if wide {
                let label = if self.collapsed {
                    "展开导航"
                } else {
                    "收起导航"
                };
                if ui
                    .add_sized([nav_width, 32.], egui::Button::new(label))
                    .clicked()
                {
                    self.collapsed = !self.collapsed;
                }
            } else {
                action = self.popup(ui, rows, filters, nav_width);
            }
            filters.filter_menu(ui, rows.catalog, rows.library, 76.);
            browse::combo(ui, "book-sort", filters.order.label(), 118., |ui| {
                for order in [
                    Order::Path,
                    Order::Title,
                    Order::Author,
                    Order::Format,
                    Order::Progress,
                ] {
                    if ui
                        .selectable_value(&mut filters.order, order, order.label())
                        .clicked()
                    {
                        self.descending = false;
                        ui.close();
                    }
                }
                ui.separator();
                ui.selectable_value(&mut self.descending, false, "升序");
                ui.selectable_value(&mut self.descending, true, "降序");
            });
            grid::view_button(ui, &mut self.grid);
        });
        action
    }
}
