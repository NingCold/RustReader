//! Inspect the final text mesh's tint, not just the nominal font or atlas rectangle.
use super::*;
use eframe::egui::{
    ColorImage, Pos2, Rect, Shape,
    epaint::{ClippedShape, Primitive, text::Row},
};

#[path = "mixed_metrics.rs"]
mod mixed_metrics;

#[cfg(windows)]
#[path = "shaped_runs.rs"]
mod shaped_runs;

// Bounds of visible ink in physical row coordinates, not the layout box.
fn ink_bounds(row: &Row, atlas: &ColorImage, ch: char, scale: f32) -> (i32, i32) {
    let g = row.glyphs.iter().find(|g| g.chr == ch).unwrap();
    let uv = g.uv_rect;
    let mut ink_rows = (uv.min[1]..uv.max[1])
        .filter(|&y| (uv.min[0]..uv.max[0]).any(|x| atlas[(x as usize, y as usize)].a() >= 128));
    let first = ink_rows
        .next()
        .unwrap_or_else(|| panic!("no visible ink: {ch}"));
    let last = ink_rows.next_back().unwrap_or(first);
    let mesh_top = row.visuals.mesh.vertices[g.first_vertex as usize].pos.y;
    let origin = (mesh_top * scale).round() as i32 - i32::from(uv.min[1]);
    (origin + i32::from(first), origin + i32::from(last))
}

pub(super) fn dark_pixels(defs: &FontDefinitions, points: f32, scale: f32) -> Vec<(char, usize)> {
    let ctx = Context::default();
    ctx.set_fonts(defs.clone());
    ctx.set_pixels_per_point(scale);
    let fg = crate::app::appearance::INK; // regular text on the light surface
    let mut output = ctx.run_ui(Default::default(), |_| {});
    assert_eq!(output.pixels_per_point, scale);
    let galley = ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            "目录 打开 PDF 123 文件完成".into(),
            FontId::proportional(points),
            fg,
        )
    });
    let primitives = ctx.tessellate(
        vec![ClippedShape {
            clip_rect: Rect::EVERYTHING,
            shape: Shape::galley(Pos2::ZERO, galley.clone(), fg),
            transform_after_tessellation: Default::default(),
        }],
        output.pixels_per_point,
    );
    output.textures_delta.clear();
    let Primitive::Mesh(mesh) = &primitives[0].primitive else {
        panic!("expected text mesh")
    };
    let image = ctx.fonts(|f| f.image());
    galley.rows[0]
        .glyphs
        .iter()
        .filter(|g| g.chr != ' ')
        .map(|g| {
            let tint = mesh.vertices[g.first_vertex as usize].color;
            let uv = g.uv_rect;
            let mut dark = 0;
            for y in uv.min[1]..uv.max[1] {
                for x in uv.min[0]..uv.max[0] {
                    let texel = image[(x as usize, y as usize)];
                    // Premultiplied sRGBA atlas sample × opaque mesh tint, over white.
                    let red = 255 - u32::from(texel.a())
                        + u32::from(texel.r()) * u32::from(tint.r()) / 255;
                    if red < 190 {
                        dark += 1;
                    }
                }
            }
            (g.chr, dark)
        })
        .collect()
}

#[test]
#[ignore = "compares installed Segoe UI and Microsoft YaHei UI with the Windows Word reference"]
fn windows_word_reference_page_label_and_filename() {
    // Word at 100% zoom, 10.5 pt on a 150% screen: the same 21 physical px/em
    // as the recent page label. These reference measurements are local to that size.
    const SCALE: f32 = 1.5;
    let ctx = Context::default();
    ctx.set_theme(eframe::egui::Theme::Light); // match Word's white paper, not the dark atlas
    let active = UiFonts::discover().apply(&ctx, "segoe-ui", "yahei-ui");
    assert_eq!(active.chinese.unwrap().id, "yahei-ui");
    assert_eq!(active.latin.unwrap().id, "segoe-ui");
    ctx.set_pixels_per_point(SCALE);
    let mut output = ctx.run_ui(Default::default(), |_| {});
    output.textures_delta.clear();
    assert_eq!(output.pixels_per_point, SCALE);

    let layout = |text: &str, size| {
        ctx.fonts_mut(|f| f.layout_no_wrap(text.into(), FontId::proportional(size), Color32::BLACK))
    };
    let page = layout("第 1 页", 14.);
    let name = layout("第1页-Report.pdf", 17.);
    let atlas = ctx.fonts(|f| f.image());
    let bounds = |row: &Row, c| ink_bounds(row, &atlas, c, SCALE);

    // At two thirds of 第's width, a vertical cut crosses the middle three
    // horizontals, clear of vertical stems. Use each stroke's ink centroid
    // so that antialiasing across two rows doesn't count as another stroke.
    let uv = page.rows[0].glyphs[0].uv_rect;
    let x = uv.min[0] + (uv.max[0] - uv.min[0]) * 2 / 3;
    let center = |rows: std::ops::RangeInclusive<u16>| {
        let (mut weight, mut moment) = (0., 0.);
        for y in rows {
            let a = f32::from(atlas[(x as usize, (uv.min[1] + y) as usize)].a());
            weight += a;
            moment += f32::from(y) * a;
        }
        assert!(weight > 0., "missing horizontal in 第");
        moment / weight
    };
    let [a, b, c] = [6..=8, 9..=11, 12..=15].map(center);
    let gaps = [(b - a).round() as i32, (c - b).round() as i32];
    let digit_offset = bounds(&page.rows[0], '1').0 - bounds(&page.rows[0], '第').0;
    assert_eq!((gaps, digit_offset), ([3, 4], 3), "第 1 页");

    // Compare optical centers in the larger filename, not page-label coordinates.
    let han = bounds(&name.rows[0], '第');
    for c in ['1', 'R'] {
        let ink = bounds(&name.rows[0], c);
        let center_delta = (ink.0 + ink.1 - han.0 - han.1).abs() as f32 / 2.;
        assert!(
            center_delta <= 1.5,
            "第1页-Report.pdf: {c} {ink:?} vs 第 {han:?}"
        );
    }
}
