//! Derive headings from the decoded paragraphs, never from rows of the
//! rendered page. Only the outline and heading styles change.
use super::{Block, Book, Chapter, OutlineRule, Pos};
use regex_automata::meta::Regex;
use std::{collections::HashMap, sync::LazyLock};

// Ranks express containment, not indentation: a chapter without a volume,
// or a numbered subsection without its parent, starts at the left.
const STANDALONE: u8 = 0;
const CHAPTER: u8 = 2;
const SECTION: u8 = 3;

static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    let n = r"\s*[0-9０-９〇零一二三四五六七八九十百千万萬两兩壹贰貳叁參肆伍陆陸柒捌玖拾佰仟]+\s*";
    let units = "one|two|three|four|five|six|seven|eight|nine";
    let en = format!(
        r"(?:\d+|[ivxlcdm]+|{units}|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen|(?:twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)(?:[- ](?:{units}))?)"
    );
    let end = r"(?:$|[\s.：:、—\-】〕）\]\)》])";
    // Pattern order: front/back matter, volume, chapter, section.
    Regex::new_many(&[
        format!(r"(?i)^(?:前言|引子|序[章幕言]?|楔子|後記|后记|尾声|尾聲|番外(?:篇|{n}|[（(]{n}[）)])?|终章|終章|引言|結語|结语|附录|附錄|prologue|epilogue){end}"),
        format!(r"(?i)^(?:第{n}(?:部分|[卷部篇])|[卷篇]{n}|[上中下][卷篇部]{end}|(?:book|part|volume)\s+{en}{end})"),
        format!(r"(?i)^(?:第{n}[章回集幕话話]|chapter(?:\s+{en}|\d+){end})"),
        format!(r"(?i)^(?:第{n}小?[节節]|section\s+{en}{end})"),
    ]).expect("TXT heading markers")
});

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Style {
    Arabic,      // 001 初遇, 1. 初遇
    Chinese,     // 一、初遇
    Bracketed,   // （一）初遇
    Decimal(u8), // 1.1 研究背景
}

#[derive(Clone, Copy)]
struct Number {
    style: Style,
    value: u16,
    parent: u16,
}

impl Number {
    fn follows(self, prev: Self) -> bool {
        (self.parent == prev.parent && self.value == prev.value + 1)
            || (self.parent == prev.parent + 1 && self.value == 1)
    }

    fn rank(self) -> u8 {
        match self.style {
            Style::Arabic => CHAPTER,
            Style::Decimal(depth) => CHAPTER + depth,
            Style::Chinese => SECTION,
            Style::Bracketed => SECTION + 1,
        }
    }
}

fn digits(input: &str) -> Option<(u16, &str)> {
    let mut rest = input;
    let mut value = 0;
    for (i, c) in input.chars().enumerate() {
        let digit = match c {
            '0'..='9' => c as u16 - '0' as u16,
            '０'..='９' => c as u16 - '０' as u16,
            _ => break,
        };
        if i >= 4 {
            return None;
        }
        value = value * 10 + digit;
        rest = &rest[c.len_utf8()..];
    }
    (rest != input).then_some((value, rest))
}

fn chinese(text: &str) -> Option<u16> {
    let one = |s: &str| {
        ["一", "二", "三", "四", "五", "六", "七", "八", "九"]
            .iter()
            .position(|&d| d == s)
            .map(|i| i as u16 + 1)
    };
    let Some((tens, units)) = text.split_once('十') else {
        return one(text);
    };
    let tens = if tens.is_empty() { 1 } else { one(tens)? };
    let units = if units.is_empty() { 0 } else { one(units)? };
    Some(10 * tens + units)
}

// A numeric prefix needs a title. Do not turn bare page numbers, dates,
// version strings or measurements without a separator into chapters.
fn numbered(title: &str) -> Option<Number> {
    if let Some((prefix, tail)) = title.split_once('、')
        && !tail.trim().is_empty()
        && let Some(value) = chinese(prefix)
    {
        return Some(Number {
            style: Style::Chinese,
            value,
            parent: 0,
        });
    }
    if let Some(rest) = title.strip_prefix(['（', '(', '【', '[', '〔']) {
        let (prefix, tail) = rest.split_once(['）', ')', '】', ']', '〕'])?;
        let value = chinese(prefix).or_else(|| {
            let (value, rest) = digits(prefix)?;
            rest.is_empty().then_some(value)
        })?;
        return (!tail.trim().is_empty()).then_some(Number {
            style: Style::Bracketed,
            value,
            parent: 0,
        });
    }

    let (mut value, mut rest) = digits(title)?;
    let year = (1800..=2199).contains(&value);
    let mut depth = 0;
    let mut parent = 0;
    while let Some(next) = rest.strip_prefix(['.', '．'])
        && let Some(parts) = digits(next)
    {
        if depth == 3 {
            return None;
        }
        parent = value;
        (value, rest) = parts;
        depth += 1;
    }
    let tail = rest
        .strip_prefix(['.', '．', '、', ':', '：'])
        .unwrap_or(rest.trim_start());
    if (year && (depth > 0 || tail.starts_with('年')))
        || tail == rest
        || !tail.trim_start().starts_with(char::is_alphabetic)
    {
        return None;
    }
    let style = if depth > 0 {
        Style::Decimal(depth)
    } else {
        Style::Arabic
    };
    Some(Number {
        style,
        value,
        parent,
    })
}

struct Candidate {
    block: usize,
    rank: u8,
    number: Option<Number>,
    accepted: bool,
}

fn candidate(block: usize, line: &Block, rule: &OutlineRule) -> Option<Candidate> {
    let title = line.text.trim();
    if line.continuation
        || title.is_empty()
        || title.len() > 240
        || title.ends_with(['。', '，', '；', ';', ','])
    {
        return None;
    }
    let marker = title
        .strip_prefix("正文")
        .unwrap_or(title)
        .trim_start()
        .trim_start_matches(['【', '〔', '[', '（', '(', '《'])
        .trim_start();
    if *rule != OutlineRule::Numbered
        && let Some(m) = NAMED.find(marker)
    {
        // Compact titles such as 第一章初遇 are common, but in-text references
        // like 第一章的例子 and 第一节课 are not a second chapter heading.
        let tail = &marker[m.end()..];
        if marker.starts_with('第')
            && [
                "的",
                "中提到",
                "介绍了",
                "介紹了",
                "讲述",
                "所述",
                "课",
                "課",
            ]
            .iter()
            .any(|s| tail.starts_with(s))
        {
            return None;
        }
        return Some(Candidate {
            block,
            rank: m.pattern().as_usize() as u8,
            number: None,
            accepted: true,
        });
    }
    if *rule == OutlineRule::Chapters {
        return None;
    }
    let number = numbered(title)?;
    Some(Candidate {
        block,
        rank: number.rank(),
        number: Some(number),
        accepted: *rule == OutlineRule::Numbered,
    })
}

// Weak candidates need both body text and a coherent sequence. A structural
// parent may go straight to its first subsection, without a paragraph.
fn confirm_numbers(rows: &mut [Candidate], blocks: &[Block]) {
    let mut previous = HashMap::<Style, (usize, Number)>::new();
    for i in 0..rows.len() {
        let Some(n) = rows[i].number else {
            if rows[i].rank <= CHAPTER {
                previous.clear();
            }
            continue;
        };
        let next = rows.get(i + 1);
        let end = next.map_or(blocks.len(), |r| r.block);
        let gap = &blocks[rows[i].block + 1..end];
        let has_child = next.and_then(|r| r.number).is_some_and(|child| {
            matches!(child.style, Style::Decimal(_))
                && child.rank() == n.rank() + 1
                && child.parent == n.value
        });
        if !has_child && !gap.iter().any(|b| !b.text.trim().is_empty()) {
            continue;
        }
        if let Some((j, prev)) = previous.insert(n.style, (i, n))
            && n.follows(prev)
        {
            rows[j].accepted = true;
            rows[i].accepted = true;
        }
        if let Style::Decimal(depth) = n.style {
            let parent = if depth == 1 {
                Style::Arabic
            } else {
                Style::Decimal(depth - 1)
            };
            if let Some(&(p, number)) = previous.get(&parent)
                && number.value == n.parent
            {
                rows[p].accepted = true;
                rows[i].accepted = true;
            }
        }
    }
}

pub(super) fn detect(book: &mut Book, rule: &OutlineRule) {
    let mut rows: Vec<_> = book
        .blocks
        .iter()
        .enumerate()
        .filter(|(i, _)| !book.blocks.get(i + 1).is_some_and(|b| b.continuation))
        .filter_map(|(i, b)| candidate(i, b, rule))
        .collect();
    if *rule == OutlineRule::Smart {
        confirm_numbers(&mut rows, &book.blocks);
    }
    let mut parents = Vec::new();
    for row in rows.into_iter().filter(|r| r.accepted) {
        while parents.last().is_some_and(|&rank| rank >= row.rank) {
            parents.pop();
        }
        let level = parents.len();
        if row.rank != STANDALONE {
            parents.push(row.rank);
        }
        let block = &mut book.blocks[row.block];
        block.heading = level as u8 + 1;
        book.toc.push(Chapter {
            title: block.text.trim().to_owned(),
            pos: Pos {
                block: row.block,
                ch: 0,
            },
            level,
        });
    }
}
