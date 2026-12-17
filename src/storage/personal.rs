//! Local shelf and text marks. Keep edits granular: scrolling in a second
//! window must not resurrect deleted notes or overwrite another category.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TextStyle {
    pub size: f32,
    pub spacing: f32,
    pub width: f32,
    pub font: String,
    pub paper: u8,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size: 21.,
            spacing: 1.7,
            width: 732.,
            font: "simsun".into(),
            paper: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TextAnchor {
    pub resource: String,
    pub offset: usize,
    pub revision: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TextMark {
    pub start: TextAnchor,
    pub end: Option<TextAnchor>,
    pub quote: String,
    pub body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextNavigation {
    pub open: bool,
    pub bookmarks: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TextRecord {
    pub title: String,
    pub author: String,
    pub categories: Vec<String>,
    pub progress: f32,
    pub chapter: String,
    pub position: TextAnchor,
    pub encoding: String,
    pub style: TextStyle,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub navigation: Option<TextNavigation>,
    pub outline: crate::flow::TxtOutline,
    pub bookmarks: BTreeMap<String, TextMark>,
    pub notes: BTreeMap<String, TextMark>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PersonalLibrary {
    pub folders: BTreeSet<PathBuf>,
    pub favorites: BTreeSet<PathBuf>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) favorited_at: BTreeMap<PathBuf, SystemTime>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) order: Vec<PathBuf>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) statuses: BTreeMap<PathBuf, (ReadingStatus, SystemTime)>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) identities: BTreeMap<PathBuf, relocation::Identity>,
    pub categories: BTreeMap<PathBuf, String>,
    pub text: BTreeMap<PathBuf, TextRecord>,
}

#[derive(Clone, Debug)]
pub enum PersonalEdit {
    Folder(bool),
    Favorite(bool),
    Category(String),
    Status(ReadingStatus),
    Progress(Box<TextRecord>),
    Style(TextStyle),
    Navigation(TextNavigation),
    Outline(crate::flow::TxtOutline),
    Bookmark(String, Option<TextMark>),
    Note(String, Option<TextMark>),
}

impl PersonalEdit {
    fn same_field(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Note(a, _), Self::Note(b, _)) | (Self::Bookmark(a, _), Self::Bookmark(b, _)) => {
                a == b
            }
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    fn apply(&self, path: &Path, library: &mut PersonalLibrary, at: SystemTime) {
        fn set(paths: &mut BTreeSet<PathBuf>, path: &Path, on: bool) {
            if on {
                paths.insert(path.to_owned());
            } else {
                paths.remove(path);
            }
        }
        match self {
            Self::Folder(on) => set(&mut library.folders, path, *on),
            Self::Favorite(on) => library.favorite(path, *on, at),
            Self::Status(status) => {
                if library.statuses.get(path).is_none_or(|(_, old)| *old <= at) {
                    library.statuses.insert(path.to_owned(), (*status, at));
                }
            }
            Self::Category(category) => {
                if category.is_empty() {
                    library.categories.remove(path);
                } else {
                    library.categories.insert(path.to_owned(), category.clone());
                }
            }
            Self::Progress(next) => {
                let old = library.text.entry(path.to_owned()).or_default();
                let mut updated = (**next).clone();
                updated.notes = std::mem::take(&mut old.notes);
                updated.bookmarks = std::mem::take(&mut old.bookmarks);
                updated.style = std::mem::take(&mut old.style);
                updated.navigation = old.navigation;
                updated.outline = std::mem::take(&mut old.outline);
                *old = updated;
            }
            Self::Navigation(navigation) => {
                library.text.entry(path.to_owned()).or_default().navigation = Some(*navigation);
            }
            Self::Outline(outline) => library
                .text
                .entry(path.to_owned())
                .or_default()
                .outline
                .clone_from(outline),
            Self::Style(style) => library
                .text
                .entry(path.to_owned())
                .or_default()
                .style
                .clone_from(style),
            Self::Note(key, change) | Self::Bookmark(key, change) => {
                let record = library.text.entry(path.to_owned()).or_default();
                let dest = if matches!(self, Self::Note(..)) {
                    &mut record.notes
                } else {
                    &mut record.bookmarks
                };
                if let Some(mark) = change {
                    dest.insert(key.clone(), mark.clone());
                } else {
                    dest.remove(key);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Edits {
    fields: BTreeMap<PathBuf, Vec<(PersonalEdit, SystemTime)>>,
    // Preserve the order of toggles and moves across batches. A stale reader
    // must not replace another window's entire hand-arranged shelf.
    pub(super) favorites: Vec<organize::FavoriteEdit>,
}

impl Edits {
    pub(super) fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.favorites.is_empty()
    }
    fn push(&mut self, path: &Path, edit: PersonalEdit, at: SystemTime) {
        if let PersonalEdit::Favorite(on) = edit {
            self.favorites
                .push(organize::FavoriteEdit::Toggle(path.to_owned(), on, at));
            return;
        }
        let list = self.fields.entry(path.to_owned()).or_default();
        list.retain(|(prior, _)| !prior.same_field(&edit));
        list.push((edit, at));
    }
    pub(super) fn append(&mut self, other: Self) {
        self.favorites.extend(other.favorites);
        for (path, list) in other.fields {
            for (edit, at) in list {
                self.push(&path, edit, at);
            }
        }
    }
    pub(super) fn apply(&self, library: &mut PersonalLibrary) {
        for (path, list) in &self.fields {
            for (edit, at) in list {
                edit.apply(path, library, *at);
            }
        }
        for edit in &self.favorites {
            edit.apply(library);
        }
    }
    pub(super) fn capture_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.fields
            .iter()
            .filter(|(_, edits)| {
                edits
                    .iter()
                    .any(|(e, _)| matches!(e, PersonalEdit::Status(_) | PersonalEdit::Category(_)))
            })
            .map(|(p, _)| p)
            .chain(self.favorites.iter().filter_map(|edit| match edit {
                organize::FavoriteEdit::Toggle(path, true, _) => Some(path),
                _ => None,
            }))
    }
}
impl Changes {
    pub fn edit_personal(&mut self, library: &mut ReadingLibrary, path: &Path, edit: PersonalEdit) {
        if let PersonalEdit::Favorite(on) = &edit
            && library.personal.favorites.contains(path) == *on
        {
            return;
        }
        // A retry or a deferred save must not re-date a favorite.
        let at = SystemTime::now();
        edit.apply(path, &mut library.personal, at);
        self.personal.push(path, edit, at);
    }
}
