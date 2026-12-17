//! Compare the same faces with and without the Windows bitmap backend. The
//! advances and editing boundaries belong to the shaper, not to the bitmap.
use super::*;
use eframe::egui::{Galley, epaint::text::cursor::CCursor};

fn context(defs: FontDefinitions) -> Context {
    let ctx = Context::default();
    ctx.set_theme(eframe::egui::Theme::Light);
    ctx.set_fonts(defs);
    ctx.set_pixels_per_point(1.5);
    ctx.run_ui(Default::default(), |_| {})
        .textures_delta
        .clear();
    ctx
}

fn layout(ctx: &Context, text: &str) -> Arc<Galley> {
    ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), FontId::proportional(20.), Color32::BLACK))
}

fn mask(ctx: &Context, c: char) -> (u16, Vec<u8>) {
    let galley = layout(ctx, &c.to_string());
    let uv = galley.rows[0].glyphs[0].uv_rect;
    assert!(!uv.is_nothing());
    ctx.fonts(|f| {
        let atlas = f.image();
        let coverage = (uv.min[1]..uv.max[1])
            .flat_map(|y| (uv.min[0]..uv.max[0]).map(move |x| (x, y)))
            .map(|(x, y)| atlas[(x as usize, y as usize)].a())
            .collect();
        (uv.max[0] - uv.min[0], coverage)
    })
}

fn check_runs(fonts: &UiFonts, latin: &str, builtin: bool) {
    let (defs, active) = fonts.definitions(latin, "yahei-ui");
    assert_eq!(
        active.latin.map(|face| face.id),
        (!builtin).then_some(latin)
    );
    let native = context(defs.clone());
    let mut outlines = defs;
    for data in outlines.font_data.values_mut() {
        Arc::make_mut(data).shaped_rasterizer = None;
    }
    let reference = context(outlines);

    // These chosen nontrivial outlines differ visibly between the two engines;
    // a backend which simply declined all Latin glyphs must not pass.
    for c in ['A', '8', 'é'] {
        assert_ne!(mask(&native, c), mask(&reference, c), "{latin}: {c}");
    }

    let text = if builtin {
        "AV office fi – Café Cafe\u{301} !123.pdf"
    } else {
        "第1页（２） AV office fi – Café Cafe\u{301} !123.pdf"
    };
    let (a, b) = (layout(&native, text), layout(&reference, text));
    assert_eq!(a.rows[0].text(), text);
    assert_eq!(a.size(), b.size(), "{latin}: line box");
    for (g, other) in a.rows[0].glyphs.iter().zip(&b.rows[0].glyphs) {
        assert_eq!((g.pos, g.advance_width), (other.pos, other.advance_width));
        assert_eq!(g.uv_rect.is_nothing(), other.uv_rect.is_nothing());
    }
    for i in 0..=text.chars().count() {
        let caret = CCursor::new(i);
        let rect = a.pos_from_cursor(caret);
        assert_eq!(rect, b.pos_from_cursor(caret), "{latin}: caret {i}");
        let hit = rect.center().to_vec2();
        assert_eq!(
            a.cursor_from_pos(hit),
            b.cursor_from_pos(hit),
            "{latin}: hit {i}"
        );
    }
    let composed = layout(&native, "é");
    let decomposed = layout(&native, "e\u{301}");
    assert_eq!(composed.size(), decomposed.size());
    assert_eq!(
        composed.rows[0].glyphs[0].uv_rect,
        decomposed.rows[0].glyphs[0].uv_rect
    );
    assert!(decomposed.rows[0].glyphs[1].uv_rect.is_nothing());

    if builtin {
        // The bundled Ubuntu Light has a standard ffi ligature. Three caret
        // slots have to survive even when the rasterizer sees just one glyph.
        let lig = layout(&native, "ffi");
        let row = &lig.rows[0];
        assert_eq!(row.glyphs.len(), 3);
        assert_eq!(
            row.glyphs
                .iter()
                .filter(|g| !g.uv_rect.is_nothing())
                .count(),
            1
        );
    } else if latin == "segoe-ui" {
        let av = layout(&native, "AV").size().x;
        assert!(av + 1. < layout(&native, "A").size().x + layout(&native, "V").size().x);
    }
}

#[test]
fn bundled_text_shaping_survives_native_rasterization() {
    check_runs(&UiFonts::in_dirs(Vec::new()), "segoe-ui", true);
}

#[test]
#[ignore = "requires the Windows UI font presets"]
fn windows_native_latin_kerning_accents_and_carets() {
    let fonts = UiFonts::discover();
    for latin in ["segoe-ui", "arial", "tahoma"] {
        check_runs(&fonts, latin, false);
    }
}

#[test]
#[ignore = "requires an installed Windows font for Chinese"]
fn windows_system_fallback_renders_missing_glyphs_natively() {
    // No selected face can supply Han here. Compare the same OS-discovered
    // face, once through the app's provider and once through eframe's original.
    let discover = |native: bool| {
        let ctx = Context::default();
        if native {
            UiFonts::install_system_fallback(&ctx);
        } else {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        }
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
        let ink = mask(&ctx, '第');
        let name = ctx.fonts_mut(|fonts| {
            assert!(fonts.has_glyph(&FontId::proportional(20.), '第'));
            let face = fonts.discovered_fonts().last().expect("missing OS face");
            assert_eq!(face.data.shaped_rasterizer.is_some(), native);
            face.name.clone()
        });
        (name, ink)
    };
    let (name, ink) = discover(true);
    let (reference, old_ink) = discover(false);
    assert_eq!(name, reference);
    assert_ne!(ink, old_ink);
}

#[test]
#[ignore = "requires installed Windows UI font families and their companion weights"]
fn windows_heading_weight_preserves_the_selected_family_and_adds_real_ink() {
    let fonts = UiFonts::discover();
    for (latin, chinese, latin_weight, chinese_weight) in [
        ("segoe-ui", "simsun", 600, 400),
        ("arial", "yahei-ui", 700, 700),
        ("tahoma", "dengxian", 700, 700),
        ("segoe-ui", "simhei", 600, 400),
    ] {
        let (defs, _) = fonts.definitions(latin, chinese);
        let ordered = &defs.families[&emphasis_family()];
        for (key, id, weight) in [
            (&ordered[0], latin, latin_weight),
            (&ordered[1], chinese, chinese_weight),
        ] {
            assert_eq!(key, &format!("{id}-emphasis"));
            let data = &defs.font_data[key];
            let face = FontRef::from_index(data.bytes(), data.index).unwrap();
            assert_eq!(face.os2().unwrap().us_weight_class(), weight);
            assert!(data.shaped_rasterizer.is_some());
        }
        let ctx = context(defs);
        let ink = |ch: char, family| {
            let galley = ctx.fonts_mut(|f| {
                f.layout_no_wrap(ch.to_string(), FontId::new(17., family), Color32::BLACK)
            });
            let uv = galley.rows[0].glyphs[0].uv_rect;
            assert!(!uv.is_nothing());
            ctx.fonts(|f| {
                let atlas = f.image();
                (uv.min[1]..uv.max[1])
                    .map(|y| {
                        (uv.min[0]..uv.max[0])
                            .map(|x| u32::from(atlas[(x as usize, y as usize)].a()))
                            .sum::<u32>()
                    })
                    .sum::<u32>()
            })
        };
        for ch in ['阅', '测', 'A', '8'] {
            let regular = ink(ch, FontFamily::Proportional);
            let heavier = ink(ch, emphasis_family());
            assert!(
                heavier > regular + regular / 12,
                "{latin}/{chinese} {ch}: {regular} -> {heavier}"
            );
        }
    }
}
