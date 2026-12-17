use super::*;
use crate::pdf::docx::layout::Style;

fn line(l: f32, r: f32, base: f32, size: f32) -> Line {
    Line {
        r: Rect {
            l,
            r,
            t: base - size * 0.75,
            b: base + size * 0.15,
        },
        base,
        style: Style {
            size,
            bold: false,
            italic: false,
        },
        runs: vec![],
    }
}
#[test]
fn short_title_and_page_note_do_not_follow_a_long_left_tail_into_its_cell() {
    let rows = vec![
        vec![line(42., 120., 76., 23.)],
        vec![line(42., 118., 98., 12.), line(290., 365., 98., 12.)],
        vec![line(42., 106., 114., 12.), line(290., 391., 114., 12.)],
        // The tail crosses the apparent cut midpoint, but clears the real right margin.
        vec![line(42., 266., 130., 12.)],
        vec![line(42., 131., 149., 8.)],
    ];
    let band = detect(&rows, 530.).unwrap().unwrap();
    let p = band
        .partition(rows.into_iter().flatten().map(Item::Text).collect())
        .unwrap();
    assert_eq!(
        (p.above.len(), p.left.len(), p.right.len(), p.below.len()),
        (1, 3, 2, 1)
    );
}
#[test]
fn alternating_indented_paragraphs_are_not_parallel_columns() {
    let rows = (0..8)
        .map(|n| {
            let left = if n % 2 == 0 { 42. } else { 280. };
            vec![line(left, left + 80., 100. + 25. * n as f32, 12.)]
        })
        .collect::<Vec<_>>();
    assert!(detect(&rows, 530.).unwrap().is_none());
}
#[test]
fn spanning_figure_between_paired_rows_is_not_assigned_to_either_cell() {
    let rows = vec![
        vec![line(42., 130., 98., 12.), line(290., 395., 98., 12.)],
        vec![line(42., 126., 127., 12.), line(290., 395., 127., 12.)],
    ];
    let band = detect(&rows, 530.).unwrap().unwrap();
    let mut items = rows
        .into_iter()
        .flatten()
        .map(Item::Text)
        .collect::<Vec<_>>();
    items.push(Item::Art(
        Rect {
            l: 160.,
            r: 315.,
            t: 104.,
            b: 114.,
        },
        vec![],
    ));
    assert!(matches!(band.partition(items),Err(ref e) if e == OVERLAP));
}

#[test]
fn staggered_columns_on_narrow_label_stock_fit_the_page() {
    use crate::pdf::docx::{
        Block,
        layout::{Frame, Glyph, flow},
    };
    let frame = Frame {
        width: 36.,
        height: 70.,
        origin: [0., 0.],
        dx: [1., 0.],
        dy: [0., 1.],
    };
    let mut glyphs = vec![];
    for base in [12., 22., 32.] {
        for (x, y, c) in [(2., base, 'L'), (27., base + 2., 'R')] {
            let l = line(x, x + 4., y, 4.);
            glyphs.push(Glyph {
                c,
                rect: l.r,
                baseline: y,
                style: l.style,
                hidden: false,
            });
        }
    }
    let page = flow::page(frame, glyphs, vec![]).unwrap();
    let [
        Block::Columns {
            widths,
            gutter,
            left,
            right,
            ..
        },
    ] = page.blocks.as_slice()
    else {
        panic!("expected two columns")
    };
    let content = page.width - page.margins[0] - page.margins[2];
    assert!(!left.is_empty() && !right.is_empty());
    assert!(content < 40. && *gutter > 0. && *gutter < 6. && widths.iter().all(|w| *w > 0.));
    assert!((widths[0] + widths[1] + gutter - content).abs() < 0.001);
}
