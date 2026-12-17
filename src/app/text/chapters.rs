//! A filtered view of the source contents. Never rewrite the author's TOC
//! when the reader folds a volume or looks for a particular title.
use super::*;
use flow::Chapter;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct ChapterList {
    query: String,
    folded: HashSet<usize>,
    rows: Vec<usize>,
    dirty: bool,
    pub(super) reveal: bool,
    navigation_loaded: Option<bool>,
}

fn group(toc: &[Chapter], i: usize) -> bool {
    toc.get(i + 1)
        .is_some_and(|child| child.level > toc[i].level)
}

impl ChapterList {
    pub(super) fn locate(&mut self) {
        self.query.clear();
        self.reveal = true;
        self.dirty = true;
    }

    fn fold_all(&mut self, toc: &[Chapter], fold: bool) {
        self.query.clear();
        self.folded.clear();
        if fold {
            self.folded
                .extend((0..toc.len()).filter(|&i| group(toc, i)));
        }
        self.dirty = true;
        self.reveal = false;
    }

    // Only explicit jumps and opening the book reveal a row. In particular,
    // moving through the body or browsing the TOC does not seize the scrollbar.
    fn update(&mut self, toc: &[Chapter], current: Option<usize>) -> Option<usize> {
        let reveal = std::mem::take(&mut self.reveal);
        let query = self.query.trim();
        if reveal
            && query.is_empty()
            && let Some(i) = current
        {
            let mut level = toc[i].level;
            for j in (0..i).rev() {
                if level == 0 || self.folded.is_empty() {
                    break;
                }
                if toc[j].level < level {
                    self.dirty |= self.folded.remove(&j);
                    level = toc[j].level;
                }
            }
        }
        if std::mem::take(&mut self.dirty) {
            self.rows.clear();
            if query.is_empty() {
                let mut hidden_below = None;
                for (i, chapter) in toc.iter().enumerate() {
                    if hidden_below.is_some_and(|level| chapter.level > level) {
                        continue;
                    }
                    self.rows.push(i);
                    hidden_below = self.folded.contains(&i).then_some(chapter.level);
                }
            } else {
                let number = query.parse::<usize>().ok();
                let needle = query.to_lowercase();
                for (i, chapter) in toc.iter().enumerate() {
                    if number == Some(i + 1) || chapter.title.to_lowercase().contains(&needle) {
                        self.rows.push(i);
                    }
                }
            }
        }
        if reveal {
            self.rows.binary_search(&current?).ok()
        } else {
            None
        }
    }
}

impl TextTab {
    pub(super) fn chapter_list(&mut self, ui: &mut egui::Ui, doc: &Content, enabled: bool) {
        // EPUB may replace provisional headings with the navigation document.
        // Snapshot one slice for both cached row indices and drawing this frame.
        let (loaded, toc) = doc.contents();
        if self.chapters.navigation_loaded != Some(loaded) {
            self.chapters.navigation_loaded = Some(loaded);
            self.chapters.folded.clear();
            self.chapters.dirty = true;
            self.chapters.reveal = true;
        }
        let current = toc.iter().rposition(|c| c.pos <= self.canvas.top);
        let txt = !doc.book.encoding.is_empty();
        let editable = txt && enabled && !self.loading();
        let mut reset_scroll = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding.x = 7.;
            if !toc.is_empty() {
                let has_text = !self.chapters.query.is_empty();
                let width = (ui.available_width() - if has_text { 84. } else { 48. }).max(64.);
                let input = ui.add(
                    egui::TextEdit::singleline(&mut self.chapters.query)
                        .hint_text("搜索目录…")
                        .align(egui::Align2::LEFT_CENTER)
                        .min_size(egui::vec2(width, 32.))
                        .desired_width(width),
                );
                input.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "搜索目录")
                });
                if input.changed() {
                    self.chapters.dirty = true;
                    reset_scroll = true;
                }
                if has_text && ui.button("×").on_hover_text("清空目录搜索").clicked() {
                    self.chapters.locate();
                    reset_scroll = true;
                }
            }
            if txt || !toc.is_empty() {
                ui.menu_button("…", |ui| {
                    if !toc.is_empty() {
                        if ui
                            .add_enabled(current.is_some(), egui::Button::new("定位当前章节"))
                            .clicked()
                        {
                            self.chapters.locate();
                            ui.close();
                        }
                        if toc.windows(2).any(|pair| pair[1].level > pair[0].level) {
                            for (title, fold) in [("展开全部", false), ("折叠全部", true)] {
                                if ui.button(title).clicked() {
                                    self.chapters.fold_all(toc, fold);
                                    reset_scroll = true;
                                    ui.close();
                                }
                            }
                        }
                        if txt {
                            ui.separator();
                        }
                    }
                    if txt {
                        ui.add_enabled_ui(editable, |ui| self.outline_options(ui, doc));
                    }
                })
                .response
                .on_hover_text("目录选项");
            }
        });
        if toc.is_empty() {
            ui.heading(&doc.book.title);
            if ui.button("跳转到进度…").clicked() {
                self.command(Command::GoTo, ui.ctx());
            }
            return;
        }

        let reveal = self.chapters.update(toc, current);
        if self.chapters.rows.is_empty() {
            ui.weak("没有匹配的章节");
            return;
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt("chapters");
        if let Some(row) = reveal {
            let height = 32. + ui.spacing().item_spacing.y;
            scroll = scroll.vertical_scroll_offset(
                (row as f32 * height - ui.available_height() * 0.45).max(0.),
            );
        } else if reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(ui, 32., self.chapters.rows.len(), |ui, rows| {
            for row in rows {
                let i = self.chapters.rows[row];
                let chapter = &toc[i];
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.;
                        ui.spacing_mut().button_padding.x = 4.;
                        if self.chapters.query.trim().is_empty() {
                            ui.add_space(10. * chapter.level.min(5) as f32);
                            if group(toc, i) {
                                let folded = self.chapters.folded.contains(&i);
                                let (icon, label) = if folded {
                                    ("›", "展开子目录")
                                } else {
                                    ("⌄", "收起子目录")
                                };
                                if ui
                                    .add(
                                        egui::Button::new(icon)
                                            .min_size(egui::vec2(22., 32.))
                                            .frame_when_inactive(false),
                                    )
                                    .on_hover_text(label)
                                    .clicked()
                                {
                                    if folded {
                                        self.chapters.folded.remove(&i);
                                    } else {
                                        self.chapters.folded.insert(i);
                                    }
                                    self.chapters.dirty = true;
                                    ui.ctx().request_repaint();
                                }
                            } else {
                                ui.add_space(22.);
                            }
                        }
                        let row = ui
                            .add(
                                egui::Button::selectable(
                                    current == Some(i),
                                    (&chapter.title, egui::Atom::grow()),
                                )
                                .min_size(egui::vec2(ui.available_width(), 32.))
                                .truncate(),
                            )
                            .on_hover_text(&chapter.title);
                        if row.clicked() {
                            self.jump(chapter.pos);
                        }
                        if editable {
                            row.context_menu(|ui| self.edit_chapter(ui, doc, chapter));
                        }
                    })
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_ignore_folds_and_locating_expands_only_the_current_branch() {
        let toc = [
            ("第一卷", 0),
            ("Chapter A", 1),
            ("初见", 2),
            ("第二卷", 0),
            ("回程", 1),
            ("终章", 1),
        ]
        .map(|(title, level)| Chapter {
            title: title.into(),
            level,
            ..Default::default()
        });
        let mut list = ChapterList::default();
        list.fold_all(&toc, true);
        assert_eq!(list.update(&toc, Some(2)), None);
        assert_eq!(list.rows, [0, 3]);
        for (query, row) in [("chapter", 1), ("3", 2), ("回程", 4)] {
            list.query = query.into();
            list.dirty = true;
            assert_eq!(list.update(&toc, Some(2)), None);
            assert_eq!(list.rows, [row]);
        }
        list.locate();
        assert_eq!(list.update(&toc, Some(2)), Some(2));
        assert_eq!(list.rows, [0, 1, 2, 3]);
        assert_eq!(list.update(&toc, Some(5)), None);
        assert!(list.folded.contains(&3));
        list.fold_all(&toc, false);
        list.update(&toc, None);
        assert_eq!(list.rows.len(), toc.len());
    }
}
