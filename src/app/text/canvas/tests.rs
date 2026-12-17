use super::*;
use crate::flow::Span;

fn frame(
    ctx: &egui::Context,
    canvas: &mut Canvas,
    doc: &Content,
    style: &TextStyle,
    width: f32,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Option<Action>) {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 460.))),
        events,
        ..Default::default()
    };
    let mut action = None;
    let mut output = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            let begin = canvas.top;
            let end = Pos {
                ch: begin.ch + 2,
                ..begin
            };
            action = canvas.show(ui, doc, style, Some((begin, end)));
        });
    });
    output.textures_delta.clear();
    (output, action)
}

#[test]
fn mixed_paragraph_keeps_characters_and_does_not_strand_chinese_punctuation() {
    let ctx = egui::Context::default();
    let block = Block {
        text: "黄昏，他对小船说：“明天（Tuesday）同一时间再来。”岸上摆着一本《河岸笔记》。"
            .repeat(6),
        spans: vec![
            Span {
                range: 7..29,
                bold: true,
                ..Default::default()
            },
            Span {
                range: 11..19,
                italic: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let style = TextStyle::default();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        for width in [198., 234., 291., 313., 425.] {
            let t = typeset::Typesetter::new(ui, &style, vec2(width, 640.), &Paper::new(0));
            let g = t.paragraph(ui, &block);
            assert!(g.rows.len() > 1);
            assert!((g.rows[0].glyphs[0].pos.x - 2. * style.size).abs() < 1.);
            assert!(g.rows[1].glyphs[0].pos.x < 1.);
            let lines = g.rows.iter().map(|r| r.text()).collect::<Vec<_>>();
            assert_eq!(lines.concat(), block.text);
            for line in lines {
                assert!(!line.starts_with(['。', '，', '”', '）', '》']), "{line}");
                assert!(!line.ends_with(['“', '（', '《']), "{line}");
            }
            assert!(g.job.sections.iter().any(|s| s.format.italics));
        }
    });
    output.textures_delta.clear();
}

#[test]
fn reflow_and_reopen_keep_exact_source_occurrence_without_laying_out_the_book() {
    let ctx = egui::Context::default();
    let mut canvas = Canvas::default();
    let mut style = TextStyle::default();
    let block = Block {
        text: "白鹭落在桥头，水波一点一点散开。".repeat(48),
        ..Default::default()
    };
    let stride = block.text.chars().count() + 1;
    let doc = Content::new(Book {
        blocks: (0..1200)
            .map(|i| Block {
                offset: i * stride,
                ..block.clone()
            })
            .collect(),
        ..Default::default()
    })
    .unwrap();
    let target = Pos {
        block: 918,
        ch: 357,
    };
    canvas.jump(target);
    for (width, size, spacing) in [
        (800., 20., 1.5),
        (370., 34., 2.),
        (456., 18., 1.25),
        (1350., 25., 1.8),
    ] {
        style.size = size;
        style.spacing = spacing;
        let (out, _) = frame(&ctx, &mut canvas, &doc, &style, width, vec![]);
        assert_eq!(canvas.top, target);
        assert!(canvas.first.unwrap().0.ch <= target.ch);
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==Paper::new(0).hit && s.clip_rect.intersects(r.rect))));
        assert!(
            out.shapes
                .iter()
                .filter(|s| matches!(&s.shape, egui::Shape::Text(_)))
                .count()
                < 4
        );
    }
    let saved = doc.anchor(canvas.top);
    let mut canvas = Canvas::default();
    canvas.jump(doc.resolve(&saved).unwrap());
    frame(&ctx, &mut canvas, &doc, &style, 610., vec![]);
    assert_eq!(canvas.top, target);
    canvas.scroll(310.);
    frame(&ctx, &mut canvas, &doc, &style, 610., vec![]);
    assert!(canvas.top > target);
    canvas.scroll(-620.);
    frame(&ctx, &mut canvas, &doc, &style, 610., vec![]);
    assert!(canvas.top < target);
}

#[test]
fn reverse_selection_and_footnote_click_use_the_same_glyph_positions() {
    let ctx = egui::Context::default();
    let mut canvas = Canvas::default();
    let style = TextStyle::default();
    let note = Pos { block: 1, ch: 2 };
    let doc = Content::new(Book {
        blocks: vec![
            Block {
                text: "夜色[1]".into(),
                spans: vec![Span {
                    range: 2..5,
                    link: Some(note),
                    ..Default::default()
                }],
                ..Default::default()
            },
            Block {
                text: "下一章".into(),
                resource: "two".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    })
    .unwrap();
    let mut draw = |events| frame(&ctx, &mut canvas, &doc, &style, 620., events);
    let (out, _) = draw(vec![]);
    let glyph = |s: &str, i: usize, left: bool| {
        out.shapes
            .iter()
            .find_map(|item| {
                let egui::Shape::Text(t) = &item.shape else {
                    return None;
                };
                if t.galley.text() != s {
                    return None;
                }
                let row = &t.galley.rows[0];
                let glyph = &row.glyphs[i];
                Some(
                    t.pos
                        + row.pos.to_vec2()
                        + vec2(
                            glyph.pos.x + glyph.advance_width * if left { 0.2 } else { 0.8 },
                            row.height() * 0.5,
                        ),
                )
            })
            .unwrap()
    };
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let link = glyph("夜色[1]", 4, false);
    draw(vec![egui::Event::PointerMoved(link), press(link, true)]);
    assert_eq!(draw(vec![press(link, false)]).1, Some(Action::Link(note)));
    let from = glyph("下一章", 1, false);
    let to = glyph("夜色[1]", 1, true);
    draw(vec![egui::Event::PointerMoved(from), press(from, true)]);
    draw(vec![egui::Event::PointerMoved(to)]);
    assert_eq!(draw(vec![press(to, false)]).1, None);
    let (out, _) = draw(vec![]);
    assert_eq!(doc.slice(canvas.selection.unwrap()), "色[1]\n下一");
    for label in ["复制", "记笔记"] {
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label))
        );
    }
}
