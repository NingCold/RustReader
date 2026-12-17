use super::{Book, Chapter, Pos};
use regex_automata::meta::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutlineRule {
    #[default]
    Smart,
    Chapters,
    Numbered,
    Custom(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TxtOutline {
    pub rule: OutlineRule,
    revision: Option<u32>,
    edits: BTreeMap<usize, Option<String>>,
}

impl OutlineRule {
    pub(crate) fn custom(pattern: &str) -> Result<Self, &'static str> {
        let rule = Self::Custom(pattern.to_owned());
        rule.matcher()?;
        Ok(rule)
    }

    fn matcher(&self) -> Result<Option<Regex>, &'static str> {
        let pattern = match self {
            Self::Smart | Self::Chapters | Self::Numbered => return Ok(None),
            Self::Custom(pattern) => {
                if pattern.trim().is_empty() || pattern.chars().count() > 512 {
                    return Err("请输入 1 到 512 个字符的正则表达式。");
                }
                pattern
            }
        };
        let regex = Regex::builder()
            .configure(Regex::config().nfa_size_limit(Some(2 << 20)))
            .build(pattern)
            .map_err(|_| "正则表达式无效或过于复杂。")?;
        if regex.is_match("") {
            return Err("表达式不能匹配空行。");
        }
        Ok(Some(regex))
    }
}

impl TxtOutline {
    /// An offset only identifies the same paragraph in the same decoded source.
    pub(crate) fn edit(&mut self, revision: u32, offset: usize, title: Option<String>) {
        if self.revision != Some(revision) {
            self.edits.clear();
            self.revision = Some(revision);
        }
        self.edits.insert(offset, title);
    }

    pub(crate) fn apply(&self, book: &mut Book, revision: u32) -> Result<(), &'static str> {
        if book.encoding.is_empty() {
            return Ok(());
        }
        let matcher = self.rule.matcher()?;
        if matches!(self.rule, OutlineRule::Chapters | OutlineRule::Numbered) {
            super::txt::preset(book, &self.rule);
        }
        let edits = (self.revision == Some(revision)).then_some(&self.edits);
        if matcher.is_none() && edits.is_none() {
            return Ok(());
        }
        let mut toc = Vec::new();
        for (index, block) in book.blocks.iter().enumerate() {
            let text = block.text.trim();
            let title = match edits.and_then(|e| e.get(&block.offset)) {
                Some(Some(title)) => title.as_str(),
                Some(None) => continue,
                None => {
                    if let Some(regex) = &matcher {
                        if block.continuation
                            || text.is_empty()
                            || text.chars().take(121).count() > 120
                            || !regex.is_match(text)
                        {
                            continue;
                        }
                    } else if block.heading == 0 {
                        continue;
                    }
                    text
                }
            };
            if toc.len() == 50_000 {
                return Err("匹配结果过多，请缩小目录规则的范围。");
            }
            toc.push(Chapter {
                title: title.to_owned(),
                pos: Pos {
                    block: index,
                    ch: 0,
                },
                level: if matcher.is_none() {
                    usize::from(block.heading.saturating_sub(1))
                } else {
                    0
                },
            });
        }
        for block in &mut book.blocks {
            block.heading = 0;
        }
        for chapter in &toc {
            book.blocks[chapter.pos.block].heading = chapter.level as u8 + 1;
        }
        book.toc = toc;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::Block;

    #[test]
    fn custom_outline_never_edits_the_source_or_reattaches_to_other_text() {
        let mut book = Book {
            encoding: "UTF-8".into(),
            blocks: ["上册", "札记：月亮", "札记：大海", "2. 返航", "第三回 终点"]
                .iter()
                .enumerate()
                .map(|(i, s)| Block {
                    text: s.to_string(),
                    offset: i * 10,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut prefs = TxtOutline {
            rule: OutlineRule::custom("^札记：").unwrap(),
            ..Default::default()
        };
        prefs.edit(7, 0, Some("序".into()));
        prefs.edit(7, 10, None);
        prefs.edit(7, 20, Some("海".into()));
        let stored = serde_json::to_string(&prefs).unwrap();
        let mut prefs: TxtOutline = serde_json::from_str(&stored).unwrap();
        prefs.apply(&mut book, 7).unwrap();
        assert_eq!(book.toc.len(), 2);
        assert_eq!(book.toc[1].title, "海");
        assert_eq!(book.blocks[2].text, "札记：大海");
        prefs.apply(&mut book, 8).unwrap();
        assert_eq!(book.toc[0].pos.block, 1);
        assert_eq!(book.toc[1].title, "札记：大海");
        prefs.rule = OutlineRule::Numbered;
        prefs.apply(&mut book, 8).unwrap();
        assert_eq!(book.toc[0].pos.block, 3);
        prefs.rule = OutlineRule::Chapters;
        prefs.apply(&mut book, 8).unwrap();
        assert_eq!(book.toc[0].pos.block, 4);
        for bad in ["(", "", ".*"] {
            assert!(OutlineRule::custom(bad).is_err());
        }
    }
}
