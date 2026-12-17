//! Personal reading marks are separate from the PDF's outline and annotations.
use super::*;
use crate::storage::PersonalMarks;

impl ReaderTab {
    pub(in crate::app) fn bookmarks_ui(&mut self, ui: &mut egui::Ui, marks: &mut PersonalMarks) {
        let current = self.current_page;
        let saved = marks.bookmarks.contains(&current);
        let action = if saved {
            "移除本页书签"
        } else {
            "添加本页书签"
        };
        if marks.bookmarks.is_empty() {
            if empty_action(ui, "暂无书签", action, false) {
                marks.bookmarks.insert(current);
            }
            return;
        }

        if page_action(ui, action) && !marks.bookmarks.remove(&current) {
            marks.bookmarks.insert(current);
        }
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt(("bookmarks", self.id))
            .show(ui, |ui| {
                for &page in &marks.bookmarks {
                    ui.push_id(page, |ui| {
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 54.).max(48.);
                            ui.allocate_ui(Vec2::new(width, 38.), |ui| {
                                if page >= self.pages.len() {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(missing_page(page)).weak(),
                                        )
                                        .wrap(),
                                    );
                                    return;
                                }
                                let title = self
                                    .outline
                                    .iter()
                                    .find(|s| s.page == Some(page))
                                    .map_or("", |s| &s.title);
                                if mark_row(
                                    ui,
                                    page == current,
                                    &self.reading_page_caption(page),
                                    title,
                                ) {
                                    self.go(page, true);
                                }
                            });
                            if ui.small_button("移除").clicked() {
                                remove = Some(page);
                            }
                        });
                    });
                }
            });
        if let Some(page) = remove {
            marks.bookmarks.remove(&page);
        }
    }

    pub(in crate::app) fn open_personal_note(&mut self, ctx: &egui::Context, page: usize) {
        self.show_tools(ToolView::Notes);
        if page < self.pages.len() {
            self.go(page, true);
        }
        let id = egui::Id::unique(("page-note", self.id, &self.path));
        ctx.data_mut(|d| d.insert_temp(id, page));
    }

    pub(in crate::app) fn notes_ui(&mut self, ui: &mut egui::Ui, marks: &mut PersonalMarks) {
        // Keep the editor pinned to its original page while the reader scrolls.
        // Only the selection lives in egui; edits go straight to the library.
        let id = egui::Id::unique(("page-note", self.id, &self.path));
        if let Some(page) = ui.data(|d| d.get_temp::<usize>(id)) {
            self.note_editor(ui, marks, id, page);
            return;
        }

        let current = self.current_page;
        let mut edit = None;
        if marks.notes.is_empty() {
            if empty_action(ui, "暂无笔记", "写本页笔记", true) {
                edit = Some(current);
            }
        } else {
            let action = if marks.notes.contains_key(&current) {
                "编辑本页笔记"
            } else {
                "写本页笔记"
            };
            if page_action(ui, action) {
                edit = Some(current);
            }
            egui::ScrollArea::vertical()
                .id_salt(("notes", self.id))
                .show(ui, |ui| {
                    for (&page, text) in &marks.notes {
                        let valid = page < self.pages.len();
                        let caption = if valid {
                            self.reading_page_caption(page)
                        } else {
                            missing_page(page)
                        };
                        if mark_row(ui, current == page, &caption, text) {
                            if valid {
                                self.go(page, true);
                            }
                            edit = Some(page);
                        }
                    }
                });
        }
        if let Some(page) = edit {
            ui.data_mut(|d| d.insert_temp(id, page));
            ui.memory_mut(|m| m.request_focus(id.with(page)));
            ui.ctx().request_repaint();
        }
    }

    fn note_editor(
        &mut self,
        ui: &mut egui::Ui,
        marks: &mut PersonalMarks,
        id: egui::Id,
        page: usize,
    ) {
        let mut leave = false;
        ui.horizontal(|ui| {
            leave = ui
                .add(egui::Button::new("全部笔记").frame_when_inactive(false))
                .clicked();
            if marks.notes.contains_key(&page) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button("删除", |ui| {
                        let action =
                            egui::RichText::new("确认删除笔记").color(ui.visuals().error_fg_color);
                        if ui.button(action).clicked() {
                            marks.notes.remove(&page);
                            leave = true;
                            ui.close();
                        }
                    });
                });
            }
        });
        if leave {
            ui.data_mut(|d| d.remove::<usize>(id));
            ui.ctx().request_repaint();
            return;
        }
        if page < self.pages.len() {
            let caption = appearance::emphasis(ui, self.reading_page_caption(page), 16.);
            if ui
                .add(
                    egui::Button::new(caption)
                        .frame_when_inactive(false)
                        .truncate(),
                )
                .on_hover_text("定位到此页")
                .clicked()
            {
                self.go(page, true);
            }
        } else {
            ui.weak(missing_page(page));
        }
        let mut draft = String::new();
        let text = marks.notes.get_mut(&page).unwrap_or(&mut draft);
        egui::ScrollArea::vertical()
            .id_salt(id.with(("body", page)))
            .show(ui, |ui| {
                let field = ui.add(
                    egui::TextEdit::multiline(text)
                        .id(id.with(page))
                        .desired_width(f32::INFINITY)
                        .desired_rows(8)
                        .margin(10)
                        .hint_text("写下想法…"),
                );
                field.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "笔记内容")
                });
            });
        if !draft.is_empty() {
            marks.notes.insert(page, draft);
        }
    }
}

fn missing_page(page: usize) -> String {
    format!("第 {} 页已不存在", page.saturating_add(1))
}

fn page_action(ui: &mut egui::Ui, action: &str) -> bool {
    ui.add_sized([ui.available_width(), 36.], egui::Button::new(action))
        .clicked()
}

fn mark_row(ui: &mut egui::Ui, selected: bool, caption: &str, preview: &str) -> bool {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontId::proportional(14.);
    let color = if selected {
        appearance::accent(ui)
    } else {
        appearance::muted(ui)
    };
    job.append(caption, 0., egui::TextFormat::simple(font.clone(), color));
    if let Some(line) = preview.trim_start().lines().next() {
        let text = line.chars().take(96).collect::<String>();
        job.append(
            &format!("\n{text}"),
            0.,
            egui::TextFormat::simple(font, appearance::ink(ui)),
        );
    }
    job.wrap.max_width = (ui.available_width() - 24.).max(40.);
    job.wrap.max_rows = 2;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    ui.add(
        egui::Button::selectable(
            selected,
            (egui::WidgetText::Galley(galley), egui::Atom::grow()),
        )
        .min_size(Vec2::new(ui.available_width(), 38.))
        .wrap(),
    )
    .clicked()
}

fn empty_action(ui: &mut egui::Ui, title: &str, action: &str, note: bool) -> bool {
    ui.vertical_centered(|ui| {
        let height = ui.available_height();
        ui.add_space(((height - 150.) / 2.).max(0.));
        if height >= 150. {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(72., 64.), Sense::hover());
            let p = |x, y| rect.center() + Vec2::new(x, y);
            let stroke = egui::Stroke::new(3., appearance::muted(ui).gamma_multiply(0.76));
            let line = |points| ui.painter().add(egui::Shape::line(points, stroke));
            if note {
                line(vec![
                    p(18., -17.),
                    p(18., -24.),
                    p(-19., -24.),
                    p(-19., 24.),
                    p(18., 24.),
                    p(18., 7.),
                ]);
                for y in [-15., -5., 5., 15.] {
                    line(vec![p(-24., y), p(-14., y)]);
                }
                line(vec![
                    p(-3., 11.),
                    p(-1., 3.),
                    p(20., -18.),
                    p(26., -12.),
                    p(5., 9.),
                    p(-3., 11.),
                ]);
                line(vec![p(15., -13.), p(21., -7.)]);
            } else {
                for side in [-1., 1.] {
                    line(vec![
                        p(0., -14.),
                        p(8. * side, -18.),
                        p(28. * side, -18.),
                        p(28. * side, 18.),
                        p(8. * side, 18.),
                        p(0., 22.),
                    ]);
                }
                line(vec![p(0., -14.), p(0., 22.)]);
                line(vec![
                    p(10., -18.),
                    p(10., 2.),
                    p(15., -2.),
                    p(20., 2.),
                    p(20., -18.),
                ]);
                for y in [-7., 0., 7.] {
                    line(vec![p(-21., y), p(-8., y)]);
                }
            }
        }
        ui.label(appearance::emphasis(ui, title, 18.));
        let label = egui::RichText::new(action).color(appearance::accent(ui));
        ui.add(
            egui::Button::new(label)
                .fill(appearance::selected(ui))
                .min_size(Vec2::new(126., 34.)),
        )
        .clicked()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::reader::{interaction_tests::button, tests::tab};

    struct Sidebar {
        ctx: egui::Context,
        tab: ReaderTab,
        marks: PersonalMarks,
        notes: bool,
    }
    impl Sidebar {
        fn new(notes: bool) -> Self {
            let ctx = egui::Context::default();
            appearance::install(&ctx);
            Self {
                ctx,
                tab: tab(),
                marks: PersonalMarks::default(),
                notes,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let mut out = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(196., 455.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            if self.notes {
                                self.tab.notes_ui(ui, &mut self.marks);
                            } else {
                                self.tab.bookmarks_ui(ui, &mut self.marks);
                            }
                        });
                },
            );
            out.textures_delta.clear();
            out
        }

        fn click(&mut self, label: &str) {
            let output = self.frame(vec![]);
            let pos = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        let rect = t.galley.rect.translate(t.pos.to_vec2());
                        assert!(s.clip_rect.contains_rect(rect), "clipped: {label}");
                        Some(rect.center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("not shown: {label}"));
            for event in [
                egui::Event::PointerMoved(pos),
                button(pos, true),
                button(pos, false),
            ] {
                self.frame(vec![event]);
            }
        }
    }

    #[test]
    fn bookmarks_navigate_and_remove_without_editing_pdf() {
        let mut s = Sidebar::new(false);
        s.click("添加本页书签");
        assert!(s.marks.bookmarks.contains(&0));
        s.tab.go(2, false);
        s.click("第 1 页");
        assert_eq!(s.tab.current_page, 0);
        s.click("移除本页书签");
        assert!(s.marks.bookmarks.is_empty());
        s.marks.bookmarks.insert(2);
        s.click("移除");
        assert_eq!(s.tab.current_page, 0);
        assert!(s.marks.bookmarks.is_empty());
        s.marks.bookmarks.insert(33);
        s.click("移除");
        assert!(s.marks.bookmarks.is_empty());
        assert!(!s.tab.dirty());
    }

    #[test]
    fn note_edits_stay_on_original_page_and_delete_needs_confirmation() {
        let mut s = Sidebar::new(true);
        s.click("写本页笔记");
        s.frame(vec![]);
        assert!(s.marks.notes.is_empty());
        s.frame(vec![egui::Event::Paste("渡口\n石阶".into())]);
        assert_eq!(s.marks.notes[&0], "渡口\n石阶");
        s.tab.go(3, false);
        s.frame(vec![egui::Event::Text("。".into())]);
        assert_eq!(s.marks.notes[&0], "渡口\n石阶。");
        assert!(!s.marks.notes.contains_key(&3));
        s.click("全部笔记");
        s.click("第 1 页\n渡口");
        assert_eq!(s.tab.current_page, 0);
        s.click("删除");
        assert_eq!(s.marks.notes[&0], "渡口\n石阶。");
        s.click("确认删除笔记");
        assert!(s.marks.notes.is_empty());
        assert!(!s.tab.dirty());
    }

    #[test]
    fn removed_pages_keep_readable_notes_without_jumping_to_the_wrong_page() {
        let mut s = Sidebar::new(true);
        s.marks.notes.insert(19, "留作参考".into());
        s.click("第 20 页已不存在\n留作参考");
        s.click("全部笔记");
        assert_eq!(s.tab.current_page, 0);
        assert_eq!(s.marks.notes[&19], "留作参考");
    }
}
