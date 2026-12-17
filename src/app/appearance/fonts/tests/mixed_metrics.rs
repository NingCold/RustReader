use super::*;
use skrifa::instance::{LocationRef, Size};

const HAN: [char; 7] = ['设', '置', '文', '件', '中', '登', '第'];
const LATIN: [char; 3] = ['1', 'A', '9'];

// The centers of the ink boxes do NOT coincide across different scripts, even
// on the same baseline. Read each glyph's native center above its own baseline.
fn design_centers<const N: usize>(data: &FontData, sample: [char; N]) -> [f32; N] {
    let face = FontRef::from_index(data.bytes(), data.index).unwrap();
    let em = f32::from(face.head().unwrap().units_per_em());
    let metrics = face.glyph_metrics(Size::unscaled(), LocationRef::default());
    sample.map(|ch| {
        let b = metrics.bounds(face.charmap().map(ch).unwrap()).unwrap();
        (b.y_min + b.y_max) / (2. * em)
    })
}

fn ink_baseline<const N: usize>(
    row: &Row,
    atlas: &ColorImage,
    sample: [char; N],
    centers: [f32; N],
    size: f32,
    scale: f32,
) -> f32 {
    let mut estimates = std::array::from_fn::<_, N, _>(|i| {
        let (top, bottom) = ink_bounds(row, atlas, sample[i], scale);
        (top + bottom + 1) as f32 / 2. + centers[i] * size * scale
    });
    estimates.sort_by(f32::total_cmp);
    estimates[N / 2]
}

// Word at 10.5 pt and 150% display scaling. Preserve the actual shape of 设/置
// rather than forcing equal bottoms; the horizontal counters in 第 must stay open.
fn check_toolbar_strokes(row: &Row, atlas: &ColorImage, han: &str) {
    let lower_edge = |ch| ink_bounds(row, atlas, ch, 1.5).1;
    let yahei = han == "yahei-ui";
    assert_eq!(
        lower_edge('设') - lower_edge('置'),
        if yahei { 2 } else { 1 },
        "{han}"
    );

    let uv = row.glyphs.iter().find(|g| g.chr == '第').unwrap().uv_rect;
    let x = uv.min[0] + (uv.max[0] - uv.min[0]) * 2 / 3;
    // Between the bamboo radical and the sweeping foot, this column crosses
    // just the three horizontal bars. Count empty pixels *between* those bars.
    let levels = (5..=14)
        .map(|y| atlas[(x as usize, (uv.min[1] + y) as usize)].a())
        .collect::<Vec<_>>();
    // Half the local peak distinguishes a thin Song stroke from white: two of
    // its crossbars have only 36% coverage on light paper. On the Word samples,
    // the same half-maximum cut leaves 2/3 (YaHei) and 2/2 (other faces) gaps.
    let peak = *levels.iter().max().unwrap();
    assert!(peak >= 128, "{han}: missing strokes in 第");
    let rows: Vec<_> = levels
        .iter()
        .enumerate()
        .filter(|(_, a)| **a >= peak.div_ceil(2))
        .map(|(y, _)| y)
        .collect();
    let gaps: Vec<_> = rows
        .windows(2)
        .map(|pair| pair[1] - pair[0] - 1)
        .filter(|&gap| gap != 0)
        .collect();
    assert_eq!(gaps, [2, if yahei { 3 } else { 2 }], "{han}: 第");
}

fn check_simsun_weight(row: &Row, atlas: &ColorImage, size: f32) {
    // Integrated ink of 置 in Word at 21, 22.5 and 25.5 physical px, in
    // equivalent fully covered pixels. Allow different antialiasing at edges.
    let word = match size as u32 {
        14 => 101.49,
        15 => 134.70,
        17 => 162.50,
        _ => return,
    };
    let uv = row.glyphs.iter().find(|g| g.chr == '置').unwrap().uv_rect;
    let alpha: u32 = (uv.min[1]..uv.max[1])
        .flat_map(|y| {
            (uv.min[0]..uv.max[0]).map(move |x| u32::from(atlas[(x as usize, y as usize)].a()))
        })
        .sum();
    let ink = alpha as f32 / 255.;
    assert!(
        (ink - word).abs() <= word / 8.,
        "宋体 置: {size} × 1.5, {ink} vs Word {word}"
    );
}

#[test]
#[ignore = "requires the four installed Windows Chinese and three Latin UI font presets"]
fn windows_all_mixed_faces_share_a_baseline() {
    let fonts = UiFonts::discover();
    let ctx = Context::default();
    ctx.set_theme(eframe::egui::Theme::Light);
    for (han, word_top, word_bottom) in [
        ("yahei-ui", 3, -2),
        ("simsun", 2, -2),
        ("dengxian", 1, -3),
        ("simhei", 2, -2),
    ] {
        for latin in ["segoe-ui", "arial", "tahoma"] {
            let active = fonts.apply(&ctx, latin, han);
            assert_eq!(active.chinese.unwrap().id, han);
            assert_eq!(active.latin.unwrap().id, latin);
            for scale in [1., 1.25, 1.5, 2.] {
                ctx.set_pixels_per_point(scale);
                let mut out = ctx.run_ui(Default::default(), |_| {});
                out.textures_delta.clear();
                let (ch_centers, en_centers) = ctx.fonts(|f| {
                    let data = &f.definitions().font_data;
                    (
                        design_centers(&data[han], HAN),
                        design_centers(&data[latin], LATIN),
                    )
                });
                for size in [13., 14., 15., 16., 17., 22., 27., 32.] {
                    let galley = ctx.fonts_mut(|f| {
                        f.layout_no_wrap(
                            "设置 文件 中文 登 第 1 页 A9".into(),
                            FontId::proportional(size),
                            Color32::BLACK,
                        )
                    });
                    let row = &galley.rows[0];
                    let atlas = ctx.fonts(|f| f.image());
                    let zh = ink_baseline(row, &atlas, HAN, ch_centers, size, scale);
                    let en = ink_baseline(row, &atlas, LATIN, en_centers, size, scale);
                    // Bounding edges are rounded; hinting can move individual strokes.
                    assert!(
                        (zh - en).abs() <= 1.5,
                        "{han}+{latin}, {size} × {scale}: {zh} vs {en} px"
                    );
                    if han == "simsun" && scale == 1.5 {
                        check_simsun_weight(row, &atlas, size);
                    }
                    if size == 14. && scale == 1.5 {
                        check_toolbar_strokes(row, &atlas, han);
                        // Native Word, 10.5 pt at 100% zoom: these are measured
                        // ink differences, not nominal baselines or identical box tops.
                        let h = ink_bounds(row, &atlas, '第', scale);
                        let n = ink_bounds(row, &atlas, '1', scale);
                        let top = word_top - i32::from(latin == "tahoma");
                        assert_eq!((n.0 - h.0, n.1 - h.1), (top, word_bottom), "{han}+{latin}");
                    }
                }
            }
        }
    }
}
