//! Plain edit commands and UI snapshots. Coordinates use the rendered page,
//! before the reader's optional view rotation; no PDF handles cross this API.
use crate::model::PageSize;
use std::{collections::BTreeSet, path::PathBuf, time::SystemTime};
pub mod catalog;
pub mod forms;
pub mod original;
pub mod overlay;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationKind {
    Highlight,
    Underline,
    StrikeOut,
    Note,
    Other,
}
impl AnnotationKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Highlight => "高亮",
            Self::Underline => "下划线",
            Self::StrikeOut => "删除线",
            Self::Note => "便签",
            Self::Other => "其他批注",
        }
    }
    pub fn pdf_name(self) -> &'static str {
        match self {
            Self::Highlight => "Highlight",
            Self::Underline => "Underline",
            Self::StrikeOut => "StrikeOut",
            Self::Note => "Text",
            Self::Other => "Unknown",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Annotation {
    pub page: usize,
    pub index: usize,
    pub kind: AnnotationKind,
    pub comment: String,
    pub comment_format: CommentFormat,
    pub quote: String,
    pub color: [u8; 3],
    pub bounds: [f32; 4],
    pub read_only: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentFormat {
    Plain,
    Rich,
    Unsupported(&'static str),
}
#[derive(Clone, Debug, Default)]
pub struct EditSnapshot {
    pub revision: u64,
    pub catalog: catalog::CatalogState,
    pub forms: forms::FormState,
    pub pages: Vec<PageSize>,
    pub page_ids: Vec<u32>,
    pub annotations: Vec<Annotation>,
    pub read_only: Option<String>,
    pub page_restriction: Option<String>,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub impact: Option<String>,
}
#[derive(Clone, Debug)]
pub enum EditAction {
    Original(original::OriginalEdit),
    PlaceOverlay(overlay::Placement),
    Catalog(catalog::CatalogEdit),
    Fill(forms::FieldEdit),
    MarkText {
        page: usize,
        kind: AnnotationKind,
        anchor: usize,
        focus: usize,
        color: [u8; 3],
        comment: String,
    },
    Add {
        page: usize,
        kind: AnnotationKind,
        boxes: Vec<[f32; 4]>,
        color: [u8; 3],
        comment: String,
    },
    Update {
        page: usize,
        index: usize,
        color: Option<[u8; 3]>,
        comment: Option<String>,
    },
    /// Deliberate format change, bound to the annotation the user reviewed.
    ConvertRichComment {
        page: usize,
        index: usize,
        revision: u64,
        comment: String,
    },
    DeleteAnnotation {
        page: usize,
        index: usize,
    },
    Arrange(Vec<usize>),
    Rotate {
        pages: Vec<usize>,
        turns: i32,
    },
    Insert {
        path: PathBuf,
        password: Option<String>,
        pages: Option<Vec<usize>>,
        at: usize,
    },
    ReplacePages {
        targets: Vec<usize>,
        path: PathBuf,
        range: String,
    },
    InsertRange {
        path: PathBuf,
        password: Option<String>,
        range: String,
        at: usize,
    },
    Undo,
    Redo,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub len: u64,
    pub modified: SystemTime,
}
impl FileStamp {
    /// Called only on a file-dialog/background thread.
    pub fn read(path: &std::path::Path) -> std::io::Result<Option<Self>> {
        match std::fs::metadata(path) {
            Ok(m) => Ok(Some(Self {
                len: m.len(),
                modified: m.modified()?,
            })),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}
#[derive(Debug)]
pub enum SaveTarget {
    Current,
    As {
        path: PathBuf,
        expected: Option<FileStamp>,
    },
}

/// Physical page ranges, in document order. A split partitions every source page once.
#[derive(Clone, Debug)]
pub enum SplitPlan {
    Ranges(String),
    Bookmarks { max_depth: usize },
}
impl SplitPlan {
    pub fn groups(
        &self,
        count: usize,
        outline: &[crate::reading::OutlineEntry],
    ) -> Result<Vec<std::ops::Range<usize>>, String> {
        let groups: Vec<_> = match self {
            Self::Ranges(input) => {
                let mut next = 0;
                let mut groups = Vec::new();
                for part in input.split([',', '，', ';', '；', '\n']) {
                    let span = page_span(part, count)?;
                    if span.start != next {
                        return Err(format!(
                            "请从实际第 {} 页继续，范围不能遗漏或重叠。",
                            next + 1
                        ));
                    }
                    next = span.end;
                    groups.push(span);
                }
                if next != count {
                    return Err(format!("请包含全部 {count} 页。"));
                }
                groups
            }
            Self::Bookmarks { max_depth } => {
                let mut starts = BTreeSet::from([0, count]);
                starts.extend(
                    outline
                        .iter()
                        .filter(|b| b.depth <= *max_depth)
                        .filter_map(|b| b.page)
                        .filter(|p| *p < count),
                );
                let starts = starts.into_iter().collect::<Vec<_>>();
                starts.windows(2).map(|p| p[0]..p[1]).collect()
            }
        };
        if groups.len() < 2 {
            return Err(match self {
                Self::Ranges(_) => "至少需要两个页段，例如 1–2,3–5。",
                Self::Bookmarks { .. } => "此级别没有可将文档分段的本地书签。",
            }
            .into());
        }
        Ok(groups)
    }
}

/// Parse one-based physical page ranges. Selection order never changes document order.
pub fn parse_pages(input: &str, count: usize) -> Result<Vec<usize>, String> {
    let mut pages = BTreeSet::new();
    if input.trim().is_empty() {
        return Err("请输入页码，例如 1–3,5。".into());
    }
    for part in input.replace(['，', '、'], ",").split(',') {
        pages.extend(page_span(part, count)?);
    }
    Ok(pages.into_iter().collect())
}
fn page_span(part: &str, count: usize) -> Result<std::ops::Range<usize>, String> {
    let part = part.trim().replace(['–', '—', '－'], "-");
    let numbers = part
        .split('-')
        .map(|s| s.trim().parse::<usize>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "页码格式无效，请使用 1–3,5。")?;
    let (start, end) = match numbers.as_slice() {
        [a] => (*a, *a),
        [a, b] if a <= b => (*a, *b),
        _ => return Err("页码范围必须由小到大。".into()),
    };
    if start == 0 || end > count {
        return Err(format!("页码必须在 1–{count} 之间。"));
    }
    Ok((start - 1)..end)
}
/// Windows selection convention: Shift replaces a range; Ctrl+Shift extends it.
pub fn select_page(
    selected: &mut BTreeSet<usize>,
    anchor: &mut usize,
    page: usize,
    ctrl: bool,
    shift: bool,
) {
    if shift {
        if !ctrl {
            selected.clear();
        }
        selected.extend((*anchor).min(page)..=(*anchor).max(page));
    } else if ctrl {
        if !selected.remove(&page) {
            selected.insert(page);
        }
        *anchor = page;
    } else {
        selected.clear();
        selected.insert(page);
        *anchor = page;
    }
}
/// `before` is the pre-operation gap, 0..=count. Selected pages keep their order.
pub fn moved_order(
    count: usize,
    selected: &BTreeSet<usize>,
    before: usize,
) -> Result<Vec<usize>, String> {
    if before > count || selected.is_empty() || selected.iter().any(|p| *p >= count) {
        return Err("请选择有效页面和目标位置。".into());
    }
    let mut order = (0..count)
        .filter(|p| !selected.contains(p))
        .collect::<Vec<_>>();
    let at = (0..before).filter(|p| !selected.contains(p)).count();
    order.splice(at..at, selected.iter().copied());
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_only_select_in_document_order() {
        assert_eq!(parse_pages("5,1–3,2", 6).unwrap(), vec![0, 1, 2, 4]);
        for s in ["0", "7", "3-1", "1,,2", "1-2-3", ""] {
            assert!(parse_pages(s, 6).is_err(), "{s}");
        }
    }
    #[test]
    fn windows_page_selection_replaces_or_extends_the_expected_range() {
        let mut selected = BTreeSet::new();
        let mut anchor = 0;
        select_page(&mut selected, &mut anchor, 0, false, false);
        select_page(&mut selected, &mut anchor, 2, true, false);
        assert_eq!(selected, [0, 2].into_iter().collect());
        select_page(&mut selected, &mut anchor, 4, false, true);
        assert_eq!(selected, [2, 3, 4].into_iter().collect());
        select_page(&mut selected, &mut anchor, 0, true, true);
        assert_eq!(selected, [0, 1, 2, 3, 4].into_iter().collect());
    }
    #[test]
    fn batch_moves_preserve_order_and_preoperation_gap() {
        let s = [1, 3].into_iter().collect();
        assert_eq!(moved_order(5, &s, 5).unwrap(), vec![0, 2, 4, 1, 3]);
        assert_eq!(moved_order(5, &s, 0).unwrap(), vec![1, 3, 0, 2, 4]);
        assert_eq!(moved_order(5, &s, 3).unwrap(), vec![0, 2, 1, 3, 4]);
    }
}
