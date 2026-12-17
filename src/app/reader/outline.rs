//! Per-document navigation for the PDF's authored outline. Filtering the list
//! never rewrites destinations, disclosure choices, or the full-text query.
use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Navigation {
    query: String,
    collapsed: HashSet<usize>,
    rows: Vec<usize>,
    chosen: Option<usize>,
    pub(super) reveal: bool,
}

fn branch(entries: &[OutlineEntry], i: usize) -> bool {
    entries
        .get(i + 1)
        .is_some_and(|item| item.depth > entries[i].depth)
}

impl Navigation {
    pub(super) fn new(entries: &[OutlineEntry]) -> Self {
        Self {
            rows: (0..entries.len()).collect(),
            reveal: true,
            ..Default::default()
        }
    }

    fn current(&self, entries: &[OutlineEntry], page: usize) -> Option<usize> {
        // PDF bookmarks need not be in page order. For multiple destinations
        // on the same page, keep the section the user actually selected.
        entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| Some((e.page.filter(|&p| p <= page)?, Some(i) == self.chosen, i)))
            .max()
            .map(|(_, _, i)| i)
    }

    fn rebuild(&mut self, entries: &[OutlineEntry]) {
        self.rows.clear();
        let query = self.query.trim().to_lowercase();
        if !query.is_empty() {
            let page = query.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            for (i, item) in entries.iter().enumerate() {
                if item.title.to_lowercase().contains(&query) || page.is_some() && item.page == page
                {
                    self.rows.push(i);
                }
            }
            return;
        }
        let mut hidden = None;
        for (i, item) in entries.iter().enumerate() {
            if hidden.is_some_and(|level| item.depth > level) {
                continue;
            }
            self.rows.push(i);
            hidden = self.collapsed.contains(&i).then_some(item.depth);
        }
    }

    fn reveal_row(&mut self, entries: &[OutlineEntry], index: usize) -> Option<usize> {
        if self.query.trim().is_empty() && !self.collapsed.is_empty() {
            let mut depth = entries[index].depth;
            for i in (0..index).rev() {
                if depth == 0 {
                    break;
                }
                if entries[i].depth < depth {
                    depth = entries[i].depth;
                    self.collapsed.remove(&i);
                }
            }
            self.rebuild(entries);
        }
        self.rows.binary_search(&index).ok()
    }

    fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        entries: &[OutlineEntry],
        current: Option<usize>,
    ) -> bool {
        let mut reset = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding.x = 7.;
            let has_text = !self.query.is_empty();
            let width = (ui.available_width() - if has_text { 84. } else { 48. }).max(64.);
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .desired_width(width)
                    .hint_text("搜索目录…")
                    .align(Align2::LEFT_CENTER)
                    .min_size(egui::vec2(width, 32.)),
            );
            search
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "搜索目录"));
            if search.changed() {
                self.rebuild(entries);
                reset = true;
            }
            if has_text && ui.button("×").on_hover_text("清空目录搜索").clicked() {
                self.query.clear();
                self.rebuild(entries);
                self.reveal = true;
                reset = true;
            }
            ui.menu_button("…", |ui| {
                if ui
                    .add_enabled(current.is_some(), egui::Button::new("定位当前章节"))
                    .clicked()
                {
                    self.query.clear();
                    self.rebuild(entries);
                    self.reveal = true;
                    ui.close();
                }
                if entries.windows(2).any(|pair| pair[0].depth < pair[1].depth) {
                    for (label, collapse) in [("展开全部", false), ("折叠全部", true)] {
                        if ui.button(label).clicked() {
                            self.query.clear();
                            self.collapsed.clear();
                            if collapse {
                                self.collapsed
                                    .extend((0..entries.len()).filter(|&i| branch(entries, i)));
                            }
                            self.rebuild(entries);
                            self.reveal = false;
                            reset = true;
                            ui.close();
                        }
                    }
                }
            })
            .response
            .on_hover_text("目录选项");
        });
        reset
    }
}

impl ReaderTab {
    pub(super) fn outline_ui(&mut self, ui: &mut egui::Ui) {
        if !self.outline_loaded {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在读取目录…");
            });
            return;
        }
        if self.outline.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(24.);
                ui.label(egui::RichText::new("此文档没有目录").color(appearance::muted(ui)));
                if ui.button("查看页面").clicked() {
                    self.select_navigation(SidebarView::Pages);
                }
            });
            return;
        }
        let nav = &mut self.outline_nav;
        let entries = &self.outline;
        let current = nav.current(entries, self.current_page);
        let reset = nav.toolbar(ui, entries, current);
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("outline", self.id))
            .auto_shrink([false, false]);
        // Only a jump, an explicit locate, or opening the list may re-centre
        // it. Ordinary document scrolling only updates the highlighted row.
        if std::mem::take(&mut nav.reveal)
            && let Some(index) = current
            && let Some(row) = nav.reveal_row(entries, index)
        {
            let y = row as f32 * (32. + ui.spacing().item_spacing.y);
            area = area.vertical_scroll_offset((y - ui.available_height() * 0.45).max(0.));
        } else if reset {
            area = area.vertical_scroll_offset(0.);
        }
        if nav.rows.is_empty() {
            ui.weak("没有匹配的章节");
            return;
        }
        let filtered = !nav.query.trim().is_empty();
        let mut target = None;
        let mut toggle = None;
        area.show_rows(ui, 32., nav.rows.len(), |ui, rows| {
            for &i in &nav.rows[rows] {
                let item = &entries[i];
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.;
                        ui.spacing_mut().button_padding.x = 4.;
                        if !filtered {
                            ui.add_space(item.depth.min(5) as f32 * 10.);
                            if branch(entries, i) {
                                let closed = nav.collapsed.contains(&i);
                                if ui
                                    .add(
                                        egui::Button::new(if closed { "›" } else { "⌄" })
                                            .min_size(egui::vec2(22., 32.))
                                            .frame_when_inactive(false),
                                    )
                                    .on_hover_text(if closed {
                                        "展开子目录"
                                    } else {
                                        "收起子目录"
                                    })
                                    .clicked()
                                {
                                    toggle = Some(i);
                                }
                            } else {
                                ui.add_space(22.);
                            }
                        }
                        let number = item
                            .page
                            .map_or_else(String::new, |page| (page + 1).to_string());
                        let button = egui::Button::selectable(
                            current == Some(i),
                            (
                                &item.title,
                                egui::Atom::grow(),
                                egui::RichText::new(number).color(appearance::muted(ui)),
                            ),
                        )
                        .min_size(egui::vec2(ui.available_width(), 32.))
                        .truncate();
                        if ui
                            .add_enabled(item.page.is_some(), button)
                            .on_hover_text(&item.title)
                            .on_disabled_hover_text("此章节没有可跳转的本地目标")
                            .clicked()
                        {
                            target = item.page.map(|page| (i, page, item.view));
                        }
                    });
                });
            }
        });
        if let Some(i) = toggle {
            if !nav.collapsed.remove(&i) {
                nav.collapsed.insert(i);
            }
            nav.rebuild(entries);
            ui.ctx().request_repaint();
        }
        if let Some((i, page, view)) = target {
            nav.chosen = Some(i);
            self.go_to_destination(page, view);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{interaction_tests::button, tests::tab};
    use super::*;

    fn item(depth: usize, page: Option<usize>, title: &str) -> OutlineEntry {
        OutlineEntry {
            title: title.into(),
            depth,
            page,
            view: None,
        }
    }

    #[test]
    fn searching_collapsed_branches_and_locating_only_open_the_needed_path() {
        let entries = [
            item(0, None, "卷首"),
            item(1, Some(0), "简介"),
            item(2, Some(1), "Reader"),
            item(0, Some(4), "结语"),
            item(1, Some(4), "尾声"),
        ];
        let mut nav = Navigation::new(&entries);
        nav.collapsed.extend([0, 1, 3]);
        nav.rebuild(&entries);
        assert_eq!(nav.rows, [0, 3]);
        for term in ["READ", "2"] {
            nav.query = term.into();
            nav.rebuild(&entries);
            assert_eq!(nav.rows, [2]);
        }
        nav.query.clear();
        nav.rebuild(&entries);
        assert_eq!(nav.rows, [0, 3]);
        assert_eq!(nav.current(&entries, 3), Some(2));
        assert_eq!(nav.reveal_row(&entries, 2), Some(2));
        assert_eq!(nav.rows, [0, 1, 2, 3]);
        assert_eq!(nav.collapsed, HashSet::from([3]));
        nav.chosen = Some(3);
        assert_eq!(nav.current(&entries, 4), Some(3));
    }

    #[test]
    fn filtered_result_returns_to_original_page_and_preserves_document_search() {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut tab = tab();
        tab.search.query = "正文查询".into();
        tab.handle(
            WorkerEvent::Outline {
                id: tab.id,
                entries: vec![item(0, None, "Part"), item(1, Some(3), "Target")],
            },
            &ctx,
        );
        tab.outline_nav.query = "tar".into();
        tab.outline_nav.rebuild(&tab.outline);
        let draw = |tab: &mut ReaderTab, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(176., 420.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tab.outline_ui(ui);
                    assert!(
                        ui.min_rect().width() <= 177.,
                        "outline exceeds narrow panel: {:?}",
                        ui.min_rect()
                    );
                },
            );
            out.textures_delta.clear();
            out
        };
        draw(&mut tab, vec![]);
        let out = draw(&mut tab, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Target" => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap();
        for event in [
            egui::Event::PointerMoved(pos),
            button(pos, true),
            button(pos, false),
        ] {
            draw(&mut tab, vec![event]);
        }
        assert_eq!(tab.current_page, 3);
        assert!(tab.can_go_back());
        tab.command(Command::Back, &ctx);
        assert_eq!(tab.current_page, 0);
        assert_eq!(tab.search.query, "正文查询");
    }
}
