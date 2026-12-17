use super::*;
use crate::app::reader::interaction_tests::{button, frame};
use crate::{editing::AnnotationKind, model::Glyph};

fn setup() -> (egui::Context, ReaderTab) {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut tab = crate::app::reader::tests::tab();
    tab.pages = Arc::new(vec![
        PageSize {
            width: 610.0,
            height: 310.0
        };
        8
    ]);
    tab.scale = 1.0;
    tab.view.fit = FitMode::Custom;
    for page in 0..8 {
        let text = PageText {
            glyphs: "甲乙丙"
                .chars()
                .enumerate()
                .map(|(i, ch)| {
                    let x = 0.22 + i as f32 * 0.04;
                    Glyph {
                        character: ch,
                        bounds: Some([x, 0.27, x + 0.035, 0.34]),
                    }
                })
                .collect(),
        };
        tab.cache.insert(
            page,
            CachedPage {
                key: RenderKey { page, width: 610 },
                texture: ctx.load_texture(
                    format!("test {page}"),
                    egui::ColorImage::filled([1, 1], Color32::WHITE),
                    Default::default(),
                ),
                text: Ok(Arc::new(text)),
                links: Default::default(),
                bytes: 4,
                touched: 0,
            },
        );
    }
    frame(&ctx, &mut tab, vec![], false);
    (ctx, tab)
}
fn glyph(tab: &ReaderTab, page: usize, i: usize) -> Pos2 {
    let p = tab.layout.pages.iter().find(|p| p.page == page).unwrap();
    let [l, t, r, b] = p.rect;
    let [x, y] = reading::rotate_point([0.235 + i as f32 * 0.04, 0.3], tab.view.rotation);
    Pos2::new(l + (r - l) * x, t + (b - t) * y) - tab.scroll
}
fn press(ctx: &egui::Context, tab: &mut ReaderTab, point: Pos2) {
    frame(ctx, tab, vec![egui::Event::PointerMoved(point)], false);
    frame(ctx, tab, vec![button(point, true)], false);
    frame(
        ctx,
        tab,
        vec![egui::Event::PointerMoved(point + Vec2::new(8.0, 0.0))],
        false,
    );
}

#[test]
fn page_spanning_pointer_drag_paints_both_parts_and_never_creates_a_single_page_mark() {
    for (start, end) in [(0, 1), (1, 0)] {
        let (ctx, mut tab) = setup();
        tab.mode(WorkspaceMode::Annotate);
        tab.edit_result(Ok(crate::editing::EditSnapshot::default()), false);
        tab.edit.tool = Some(AnnotationKind::Highlight);
        let a = glyph(&tab, start, 1);
        let b = glyph(&tab, end, 1);
        press(&ctx, &mut tab, a);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(b)], false);
        frame(&ctx, &mut tab, vec![button(b, false)], false);
        let range = tab.selection.unwrap();
        assert_eq!(
            (range.anchor, range.focus),
            (TextPosition::glyph(start, 1), TextPosition::glyph(end, 1))
        );
        assert!(range.single_page().is_none());
        assert_eq!(tab.edit.pending, 0);
        let painted = frame(&ctx, &mut tab, vec![], false);
        let color = Color32::from_rgba_unmultiplied(45, 111, 190, 75);
        let boxes: Vec<_> = painted
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == color => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(boxes.len(), 4);
        for p in [0, 1] {
            let y = glyph(&tab, p, 1).y;
            assert_eq!(boxes.iter().filter(|r| r.y_range().contains(y)).count(), 2);
        }
        tab.evict(start, false);
        tab.evict(end, false);
        tab.copy_allowed = false;
        tab.copy(&ctx);
        assert!(tab.copying.is_none());
        tab.copy_allowed = true;
        tab.copy(&ctx);
        assert!(tab.copying.is_some());
        assert_eq!(tab.copy_progress, Some((0, 2)));
    }
}

#[test]
fn held_pointer_scrolls_beyond_the_anchor_and_keeps_a_cold_endpoint_on_release() {
    let (ctx, mut tab) = setup();
    tab.cache.retain(|p, _| *p == 0);
    let a = glyph(&tab, 0, 0);
    press(&ctx, &mut tab, a);
    let edge = Pos2::new(a.x, 658.0);
    frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(edge)], false);
    for _ in 0..180 {
        frame(&ctx, &mut tab, vec![], false);
        if tab.selection.unwrap().focus.page >= 4 {
            break;
        }
    }
    frame(&ctx, &mut tab, vec![button(edge, false)], false);
    let selection = tab.selection.unwrap();
    assert_eq!(selection.anchor, TextPosition::glyph(0, 0));
    assert!(selection.focus.page >= 4 && matches!(selection.focus.cursor, TextCursor::Nearest(_)));
    assert!(!tab.drag_text.active);
    assert!(tab.scroll.y > tab.layout.pages[0].rect[3]);
    let offset = tab.scroll;
    frame(&ctx, &mut tab, vec![], false);
    assert_eq!(tab.scroll, offset);
}

#[test]
fn rotated_spread_drag_and_edge_turns_keep_the_original_endpoint() {
    let (ctx, mut tab) = setup();
    tab.view.mode = ReadingMode::Paginated;
    tab.view.layout = PageLayout::Double;
    tab.view.cover = false;
    tab.view.rotation = 1;
    tab.scale = 0.6;
    tab.go(0, false);
    frame(&ctx, &mut tab, vec![], false);
    let start = glyph(&tab, 1, 2);
    let end = glyph(&tab, 0, 1);
    press(&ctx, &mut tab, start);
    frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(end)], false);
    assert_eq!(tab.selection.unwrap().focus, TextPosition::glyph(0, 1));
    let edge = Pos2::new(end.x, 658.0);
    frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(edge)], false);
    for _ in 0..40 {
        frame(&ctx, &mut tab, vec![], false);
        if tab.current_page == 2 {
            break;
        }
    }
    assert_eq!(tab.current_page, 2);
    let end = glyph(&tab, 3, 0);
    frame(
        &ctx,
        &mut tab,
        vec![egui::Event::PointerMoved(end), button(end, false)],
        false,
    );
    assert_eq!(
        tab.selection,
        Some(TextRange {
            anchor: TextPosition::glyph(1, 2),
            focus: TextPosition::glyph(3, 0)
        })
    );
}

#[test]
fn a_cancelled_copy_result_cannot_take_over_a_new_selection_copy() {
    let (ctx, mut tab) = setup();
    let range = TextRange {
        anchor: TextPosition::glyph(0, 1),
        focus: TextPosition::glyph(1, 1),
    };
    tab.selection = Some(range);
    tab.copy(&ctx);
    let old = tab.copying.unwrap();
    tab.command(Command::Escape, &ctx);
    tab.selection = Some(range);
    tab.copy(&ctx);
    let new = tab.copying.unwrap();
    assert_ne!(old, new);
    tab.handle(
        WorkerEvent::Copied {
            id: tab.id,
            ticket: old,
            result: Ok("old".into()),
        },
        &ctx,
    );
    assert_eq!(tab.copying, Some(new));
    tab.handle(
        WorkerEvent::Copied {
            id: tab.id,
            ticket: new,
            result: Err("page unavailable".into()),
        },
        &ctx,
    );
    assert!(tab.copying.is_none());
    assert_eq!(tab.error.as_deref(), Some("page unavailable"));
    assert_eq!(tab.selection, Some(range));
}
