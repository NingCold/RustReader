use super::*;
use crate::storage::PersonalLibrary;
use appearance::line;
use std::borrow::Cow;

pub(super) const HEIGHT: f32 = 96.;

pub(super) struct Documents<'a> {
    pub library: &'a ReadingLibrary,
    pub selection: &'a mut manage::Selection,
    pub page: Page,
    pub opened: &'a BTreeSet<PathBuf>,
    pub catalog: &'a Catalog,
    pub covers: &'a mut Covers,
    pub category: &'a mut String,
}

pub(super) fn filename(path: &Path) -> Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

// Keep the leading distinctive directory, even when two editions are both
// in a subdirectory with the same name (e.g. "初稿/2026" and "定稿/2026").
pub(super) fn folder_label<'a>(path: &'a Path, paths: &[&Path]) -> Option<&'a Path> {
    let parent = path.parent()?;
    for ancestor in parent.ancestors().skip(1) {
        let suffix = path.strip_prefix(ancestor).ok()?;
        if !paths.iter().any(|p| *p != path && p.ends_with(suffix)) {
            return suffix.parent();
        }
    }
    Some(parent)
}

fn root_prefix<'a>(root: &'a Path, roots: &BTreeSet<PathBuf>) -> Option<&'a Path> {
    root.ancestors().skip(1).find(|ancestor| {
        root.strip_prefix(ancestor)
            .is_ok_and(|suffix| !roots.iter().any(|p| p != root && p.ends_with(suffix)))
    })
}

pub(super) fn short_root<'a>(root: &'a Path, roots: &BTreeSet<PathBuf>) -> &'a Path {
    root_prefix(root, roots)
        .and_then(|p| root.strip_prefix(p).ok())
        .unwrap_or(root)
}

// A library row includes the chosen root and its subfolder. Compare only
// configured roots here: a directory with many files must stay cheap to scroll.
pub(super) fn indexed_folder<'a>(path: &'a Path, roots: &BTreeSet<PathBuf>) -> Option<&'a Path> {
    let parent = path.parent()?;
    let prefix = roots
        .iter()
        .find(|root| path.starts_with(root))
        .and_then(|root| root_prefix(root, roots));
    Some(
        prefix
            .and_then(|p| parent.strip_prefix(p).ok())
            .unwrap_or(parent),
    )
}

pub(super) fn click_row(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    name: String,
) -> egui::Response {
    let r = ui.interact(rect, id, egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name.as_str()));
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
    if r.hovered() || r.has_focus() || r.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 8., appearance::chrome(ui));
    }
    if r.has_focus() {
        ui.painter().rect_stroke(
            rect,
            8.,
            Stroke::new(1.5, appearance::accent(ui)),
            egui::StrokeKind::Inside,
        );
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn fraction(library: &ReadingLibrary, path: &Path) -> Option<f32> {
    if let Some(record) = library.personal().text.get(path) {
        return Some(record.progress.clamp(0., 1.));
    }
    let pdf = library.view_ref(path)?;
    let page = pdf.anchor.page.saturating_add(1);
    pdf.page_count
        .filter(|&n| n >= page)
        .map(|n| page as f32 / n as f32)
}

pub(super) fn position(library: &ReadingLibrary, path: &Path) -> (String, Option<f32>) {
    let fraction = fraction(library, path);
    let label = if let Some(pdf) = library.view_ref(path) {
        let page = pdf.anchor.page.saturating_add(1);
        if let Some(n) = pdf.page_count.filter(|&n| n >= page) {
            format!("{page} / {n} 页")
        } else {
            format!("第 {page} 页")
        }
    } else if let Some(value) = fraction {
        format!("{:.0}%", value * 100.)
    } else {
        String::new()
    };
    (label, fraction)
}

fn progress(ui: &egui::Ui, content: Rect, label: &str, fraction: Option<f32>) -> f32 {
    if label.is_empty() {
        return content.right();
    }
    let track = fraction.is_some() && content.width() >= 350.;
    let page = ui.painter().text(
        content.right_center() - vec2(0., if track { 4. } else { 0. }),
        Align2::RIGHT_CENTER,
        label,
        egui::FontId::proportional(15.),
        appearance::accent(ui),
    );
    let mut end = page.left();
    if let Some(fraction) = fraction.filter(|_| track) {
        end = end.min(content.right() - (content.width() * 0.23).clamp(86., 148.));
        let bar = Rect::from_min_size(
            egui::pos2(end, content.center().y + 18.),
            vec2(content.right() - end, 4.),
        );
        ui.painter().rect_filled(bar, 2., appearance::border(ui));
        if fraction > 0. {
            ui.painter().rect_filled(
                Rect::from_min_size(
                    bar.min,
                    vec2((bar.width() * fraction).max(1.), bar.height()),
                ),
                2.,
                appearance::accent(ui),
            );
        }
    }
    end - 16.
}

impl Documents<'_> {
    pub fn show(&mut self, ui: &mut egui::Ui, path: &Path, paths: &[&Path]) -> Option<Action> {
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), HEIGHT));
        let mut main = rect.shrink2(vec2(0., 3.));
        main.max.x -= 78.;
        let (label, fraction) = position(self.library, path);
        let r = click_row(
            ui,
            main,
            row_id(path),
            if label.is_empty() {
                path.display().to_string()
            } else {
                format!("{}，{label}", path.display())
            },
        )
        .on_hover_text(path.display().to_string());
        if !ui.is_rect_visible(rect) {
            return r.clicked().then(|| Action::Open(path.to_owned()));
        }

        let personal = self.library.personal();
        let category = personal.categories.get(path);
        let content = main.shrink2(vec2(12., 0.));
        let slot = Rect::from_center_size(content.left_center() + vec2(28., 0.), vec2(56., 76.));
        let format = catalog::format(path).unwrap_or("PDF");
        let record = personal.text.get(path);
        let file = filename(path);
        let (title, author, tags) = self.catalog.details(path, personal);
        let title = if title.is_empty() {
            file.as_ref()
        } else {
            title
        };
        if let Some(texture) = self.covers.get(path, ui.ctx()) {
            paint_cover(ui, slot, texture);
        } else {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            grid::fallback(ui, slot, if title == file { &name } else { title }, format);
        }
        let duplicate = self.page != Page::Library
            && paths.iter().any(|p| {
                *p != path
                    && (p.file_name() == path.file_name()
                        || !title.is_empty() && self.catalog.details(p, personal).0 == title)
            });
        let folder = if self.page == Page::Library {
            indexed_folder(path, &personal.folders)
        } else if duplicate {
            folder_label(path, paths)
        } else {
            None
        }
        .map(|p| p.to_string_lossy())
        .unwrap_or_default();
        let mut info = Vec::new();
        if !folder.is_empty() {
            info.push(folder.as_ref());
        }
        if !author.is_empty() {
            info.push(author);
        }
        info.push(format);
        if let Some(tag) = category.or_else(|| tags.first()) {
            info.push(tag);
        }
        let chapter = record.map_or("", |r| r.chapter.as_str());
        let origin = slot.right_center() + vec2(18., 0.);
        let width = progress(ui, content, &label, fraction) - origin.x;
        let top = if chapter.is_empty() { -12. } else { -24. };
        let is_open = self.opened.contains(path);
        let gap = if is_open { 14. } else { 0. };
        if is_open {
            ui.painter()
                .circle_filled(origin + vec2(4., top), 3.5, appearance::accent(ui));
        }
        line(
            ui,
            origin + vec2(gap, top),
            width - gap,
            appearance::emphasis(ui, title, 18.),
        );
        line(
            ui,
            origin + vec2(0., top + 24.),
            width,
            RichText::new(info.join(" · "))
                .size(14.)
                .color(appearance::muted(ui)),
        );
        if !chapter.is_empty() {
            line(
                ui,
                origin + vec2(0., top + 46.),
                width,
                RichText::new(chapter)
                    .size(14.)
                    .color(appearance::muted(ui)),
            );
        }
        self.controls(
            ui,
            path,
            &r,
            rect.right_center() - vec2(21., 0.),
            Some(rect.right_center() - vec2(57., 0.)),
        )
    }

    pub(super) fn controls(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        row: &egui::Response,
        center: egui::Pos2,
        star_center: Option<egui::Pos2>,
    ) -> Option<Action> {
        if self.selection.active {
            self.selection.cell(ui, path, row, center);
            return None;
        }
        let personal = self.library.personal();
        let favorite = personal.favorites.contains(path);
        if let Some(pos) = star_center
            && star(ui, path, pos, favorite)
        {
            return Some(Action::Favorite(path.to_owned(), !favorite));
        }
        more_actions(
            ui,
            path,
            row,
            center,
            self.library,
            self.category,
            self.page == Page::Recent,
        )
        .or_else(|| row.clicked().then(|| Action::Open(path.to_owned())))
    }
}
// Outline the actual page rather than its slot: wide and white covers should
// keep their original proportions and remain distinct from the shelf.
pub(super) fn paint_cover(ui: &egui::Ui, slot: Rect, texture: &egui::TextureHandle) {
    let size = texture.size_vec2();
    let scale = (slot.width() / size.x).min(slot.height() / size.y);
    let page = Rect::from_center_size(slot.center(), size * scale);
    ui.painter().image(
        texture.id(),
        page,
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        egui::Color32::WHITE,
    );
    ui.painter().rect_stroke(
        page,
        0.,
        Stroke::new(1., appearance::border(ui)),
        egui::StrokeKind::Outside,
    );
}

fn control(
    ui: &mut egui::Ui,
    path: &Path,
    name: &str,
    center: egui::Pos2,
    active: bool,
) -> egui::Response {
    let rect = Rect::from_center_size(center, Vec2::splat(34.));
    let id = row_id(path).with(name);
    let r = ui.interact(rect, id, egui::Sense::click());
    r.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            active,
            format!("{name} {}", filename(path)),
        )
    });
    if r.hovered() || r.has_focus() || r.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 7., appearance::chrome(ui));
    }
    if r.has_focus() {
        ui.painter().rect_stroke(
            rect,
            7.,
            Stroke::new(1., appearance::accent(ui)),
            egui::StrokeKind::Inside,
        );
    }
    r.on_hover_text(name)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn star(ui: &mut egui::Ui, path: &Path, center: egui::Pos2, active: bool) -> bool {
    let name = if active { "取消收藏" } else { "收藏" };
    let r = control(ui, path, name, center, active);
    let ink = if active || r.hovered() {
        appearance::accent(ui)
    } else {
        appearance::muted(ui)
    };
    let corners: Vec<_> = (0..10)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::TAU / 10.;
            let radius = if i % 2 == 0 { 10. } else { 5. };
            center + vec2(angle.sin(), -angle.cos()) * radius
        })
        .collect();
    if active {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, ink);
        for (i, &p) in corners.iter().enumerate() {
            mesh.colored_vertex(p, ink);
            let i = i as u32;
            mesh.add_triangle(0, i + 1, (i + 1) % 10 + 1);
        }
        ui.painter().add(mesh);
    }
    ui.painter()
        .add(egui::Shape::closed_line(corners, Stroke::new(1.5, ink)));
    r.clicked()
}

fn more_actions(
    ui: &mut egui::Ui,
    path: &Path,
    row: &egui::Response,
    center: egui::Pos2,
    library: &ReadingLibrary,
    value: &mut String,
    recent: bool,
) -> Option<Action> {
    use crate::storage::ReadingStatus;
    let personal = library.personal();
    let menu = row_id(path).with("actions");
    let open = egui::Popup::is_id_open(ui.ctx(), menu);
    let r = control(ui, path, "更多操作", center, open);
    for x in [-6., 0., 6.] {
        ui.painter()
            .circle_filled(center + vec2(x, 0.), 1.65, appearance::muted(ui));
    }
    let context_menu = row.secondary_clicked()
        || row.has_focus()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
    if context_menu {
        egui::Popup::open_id(ui.ctx(), menu);
    }
    if r.clicked() || context_menu {
        *value = personal.categories.get(path).cloned().unwrap_or_default();
    }
    let mut result = None;
    egui::Popup::menu(&r)
        .id(menu)
        .align(egui::RectAlign::BOTTOM_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(184.)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.spacing_mut().button_padding.x = 10.;
            if ui.button(("打开", egui::Atom::grow())).clicked() {
                result = Some(Action::Open(path.to_owned()));
            }
            if ui.button(("在文件夹中显示", egui::Atom::grow())).clicked() {
                result = Some(Action::Reveal(path.to_owned()));
            }
            if ui.button(("复制文件路径", egui::Atom::grow())).clicked() {
                result = Some(Action::CopyPath(path.to_owned()));
            }
            ui.separator();
            let favorite = personal.favorites.contains(path);
            let label = if favorite {
                "取消收藏"
            } else {
                "加入收藏"
            };
            if ui.button((label, egui::Atom::grow())).clicked() {
                result = Some(Action::Favorite(path.to_owned(), !favorite));
            }
            if let Some(name) = ui
                .menu_button("设置分类", |ui| {
                    categories(ui, personal, Some(path), value)
                })
                .inner
                .flatten()
            {
                result = Some(Action::Category(path.to_owned(), name));
            }
            let status = library.status(path);
            for (next, title) in [
                (ReadingStatus::Read, "标记为已读"),
                (ReadingStatus::Unread, "标记为未读"),
            ] {
                if status != next && ui.button((title, egui::Atom::grow())).clicked() {
                    result = Some(Action::Status(path.to_owned(), next));
                }
            }
            ui.separator();
            if (recent || favorite) && ui.button(("重新定位…", egui::Atom::grow())).clicked()
            {
                result = Some(Action::Locate(path.to_owned()));
            }
            if ui.button(("文档信息", egui::Atom::grow())).clicked() {
                result = Some(Action::Info(path.to_owned()));
            }
            if recent {
                ui.separator();
                if ui
                    .button(("从阅读记录中移除", egui::Atom::grow()))
                    .on_hover_text("保留文件、阅读进度和个人标记")
                    .clicked()
                {
                    result = Some(Action::RemoveRecent(path.to_owned()));
                }
            }
            if result.is_some() {
                ui.close();
            }
        });
    result
}

pub(super) fn categories(
    ui: &mut egui::Ui,
    personal: &PersonalLibrary,
    path: Option<&Path>,
    value: &mut String,
) -> Option<String> {
    ui.set_width(228.);
    ui.spacing_mut().button_padding.x = 10.;
    let current = path.and_then(|path| personal.categories.get(path));
    let mut choice = None;
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(value)
                .hint_text("分类名称")
                .char_limit(48)
                .margin(6.)
                .desired_width(150.),
        );
        let save = ui.add_enabled(
            !value.trim().is_empty(),
            egui::Button::new("保存").min_size(vec2(54., 32.)),
        );
        if save.clicked()
            || (save.enabled()
                && field.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            choice = Some(value.trim().to_owned());
        }
    });
    if !personal.categories.is_empty() {
        ui.separator();
        let names: Vec<_> = personal
            .categories
            .values()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        egui::ScrollArea::vertical().max_height(168.).show_rows(
            ui,
            ui.spacing().interact_size.y,
            names.len(),
            |ui, rows| {
                for &name in &names[rows] {
                    if ui
                        .add(
                            egui::Button::selectable(
                                current == Some(name),
                                (name, egui::Atom::grow()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(name)
                        .clicked()
                    {
                        choice = Some(name.clone());
                    }
                }
            },
        );
    }
    if current.is_some() || path.is_none() {
        ui.separator();
        if ui.button(("移除分类", egui::Atom::grow())).clicked() {
            choice = Some(String::new());
        }
    }
    choice
}

struct Note<'a> {
    path: &'a Path,
    key: String,
    page: Option<usize>,
    body: &'a str,
    quote: &'a str,
}

fn all_notes<'a>(library: &'a ReadingLibrary, query: &str) -> Vec<Note<'a>> {
    let mut notes = Vec::new();
    for (path, marks) in library.all_marks() {
        for (&page, body) in &marks.notes {
            notes.push(Note {
                path,
                key: page.to_string(),
                page: Some(page),
                body,
                quote: "",
            });
        }
    }
    for (path, record) in &library.personal().text {
        for (key, mark) in &record.notes {
            notes.push(Note {
                path,
                key: key.clone(),
                page: None,
                body: &mark.body,
                quote: &mark.quote,
            });
        }
    }
    let query = query.trim().to_lowercase();
    if !query.is_empty() {
        notes.retain(|n| {
            n.body.to_lowercase().contains(&query)
                || n.quote.to_lowercase().contains(&query)
                || filename(n.path).to_lowercase().contains(&query)
                || library
                    .personal()
                    .text
                    .get(n.path)
                    .is_some_and(|t| t.title.to_lowercase().contains(&query))
        });
    }
    notes
}

pub(super) fn notes(
    ui: &mut egui::Ui,
    library: &ReadingLibrary,
    query: &mut String,
) -> Option<Action> {
    search(
        ui,
        Page::Notes.search_id(),
        query,
        "搜索笔记、摘录或书名",
        ui.available_width().min(450.),
    );
    let notes = all_notes(library, query);
    if notes.is_empty() {
        empty(
            ui,
            if query.is_empty() {
                "暂无笔记"
            } else {
                "没有匹配的笔记"
            },
        );
        return None;
    }
    let paths: Vec<_> = notes.iter().map(|n| n.path).collect();
    let mut action = None;
    ui.spacing_mut().item_spacing.y = 0.;
    egui::ScrollArea::vertical().id_salt("all-notes").show_rows(
        ui,
        96.,
        notes.len(),
        |ui, range| {
            for n in &notes[range] {
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 96.));
                let id = egui::Id::unique(("note", n.path, n.key.as_str()));
                let body = n.body.trim().lines().next().unwrap_or_default();
                let quote = n.quote.trim().lines().next().unwrap_or_default();
                let (body, quote) = if body.is_empty() {
                    (quote, "")
                } else {
                    (body, quote)
                };
                let r = click_row(
                    ui,
                    rect.shrink2(vec2(0., 3.)),
                    id,
                    format!("{}，{body}", n.path.display()),
                )
                .on_hover_text(n.path.display().to_string());
                if r.clicked() {
                    action = Some(Action::Jump(n.path.to_owned(), n.key.clone()));
                }
                let file = filename(n.path);
                let title = library
                    .personal()
                    .text
                    .get(n.path)
                    .filter(|t| !t.title.is_empty())
                    .map_or(file.as_ref(), |t| &t.title);
                let mut source = title.to_owned();
                if let Some(folder) =
                    folder_label(n.path, &paths).filter(|p| !p.as_os_str().is_empty())
                {
                    source.push_str(&format!(" · {}", folder.display()));
                }
                if let Some(page) = n.page {
                    source.push_str(&format!(" · 第 {} 页", page.saturating_add(1)));
                }
                let origin = rect.left_center() + vec2(14., 0.);
                let width = rect.width() - 72.;
                let more = ui.interact(
                    Rect::from_center_size(rect.right_center() - vec2(24., 0.), Vec2::splat(34.)),
                    id.with("origin"),
                    egui::Sense::click(),
                );
                more.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        ui.is_enabled(),
                        format!("笔记出处 {}", filename(n.path)),
                    )
                });
                let center = more.rect.center();
                for x in [-6., 0., 6.] {
                    ui.painter()
                        .circle_filled(center + vec2(x, 0.), 1.65, appearance::muted(ui));
                }
                egui::Popup::menu(&more).show(|ui| {
                    if ui.button("重新定位…").clicked() {
                        action = Some(Action::Locate(n.path.to_owned()));
                        ui.close();
                    }
                });
                let h = if quote.is_empty() { 13. } else { 25. };
                line(
                    ui,
                    origin - vec2(0., h),
                    width,
                    appearance::emphasis(ui, body, 17.),
                );
                if !quote.is_empty() {
                    line(
                        ui,
                        origin,
                        width,
                        RichText::new(quote).size(15.).color(appearance::muted(ui)),
                    );
                }
                line(
                    ui,
                    origin + vec2(0., h),
                    width,
                    RichText::new(source)
                        .size(14.)
                        .color(appearance::accent(ui)),
                );
            }
        },
    );
    action
}
