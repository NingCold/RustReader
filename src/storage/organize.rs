//! Personal reading state and manual order never alter the documents or their anchors.
use super::*;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum ReadingStatus {
    #[default]
    Unread,
    Reading,
    Read,
}

impl ReadingLibrary {
    pub fn status(&self, path: &Path) -> ReadingStatus {
        if let Some(&(status, at)) = self.personal.statuses.get(path) {
            // Opening a deliberately unread book starts reading again. Old
            // saves and MRU promotions do not undo an explicit choice.
            if status == ReadingStatus::Unread
                && self.last_read(path).is_some_and(|visit| visit > at)
            {
                return ReadingStatus::Reading;
            }
            return status;
        }
        if self.last_read.contains_key(path)
            || self.views.contains_key(path)
            || self.personal.text.contains_key(path)
        {
            ReadingStatus::Reading
        } else {
            ReadingStatus::Unread
        }
    }
    pub fn favorite_order(&self) -> &[PathBuf] {
        &self.personal.order
    }
}

impl PersonalLibrary {
    pub(super) fn restore_order(&mut self) {
        let mut missing = self.favorites.clone();
        self.order.retain(|p| missing.remove(p));
        // Before manual ordering, favorites were iterated by path. Preserve
        // that order rather than inventing data for undated entries.
        self.order.extend(missing);
    }
    pub(super) fn favorite(&mut self, path: &Path, on: bool, at: SystemTime) {
        if on {
            if self.favorites.insert(path.to_owned()) {
                self.order.push(path.to_owned());
                self.favorited_at.insert(path.to_owned(), at);
            }
        } else if self.favorites.remove(path) {
            self.order.retain(|p| p != path);
            self.favorited_at.remove(path);
        }
    }
}
pub(super) enum FavoriteEdit {
    Toggle(PathBuf, bool, SystemTime),
    Place {
        path: PathBuf,
        target: PathBuf,
        after: bool,
    },
}
impl FavoriteEdit {
    pub(super) fn apply(&self, library: &mut PersonalLibrary) {
        match self {
            Self::Toggle(path, on, at) => library.favorite(path, *on, *at),
            Self::Place {
                path,
                target,
                after,
            } => {
                // The destination is a neighbor, not an index into a stale or
                // filtered list. Don't re-add books removed by another window.
                let order = &mut library.order;
                let Some(from) = order.iter().position(|p| p == path) else {
                    return;
                };
                let Some(to) = order.iter().position(|p| p == target) else {
                    return;
                };
                let book = order.remove(from);
                let index = to - usize::from(from < to) + usize::from(*after);
                order.insert(index, book);
            }
        }
    }
}
impl Changes {
    pub fn set_status(&mut self, library: &mut ReadingLibrary, path: &Path, status: ReadingStatus) {
        self.edit_personal(library, path, PersonalEdit::Status(status));
    }
    pub fn move_favorite(&mut self, library: &mut ReadingLibrary, from: &Path, to: &Path) -> bool {
        let order = library.favorite_order();
        let (Some(a), Some(b)) = (
            order.iter().position(|p| p == from),
            order.iter().position(|p| p == to),
        ) else {
            return false;
        };
        if a == b {
            return false;
        }
        let edit = FavoriteEdit::Place {
            path: from.to_owned(),
            target: to.to_owned(),
            after: a < b,
        };
        edit.apply(&mut library.personal);
        self.personal.favorites.push(edit);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn explicit_reading_status_respects_visits_without_changing_the_resume_point() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state.json");
        let pdf = Path::new("paper.pdf");
        let txt = Path::new("novel.txt");
        let mut library = ReadingLibrary::default();
        assert_eq!(library.status(pdf), ReadingStatus::Unread);
        let mut actions = Changes::default();
        let mut view = ViewPreferences::default();
        view.anchor.page = 2;
        view.page_count = Some(3);
        actions.update_view(&mut library, pdf, &ViewPreferences::default(), view.clone());
        let old = SystemTime::UNIX_EPOCH;
        actions.visit(&mut library, pdf, old);
        actions.edit_personal(
            &mut library,
            txt,
            PersonalEdit::Progress(Box::new(TextRecord {
                progress: 1.,
                ..Default::default()
            })),
        );
        assert_eq!(library.status(pdf), ReadingStatus::Reading);
        assert_eq!(library.status(txt), ReadingStatus::Reading);
        actions.set_status(&mut library, pdf, ReadingStatus::Unread);
        actions.set_status(&mut library, txt, ReadingStatus::Read);
        actions.promote(&mut library, pdf);
        merge_and_save(&state, &actions).unwrap();
        let mut reopened = load(&state).unwrap();
        assert_eq!(reopened.status(pdf), ReadingStatus::Unread);
        assert_eq!(reopened.view(pdf), Some(view.clone()));
        let mut visit = Changes::default();
        let now = SystemTime::now() + Duration::from_secs(1);
        visit.visit(&mut reopened, pdf, now);
        visit.visit(&mut reopened, txt, now);
        merge_and_save(&state, &visit).unwrap();
        let reopened = load(&state).unwrap();
        assert_eq!(reopened.status(pdf), ReadingStatus::Reading);
        assert_eq!(reopened.status(txt), ReadingStatus::Read);
        assert_eq!(reopened.view(pdf), Some(view));
        assert_eq!(reopened.personal().text[txt].progress, 1.);
    }

    #[test]
    fn favorite_moves_replay_between_neighbors_without_restoring_removed_books() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state.json");
        let mut library = ReadingLibrary::default();
        let [a, b, c, d] = ["z.pdf", "a.epub", "b.txt", "d.pdf"].map(PathBuf::from);
        let mut edits = Changes::default();
        for p in [&a, &b, &c] {
            edits.edit_personal(&mut library, p, PersonalEdit::Favorite(true));
        }
        assert!(edits.move_favorite(&mut library, &c, &a));
        assert_eq!(library.favorite_order(), [c.clone(), a.clone(), b.clone()]);
        merge_and_save(&state, &edits).unwrap();
        let mut other = load(&state).unwrap();
        assert_eq!(other.favorite_order(), library.favorite_order());
        let mut delayed = Changes::default();
        assert!(delayed.move_favorite(&mut library, &b, &a));
        assert!(delayed.move_favorite(&mut library, &c, &a));
        let mut update = Changes::default();
        update.edit_personal(&mut other, &b, PersonalEdit::Favorite(false));
        update.edit_personal(&mut other, &d, PersonalEdit::Favorite(true));
        merge_and_save(&state, &update).unwrap();
        merge_and_save(&state, &delayed).unwrap();
        let saved = load(&state).unwrap();
        assert_eq!(saved.favorite_order(), [a, c, d]);
        assert!(!saved.personal().favorites.contains(&b));
        assert!(saved.recent().next().is_none());
    }
}
