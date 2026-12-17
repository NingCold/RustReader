//! Reading history, favorites and notes are independent of the optional folder index.
mod browse;
mod catalog;
mod favorites;
mod grid;
mod library;
mod manage;
mod relocate;
mod rows;
#[cfg(test)]
mod tests;

use super::{Picker, RustReaderApp, appearance, picker::Picked};
use crate::storage::ReadingLibrary;
use browse::{Filters, FolderAction, group, matches_search, search};
use catalog::{Catalog, Covers};
use eframe::egui::{self, Align, Align2, Layout, Rect, RichText, Stroke, Vec2, vec2};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub(super) fn tab_folder<'a>(path: &'a Path, paths: &[&Path]) -> Option<&'a Path> {
    rows::folder_label(path, paths)
}

const OPEN_SIZE: Vec2 = vec2(122., 40.);
const ADD_FOLDER: Vec2 = vec2(112., 32.);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Page {
    #[default]
    Recent,
    Favorites,
    Library,
    Notes,
}

#[derive(Default)]
pub(super) struct Shelf {
    page: Page,
    preferences: crate::storage::ShelfPreferences,
    folded: BTreeSet<browse::Group>,
    opened: BTreeSet<PathBuf>,
    details: Option<PathBuf>,
    selection: manage::Selection,
    relocation: relocate::Relocation,
    catalog: Catalog,
    covers: Covers,
    filters: Filters,
    navigation: library::Navigation,
    recent_query: String,
    favorites_query: String,
    favorites_category: String,
    notes_query: String,
    category: String,
}

enum Action {
    Open(PathBuf),
    Reveal(PathBuf),
    CopyPath(PathBuf),
    Info(PathBuf),
    Status(PathBuf, crate::storage::ReadingStatus),
    MoveFavorite(PathBuf, PathBuf),
    Locate(PathBuf),
    Folder(FolderAction),
    Jump(PathBuf, String),
    Favorite(PathBuf, bool),
    Category(PathBuf, String),
    RemoveRecent(PathBuf),
}

pub(super) fn row_id(path: &Path) -> egui::Id {
    egui::Id::unique(("continue-reading", path))
}

impl RustReaderApp {
    pub(super) fn poll_shelf(&mut self, ctx: &egui::Context) {
        match self.poll_dialog() {
            Some(Picked::Files(paths)) => {
                for path in paths {
                    self.open(path);
                }
            }
            Some(Picked::Replacement(to)) => self.confirm_location(to),
            Some(Picked::Folder(path)) => {
                self.shelf.selection.cancel();
                self.set_folder(path, true);
                self.shelf.filters.reset_scope();
                self.shelf.navigation.clear_scope();
                self.shelf.page = Page::Library;
                self.refresh_shelf(ctx);
            }
            None => {}
        }
        if self.shelf.catalog.loading_favorites() {
            self.shelf
                .catalog
                .poll_favorites(self.library.personal(), ctx);
        }
        if self.shelf.catalog.scanning() {
            self.shelf
                .catalog
                .poll(&self.library.personal().folders, ctx);
        }
    }

    fn refresh_shelf(&mut self, ctx: &egui::Context) {
        self.shelf.covers = Covers::default();
        self.shelf
            .catalog
            .refresh(&self.library.personal().folders, ctx);
    }

    fn add_folder_button(&mut self, ui: &mut egui::Ui) {
        let caption = self.picker_caption(Picker::Folder, "添加文件夹…");
        if ui
            .add_enabled(
                self.storage_loaded && self.dialog.is_none(),
                egui::Button::new(caption).min_size(ADD_FOLDER),
            )
            .clicked()
        {
            self.choose(Picker::Folder, ui.ctx());
        }
    }

    pub(super) fn home(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(appearance::surface(ui)))
            .show(ui, |ui| {
                let size = ui.available_size();
                ui.vertical_centered(|ui| {
                    ui.add_space((size.y * 0.045).clamp(12., 40.));
                    let wide = match self.shelf.page {
                        Page::Favorites => self.shelf.preferences.favorites_grid,
                        Page::Library => true,
                        _ => false,
                    };
                    let width = (size.x - 48.).clamp(1., if wide { 1440. } else { 1120. });
                    ui.allocate_ui_with_layout(
                        vec2(width, (ui.available_height() - 12.).max(0.)),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(width);
                            ui.horizontal(|ui| {
                                ui.set_height(OPEN_SIZE.y);
                                if self.shelf.selection.active {
                                    if let Some(op) = self.shelf.selection.toolbar(
                                        ui,
                                        &self.library,
                                        &mut self.shelf.category,
                                    ) {
                                        self.apply_to_selection(op);
                                    }
                                    return;
                                }
                                self.shelf.tabs(ui);
                                if !self.welcome() {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        self.open_button(ui);
                                        if self.can_select()
                                            && ui
                                                .add_sized([76., 36.], egui::Button::new("多选"))
                                                .clicked()
                                        {
                                            self.shelf.category.clear();
                                            self.shelf.selection.active = true;
                                        }
                                    });
                                }
                            });
                            ui.separator();
                            ui.add_space(8.);
                            if self.welcome() {
                                ui.vertical_centered(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.;
                                    ui.add_space(((ui.available_height() - 236.) * 0.40).max(0.));
                                    appearance::app_mark(ui, 76.);
                                    ui.add_space(12.);
                                    ui.label(appearance::emphasis(ui, "RustReader", 32.));
                                    ui.add_space(26.);
                                    self.open_button(ui);
                                    ui.add_space(12.);
                                    self.add_folder_button(ui);
                                });
                                return;
                            }
                            if self.shelf.page == Page::Library {
                                self.folders(ui);
                            }
                            self.shelf.covers.poll(ui.ctx(), self.worker.requests());
                            self.shelf
                                .opened
                                .retain(|p| self.tabs.iter().any(|t| t.path() == p));
                            for tab in &self.tabs {
                                if !self.shelf.opened.contains(tab.path()) {
                                    self.shelf.opened.insert(tab.path().to_owned());
                                }
                            }
                            let action = self.shelf.show_list(ui, &self.library);
                            self.shelf
                                .navigation
                                .preferences(&self.shelf.filters, &mut self.shelf.preferences);
                            if self.storage_loaded
                                && self
                                    .history
                                    .pending
                                    .update_shelf(&mut self.library, self.shelf.preferences)
                            {
                                self.dirty_since.get_or_insert_with(std::time::Instant::now);
                            }
                            match action {
                                Some(Action::Open(path)) => self.open(path),
                                Some(Action::Reveal(path)) => self.tab_session.reveal_path(&path),
                                Some(Action::CopyPath(path)) => {
                                    self.tab_session.copy_path(ui.ctx(), &path)
                                }
                                Some(Action::Folder(op)) => self.manage_folder(ui.ctx(), op),
                                Some(Action::Locate(path)) => self.locate(ui.ctx(), path),
                                Some(Action::Status(path, status)) => {
                                    self.set_reading_status(&path, status)
                                }
                                Some(Action::MoveFavorite(from, to)) => {
                                    if self.history.pending.move_favorite(
                                        &mut self.library,
                                        &from,
                                        &to,
                                    ) {
                                        self.dirty_since
                                            .get_or_insert_with(std::time::Instant::now);
                                    }
                                }
                                Some(Action::Info(path)) => self.shelf.details = Some(path),
                                Some(Action::Jump(path, key)) => self.open_note(path, key),
                                Some(Action::Favorite(path, on)) => self.set_favorite(path, on),
                                Some(Action::Category(path, name)) => self.set_category(path, name),
                                Some(Action::RemoveRecent(path)) => self.remove_recent(&path),
                                None => {}
                            }
                        },
                    );
                });
            });
        self.shelf.details_dialog(ui.ctx(), &self.library);
    }

    fn can_select(&self) -> bool {
        self.storage_loaded
            && match self.shelf.page {
                Page::Recent => !self.welcome(),
                Page::Favorites => !self.library.personal().favorites.is_empty(),
                Page::Library => !self.shelf.catalog.books.is_empty(),
                Page::Notes => false,
            }
    }

    fn welcome(&self) -> bool {
        self.shelf.page == Page::Recent && self.library.recent().len() == 0
    }

    fn folders(&mut self, ui: &mut egui::Ui) {
        let roots = &self.library.personal().folders;
        if roots.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.3);
                self.add_folder_button(ui);
            });
            return;
        }
        if !self.shelf.catalog.scanning() {
            self.shelf.catalog.poll(roots, ui.ctx());
        }
        self.shelf.navigation.pending = self.picker_caption(Picker::Folder, "").to_owned();
    }

    fn manage_folder(&mut self, ctx: &egui::Context, op: FolderAction) {
        match op {
            FolderAction::Add => self.choose(Picker::Folder, ctx),
            FolderAction::Refresh => self.refresh_shelf(ctx),
            FolderAction::Remove(root) => {
                self.shelf.selection.cancel();
                self.set_folder(root, false);
                self.shelf.filters.reset_scope();
                self.shelf.navigation.clear_scope();
                self.refresh_shelf(ctx);
            }
        }
    }

    fn open_button(&mut self, ui: &mut egui::Ui) {
        let caption = self.picker_caption(Picker::Files, "打开文件…");
        let open = ui.scope(|ui| {
            let accent = appearance::accent(ui);
            let ink = appearance::ink(ui);
            let on_accent = appearance::surface(ui);
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = accent;
            widgets.hovered.weak_bg_fill = ink;
            widgets.active.weak_bg_fill = ink;
            widgets.inactive.bg_stroke = Stroke::NONE;
            widgets.hovered.bg_stroke = Stroke::NONE;
            widgets.active.bg_stroke = Stroke::new(2., accent);
            ui.add_enabled(
                self.dialog.is_none(),
                egui::Button::new(RichText::new(caption).size(16.).color(on_accent))
                    .frame(true)
                    .corner_radius(8)
                    .min_size(OPEN_SIZE),
            )
            .on_hover_text("打开文件（Ctrl+O），也可以将文件拖入窗口")
        });
        if open.inner.clicked() {
            self.choose(Picker::Files, ui.ctx());
        }
    }
}

impl Filters {
    fn reset_scope(&mut self) {
        *self = Self {
            order: self.order,
            ..Default::default()
        };
    }
}

impl Shelf {
    pub(super) fn restore(&mut self, preferences: crate::storage::ShelfPreferences) {
        self.preferences = preferences;
        self.navigation.restore(&mut self.filters, preferences);
    }
    pub(super) fn modal(&self) -> bool {
        self.details.is_some() || self.relocation.modal()
    }

    fn details_dialog(&mut self, ctx: &egui::Context, library: &ReadingLibrary) {
        let Some(path) = &self.details else { return };
        let (title, author, _) = self.catalog.details(path, library.personal());
        let location = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        let (position, _) = rows::position(library, path);
        let dialog = egui::Modal::new(egui::Id::unique("shelf-file-details")).show(ctx, |ui| {
            ui.set_width(420.);
            ui.heading("文档信息");
            ui.separator();
            for (key, value) in [
                ("文件名", rows::filename(path).into_owned()),
                ("书名", title.to_owned()),
                ("作者", author.to_owned()),
                ("格式", catalog::format(path).unwrap_or("").to_owned()),
                (
                    "阅读状态",
                    match library.status(path) {
                        crate::storage::ReadingStatus::Read => "已读",
                        crate::storage::ReadingStatus::Reading => "在读",
                        crate::storage::ReadingStatus::Unread => "未读",
                    }
                    .into(),
                ),
                ("阅读进度", position),
                (
                    "分类",
                    library
                        .personal()
                        .categories
                        .get(path)
                        .cloned()
                        .unwrap_or_default(),
                ),
                ("位置", location.display().to_string()),
            ] {
                if !value.is_empty() {
                    ui.horizontal_top(|ui| {
                        ui.add_sized(
                            [72., 22.],
                            egui::Label::new(RichText::new(key).color(appearance::muted(ui))),
                        );
                        ui.add(egui::Label::new(value).selectable(true).wrap());
                    });
                }
            }
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.button("关闭").clicked()
            })
            .inner
        });
        if dialog.inner || dialog.should_close() {
            self.details = None;
        }
    }

    pub(super) fn continue_reading(&mut self) {
        self.selection.cancel();
        self.page = Page::Recent;
        // Alt+Home targets the first recent file, even after a search.
        self.recent_query.clear();
        self.folded.clear();
    }

    pub(super) fn search_id(&self) -> egui::Id {
        self.page.search_id()
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            for (page, title) in [
                (Page::Recent, "阅读记录"),
                (Page::Favorites, "收藏"),
                (Page::Library, "书库"),
                (Page::Notes, "笔记"),
            ] {
                let active = page == self.page;
                let text = if active {
                    appearance::emphasis(ui, title, 18.).color(appearance::accent(ui))
                } else {
                    RichText::new(title).size(17.).color(appearance::muted(ui))
                };
                let response = ui.add(
                    egui::Button::new(text)
                        .frame_when_inactive(false)
                        .min_size(vec2(if page == Page::Recent { 96. } else { 64. }, 38.)),
                );
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Tab, true, active, title)
                });
                if active {
                    let bottom = response.rect.center_bottom() + vec2(0., 4.);
                    ui.painter().rect_filled(
                        Rect::from_center_size(bottom, vec2(response.rect.width() - 18., 3.)),
                        2.,
                        appearance::accent(ui),
                    );
                }
                if response.clicked() {
                    self.page = page;
                    ui.ctx().request_repaint();
                }
            }
        });
    }

    fn show_list(&mut self, ui: &mut egui::Ui, library: &ReadingLibrary) -> Option<Action> {
        let personal = library.personal();
        let id = self.search_id();
        let paths = match self.page {
            Page::Recent => {
                search(
                    ui,
                    id,
                    &mut self.recent_query,
                    "搜索书名、作者或文件名",
                    ui.available_width().min(450.),
                );
                ui.add_space(6.);
                let needle = self.recent_query.trim().to_lowercase();
                let paths: Vec<_> = library
                    .recent()
                    .map(|(p, _)| p.as_path())
                    .filter(|p| {
                        let (title, author, _) = self.catalog.details(p, personal);
                        matches_search(p, title, author, &needle)
                    })
                    .collect();
                self.selection.restrict(&paths);
                if paths.is_empty() {
                    empty(ui, "没有匹配的文档");
                    return None;
                }
                paths
            }
            Page::Favorites => {
                if !self.catalog.loading_favorites() {
                    self.catalog.poll_favorites(personal, ui.ctx());
                }
                let paths = favorites::show(
                    ui,
                    library,
                    &self.catalog,
                    &mut self.favorites_query,
                    &mut self.favorites_category,
                    &mut self.preferences,
                );
                ui.add_space(12.);
                self.selection.restrict(&paths);
                if paths.is_empty() {
                    empty(
                        ui,
                        if self.catalog.loading_favorites() {
                            "正在读取书目信息…"
                        } else if self.favorites_query.trim().is_empty()
                            && self.favorites_category.is_empty()
                        {
                            "暂无收藏"
                        } else {
                            "没有匹配的文档"
                        },
                    );
                    return None;
                }
                paths
            }
            Page::Library => {
                if personal.folders.is_empty() {
                    return None;
                }
                self.catalog
                    .prepare_order(if self.filters.order == browse::Order::Progress {
                        browse::Order::Path
                    } else {
                        self.filters.order
                    });
                Vec::new()
            }
            Page::Notes => return rows::notes(ui, library, &mut self.notes_query),
        };
        let mut action = None;
        let mut rows = rows::Documents {
            library,
            page: self.page,
            catalog: &self.catalog,
            covers: &mut self.covers,
            category: &mut self.category,
            opened: &self.opened,
            selection: &mut self.selection,
        };
        if self.page == Page::Library {
            return self.navigation.show(ui, &mut rows, &mut self.filters);
        }
        ui.spacing_mut().item_spacing.y = 0.;
        if self.page == Page::Favorites && self.preferences.favorites_grid {
            return grid::show(ui, &mut rows, &paths);
        }
        let scroll = egui::ScrollArea::vertical()
            .id_salt(("documents", self.page))
            .auto_shrink([false, true]);
        // All recent rows remain keyboard-reachable, including Alt+Home after
        // scrolling down. The two unbounded lists virtualize the offscreen rows.
        if self.page == Page::Recent {
            scroll.show(ui, |ui| {
                let today = chrono::Local::now().date_naive();
                let mut last = None;
                let mut dated = paths
                    .iter()
                    .map(|&p| (group(today, library.last_read(p)), p))
                    .collect::<Vec<_>>();
                // Stable grouping retains the original order of legacy records.
                dated.sort_by_key(|(day, _)| *day);
                for (day, path) in dated {
                    if last != Some(day) {
                        let collapsed = self.folded.contains(&day);
                        if day.heading(ui, collapsed) {
                            if collapsed {
                                self.folded.remove(&day);
                            } else {
                                self.folded.insert(day);
                            }
                        }
                        last = Some(day);
                    }
                    if self.folded.contains(&day) {
                        rows.selection.exclude(path);
                        continue;
                    }
                    if let Some(next) = rows.show(ui, path, &paths) {
                        action = Some(next);
                    }
                }
            });
        } else {
            return grid::list(ui, &mut rows, &paths);
        }
        action
    }
}

fn empty(ui: &mut egui::Ui, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.32);
        ui.label(RichText::new(text).size(17.).color(appearance::muted(ui)));
    });
}
