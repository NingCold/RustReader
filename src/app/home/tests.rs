use super::*;
use crate::reading::ViewPreferences;
use crate::storage::{Changes, PersonalEdit, PersonalMarks, TextMark, TextRecord};
use std::time::{Duration, Instant, SystemTime};

#[test]
fn same_named_recent_files_keep_distinct_keyboard_targets_and_fit_the_row() {
    let ctx = egui::Context::default();
    let name = format!("{}.pdf", "A long file title ".repeat(12));
    let entries = ["Drafts", "Published"].map(|folder| Path::new(folder).join("2026").join(&name));
    let mut library = ReadingLibrary::default();
    library.remember(entries[0].clone(), ViewPreferences::default());
    library.remember(
        entries[1].clone(),
        ViewPreferences {
            page_count: Some(12),
            ..Default::default()
        },
    );
    assert_eq!(
        rows::folder_label(&entries[0], &entries.each_ref().map(|p| p.as_path())),
        entries[0].parent()
    );
    let mut selected = None;
    for focus in [true, false] {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(320., 210.),
                )),
                events: if focus {
                    vec![]
                } else {
                    vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]
                },
                ..Default::default()
            },
            |ui| {
                if focus {
                    ui.memory_mut(|m| m.request_focus(row_id(&entries[1])));
                }
                if let Some(Action::Open(path)) = Shelf::default().show_list(ui, &library) {
                    selected = Some(path);
                }
            },
        );
        out.textures_delta.clear();
        let text = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t),
                _ => None,
            })
            .collect::<Vec<_>>();
        let title = text.iter().find(|t| t.galley.text() == name).unwrap();
        let page = text.iter().find(|t| t.galley.text() == "第 1 页").unwrap();
        assert!(text.iter().any(|t| t.galley.text() == "1 / 12 页"));
        assert!(title.galley.elided && title.pos.x + title.galley.size().x < page.pos.x);
    }
    assert_eq!(selected, Some(entries[1].clone()));
}

#[test]
fn only_explicit_roots_are_scanned_and_removal_invalidates_old_results() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let a = root.join("北岸").join("书");
    let b = root.join("南岸").join("书");
    let sub = a.join("2026");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let txt = a.join("来信.TXT");
    let twin = b.join("来信.TXT");
    let pdf = sub.join("手记.pDf");
    let epub = b.join("待修复.epub");
    for path in [
        &txt,
        &twin,
        &pdf,
        &epub,
        &root.join("库外.txt"),
        &a.join("其他.html"),
    ] {
        std::fs::write(path, b"untouched").unwrap();
    }
    let roots = BTreeSet::from([a.clone(), b.clone(), sub, root.join("已离线")]);
    let ctx = egui::Context::default();
    let mut index = Catalog::default();
    let finish = |index: &mut Catalog, roots: &BTreeSet<PathBuf>| {
        let start = Instant::now();
        while index.scanning() {
            index.poll(roots, &ctx);
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    index.refresh(&roots, &ctx);
    finish(&mut index, &roots);
    assert_eq!(
        index.books.keys().collect::<BTreeSet<_>>(),
        BTreeSet::from([&txt, &twin, &pdf, &epub])
    );
    assert_eq!(index.skipped, 1);
    assert_eq!(rows::short_root(&a, &roots), Path::new("北岸").join("书"));
    assert_eq!(
        rows::indexed_folder(&txt, &roots),
        Some(Path::new("北岸").join("书").as_path())
    );
    index.refresh(&roots, &ctx);
    let only_b = BTreeSet::from([b]);
    index.poll(&only_b, &ctx);
    finish(&mut index, &only_b);
    assert_eq!(
        index.books.keys().collect::<BTreeSet<_>>(),
        BTreeSet::from([&twin, &epub])
    );
    assert_eq!(std::fs::read(txt).unwrap(), b"untouched");
}

#[test]
fn narrow_library_keeps_actions_reachable_for_long_metadata() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut library = ReadingLibrary::default();
    let root = PathBuf::from("long root".repeat(120));
    Changes::default().edit_personal(&mut library, &root, PersonalEdit::Folder(true));
    let filters = Filters {
        folder: Some(root),
        query: "long search ".repeat(120),
        author: "long author ".repeat(120),
        category: "long tag ".repeat(120),
        ..Default::default()
    };
    let mut shelf = Shelf {
        page: Page::Library,
        filters,
        ..Default::default()
    };
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(560., 380.))),
            ..Default::default()
        },
        |ui| {
            let right = ui.max_rect().right();
            shelf.show_list(ui, &library);
            assert!(
                ui.min_rect().right() <= right + 1.,
                "filters overflow: {:?}",
                ui.min_rect()
            );
        },
    );
    out.textures_delta.clear();
}

#[test]
fn folder_author_format_and_manual_or_published_categories_intersect() {
    let book = catalog::Publication {
        title: "潮汐图志".into(),
        author: "许川".into(),
        categories: vec!["随笔".into()],
    };
    let path = Path::new("收藏夹/tides.EPUB");
    let mut filters = Filters {
        folder: Some("收藏夹".into()),
        query: String::new(),
        author: "许川".into(),
        kind: "EPUB".into(),
        category: "随笔".into(),
        order: browse::Order::Path,
    };
    let manual = "待精读".to_owned();
    assert!(filters.matches(path, &book, Some(&manual), "潮汐"));
    assert!(!filters.matches(Path::new("书桌/tides.EPUB"), &book, None, ""));
    filters.category.clone_from(&manual);
    assert!(filters.matches(path, &book, Some(&manual), "tides"));
    assert!(!filters.matches(path, &book, None, ""));
    filters.kind = "PDF".into();
    assert!(!filters.matches(path, &book, Some(&manual), ""));
    filters.kind.clear();
    filters.author = "钱塘".into();
    assert!(!filters.matches(path, &book, Some(&manual), ""));
}

pub(super) fn frame(
    ctx: &egui::Context,
    shelf: &mut Shelf,
    library: &ReadingLibrary,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Option<Action>) {
    let mut action = None;
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(592., 368.))),
            events,
            ..Default::default()
        },
        |ui| {
            let right = ui.max_rect().right();
            action = shelf.show_list(ui, library);
            assert!(
                ui.min_rect().right() <= right + 1.,
                "overflow: {:?}",
                ui.min_rect()
            );
        },
    );
    out.textures_delta.clear();
    (out, action)
}

pub(super) fn click(
    ctx: &egui::Context,
    shelf: &mut Shelf,
    library: &ReadingLibrary,
    id: egui::Id,
) -> Option<Action> {
    frame(ctx, shelf, library, vec![]);
    let pos = ctx
        .read_response(id)
        .expect("visible row control")
        .rect
        .center();
    click_at(ctx, shelf, library, pos)
}

fn click_at(
    ctx: &egui::Context,
    shelf: &mut Shelf,
    library: &ReadingLibrary,
    pos: egui::Pos2,
) -> Option<Action> {
    frame(ctx, shelf, library, vec![egui::Event::PointerMoved(pos)]);
    let press = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    frame(ctx, shelf, library, vec![press(true)]);
    frame(ctx, shelf, library, vec![press(false)]).1
}

fn label(out: &egui::FullOutput, name: &str) -> Option<Rect> {
    out.shapes.iter().rev().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == name => Some(t.visual_bounding_rect()),
        _ => None,
    })
}

#[test]
fn white_and_wide_covers_fit_without_stretching_or_cropping() {
    let ctx = egui::Context::default();
    let slot = Rect::from_center_size(egui::pos2(60., 60.), vec2(50., 66.));
    for (size, expected) in [([120, 60], vec2(50., 25.)), ([60, 120], vec2(33., 66.))] {
        let cover = ctx.load_texture(
            "white",
            egui::ColorImage::filled(size, egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let mut out = ctx.run_ui(Default::default(), |ui| rows::paint_cover(ui, slot, &cover));
        out.textures_delta.clear();
        let page = Rect::from_center_size(slot.center(), expected);
        assert!(out.shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Mesh(mesh)
                if mesh.texture_id == cover.id() && mesh.calc_bounds() == page)
        }));
        assert!(out.shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Rect(r) if r.rect == page && !r.stroke.is_empty())
        }));
    }
}

#[test]
fn row_menu_lists_actions_before_categories_and_keeps_the_path() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut shelf = Shelf::default();
    shelf.preferences.favorites_grid = false;
    let mut library = ReadingLibrary::default();
    let mut changes = Changes::default();
    let a = Path::new("北岸/来信.pdf");
    let b = Path::new("南岸/来信.pdf");
    for path in [a, b] {
        library.remember(path.to_owned(), ViewPreferences::default());
    }
    changes.edit_personal(&mut library, b, PersonalEdit::Category("随笔".into()));
    let more = row_id(a).with("更多操作");
    assert!(click(&ctx, &mut shelf, &library, more).is_none());
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let items =
        ["打开", "加入收藏", "设置分类", "从阅读记录中移除"].map(|s| label(&out, s).unwrap());
    assert!(
        items
            .windows(2)
            .all(|w| w[0].bottom() < w[1].top() && (w[0].left() - w[1].left()).abs() < 2.),
        "{items:?}"
    );
    assert!(label(&out, "分类名称").is_none() && label(&out, "保存").is_none());
    assert!(!ctx.text_edit_focused());
    assert!(click_at(&ctx, &mut shelf, &library, items[2].center()).is_none());
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let existing = label(&out, "随笔").unwrap();
    let event = click_at(&ctx, &mut shelf, &library, existing.center());
    assert!(matches!(event, Some(Action::Category(p, name)) if p == a && name == "随笔"));
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(click(&ctx, &mut shelf, &library, more).is_none());
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let favorite = label(&out, "加入收藏").unwrap();
    let event = click_at(&ctx, &mut shelf, &library, favorite.center());
    assert!(matches!(event, Some(Action::Favorite(p, true)) if p == a));
    changes.edit_personal(&mut library, a, PersonalEdit::Favorite(true));
    shelf.page = Page::Favorites;
    // Let egui commit the new position: the second row is now the first.
    frame(&ctx, &mut shelf, &library, vec![]);
    assert!(click(&ctx, &mut shelf, &library, more).is_none());
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    assert!(label(&out, "取消收藏").is_some() && label(&out, "从阅读记录中移除").is_none());
    let open = label(&out, "打开").unwrap();
    let event = click_at(&ctx, &mut shelf, &library, open.center());
    assert!(matches!(event, Some(Action::Open(p)) if p == a));
}

#[test]
fn group_toggle_and_secondary_click_do_not_open_a_document() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut shelf = Shelf::default();
    let mut library = ReadingLibrary::default();
    let p = Path::new("北岸/灯塔.pdf");
    library.remember(p.to_owned(), ViewPreferences::default());
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let header = label(&out, "时间未知").unwrap().center();
    assert!(click_at(&ctx, &mut shelf, &library, header).is_none());
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    assert!(label(&out, "灯塔.pdf").is_none());
    shelf.continue_reading();
    frame(&ctx, &mut shelf, &library, vec![]);
    let pos = ctx.read_response(row_id(p)).unwrap().rect.center();
    for pressed in [true, false] {
        let (_, action) = frame(
            &ctx,
            &mut shelf,
            &library,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Secondary,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(action.is_none());
    }
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let info = label(&out, "文档信息").unwrap().center();
    assert!(matches!(click_at(&ctx,&mut shelf,&library,info),Some(Action::Info(file)) if file==p));
}
#[test]
fn categories_accept_new_names_and_remove_only_the_assignment() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut shelf = Shelf::default();
    let mut library = ReadingLibrary::default();
    let mut changes = Changes::default();
    let path = Path::new("书/来信.pdf");
    library.remember(path.to_owned(), ViewPreferences::default());
    let open = |shelf: &mut Shelf, library: &ReadingLibrary| {
        let more = row_id(path).with("更多操作");
        assert!(click(&ctx, shelf, library, more).is_none());
        let (out, _) = frame(&ctx, shelf, library, vec![]);
        let button = label(&out, "设置分类").unwrap();
        assert!(click_at(&ctx, shelf, library, button.center()).is_none());
        frame(&ctx, shelf, library, vec![]).0
    };
    let out = open(&mut shelf, &library);
    assert!(label(&out, "移除分类").is_none());
    let field = label(&out, "分类名称").unwrap();
    assert!(click_at(&ctx, &mut shelf, &library, field.center()).is_none());
    let (out, _) = frame(
        &ctx,
        &mut shelf,
        &library,
        vec![egui::Event::Text("  待读  ".into())],
    );
    let save = label(&out, "保存").unwrap();
    let event = click_at(&ctx, &mut shelf, &library, save.center());
    assert!(matches!(event, Some(Action::Category(p, name)) if p == path && name == "待读"));
    changes.edit_personal(&mut library, path, PersonalEdit::Category("待读".into()));
    let out = open(&mut shelf, &library);
    assert_eq!(shelf.category, "待读");
    let remove = label(&out, "移除分类").unwrap();
    let event = click_at(&ctx, &mut shelf, &library, remove.center());
    assert!(matches!(event, Some(Action::Category(p, name)) if p == path && name.is_empty()));
}

#[test]
fn recent_menu_removes_only_the_selected_path_not_its_twin_or_favorite() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut shelf = Shelf::default();
    let mut library = ReadingLibrary::default();
    let mut changes = Changes::default();
    let a = Path::new("北岸/来信.pdf");
    let b = Path::new("南岸/来信.pdf");
    for path in [a, b] {
        library.remember(path.to_owned(), ViewPreferences::default());
    }
    changes.edit_personal(&mut library, a, PersonalEdit::Favorite(true));
    let more = row_id(a).with("更多操作");
    assert!(click(&ctx, &mut shelf, &library, more).is_none());
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let pos = label(&out, "从阅读记录中移除").unwrap().center();
    let Some(Action::RemoveRecent(selected)) = click_at(&ctx, &mut shelf, &library, pos) else {
        panic!("a menu click must not open the document or change its category");
    };
    assert_eq!(selected, a);
    changes.remove_recent(&mut library, &selected);
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let visible = |name: &str| {
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == name))
    };
    assert!(visible("来信.pdf") && visible("PDF"));
    assert!(!visible("南岸 · PDF") && !visible("北岸 · PDF"));
    assert!(ctx.read_response(row_id(b)).is_some());
    shelf.page = Page::Favorites;
    let action = click(&ctx, &mut shelf, &library, row_id(a));
    assert!(matches!(action, Some(Action::Open(p)) if p == a));
}

#[test]
fn notes_route_by_path_and_exact_key_even_outside_the_index() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut library = ReadingLibrary::default();
    let mut changes = Changes::default();
    let a = Path::new("北岸/来信.txt");
    let b = Path::new("南岸/来信.txt");
    for p in [a, b] {
        changes.edit_personal(
            &mut library,
            p,
            PersonalEdit::Note(
                "k".into(),
                Some(TextMark {
                    body: "相同段落".into(),
                    quote: "芦苇带".into(),
                    ..Default::default()
                }),
            ),
        );
    }
    let pdf = Path::new("手记.pdf");
    changes.update_marks(
        &mut library,
        pdf,
        PersonalMarks {
            notes: [(1, "第2页手写".into())].into(),
            ..Default::default()
        },
    );
    let mut shelf = Shelf {
        page: Page::Notes,
        ..Default::default()
    };
    for (path, key) in [(b, "k"), (a, "k"), (pdf, "1")] {
        let action = click(
            &ctx,
            &mut shelf,
            &library,
            egui::Id::unique(("note", path, key)),
        );
        assert!(matches!(action,Some(Action::Jump(p,k)) if p==path && k==key));
    }
    shelf.notes_query = "芦苇".into();
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    assert_eq!(
        out.shapes
            .iter()
            .filter(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="相同段落"))
            .count(),
        2
    );
}

#[test]
fn star_toggle_keeps_reading_position_and_large_library_draws_only_visible_rows() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut library = ReadingLibrary::default();
    let mut changes = Changes::default();
    let path = Path::new("北岸/0000.txt");
    changes.edit_personal(
        &mut library,
        path,
        PersonalEdit::Progress(Box::new(TextRecord {
            title: "来信".into(),
            chapter: "第二章".into(),
            progress: 0.32,
            ..Default::default()
        })),
    );
    changes.visit(&mut library, path, SystemTime::now());
    let mut shelf = Shelf::default();
    shelf.preferences.favorites_grid = false;
    for (name, on) in [("收藏", true), ("取消收藏", false)] {
        let action = click(&ctx, &mut shelf, &library, row_id(path).with(name));
        assert!(matches!(action,Some(Action::Favorite(p,active)) if p==path && active==on));
        changes.edit_personal(&mut library, path, PersonalEdit::Favorite(on));
        shelf.page = Page::Favorites;
    }
    assert_eq!(library.personal().text[path].progress, 0.32);
    shelf.page = Page::Library;
    changes.edit_personal(&mut library, Path::new("北岸"), PersonalEdit::Folder(true));
    for i in 0..3000 {
        shelf.catalog.books.insert(
            format!("北岸/{i:04}.txt").into(),
            catalog::Publication::default(),
        );
    }
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let count = out
        .shapes
        .iter()
        .filter(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="TXT"))
        .count();
    assert!((3..=6).contains(&count));
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="32%"))
    );
}

#[test]
fn local_day_groups_have_disjoint_calendar_boundaries() {
    use browse::Group;
    use chrono::{Days, Local, NaiveDate};
    let today = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
    for (days, group_expected) in [
        (0, Group::Today),
        (1, Group::Yesterday),
        (2, Group::Week),
        (6, Group::Week),
        (7, Group::Older),
        (366, Group::Older),
    ] {
        let late = (today - Days::new(days))
            .and_hms_opt(23, 59, 59)
            .unwrap()
            .and_local_timezone(Local)
            .earliest()
            .unwrap();
        assert_eq!(group(today, Some(late.into())), group_expected);
    }
    assert_eq!(group(today, None), Group::Unknown);
}

#[test]
fn search_is_page_local_and_uses_reading_data_without_a_folder() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut library = ReadingLibrary::default();
    let mut changes = Changes::default();
    let path = Path::new("第一版/seaside.epub");
    changes.edit_personal(
        &mut library,
        path,
        PersonalEdit::Progress(Box::new(TextRecord {
            title: "潮汐图志".into(),
            author: "许川".into(),
            chapter: "晨渡".into(),
            ..Default::default()
        })),
    );
    changes.edit_personal(&mut library, path, PersonalEdit::Favorite(true));
    changes.visit(&mut library, path, SystemTime::now());
    let other = PathBuf::from("旧版/往事.pdf");
    library.remember(other.clone(), ViewPreferences::default());
    let mut shelf = Shelf::default();
    let (all, _) = frame(&ctx, &mut shelf, &library, vec![]);
    assert!(label(&all, "今天").unwrap().top() < label(&all, "时间未知").unwrap().top());
    assert!(label(&all, "许川 · EPUB").is_some() && label(&all, "晨渡").is_some());

    ctx.memory_mut(|m| m.request_focus(shelf.search_id()));
    let (out, _) = frame(
        &ctx,
        &mut shelf,
        &library,
        vec![egui::Event::Text("  许川 ".into())],
    );
    assert!(label(&out, "潮汐图志").is_some() && label(&out, "时间未知").is_none());
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    let clear = label(&out, "×").unwrap().center();
    click_at(&ctx, &mut shelf, &library, clear);
    assert!(shelf.recent_query.is_empty());
    shelf.recent_query = "往事".into();
    shelf.page = Page::Favorites;
    // The same row ID now identifies a tile instead of a full-width row.
    frame(&ctx, &mut shelf, &library, vec![]);
    for query in ["潮汐", " 许川", "SeaSide.EPUB "] {
        shelf.favorites_query = query.into();
        assert!(
            matches!(click(&ctx, &mut shelf, &library, row_id(path)), Some(Action::Open(p)) if p == path),
            "query={query:?}, tile={:?}",
            ctx.read_response(row_id(path)).map(|r| r.rect)
        );
    }
    shelf.favorites_query = "往事".into();
    let (none, _) = frame(&ctx, &mut shelf, &library, vec![]);
    assert!(label(&none, "没有匹配的文档").is_some());
    shelf.continue_reading();
    assert!(shelf.recent_query.is_empty());
    assert!(
        matches!(click(&ctx, &mut shelf, &library, row_id(&other)), Some(Action::Open(p)) if p == other)
    );
}

#[test]
fn book_order_is_stable_across_duplicate_titles_and_new_scan_results() {
    use browse::Order;
    let mut catalog = Catalog::default();
    for (path, title, author) in [
        ("a/1.pdf", "z", "A"),
        ("b/2.epub", "Book", "C"),
        ("c/3.txt", "book", "B"),
    ] {
        catalog.books.insert(
            path.into(),
            catalog::Publication {
                title: title.into(),
                author: author.into(),
                categories: vec![],
            },
        );
    }
    for (order, expected) in [
        (Order::Title, ["b/2.epub", "c/3.txt", "a/1.pdf"]),
        (Order::Author, ["a/1.pdf", "c/3.txt", "b/2.epub"]),
        (Order::Format, ["b/2.epub", "a/1.pdf", "c/3.txt"]),
        (Order::Path, ["a/1.pdf", "b/2.epub", "c/3.txt"]),
    ] {
        catalog.prepare_order(order);
        assert!(
            catalog
                .ordered()
                .map(|(p, _)| p)
                .eq(expected.map(Path::new))
        );
    }
    catalog.prepare_order(Order::Title);
    catalog
        .books
        .insert("d/alpha.txt".into(), catalog::Publication::default());
    catalog.prepare_order(Order::Title);
    assert_eq!(
        catalog.ordered().next().unwrap().0,
        Path::new("d/alpha.txt")
    );
}

#[test]
fn favorites_can_find_unopened_books_after_their_folder_is_removed() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unopened.epub");
    let mut archive = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (name, body) in [
        ("mimetype", "application/epub+zip"),
        (
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#,
        ),
        (
            "book.opf",
            r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>海边</dc:title><dc:creator>林青</dc:creator></metadata><manifest><item id="a" href="a.xhtml"/></manifest><spine><itemref idref="a"/></spine></package>"#,
        ),
        ("a.xhtml", "<html><body><p>海</p></body></html>"),
    ] {
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(body.as_bytes()).unwrap();
    }
    archive.finish().unwrap();
    let ctx = egui::Context::default();
    let mut library = ReadingLibrary::default();
    Changes::default().edit_personal(&mut library, &path, PersonalEdit::Favorite(true));
    let mut shelf = Shelf {
        page: Page::Favorites,
        favorites_query: "林青".into(),
        ..Default::default()
    };
    let start = Instant::now();
    loop {
        shelf.catalog.poll_favorites(library.personal(), &ctx);
        let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
        if label(&out, "海边").is_some() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(shelf.catalog.books.is_empty() && library.recent().len() == 0);
}

#[test]
fn library_filters_and_sort_are_reachable_without_replacing_the_query() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut library = ReadingLibrary::default();
    let mut shelf = Shelf {
        page: Page::Library,
        ..Default::default()
    };
    let path = Path::new("藏书/tide.epub");
    let mut changes = Changes::default();
    changes.edit_personal(&mut library, Path::new("藏书"), PersonalEdit::Folder(true));
    changes.edit_personal(&mut library, path, PersonalEdit::Category("散文".into()));
    shelf
        .catalog
        .books
        .insert(path.into(), catalog::Publication::default());
    shelf.filters.query = "tide".into();
    let choose = |shelf: &mut Shelf, text: &str| {
        let (out, _) = frame(&ctx, shelf, &library, vec![]);
        let point = label(&out, text)
            .unwrap_or_else(|| panic!("expected control: {text}"))
            .center();
        assert!(click_at(&ctx, shelf, &library, point).is_none());
    };
    for text in ["筛选", "分类", "散文"] {
        choose(&mut shelf, text);
    }
    assert_eq!(shelf.filters.category, "散文");
    for text in ["按路径排序", "按书名排序", "筛选 1", "清除筛选"] {
        choose(&mut shelf, text);
    }
    assert_eq!(shelf.filters.order, browse::Order::Title);
    assert_eq!(shelf.filters.query, "tide");
    assert!(shelf.filters.category.is_empty());
    choose(&mut shelf, "全部图书");
    let (out, _) = frame(&ctx, &mut shelf, &library, vec![]);
    for text in ["添加文件夹…", "刷新", "移出书库"] {
        assert!(label(&out, text).is_some(), "{text}");
    }
}
