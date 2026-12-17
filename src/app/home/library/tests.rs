use super::*;
use crate::reading::ViewPreferences;
use crate::storage::{Changes, PersonalEdit, ReadingStatus, TextRecord};

fn fixture() -> (ReadingLibrary, Shelf) {
    let mut library = ReadingLibrary::default();
    let mut shelf = Shelf {
        page: Page::Library,
        ..Default::default()
    };
    let mut changes = Changes::default();
    for folder in ["北岸", "北岸/故事", "南岸"] {
        changes.edit_personal(&mut library, Path::new(folder), PersonalEdit::Folder(true));
    }
    for path in ["北岸/故事/渡口.txt", "南岸/渡口.txt", "北岸/附录.pdf"] {
        shelf
            .catalog
            .books
            .insert(path.into(), catalog::Publication::default());
    }
    changes.edit_personal(
        &mut library,
        Path::new("北岸/故事/渡口.txt"),
        PersonalEdit::Category("散文".into()),
    );
    (library, shelf)
}

#[test]
fn status_branches_follow_manual_changes_and_keep_format_filters() {
    let (mut library, mut shelf) = fixture();
    let mut changes = Changes::default();
    let txt = Path::new("北岸/故事/渡口.txt");
    let pdf = Path::new("北岸/附录.pdf");
    let unread = Path::new("南岸/渡口.txt");
    changes.set_status(&mut library, txt, ReadingStatus::Read);
    library.remember(
        pdf.to_owned(),
        ViewPreferences {
            page_count: Some(1),
            ..Default::default()
        },
    );
    let nav = &mut shelf.navigation;
    for (status, path) in [
        (ReadingStatus::Unread, unread),
        (ReadingStatus::Reading, pdf),
        (ReadingStatus::Read, txt),
    ] {
        nav.scope = sidebar::Scope::Status(status);
        assert_eq!(nav.paths(&shelf.catalog, &library, &shelf.filters), [path]);
    }
    shelf.filters.kind = "PDF".into();
    assert!(
        nav.paths(&shelf.catalog, &library, &shelf.filters)
            .is_empty()
    );
    changes.set_status(&mut library, pdf, ReadingStatus::Read);
    assert_eq!(nav.paths(&shelf.catalog, &library, &shelf.filters), [pdf]);
}

#[test]
fn progress_sort_distinguishes_zero_from_unknown_and_round_trips_separately_from_grid() {
    let (mut library, mut shelf) = fixture();
    let mut changes = Changes::default();
    let (a, b, c) = (
        Path::new("北岸/故事/渡口.txt"),
        Path::new("北岸/附录.pdf"),
        Path::new("南岸/渡口.txt"),
    );
    changes.edit_personal(&mut library, a, PersonalEdit::Progress(Box::default()));
    let record: &TextRecord = &library.personal().text[a];
    assert_eq!(record.progress, 0.);
    library.remember(
        b.to_owned(),
        ViewPreferences {
            page_count: Some(10),
            ..Default::default()
        },
    );
    let nav = &mut shelf.navigation;
    shelf.filters.order = Order::Progress;
    assert_eq!(
        nav.paths(&shelf.catalog, &library, &shelf.filters),
        [a, b, c]
    );
    nav.descending = true;
    nav.grid = true;
    assert_eq!(
        nav.paths(&shelf.catalog, &library, &shelf.filters),
        [b, a, c]
    );
    let mut saved = ShelfPreferences::default();
    nav.preferences(&shelf.filters, &mut saved);
    let mut fresh = Navigation::default();
    let mut filters = Filters::default();
    fresh.restore(&mut filters, saved);
    assert!(fresh.grid && fresh.descending && filters.order == Order::Progress);
}

#[test]
fn column_sort_and_scope_survive_temporarily_narrowing_the_window() {
    let (library, mut shelf) = fixture();
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let draw = |shelf: &mut Shelf, width: f32, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 520.))),
                events,
                ..Default::default()
            },
            |ui| {
                let right = ui.max_rect().right();
                assert!(shelf.show_list(ui, &library).is_none());
                assert!(ui.min_rect().right() <= right + 1.);
            },
        );
        out.textures_delta.clear();
        out
    };
    let label = |out: &egui::FullOutput, name: &str| {
        out.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == name => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
    };
    let click = |shelf: &mut Shelf, name: &str| {
        let pos =
            label(&draw(shelf, 1000., vec![]), name).unwrap_or_else(|| panic!("missing {name}"));
        draw(shelf, 1000., vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            draw(
                shelf,
                1000.,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    };
    click(&mut shelf, "书名");
    assert_eq!(shelf.filters.order, Order::Title);
    click(&mut shelf, "书名");
    assert!(shelf.navigation.descending);
    click(&mut shelf, "散文");
    let narrow = draw(&mut shelf, 560., vec![]);
    assert!(label(&narrow, "1 份文档").is_some());
    assert!(label(&narrow, "收起导航").is_none());
    click(&mut shelf, "收起导航");
    assert!(shelf.navigation.collapsed);
    click(&mut shelf, "展开导航");
    click(&mut shelf, "全部图书");
    assert!(label(&draw(&mut shelf, 1000., vec![]), "3 份文档").is_some());
}
