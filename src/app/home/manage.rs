//! Home-only selection and personal metadata. Operations never edit a document.
use super::*;
use crate::storage::{Changes, PersonalEdit, ReadingStatus};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Selection {
    pub(super) active: bool,
    picked: BTreeSet<PathBuf>,
}

pub(super) enum Operation {
    Favorite(bool),
    Category(String),
    Status(ReadingStatus),
}

impl Selection {
    pub(super) fn cancel(&mut self) {
        self.active = false;
        self.picked.clear();
    }

    pub(super) fn exclude(&mut self, path: &Path) {
        self.picked.remove(path);
    }

    // Selection is scoped to the current result set, not to the visible rows
    // of the scroll area. Never apply an operation to a filtered-out book.
    pub(super) fn restrict(&mut self, paths: &[&Path]) {
        if !self.picked.is_empty() {
            let present: BTreeSet<_> = paths.iter().copied().collect();
            self.picked.retain(|p| present.contains(p.as_path()));
        }
    }

    pub(super) fn cell(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        row: &egui::Response,
        center: egui::Pos2,
    ) {
        let selected = self.picked.contains(path);
        let action = if selected { "取消选择" } else { "选择" };
        let rect = Rect::from_center_size(center, Vec2::splat(34.));
        let r = ui.interact(rect, row_id(path).with("select"), egui::Sense::click());
        r.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Button,
                ui.is_enabled(),
                selected,
                format!("{action} {}", rows::filename(path)),
            )
        });
        let check = Rect::from_center_size(center, Vec2::splat(20.));
        let accent = appearance::accent(ui);
        let color = if selected || r.hovered() || r.has_focus() {
            accent
        } else {
            appearance::muted(ui)
        };
        if selected {
            ui.painter().rect_stroke(
                row.rect.shrink(1.),
                7.,
                Stroke::new(1.5, accent),
                egui::StrokeKind::Inside,
            );
        }
        ui.painter().rect_filled(
            check,
            4.,
            if selected {
                accent
            } else {
                appearance::surface(ui)
            },
        );
        ui.painter()
            .rect_stroke(check, 4., Stroke::new(1.5, color), egui::StrokeKind::Inside);
        if selected {
            ui.painter().add(egui::Shape::line(
                vec![
                    center + vec2(-5., 0.),
                    center + vec2(-1., 4.),
                    center + vec2(6., -4.),
                ],
                Stroke::new(2., appearance::surface(ui)),
            ));
        }
        if r.clicked() || row.clicked() {
            if selected {
                self.picked.remove(path);
            } else {
                self.picked.insert(path.to_owned());
            }
        }
    }

    pub(super) fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        library: &ReadingLibrary,
        category: &mut String,
    ) -> Option<Operation> {
        let mut op = None;
        ui.label(appearance::emphasis(
            ui,
            format!("已选 {} 本", self.picked.len()),
            16.,
        ));
        ui.add_space(6.);
        ui.add_enabled_ui(!self.picked.is_empty(), |ui| {
            ui.menu_button("收藏", |ui| {
                for (name, on) in [("加入收藏", true), ("取消收藏", false)] {
                    if ui.button(name).clicked() {
                        op = Some(Operation::Favorite(on));
                        ui.close();
                    }
                }
            });
            ui.menu_button("设置分类", |ui| {
                if let Some(name) = rows::categories(ui, library.personal(), None, category) {
                    op = Some(Operation::Category(name));
                    ui.close();
                }
            });
            ui.menu_button("阅读状态", |ui| {
                for (name, status) in [
                    ("标记为已读", ReadingStatus::Read),
                    ("标记为未读", ReadingStatus::Unread),
                ] {
                    if ui.button(name).clicked() {
                        op = Some(Operation::Status(status));
                        ui.close();
                    }
                }
            });
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("取消").clicked()
                || !egui::Popup::is_any_open(ui.ctx())
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.cancel();
            }
        });
        op
    }
}

impl RustReaderApp {
    pub(super) fn set_reading_status(&mut self, path: &Path, status: ReadingStatus) {
        self.history
            .pending
            .set_status(&mut self.library, path, status);
        self.dirty_since.get_or_insert_with(Instant::now);
    }

    pub(super) fn apply_to_selection(&mut self, op: Operation) {
        if !self.storage_loaded {
            return;
        }
        if let Some(message) = self
            .shelf
            .organize(op, &mut self.library, &mut self.history.pending)
        {
            self.tab_session.file_error = Some(message);
        }
        self.flush_reading();
    }
}

impl Shelf {
    fn organize(
        &mut self,
        op: Operation,
        library: &mut ReadingLibrary,
        changes: &mut Changes,
    ) -> Option<String> {
        let paths = std::mem::take(&mut self.selection.picked);
        for path in paths {
            if self.busy_path(&path) || path.to_str().is_none() {
                self.selection.picked.insert(path);
                continue;
            }
            let edit = match &op {
                Operation::Favorite(on) => PersonalEdit::Favorite(*on),
                Operation::Category(name) => PersonalEdit::Category(name.clone()),
                Operation::Status(status) => PersonalEdit::Status(*status),
            };
            changes.edit_personal(library, &path, edit);
        }
        let skipped = &self.selection.picked;
        if skipped.is_empty() {
            self.selection.cancel();
            None
        } else {
            Some(format!(
                "{} 本未更改，仍保留选中：{}",
                skipped.len(),
                skipped
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("、")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::home::tests::{click, frame};

    #[test]
    fn a_busy_book_stays_selected_and_is_reported_while_ready_books_are_updated() {
        let mut shelf = Shelf::default();
        let ready = PathBuf::from("one.txt");
        let busy = PathBuf::from("two.txt");
        let mut library = ReadingLibrary::default();
        let mut changes = Changes::default();
        shelf.selection.active = true;
        shelf.selection.picked.extend([ready.clone(), busy.clone()]);
        shelf.relocation = relocate::Relocation::Working(busy.clone(), "new.txt".into());
        let message = shelf
            .organize(
                Operation::Status(ReadingStatus::Read),
                &mut library,
                &mut changes,
            )
            .unwrap();
        assert!(message.contains("two.txt") && !message.contains("one.txt"));
        assert_eq!(library.status(&busy), ReadingStatus::Unread);
        assert_eq!(library.status(&ready), ReadingStatus::Read);
        assert_eq!(shelf.selection.picked, BTreeSet::from([busy.clone()]));
        shelf.relocation = relocate::Relocation::Idle;
        assert!(
            shelf
                .organize(
                    Operation::Category("旅行".into()),
                    &mut library,
                    &mut changes
                )
                .is_none()
        );
        assert!(!shelf.selection.active);
        assert_eq!(library.personal().categories[&busy], "旅行");
        assert!(!library.personal().categories.contains_key(&ready));
    }

    #[test]
    fn selection_never_opens_a_book_and_a_query_limits_batch_scope() {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut library = ReadingLibrary::default();
        let mut changes = Changes::default();
        let mut shelf = Shelf {
            page: Page::Favorites,
            ..Default::default()
        };
        let paths = [Path::new("first.txt"), Path::new("second.txt")];
        for p in paths {
            changes.edit_personal(&mut library, p, PersonalEdit::Favorite(true));
        }
        shelf.selection.active = true;
        for p in paths {
            assert!(click(&ctx, &mut shelf, &library, row_id(p).with("select")).is_none());
        }
        assert_eq!(shelf.selection.picked.len(), 2);
        shelf.favorites_query = "first".into();
        frame(&ctx, &mut shelf, &library, vec![]);
        assert_eq!(
            shelf.selection.picked,
            BTreeSet::from([paths[0].to_owned()])
        );
        shelf.selection.cancel();
        assert!(!shelf.selection.active && shelf.selection.picked.is_empty());
        assert!(library.recent().len() == 0 && library.personal().favorites.len() == 2);
    }
}
