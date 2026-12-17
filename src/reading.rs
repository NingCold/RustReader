//! Reading state and geometry, independent of the PDF engine and UI lifetime.

use crate::model::{PAGE_GAP, PAGE_MARGIN, PageSize};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadingMode {
    #[default]
    Scroll,
    Paginated,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageLayout {
    #[default]
    Single,
    Double,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FitMode {
    #[default]
    Width,
    Page,
    Custom,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidebarView {
    #[default]
    Outline,
    Pages,
    Bookmarks,
    /// Pre-0.7 reading records. Migrated on load, never selected by the UI.
    Search,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolView {
    #[default]
    Annotations,
    Notes,
    Search,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReadingAnchor {
    pub page: usize,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewPreferences {
    pub mode: ReadingMode,
    pub layout: PageLayout,
    pub cover: bool,
    pub fit: FitMode,
    pub percentage: f32,
    pub rotation: u8,
    pub anchor: ReadingAnchor,
    /// Last observed length for Home only. Navigation uses the open document.
    pub page_count: Option<usize>,
    pub sidebar: SidebarView,
    pub sidebar_open: bool,
    pub tools: ToolView,
    pub tools_open: bool,
    /// Zero-based file page which the reader identifies as book page 1.
    pub book_start: Option<usize>,
}
impl Default for ViewPreferences {
    fn default() -> Self {
        Self {
            mode: ReadingMode::Scroll,
            layout: PageLayout::Single,
            cover: true,
            fit: FitMode::Width,
            percentage: 100.0,
            rotation: 0,
            anchor: ReadingAnchor::default(),
            page_count: None,
            sidebar: SidebarView::Outline,
            sidebar_open: true,
            tools: ToolView::Annotations,
            tools_open: false,
            book_start: None,
        }
    }
}

impl ViewPreferences {
    pub(crate) fn migrate_sidebars(&mut self) {
        if self.sidebar == SidebarView::Search {
            self.tools = ToolView::Search;
            self.tools_open = self.sidebar_open;
            self.sidebar = SidebarView::Outline;
            self.sidebar_open = false;
        }
    }
}

#[derive(Clone, Debug)]
pub struct OutlineEntry {
    pub title: String,
    pub depth: usize,
    pub page: Option<usize>,
    pub view: Option<DestinationView>,
}
/// Normalized top-left coordinates on the target page, after native crop/rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DestinationView {
    Xyz {
        point: [Option<f32>; 2],
        zoom: Option<f32>,
    },
    Fit {
        bounds: [f32; 4],
        axis: FitAxis,
        point: [Option<f32>; 2],
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitAxis {
    Both,
    Width,
    Height,
}
#[derive(Clone, Debug)]
pub enum LinkTarget {
    Page(usize),
    Destination(usize, DestinationView),
    Uri(String),
}
impl LinkTarget {
    pub fn page(&self) -> Option<usize> {
        match self {
            Self::Page(p) | Self::Destination(p, _) => Some(*p),
            Self::Uri(_) => None,
        }
    }
}
#[derive(Clone, Debug)]
pub struct PageLink {
    pub bounds: [f32; 4],
    pub target: LinkTarget,
}

mod search;
pub(crate) use search::SearchPattern;
pub use search::{SearchMatch, find_matches};

pub fn rotated_size(size: PageSize, rotation: u8) -> PageSize {
    if rotation % 2 == 1 {
        PageSize {
            width: size.height,
            height: size.width,
        }
    } else {
        size
    }
}
pub fn rotate_point([x, y]: [f32; 2], rotation: u8) -> [f32; 2] {
    match rotation % 4 {
        1 => [1.0 - y, x],
        2 => [1.0 - x, 1.0 - y],
        3 => [y, 1.0 - x],
        _ => [x, y],
    }
}
pub fn rotate_bounds([left, top, right, bottom]: [f32; 4], rotation: u8) -> [f32; 4] {
    let [x, y] = rotate_point([left, top], rotation);
    let [r, b] = rotate_point([right, bottom], rotation);
    [x.min(r), y.min(b), x.max(r), y.max(b)]
}
pub fn spread(page: usize, count: usize, layout: PageLayout, cover: bool) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    let page = page.min(count - 1);
    if layout == PageLayout::Single || cover && page == 0 {
        return vec![page];
    }
    let offset = usize::from(cover);
    let first = offset + (page - offset) / 2 * 2;
    (first..(first + 2).min(count)).collect()
}

#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub page: usize,
    pub rect: [f32; 4],
}
#[derive(Clone, Debug, Default)]
pub struct CanvasLayout {
    pub pages: Vec<Placement>,
    pub size: [f32; 2],
}
impl CanvasLayout {
    pub fn anchor(&self, point: [f32; 2], preferred: usize) -> ReadingAnchor {
        let item = self
            .pages
            .iter()
            .find(|p| {
                point[0] >= p.rect[0]
                    && point[0] <= p.rect[2]
                    && point[1] >= p.rect[1]
                    && point[1] <= p.rect[3]
            })
            .or_else(|| {
                self.pages
                    .iter()
                    .find(|p| point[1] >= p.rect[1] && point[1] <= p.rect[3])
            })
            .or_else(|| self.pages.iter().find(|p| p.page == preferred))
            .or(self.pages.first());
        item.map(|p| ReadingAnchor {
            page: p.page,
            x: (point[0] - p.rect[0]) / (p.rect[2] - p.rect[0]),
            y: (point[1] - p.rect[1]) / (p.rect[3] - p.rect[1]),
        })
        .unwrap_or_default()
    }
    pub fn offset(&self, anchor: ReadingAnchor, pointer: [f32; 2], viewport: [f32; 2]) -> [f32; 2] {
        let point = self
            .pages
            .iter()
            .find(|p| p.page == anchor.page)
            .map(|p| {
                [
                    p.rect[0] + anchor.x * (p.rect[2] - p.rect[0]),
                    p.rect[1] + anchor.y * (p.rect[3] - p.rect[1]),
                ]
            })
            .unwrap_or([0.0; 2]);
        [
            (point[0] - pointer[0]).clamp(0.0, (self.size[0] - viewport[0]).max(0.0)),
            (point[1] - pointer[1]).clamp(0.0, (self.size[1] - viewport[1]).max(0.0)),
        ]
    }
}
pub fn canvas_layout(
    pages: &[PageSize],
    view: &ViewPreferences,
    scale: f32,
    viewport: [f32; 2],
    current: usize,
) -> CanvasLayout {
    let sizes: Vec<_> = pages
        .iter()
        .map(|p| rotated_size(*p, view.rotation))
        .collect();
    let mut result = CanvasLayout::default();
    if view.mode == ReadingMode::Scroll {
        let width = (sizes.iter().map(|p| p.width).fold(0.0, f32::max) * scale + 2.0 * PAGE_MARGIN)
            .max(viewport[0]);
        let mut top = PAGE_MARGIN;
        for (page, size) in sizes.iter().enumerate() {
            let left = (width - size.width * scale) * 0.5;
            result.pages.push(Placement {
                page,
                rect: [
                    left,
                    top,
                    left + size.width * scale,
                    top + size.height * scale,
                ],
            });
            top += size.height * scale + PAGE_GAP;
        }
        result.size = [width, top.max(viewport[1])];
    } else {
        let group = spread(current, sizes.len(), view.layout, view.cover);
        let width = group.iter().map(|i| sizes[*i].width * scale).sum::<f32>()
            + PAGE_GAP * group.len().saturating_sub(1) as f32;
        let height = group
            .iter()
            .map(|i| sizes[*i].height * scale)
            .fold(0.0, f32::max);
        result.size = [
            (width + 2.0 * PAGE_MARGIN).max(viewport[0]),
            (height + 2.0 * PAGE_MARGIN).max(viewport[1]),
        ];
        let mut left = (result.size[0] - width) * 0.5;
        for page in group {
            let size = sizes[page];
            let top = (result.size[1] - size.height * scale) * 0.5;
            result.pages.push(Placement {
                page,
                rect: [
                    left,
                    top,
                    left + size.width * scale,
                    top + size.height * scale,
                ],
            });
            left += size.width * scale + PAGE_GAP;
        }
    }
    result
}
pub fn fit_scale(
    pages: &[PageSize],
    view: &ViewPreferences,
    viewport: [f32; 2],
    current: usize,
) -> f32 {
    if view.fit == FitMode::Custom {
        return 96.0 / 72.0 * view.percentage.clamp(1.0, 400.0) / 100.0;
    }
    let group = spread(
        current,
        pages.len(),
        if view.mode == ReadingMode::Scroll {
            PageLayout::Single
        } else {
            view.layout
        },
        view.cover,
    );
    let width = if view.mode == ReadingMode::Scroll && view.fit == FitMode::Width {
        pages
            .iter()
            .map(|p| rotated_size(*p, view.rotation).width)
            .fold(1.0, f32::max)
    } else {
        group
            .iter()
            .map(|p| rotated_size(pages[*p], view.rotation).width)
            .sum::<f32>()
            .max(1.0)
    };
    let gap = if view.mode == ReadingMode::Paginated {
        PAGE_GAP * group.len().saturating_sub(1) as f32
    } else {
        0.0
    };
    let fit_width = ((viewport[0] - 2.0 * PAGE_MARGIN - gap) / width).max(0.01);
    if view.fit == FitMode::Width {
        return fit_width;
    }
    let height = group
        .iter()
        .map(|p| rotated_size(pages[*p], view.rotation).height)
        .fold(1.0, f32::max);
    fit_width.min(((viewport[1] - 2.0 * PAGE_MARGIN) / height).max(0.01))
}

pub struct NavigationHistory<T = ReadingAnchor> {
    pub back: Vec<T>,
    pub forward: Vec<T>,
}
impl<T> Default for NavigationHistory<T> {
    fn default() -> Self {
        Self {
            back: Vec::new(),
            forward: Vec::new(),
        }
    }
}
impl<T> NavigationHistory<T> {
    pub fn record(&mut self, anchor: T) {
        self.back.push(anchor);
        if self.back.len() > 100 {
            self.back.remove(0);
        }
        self.forward.clear();
    }
    pub fn back(&mut self, current: T) -> Option<T> {
        let target = self.back.pop()?;
        self.forward.push(current);
        Some(target)
    }
    pub fn forward(&mut self, current: T) -> Option<T> {
        let target = self.forward.pop()?;
        self.back.push(current);
        Some(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Glyph;
    #[test]
    fn spread_contains_exactly_one_or_two_pages() {
        assert_eq!(spread(0, 7, PageLayout::Double, true), vec![0]);
        assert_eq!(spread(2, 7, PageLayout::Double, true), vec![1, 2]);
        assert_eq!(spread(6, 7, PageLayout::Double, false), vec![6]);
        let pages = vec![
            PageSize {
                width: 600.0,
                height: 800.0
            };
            7
        ];
        for width in [640.0, 1280.0, 3440.0] {
            for layout in [PageLayout::Single, PageLayout::Double] {
                let view = ViewPreferences {
                    mode: ReadingMode::Paginated,
                    layout,
                    fit: FitMode::Page,
                    ..Default::default()
                };
                let scale = fit_scale(&pages, &view, [width, 900.0], 2);
                let plan = canvas_layout(&pages, &view, scale, [width, 900.0], 2);
                assert_eq!(
                    plan.pages.len(),
                    if layout == PageLayout::Single { 1 } else { 2 }
                );
                for p in plan.pages {
                    assert!(p.rect[0] >= 0.0 && p.rect[2] <= width + 0.01 && p.rect[3] <= 900.01);
                }
            }
        }
    }
    #[test]
    fn rotation_round_trip_and_geometry() {
        for r in 0..4 {
            let p = rotate_point(rotate_point([0.2, 0.7], r), (4 - r) % 4);
            assert!((p[0] - 0.2).abs() < 0.0001 && (p[1] - 0.7).abs() < 0.0001);
        }
        assert_eq!(rotate_bounds([0.1, 0.2, 0.3, 0.4], 1), [0.6, 0.1, 0.8, 0.3]);
    }
    #[test]
    fn unicode_search_returns_original_character_ranges() {
        let text = crate::model::PageText {
            glyphs: "中文 PDF\r\nText Straße İ test testing"
                .chars()
                .map(|character| Glyph {
                    character,
                    bounds: None,
                })
                .collect(),
        };
        let result = find_matches(&text, 4, "pdf text", false, false);
        assert_eq!(result.len(), 1);
        assert_eq!(
            text.selected_text(result[0].start, result[0].end),
            "PDF\nText"
        );
        assert_eq!(find_matches(&text, 0, "中文", false, false).len(), 1);
        assert!(find_matches(&text, 0, "pdf", true, false).is_empty());
        assert_eq!(find_matches(&text, 0, "test", false, true).len(), 1);
        assert_eq!(find_matches(&text, 0, "test", false, false).len(), 2);
    }
    #[test]
    fn zoom_layout_keeps_the_same_page_local_point() {
        let pages = vec![
            PageSize {
                width: 600.0,
                height: 800.0
            };
            5
        ];
        let view = ViewPreferences::default();
        let old = canvas_layout(&pages, &view, 1.0, [1000.0, 700.0], 1);
        let anchor = old.anchor([500.0, 1100.0], 1);
        let new = canvas_layout(&pages, &view, 2.0, [1000.0, 700.0], 1);
        let offset = new.offset(anchor, [500.0, 200.0], [1000.0, 700.0]);
        let after = new.anchor([offset[0] + 500.0, offset[1] + 200.0], 1);
        assert_eq!(after.page, anchor.page);
        assert!((after.y - anchor.y).abs() < 0.0001);
    }
}
