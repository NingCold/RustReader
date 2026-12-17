//! Regression checks at the canvas boundary: pointer input, sidebar result clicks,
//! scroll offsets and edit submission, rather than only command routing.
use super::*;
use crate::{
    editing::{AnnotationKind, EditSnapshot},
    model::Glyph,
};

use crate::pdf::worker::PdfWorker;
use lopdf::{Document, Object, Stream, dictionary};
use std::time::Duration;

pub(super) fn write_two_page_fixture(path: &std::path::Path) {
    let mut d = Document::with_version("1.7");
    let root = d.new_object_id();
    let font =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let mut kids = Vec::new();
    for title in ["Cover", "SIGNTARGET"] {
        let body = d.add_object(Stream::new(
            dictionary! {},
            format!("BT /F1 18 Tf 40 375 Td ({title}) Tj ET").into_bytes(),
        ));
        kids.push(Object::Reference(d.add_object(dictionary!{"Type"=>"Page","Parent"=>root,
            "MediaBox"=>vec![0.into(),0.into(),400.into(),450.into()],"Contents"=>body,"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}})));
    }
    d.objects.insert(
        root,
        dictionary! {"Type"=>"Pages","Kids"=>kids,"Count"=>2}.into(),
    );
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    d.trailer.set("Root", cat);
    d.save(path).unwrap();
}
pub(super) fn pump_until(
    w: &PdfWorker,
    t: &mut ReaderTab,
    c: &egui::Context,
    done: impl Fn(&ReaderTab) -> bool,
) {
    while !done(t) {
        let e = w
            .events
            .recv_timeout(Duration::from_secs(5))
            .expect("worker did not finish");
        assert!(
            !matches!(e, WorkerEvent::Unavailable(_)),
            "PDFium unavailable"
        );
        t.handle(e, c);
        assert!(
            t.error.is_none() && t.edit.failure.is_none(),
            "{:?} {:?}",
            t.error,
            t.edit.failure
        );
    }
}

pub(super) fn frame(
    ctx: &egui::Context,
    tab: &mut ReaderTab,
    events: Vec<egui::Event>,
    search: bool,
) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(740.0, 660.0))),
            events,
            ..Default::default()
        },
        |ui| {
            if search {
                egui::Panel::right("nav")
                    .exact_size(240.0)
                    .show(ui, |ui| tab.tools_sidebar(ui, None));
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| tab.canvas(ui));
        },
    );
    output.textures_delta.clear();
    output
}

pub(super) fn button(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn label(output: &egui::FullOutput, text: &str) -> Pos2 {
    output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(s) if s.galley.text() == text => {
                Some(s.pos + s.galley.rect.center().to_vec2())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("did not paint {text:?}"))
}

fn click(ctx: &egui::Context, tab: &mut ReaderTab, point: Pos2, search: bool) {
    frame(ctx, tab, vec![egui::Event::PointerMoved(point)], search);
    frame(ctx, tab, vec![button(point, true)], search);
    frame(ctx, tab, vec![button(point, false)], search);
}

#[test]
fn reading_shortcuts_disarm_markup_and_only_the_quick_button_submits_a_mark() {
    let ctx = egui::Context::default();
    appearance::install(&ctx);
    let mut tab = tests::tab();
    tab.mode(WorkspaceMode::Annotate);
    tab.edit_result(Ok(EditSnapshot::default()), false);
    for cmd in [
        Command::Sidebar,
        Command::Outline,
        Command::GoTo,
        Command::Find,
    ] {
        tab.mode(WorkspaceMode::Annotate);
        tab.edit.tool = Some(AnnotationKind::Highlight);
        tab.edit.dragging = true;
        tab.command(cmd, &ctx);
        assert!(tab.edit.mode == WorkspaceMode::Read && !tab.edit.panel);
        assert!(tab.edit.tool.is_none() && !tab.edit.dragging);
    }
    let text = PageText {
        glyphs: (0..5)
            .map(|i| {
                let x = 0.2 + 0.02 * i as f32;
                Glyph {
                    character: 'A',
                    bounds: Some([x, 0.30, x + 0.02, 0.32]),
                }
            })
            .collect(),
    };
    tab.cache.insert(
        0,
        CachedPage {
            key: RenderKey {
                page: 0,
                width: 600,
            },
            texture: ctx.load_texture(
                "fixture",
                egui::ColorImage::filled([1, 1], Color32::WHITE),
                Default::default(),
            ),
            text: Ok(Arc::new(text)),
            links: Default::default(),
            bytes: 4,
            touched: 0,
        },
    );
    frame(&ctx, &mut tab, vec![], false);
    let [l, t, r, b] = tab.layout.pages[0].rect;
    let point = |x| Pos2::new(l + x * (r - l), t + 0.31 * (b - t)) - tab.scroll;
    let (start, end) = (point(0.21), point(0.29));
    frame(
        &ctx,
        &mut tab,
        vec![egui::Event::PointerMoved(start), button(start, true)],
        false,
    );
    frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(end)], false);
    frame(&ctx, &mut tab, vec![button(end, false)], false);
    let selected = tab
        .selection
        .and_then(TextRange::single_page)
        .expect("reading drag selected text");
    assert_eq!((selected.anchor, selected.focus), (0, 4));
    assert_eq!(
        tab.edit.pending, 0,
        "reading drag must not queue a PDF edit"
    );
    frame(&ctx, &mut tab, vec![], false);
    let out = frame(&ctx, &mut tab, vec![], false);
    let action = label(&out, AnnotationKind::Highlight.label());
    click(&ctx, &mut tab, action, false);
    assert_eq!(
        tab.edit.pending, 1,
        "explicit quick highlight must still submit a PDF edit"
    );
}

#[test]
fn sidebar_and_find_keys_reveal_the_highlight_in_a_zoomed_rotated_canvas() {
    for rotation in [0, 1, 2, 3] {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut tab = tests::tab();
        tab.view.rotation = rotation;
        tab.view.tools = ToolView::Search;
        tab.view.fit = FitMode::Custom;
        tab.scale = BASE_SCALE * 3.0;
        tab.search.matches = vec![
            SearchMatch {
                page: 1,
                start: 0,
                end: 1,
                excerpt: "first hit".into(),
                bounds: vec![[0.8, 0.12, 0.81, 0.14], [0.81, 0.12, 0.82, 0.14]],
            },
            SearchMatch {
                page: 2,
                start: 0,
                end: 1,
                excerpt: "right column".into(),
                bounds: vec![[0.76, 0.77, 0.77, 0.79], [0.77, 0.77, 0.78, 0.79]],
            },
        ];
        tab.search.status = SearchStatus::Complete;
        frame(&ctx, &mut tab, vec![], true);
        let out = frame(&ctx, &mut tab, vec![], true);
        let origin = tab.scroll;
        let point = label(&out, "第 3 页\nright column");
        click(&ctx, &mut tab, point, true);
        for (command, index) in [
            (None, 1),
            (Some(Command::FindPrevious), 0),
            (Some(Command::FindNext), 1),
        ] {
            if let Some(cmd) = command {
                tab.command(cmd, &ctx);
            }
            frame(&ctx, &mut tab, vec![], true);
            assert_eq!(tab.search.active, Some(index));
            let hit = &tab.search.matches[index];
            assert_eq!(tab.current_page, hit.page);
            let [l, t, r, b] = tab
                .layout
                .pages
                .iter()
                .find(|p| p.page == hit.page)
                .unwrap()
                .rect;
            let view = Rect::from_min_size(tab.scroll.to_pos2(), tab.viewport);
            for &glyph in &hit.bounds {
                let [x, y, right, bottom] = reading::rotate_bounds(glyph, rotation);
                assert!(
                    view.contains(Pos2::new(l + x * (r - l), t + y * (b - t)))
                        && view.contains(Pos2::new(l + right * (r - l), t + bottom * (b - t))),
                    "rotation={rotation} hit={index} outside {view:?}"
                );
            }
        }
        for _ in 0..3 {
            tab.command(Command::Back, &ctx);
            frame(&ctx, &mut tab, vec![], true);
        }
        assert_eq!(tab.current_page, 0);
        assert!((tab.scroll - origin).length() < 0.1);
    }
}
