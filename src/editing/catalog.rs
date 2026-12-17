//! Metadata controls use PDF object identities for bookmarks and file order for label ranges.
pub type BookmarkId = (u32, u16);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub id: BookmarkId,
    pub parent: Option<BookmarkId>,
    pub depth: usize,
    pub title: String,
    pub page: Option<usize>,
    pub can_retarget: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelStyle {
    Decimal,
    RomanLower,
    RomanUpper,
    AlphaLower,
    AlphaUpper,
    Prefix,
}
impl LabelStyle {
    pub const ALL: [Self; 6] = [
        Self::Decimal,
        Self::RomanLower,
        Self::RomanUpper,
        Self::AlphaLower,
        Self::AlphaUpper,
        Self::Prefix,
    ];
    pub fn caption(self) -> &'static str {
        match self {
            Self::Decimal => "1, 2, 3",
            Self::RomanLower => "i, ii, iii",
            Self::RomanUpper => "I, II, III",
            Self::AlphaLower => "a, b, c",
            Self::AlphaUpper => "A, B, C",
            Self::Prefix => "仅前缀",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelRange {
    pub page: usize,
    pub style: LabelStyle,
    pub prefix: String,
    pub start: u32,
}
impl LabelRange {
    pub fn decimal(page: usize) -> Self {
        Self {
            page,
            style: LabelStyle::Decimal,
            prefix: String::new(),
            start: 1,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct CatalogState {
    pub bookmarks: Vec<Bookmark>,
    pub outline_error: Option<String>,
    pub labels: Vec<LabelRange>,
    pub labels_error: Option<String>,
}
#[derive(Clone, Copy, Debug)]
pub enum BookmarkMove {
    Up,
    Down,
    Indent,
    Outdent,
}
#[derive(Clone, Debug)]
pub enum CatalogEdit {
    Add {
        parent: Option<BookmarkId>,
        title: String,
        page: usize,
    },
    Update {
        id: BookmarkId,
        title: String,
        new_page: Option<usize>,
    },
    Move {
        id: BookmarkId,
        direction: BookmarkMove,
    },
    Delete(BookmarkId),
    SetLabel {
        previous: Option<usize>,
        range: LabelRange,
    },
    DeleteLabel(usize),
}
