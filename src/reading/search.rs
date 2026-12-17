use crate::model::PageText;
use regex_automata::meta::Regex;
use regex_syntax::hir::{Hir, Look};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchMatch {
    pub page: usize,
    pub start: usize,
    pub end: usize,
    pub excerpt: String,
    pub bounds: Vec<[f32; 4]>,
}

/// The worker prepares a query once, then yields between PDF pages.
pub(crate) enum SearchPattern {
    Literal {
        needle: Vec<char>,
        case: bool,
        word: bool,
    },
    Regex(Regex),
}

impl SearchPattern {
    pub(crate) fn literal(query: &str, case: bool, word: bool) -> Self {
        let (needle, _) = normalize(query.trim().chars(), case);
        Self::Literal { needle, case, word }
    }

    pub(crate) fn regex(query: &str, case: bool, word: bool) -> Result<Self, String> {
        let hir = regex_syntax::ParserBuilder::new()
            .case_insensitive(!case)
            .crlf(true)
            .build()
            .parse(query)
            .map_err(expression_error)?;
        // Add assertions to the parsed expression rather than interpolating user
        // syntax. This preserves alternation, inline flags and verbose comments.
        let hir = if word {
            Hir::concat(vec![
                Hir::look(Look::WordStartHalfUnicode),
                hir,
                Hir::look(Look::WordEndHalfUnicode),
            ])
        } else {
            hir
        };
        Regex::builder()
            .build_from_hir(&hir)
            .map(Self::Regex)
            .map_err(|_| "正则表达式过于复杂，请简化重复次数或分支。".into())
    }

    pub(crate) fn find(&self, text: &PageText, page: usize, limit: usize) -> Vec<SearchMatch> {
        match self {
            Self::Literal { needle, case, word } => {
                let (haystack, glyphs) = normalize(text.glyphs.iter().map(|g| g.character), *case);
                if needle.is_empty() || needle.len() > haystack.len() {
                    return vec![];
                }
                let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
                haystack
                    .windows(needle.len())
                    .enumerate()
                    .filter_map(|(i, candidate)| {
                        let end = i + needle.len();
                        if needle != candidate
                            || *word
                                && (i > 0 && is_word(haystack[i - 1])
                                    || end < haystack.len() && is_word(haystack[end]))
                        {
                            return None;
                        }
                        Some(make_hit(text, page, glyphs[i], glyphs[end - 1]))
                    })
                    .take(limit)
                    .collect()
            }
            Self::Regex(regex) => {
                // Preserve whitespace and Unicode exactly. Regex reports UTF-8
                // byte offsets; PDF selection and overlays use glyph indices.
                let mut raw = String::new();
                let mut offsets = Vec::with_capacity(text.glyphs.len() + 1);
                for glyph in &text.glyphs {
                    offsets.push(raw.len());
                    raw.push(glyph.character);
                }
                offsets.push(raw.len());
                regex
                    .find_iter(&raw)
                    .filter(|m| !m.is_empty())
                    .take(limit)
                    .map(|m| {
                        let start = offsets
                            .binary_search(&m.start())
                            .expect("UTF-8 match start");
                        let end = offsets.binary_search(&m.end()).expect("UTF-8 match end");
                        make_hit(text, page, start, end - 1)
                    })
                    .collect()
            }
        }
    }
}

fn expression_error(error: regex_syntax::Error) -> String {
    use regex_syntax::ast::ErrorKind::*;
    let (column, cause) = match error {
        regex_syntax::Error::Parse(e) => {
            let cause = match e.kind() {
                ClassUnclosed => "字符集缺少 ]".into(),
                GroupUnclosed => "分组缺少 )".into(),
                GroupUnopened => "多余的右括号 )".into(),
                RepetitionMissing => "重复符前缺少要匹配的内容".into(),
                RepetitionCountInvalid | RepetitionCountUnclosed | RepetitionCountDecimalEmpty => {
                    "重复次数格式不正确".into()
                }
                ClassRangeInvalid | ClassRangeLiteral => "字符集范围不正确".into(),
                EscapeUnrecognized | EscapeUnexpectedEof => "无效的转义符".into(),
                UnsupportedLookAround => "不支持前后查找断言".into(),
                UnsupportedBackreference => "不支持反向引用".into(),
                other => other.to_string(),
            };
            (e.span().start.column, cause)
        }
        regex_syntax::Error::Translate(e) => (e.span().start.column, e.kind().to_string()),
        other => return format!("正则表达式无效：{other}"),
    };
    format!("正则表达式第 {column} 列：{cause}")
}

/// Ordinary searches fold whitespace and optionally lowercase Unicode; both
/// transformations keep the original PDF glyph index for each output scalar.
fn normalize(chars: impl Iterator<Item = char>, case: bool) -> (Vec<char>, Vec<usize>) {
    let mut out = Vec::new();
    let mut indices = Vec::new();
    for (i, c) in chars.enumerate() {
        if c.is_whitespace() {
            if out.last() != Some(&' ') {
                out.push(' ');
                indices.push(i);
            }
        } else if case {
            out.push(c);
            indices.push(i);
        } else {
            for lower in c.to_lowercase() {
                out.push(lower);
                indices.push(i);
            }
        }
    }
    (out, indices)
}

fn make_hit(text: &PageText, page: usize, start: usize, end: usize) -> SearchMatch {
    let excerpt = text.glyphs[start.saturating_sub(20)..(end + 31).min(text.glyphs.len())]
        .iter()
        .map(|g| {
            if g.character.is_whitespace() {
                ' '
            } else {
                g.character
            }
        })
        .collect();
    SearchMatch {
        page,
        start,
        end,
        excerpt,
        bounds: text.glyphs[start..=end]
            .iter()
            .filter_map(|g| g.bounds)
            .collect(),
    }
}

pub fn find_matches(
    text: &PageText,
    page: usize,
    query: &str,
    case: bool,
    word: bool,
) -> Vec<SearchMatch> {
    SearchPattern::literal(query, case, word).find(text, page, usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Glyph;

    fn page(raw: &str) -> PageText {
        PageText {
            glyphs: raw
                .chars()
                .enumerate()
                .map(|(i, character)| Glyph {
                    character,
                    bounds: Some([i as f32, 0., i as f32 + 1., 1.]),
                })
                .collect(),
        }
    }

    #[test]
    fn regex_keeps_whitespace_and_maps_utf8_matches_back_to_pdf_glyphs() {
        let raw = page("𠀀 文📖 第 １２ 页\r\nTo\tTo  To");
        let pattern = SearchPattern::regex(r"第\s+\d+\s页\r?\nTo\tTo", true, false).unwrap();
        let hits = pattern.find(&raw, 5, 10_001);
        assert_eq!(hits.len(), 1);
        let m = &hits[0];
        assert_eq!(m.page, 5);
        assert_eq!(m.start, 5);
        assert_eq!(raw.selected_text(m.start, m.end), "第 １２ 页\nTo\tTo");
        assert_eq!(
            m.bounds,
            raw.glyphs[m.start..=m.end]
                .iter()
                .filter_map(|g| g.bounds)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            SearchPattern::regex("  ", true, false)
                .unwrap()
                .find(&raw, 0, 3)
                .len(),
            1
        );
        assert!(
            SearchPattern::regex(r"^|\b|$", true, false)
                .unwrap()
                .find(&raw, 0, 10)
                .is_empty()
        );
    }

    #[test]
    fn whole_word_wraps_the_expression_without_changing_its_syntax_or_consuming_delimiters() {
        let doc = page("Dog Dogs dog2 _dog dog- DOG");
        let get = |pattern: &str, case, word| {
            SearchPattern::regex(pattern, case, word)
                .unwrap()
                .find(&doc, 0, 10_001)
                .iter()
                .map(|m| doc.selected_text(m.start, m.end))
                .collect::<Vec<_>>()
        };
        assert_eq!(get("dog|dogs", false, true), ["Dog", "Dogs", "dog", "DOG"]);
        assert_eq!(get("(?x)dog # trailing comment", true, true), ["dog"]);
        assert_eq!(get("dog", true, false), ["dog", "dog", "dog"]);
        let alphabetic = page("aa");
        assert_eq!(
            SearchPattern::regex(".", false, false)
                .unwrap()
                .find(&alphabetic, 0, 1)
                .len(),
            1
        );
    }

    #[test]
    fn invalid_expression_reports_the_user_column_without_echoing_the_query() {
        let msg = SearchPattern::regex("正文[", false, true).err().unwrap();
        assert_eq!(msg, "正则表达式第 3 列：字符集缺少 ]");
        let msg = SearchPattern::regex(r"(.)\1", true, false).err().unwrap();
        assert!(msg.contains("不支持反向引用"));
        assert!(SearchPattern::regex("a{999999999}", true, false).is_err());
    }
}
