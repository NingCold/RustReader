use super::*;
use crate::app::{
    RustReaderApp,
    reader::interaction_tests::{button, write_two_page_fixture},
};
use eframe::App;
use std::{
    process::Command as Process,
    time::{Duration, Instant},
};

fn text(out: &egui::FullOutput, label: &str, bounds: Rect) -> Pos2 {
    out.shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => {
                let pos = t.pos + t.galley.rect.center().to_vec2();
                (bounds.contains(pos) && s.clip_rect.contains(pos)).then_some(pos)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("'{label}' not painted in {bounds:?}"))
}
fn grip(out: &egui::FullOutput, dock: Rect) -> Pos2 {
    // Hit the six painted dots, not an approximate offset or a mode control.
    let dots: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Circle(c) if (c.radius - 1.1).abs() < 0.01 && dock.contains(c.center) => {
                Some(c.center)
            }
            _ => None,
        })
        .collect();
    assert_eq!(dots.len(), 6);
    Rect::from_points(&dots).center()
}

#[test]
#[ignore = "real headless app with isolated state and the pinned PDFium runtime"]
fn moving_dock_by_its_grip_preserves_text_and_controls_on_a_narrow_canvas() {
    let Some(root) = std::env::var_os("RR_TEST_DOCK_DIR") else {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            Process::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--ignored",
                    "--nocapture"
                ])
                .env("RUSTREADER_STATE_DIR", dir.path())
                .env("RR_TEST_DOCK_DIR", dir.path())
                .status()
                .unwrap()
                .success()
        );
        assert!(dir.path().join("passed").exists());
        return;
    };
    assert_eq!(
        std::env::var_os("RUSTREADER_STATE_DIR").as_ref(),
        Some(&root)
    );
    let root = PathBuf::from(root);
    let path = root.join("dock-fixture.pdf");
    write_two_page_fixture(&path);
    let original = std::fs::read(&path).unwrap();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut host = eframe::Frame::_new_kittest();
    let mut app = RustReaderApp::with_paths(&cc, [path.clone()]);
    // Leave room for the full page address, fit modes and the 85 dp drag.
    let large = Vec2::new(1350., 740.);
    let small = Vec2::new(640., 480.);
    let mut draw = |app: &mut RustReaderApp, size: Vec2, events: Vec<egui::Event>| {
        let mut bg = Color32::TRANSPARENT;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| {
                bg = appearance::canvas(ui);
                app.ui(ui, &mut host);
            },
        );
        out.textures_delta.clear();
        let canvas = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == bg => Some(r.rect.intersect(s.clip_rect)),
                _ => None,
            })
            .max_by(|a, b| a.area().total_cmp(&b.area()))
            .unwrap_or(Rect::NOTHING);
        (out, canvas)
    };
    let id = egui::Id::unique(("reading-dock", app.tabs[0].pdf().unwrap().id));
    let area = || egui::AreaState::load(&ctx, id).unwrap().rect();
    let started = Instant::now();
    loop {
        draw(&mut app, large, vec![]);
        let t = app.tabs[0].pdf().unwrap();
        if t.restored
            && t.cache
                .get(&0)
                .is_some_and(|p| p.text.as_ref().is_ok_and(|t| !t.glyphs.is_empty()))
        {
            break;
        }
        assert!(
            app.runtime_error.is_none()
                && t.error.is_none()
                && started.elapsed() < Duration::from_secs(15)
        );
        std::thread::sleep(Duration::from_millis(6));
    }
    app.tabs[0].pdf_mut().unwrap().view.sidebar_open = false;
    let (_, reading) = draw(&mut app, large, vec![]);
    assert!(
        (reading.width() - large.x).abs() < 2.,
        "collapsed panels must release the full canvas: {reading:?}"
    );
    // Addressing a page and marking it no longer require a navigation panel.
    app.dispatch(crate::app::Command::GoTo, &ctx);
    draw(&mut app, large, vec![]);
    let field = egui::Id::unique(("page-number", app.tabs[0].id()));
    assert!(ctx.memory(|m| m.has_focus(field)));
    assert!(!app.tabs[0].pdf().unwrap().view.sidebar_open);
    ctx.memory_mut(|m| m.surrender_focus(field));
    for saved in [true, false] {
        app.dispatch(crate::app::Command::Bookmark, &ctx);
        draw(&mut app, large, vec![]);
        assert_eq!(
            app.library
                .marks(&path)
                .is_some_and(|m| m.bookmarks.contains(&0)),
            saved
        );
        assert!(!app.tabs[0].dirty());
    }
    for pressed in [true, false] {
        draw(
            &mut app,
            large,
            vec![egui::Event::Key {
                key: egui::Key::F9,
                physical_key: Some(egui::Key::F9),
                modifiers: egui::Modifiers::NONE,
                pressed,
                repeat: false,
            }],
        );
    }
    assert!(app.tabs[0].pdf().unwrap().view.sidebar_open);
    // Stabilize after the panel width and Area's measured size are known.
    draw(&mut app, large, vec![]);
    let (out, canvas) = draw(&mut app, large, vec![]);
    let before = area();
    assert!(canvas.expand(1.).contains_rect(before));
    let start = grip(&out, before);
    let delta = Vec2::new(-85., -133.);
    for e in [
        egui::Event::PointerMoved(start),
        button(start, true),
        egui::Event::PointerMoved(start + delta * 0.4),
        egui::Event::PointerMoved(start + delta),
        button(start + delta, false),
    ] {
        draw(&mut app, large, vec![e]);
        assert!(
            app.tabs[0].pdf().unwrap().selection.is_none() && !app.tabs[0].pdf().unwrap().dirty()
        );
    }
    let (after_frame, _) = draw(&mut app, large, vec![]);
    let after = area();
    let motion = grip(&after_frame, after) - start;
    assert!(
        (motion - delta).length() < 3.,
        "dock did not track drag: {motion:?}, expected {delta:?}; {before:?} -> {after:?}"
    );

    // The previous drag would now cross the panel: clamp it, not the controls.
    let medium = Vec2::new(1050., 740.);
    draw(&mut app, medium, vec![]);
    let (_, resized) = draw(&mut app, medium, vec![]);
    assert!(resized.expand(1.).contains_rect(area()));
    draw(&mut app, small, vec![]);
    let (out, canvas) = draw(&mut app, small, vec![]);
    let narrow = area();
    assert!(
        canvas.width() < 410. && canvas.expand(1.).contains_rect(narrow),
        "unreachable dock: {narrow:?} vs {canvas:?}"
    );
    let _grip = grip(&out, narrow);
    let mode = text(&out, "PDF 工具", narrow);
    for e in [
        egui::Event::PointerMoved(mode),
        button(mode, true),
        button(mode, false),
    ] {
        draw(&mut app, small, vec![e]);
    }
    let (out, _) = draw(&mut app, small, vec![]);
    let choice = text(&out, "批注", Rect::from_min_size(Pos2::ZERO, small));
    for e in [
        egui::Event::PointerMoved(choice),
        button(choice, true),
        button(choice, false),
    ] {
        draw(&mut app, small, vec![e]);
    }
    assert!(
        app.tabs[0].pdf().unwrap().edit.mode == WorkspaceMode::Annotate,
        "moved mode picker did not change mode"
    );
    // Keyboard navigation in the popup must not scroll the document behind it.
    let page = app.tabs[0].pdf().unwrap().current_page;
    for (key, modifiers) in [
        (egui::Key::T, egui::Modifiers::ALT),
        (egui::Key::ArrowDown, egui::Modifiers::NONE),
        (egui::Key::Enter, egui::Modifiers::NONE),
    ] {
        for pressed in [true, false] {
            draw(
                &mut app,
                small,
                vec![egui::Event::Key {
                    key,
                    modifiers,
                    pressed,
                    physical_key: Some(key),
                    repeat: false,
                }],
            );
        }
    }
    assert!(app.tabs[0].pdf().unwrap().edit.mode == WorkspaceMode::Read);
    assert!(!app.tabs[0].pdf().unwrap().view.tools_open);
    assert_eq!(app.tabs[0].pdf().unwrap().current_page, page);
    assert!(app.tabs[0].pdf().unwrap().selection.is_none() && !app.tabs[0].pdf().unwrap().dirty());
    assert_eq!(std::fs::read(path).unwrap(), original);
    std::fs::write(root.join("passed"), b"ok").unwrap();
}
