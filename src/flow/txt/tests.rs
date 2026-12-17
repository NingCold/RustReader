use super::*;
use std::fs;

fn open(source: &str) -> Book {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("灯塔.txt");
    fs::write(&path, source).unwrap();
    read(&path, "自动").unwrap()
}

fn outline(book: &Book) -> Vec<(&str, usize)> {
    book.toc
        .iter()
        .map(|c| {
            let line = &book.blocks[c.pos.block];
            assert_eq!(line.text.trim(), c.title);
            assert_eq!(c.pos.ch, 0);
            assert_eq!(line.heading as usize, c.level + 1);
            (c.title.as_str(), c.level)
        })
        .collect()
}

#[test]
fn named_headings_nest_only_when_there_is_a_parent() {
    let book = open(
        "楔子\n第一章初遇\n　【第一卷】霧　\r\n第貳回 風\n第 ３ 節 歸途\n\
        卷二\n第三话 夜航\n後記\nPart Two: Ashore\nCHAPTER XI. The bay\nSection 2\n\
        Chapter Twenty-One — Home\nEpilogue",
    );
    assert_eq!(
        outline(&book),
        [
            ("楔子", 0),
            ("第一章初遇", 0),
            ("【第一卷】霧", 0),
            ("第貳回 風", 1),
            ("第 ３ 節 歸途", 2),
            ("卷二", 0),
            ("第三话 夜航", 1),
            ("後記", 0),
            ("Part Two: Ashore", 0),
            ("CHAPTER XI. The bay", 1),
            ("Section 2", 2),
            ("Chapter Twenty-One — Home", 1),
            ("Epilogue", 0),
        ]
    );
    assert_eq!(book.blocks[2].text, "　【第一卷】霧　");
}

#[test]
fn numbered_volumes_preserve_source_prefixes_and_compact_titles() {
    let book = open("上卷\n正文 第1章港口\n第2小節 雨\n下卷\nChapter2: Fog\n番外（一）");
    assert_eq!(
        outline(&book),
        [
            ("上卷", 0),
            ("正文 第1章港口", 1),
            ("第2小節 雨", 2),
            ("下卷", 0),
            ("Chapter2: Fog", 1),
            ("番外（一）", 0)
        ]
    );
}

#[test]
fn nested_numbers_can_follow_their_parent_immediately() {
    let book = open(
        "1. 港湾\n1.1 风向\n海鸟。\n1.2 水位\n海藻。\n\
        ２．沙洲\n２．１ 归帆\n2.1.1 鸟群\n观测。\n2.2 水鸟\n记录。",
    );
    assert_eq!(
        outline(&book),
        [
            ("1. 港湾", 0),
            ("1.1 风向", 1),
            ("1.2 水位", 1),
            ("２．沙洲", 0),
            ("２．１ 归帆", 1),
            ("2.1.1 鸟群", 2),
            ("2.2 水鸟", 1),
        ]
    );
}

#[test]
fn repeated_numbers_need_prose_between_entries() {
    let book = open(
        "009 潮汐\n潮。\n010 归途\n水。\n一、风\n下雨。\n二、雨\n起风。\n\
        （一）海上\n一艘船。\n（二）陆上\n一座岛。",
    );
    assert_eq!(
        outline(&book),
        [
            ("009 潮汐", 0),
            ("010 归途", 0),
            ("一、风", 1),
            ("二、雨", 1),
            ("（一）海上", 2),
            ("（二）陆上", 2),
        ]
    );
    let noise = open(
        "2024.6.1 天晴\n游记\n2024.6.2 阴天\n游记\n10000 张纸\n\
        1. 灯\n2. 火柴\n3. 雨鞋\n整理行囊。\n\
        第一章的故事\n第一节课\n第十章介绍了这件事\n第二回 他终于回家。\n\
        chapter twentyish\n书签\n２\n１３\n4.5mm\n5.5mm\n一、临时清单\n备注。",
    );
    assert!(noise.toc.is_empty());
}

#[test]
fn soft_breaks_cannot_manufacture_a_heading_or_shift_an_anchor() {
    let source = format!(
        "{}第一章 这不是段首\n【第十章】岛\n离岸。",
        "海".repeat(1100)
    );
    let book = open(&source);
    assert!(book.blocks[1].continuation);
    assert_eq!(outline(&book), [("【第十章】岛", 0)]);
    assert_eq!(book.toc[0].pos.block, 2);
    assert_eq!(
        book.blocks[2].offset,
        source.split_once('\n').unwrap().0.chars().count() + 1
    );
}

#[test]
fn presets_replace_previous_titles_and_heading_styles() {
    let mut book = open("第三回 终点\n正文。\n2. 返航\n正文。\n一、北平\n正文。");
    assert_eq!(outline(&book), [("第三回 终点", 0)]);
    preset(&mut book, &OutlineRule::Numbered);
    assert_eq!(outline(&book), [("2. 返航", 0), ("一、北平", 1)]);
    assert_eq!(book.blocks[0].heading, 0);
    preset(&mut book, &OutlineRule::Chapters);
    assert_eq!(outline(&book), [("第三回 终点", 0)]);
    assert_eq!(book.blocks[2].heading, 0);
    assert_eq!(book.blocks[4].heading, 0);
}

#[test]
#[ignore = "generate with python scripts/m101_txt_fixtures.py"]
fn generated_outline_samples() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".cache/rr101");
    for (name, levels) in [
        ("灯塔来信.txt", &[0, 1, 2, 2, 1, 0, 1, 2, 2, 1, 0][..]),
        ("潮间带手册.txt", &[0, 1, 1, 0, 1, 1][..]),
    ] {
        let book = read(&root.join(name), "自动").unwrap();
        assert_eq!(
            outline(&book)
                .iter()
                .map(|&(_, level)| level)
                .collect::<Vec<_>>(),
            levels,
            "{name}"
        );
    }
}
