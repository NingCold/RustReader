//! A collection is independent of the optional folder index and the bounded history.
use super::*;
use crate::storage::ShelfPreferences;
use std::cmp::Reverse;

const SORTS: [&str; 4] = ["按最近阅读", "按收藏时间", "按书名排序", "自定义"];
const MANUAL: u8 = 3;

pub(super) fn show<'a>(
    ui: &mut egui::Ui,
    library: &'a ReadingLibrary,
    catalog: &Catalog,
    query: &mut String,
    category: &mut String,
    preferences: &mut ShelfPreferences,
) -> Vec<&'a Path> {
    ui.horizontal(|ui| {
        let width = ui.available_width();
        let filter = (width * 0.22).clamp(112., 184.);
        let space = width - filter - 128. - 38. - 3. * ui.spacing().item_spacing.x;
        let field = space.min(492.);
        search(
            ui,
            Page::Favorites.search_id(),
            query,
            "搜索书名、作者或文件名",
            field,
        );
        if space > field {
            ui.add_space(space - field);
        }
        let shown = if category.is_empty() {
            "全部分类".to_owned()
        } else {
            category.clone()
        };
        browse::combo(ui, "favorites-category", &shown, filter, |ui| {
            let personal = library.personal();
            let mut categories = BTreeSet::new();
            for path in &personal.favorites {
                if let Some(assigned) = personal.categories.get(path) {
                    categories.insert(assigned);
                }
                categories.extend(catalog.details(path, personal).2);
            }
            if ui
                .selectable_value(category, String::new(), "全部分类")
                .clicked()
            {
                ui.close();
            }
            for tag in categories {
                if ui
                    .add(egui::Button::selectable(category == tag, tag.as_str()).truncate())
                    .on_hover_text(tag)
                    .clicked()
                {
                    category.clone_from(tag);
                    ui.close();
                }
            }
        });
        let order = &mut preferences.favorites_order;
        let shown = SORTS.get(*order as usize).copied().unwrap_or(SORTS[0]);
        let button = browse::combo(ui, "favorites-order", shown, 128., |ui| {
            for (index, label) in SORTS.iter().enumerate() {
                if ui.selectable_value(order, index as u8, *label).clicked() {
                    ui.close();
                }
            }
        });
        if *order == MANUAL {
            button.on_hover_text(if query.trim().is_empty() && category.is_empty() {
                "自定义 · 拖动书籍或用 Ctrl+Shift+方向键调整顺序"
            } else {
                "自定义 · 显示全部收藏后可调整顺序"
            });
        }
        grid::view_button(ui, &mut preferences.favorites_grid);
    });
    paths(
        library,
        catalog,
        query,
        category,
        preferences.favorites_order,
    )
}

fn paths<'a>(
    library: &'a ReadingLibrary,
    catalog: &Catalog,
    query: &str,
    category: &str,
    order: u8,
) -> Vec<&'a Path> {
    let query = query.trim().to_lowercase();
    let personal = library.personal();
    let mut items: Vec<_> = if order == MANUAL {
        library
            .favorite_order()
            .iter()
            .map(PathBuf::as_path)
            .collect()
    } else {
        personal.favorites.iter().map(PathBuf::as_path).collect()
    };
    if !query.is_empty() || !category.is_empty() {
        items.retain(|p| {
            let (title, author, tags) = catalog.details(p, personal);
            (category.is_empty()
                || personal.categories.get(*p).is_some_and(|s| s == category)
                || tags.iter().any(|s| s == category))
                && matches_search(p, title, author, &query)
        });
    }
    // Stable sorting preserves the path order of unknown dates and tied keys.
    match order {
        MANUAL => {}
        1 => items.sort_by_cached_key(|p| Reverse(library.favorited_at(p))),
        2 => items.sort_by_cached_key(|p| {
            let (title, _, _) = catalog.details(p, personal);
            if title.is_empty() {
                rows::filename(p).to_lowercase()
            } else {
                title.to_lowercase()
            }
        }),
        _ => items.sort_by_cached_key(|p| Reverse(library.last_read(p))),
    }
    items
}

// The same interaction applies to grid tiles and list rows. Inspect only this
// viewport's responses, so a folder with thousands of books never requires
// thousands of draggable widgets. The drag remembers a document, not an index.
pub(super) fn arrange(
    ui: &mut egui::Ui,
    rows: &rows::Documents<'_>,
    paths: &[&Path],
    visible: std::ops::Range<usize>,
    columns: usize,
    height: f32,
) -> Option<Action> {
    if rows.page != Page::Favorites {
        return None;
    }
    // Moving to another visible index must never reorder hidden books.
    let enabled = rows.library.shelf.favorites_order == MANUAL
        && !rows.selection.active
        && paths.len() == rows.library.personal().favorites.len();
    reorder(ui, paths, visible, columns, height, enabled)
}

fn reorder(
    ui: &mut egui::Ui,
    paths: &[&Path],
    visible: std::ops::Range<usize>,
    columns: usize,
    height: f32,
    enabled: bool,
) -> Option<Action> {
    let id = egui::Id::unique("reorder-favorite");
    if !enabled
        || egui::Popup::is_any_open(ui.ctx())
        || ui.input(|i| i.key_pressed(egui::Key::Escape))
    {
        ui.data_mut(|d| d.remove::<PathBuf>(id));
        return None;
    }
    let range = visible.start * columns..(visible.end * columns).min(paths.len());
    let (pressed, held, released, dragging, point) = ui.input(|i| {
        let p = &i.pointer;
        (
            p.primary_pressed(),
            p.primary_down(),
            p.primary_released(),
            p.is_decidedly_dragging(),
            p.interact_pos(),
        )
    });
    let mut target = None;
    for index in range {
        let Some(r) = ui.ctx().read_response(row_id(paths[index])) else {
            continue;
        };
        if r.has_focus()
            && !held
            && !released
            && let Some(to) = keyboard_destination(ui, index, columns, paths.len())
        {
            let pitch = height + ui.spacing().item_spacing.y;
            let shift = (to / columns) as f32 - (index / columns) as f32;
            ui.scroll_to_rect(r.rect.translate(vec2(0., shift * pitch)), None);
            r.request_focus();
            return Some(Action::MoveFavorite(
                paths[index].to_owned(),
                paths[to].to_owned(),
            ));
        }
        if pressed && r.is_pointer_button_down_on() {
            ui.data_mut(|d| d.insert_temp(id, paths[index].to_owned()));
        }
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if point.is_some_and(|p| r.interact_rect.contains(p)) {
            target = Some((index, r.rect));
        }
    }
    let source = ui.data_mut(|d| {
        let source = d.get_temp::<PathBuf>(id);
        if !held {
            d.remove::<PathBuf>(id);
        }
        source
    })?;
    if !dragging {
        return None;
    }
    let point = point.filter(|p| ui.clip_rect().contains(*p))?;
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    if held {
        if point.y < ui.clip_rect().top() + 28. && visible.start > 0 {
            ui.scroll_with_delta(vec2(0., 12.));
            ui.ctx().request_repaint();
        } else if point.y > ui.clip_rect().bottom() - 28. && visible.end * columns < paths.len() {
            ui.scroll_with_delta(vec2(0., -12.));
            ui.ctx().request_repaint();
        }
    }
    let from = paths.iter().position(|&p| p == source)?;
    let (to, rect) = target.filter(|(to, _)| *to != from)?;
    let stroke = Stroke::new(2.5, appearance::accent(ui));
    if columns == 1 {
        ui.painter().hline(
            rect.x_range(),
            if from < to { rect.bottom() } else { rect.top() },
            stroke,
        );
    } else {
        ui.painter().vline(
            if from < to { rect.right() } else { rect.left() },
            rect.y_range(),
            stroke,
        );
    }
    if released {
        ui.memory_mut(|m| m.request_focus(row_id(&source)));
        return Some(Action::MoveFavorite(source, paths[to].to_owned()));
    }
    None
}

fn keyboard_destination(
    ui: &egui::Ui,
    index: usize,
    columns: usize,
    count: usize,
) -> Option<usize> {
    use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp};
    let step = columns as isize;
    let delta = ui.input_mut(|input| {
        [
            (ArrowUp, -step),
            (ArrowDown, step),
            (ArrowLeft, -1),
            (ArrowRight, 1),
        ]
        .into_iter()
        .find(|(key, _)| input.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, *key))
        .map(|(_, value)| value)
    })?;
    index.checked_add_signed(delta).filter(|&i| i < count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Changes, PersonalEdit, TextRecord};
    use std::time::{Duration, SystemTime};

    #[test]
    fn favorite_orders_keep_unknown_times_last_and_combine_tags_with_search() {
        let mut library = ReadingLibrary::default();
        let mut changes = Changes::default();
        let [a, b, c] = ["A.epub", "B.epub", "C.epub"].map(Path::new);
        for (p, title) in [(a, "Zeta"), (b, "Alpha"), (c, "Beta")] {
            changes.edit_personal(
                &mut library,
                p,
                PersonalEdit::Progress(Box::new(TextRecord {
                    title: title.into(),
                    author: "许川".into(),
                    categories: vec!["自然".into()],
                    ..Default::default()
                })),
            );
            changes.edit_personal(&mut library, p, PersonalEdit::Favorite(true));
        }
        changes.edit_personal(&mut library, b, PersonalEdit::Category("精选".into()));
        let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
        changes.visit(&mut library, c, then);
        changes.visit(&mut library, b, then + Duration::from_secs(1));
        changes.remove_recent(&mut library, b);
        let catalog = Catalog::default();
        assert_eq!(paths(&library, &catalog, "许川", "自然", 0), [b, c, a]);
        assert_eq!(paths(&library, &catalog, "alp", "精选", 1), [b]);
        assert_eq!(paths(&library, &catalog, "", "", 2), [b, c, a]);
        assert!(paths(&library, &catalog, "Beta", "精选", 0).is_empty());
        assert!(changes.move_favorite(&mut library, c, a));
        assert_eq!(paths(&library, &catalog, "", "", MANUAL), [c, a, b]);
        assert_eq!(paths(&library, &catalog, "", "", 2), [b, c, a]);
        assert_eq!(paths(&library, &catalog, "", "", MANUAL), [c, a, b]);
    }

    #[test]
    fn dragging_a_favorite_and_moving_it_by_keyboard_target_the_same_path() {
        use egui::{Event, Key, Modifiers, PointerButton, pos2};
        let ctx = egui::Context::default();
        let paths = ["灯塔.txt", "港口.txt", "潮汐.txt"].map(Path::new);
        let frame = |events, enabled| {
            let mut action = None;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    for (i, p) in paths.iter().enumerate() {
                        let cell =
                            Rect::from_min_size(pos2(10., 10. + i as f32 * 100.), vec2(200., 96.));
                        let _ = rows::click_row(ui, cell, row_id(p), p.display().to_string());
                    }
                    action = reorder(ui, &paths, 0..3, 1, 100., enabled);
                },
            );
            out.textures_delta.clear();
            action
        };
        let a = pos2(64., 65.);
        let b = pos2(64., 159.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        let key = |key, modifiers| Event::Key {
            key,
            modifiers,
            pressed: true,
            repeat: false,
            physical_key: Some(key),
        };
        let moved = |action| matches!(action,Some(Action::MoveFavorite(from,to)) if from==paths[0]&&to==paths[1]);
        assert!(frame(vec![], true).is_none());
        for (enabled, cancel) in [(false, false), (true, true), (true, false)] {
            frame(vec![Event::PointerMoved(a)], enabled);
            frame(vec![button(a, true)], enabled);
            frame(vec![Event::PointerMoved(b)], enabled);
            if cancel {
                frame(vec![key(Key::Escape, Modifiers::NONE)], enabled);
            }
            assert_eq!(
                moved(frame(vec![button(b, false)], enabled)),
                enabled && !cancel
            );
        }
        ctx.memory_mut(|m| m.request_focus(row_id(paths[0])));
        assert!(moved(frame(
            vec![key(Key::ArrowDown, Modifiers::CTRL | Modifiers::SHIFT)],
            true
        )));
    }
}
