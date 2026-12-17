use super::super::font_settings::FontSettings;
use super::*;
use workspace::{ReadingUi, Side};

struct TextView<'a> {
    doc: &'a Content,
    record: Option<&'a TextRecord>,
    fonts: &'a FontSettings,
    enabled: bool,
}

impl RustReaderApp {
    pub(in crate::app) fn text_workspace(&mut self, ui: &mut egui::Ui, i: usize, chrome: bool) {
        let Tab::Text(tab) = &mut self.tabs[i] else {
            return;
        };
        if let Some(doc) = tab.doc.clone() {
            self.font_settings.reading_font(ui.ctx(), &tab.style.font);
            let view = TextView {
                doc: &doc,
                record: self.library.personal().text.get(&tab.path),
                fonts: &self.font_settings,
                enabled: self.storage_loaded && !tab.detached,
            };
            ui.push_id(("text", tab.id), |ui| {
                tab.show(ui, &view, chrome, &mut self.reading_ui);
            });
        } else {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.32);
                    if let Some(e) = &tab.error {
                        ui.heading("无法打开这份文档");
                        ui.label(e);
                        if ui.button("重试").clicked() {
                            tab.load(ui.ctx());
                        }
                    } else {
                        ui.spinner();
                    }
                });
            });
        }
    }
}

impl TextTab {
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        view: &TextView<'_>,
        chrome: bool,
        reading_ui: &mut ReadingUi,
    ) {
        let TextView {
            doc,
            record,
            enabled,
            ..
        } = *view;
        if self.detached || self.notice.is_some() || self.loading() {
            egui::Panel::top("text-feedback").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if self.loading() {
                        ui.spinner();
                        ui.label(if self.reindex.is_some() {
                            "正在更新目录…"
                        } else {
                            "正在重新解码…"
                        });
                    } else if self.detached {
                        ui.label("正文已变化，原进度和笔记已保留。");
                        if ui.button("从当前版本记录进度").clicked() {
                            self.detached = false;
                            self.last_pos = None;
                        }
                    } else if let Some(msg) = &self.notice {
                        ui.label(msg);
                        if ui.button("关闭").clicked() {
                            self.notice = None;
                        }
                    }
                });
            });
        }
        let panels = reading_ui.layout(
            ui.available_width(),
            chrome && self.left,
            chrome && self.right.is_some(),
            self.prefer_right,
        );
        let right = self.right.filter(|_| panels.right);
        if panels.left {
            reading_ui.panel(ui, Side::Left, &panels, |ui| {
                self.navigation(ui, doc, record, enabled);
            });
        }
        if let Some(active) = right {
            reading_ui.panel(ui, Side::Right, &panels, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_value(&mut self.right, Some(Right::Search), "搜索")
                        .clicked()
                    {
                        self.search.focus = true;
                    }
                    ui.selectable_value(&mut self.right, Some(Right::Notes), "笔记");
                    if workspace::collapse(ui, Side::Right) {
                        self.right = None;
                    }
                });
                ui.separator();
                match active {
                    Right::Notes => self.notes(ui, doc, record, enabled),
                    Right::Search => self.search_panel(ui, doc),
                }
            });
        }
        let rect = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                self.viewport = ui.available_height() - 60.;
                if ui.rect_contains_pointer(ui.max_rect()) {
                    let zoom = ui.input(|i| i.zoom_delta());
                    if zoom != 1. {
                        self.resize(if zoom > 1. { 1. } else { -1. });
                    }
                }
                let hit = self
                    .search
                    .current
                    .and_then(|i| self.search.results.get(i))
                    .copied();
                match self.canvas.show(ui, doc, &self.style, hit) {
                    Some(Action::Link(p)) => self.jump(p),
                    Some(Action::Copy) => self.command(Command::Copy, ui.ctx()),
                    Some(Action::Note) if enabled => self.write_note(doc, record),
                    Some(Action::Note) => self.notice = Some("当前阅读记录不可写。".into()),
                    None => {}
                }
                ui.max_rect()
            })
            .inner;
        if chrome && !panels.left && workspace::expand_navigation(ui.ctx(), rect) {
            self.left = true;
            self.prefer_right = false;
        }
        if reading_ui.visible(ui.ctx(), rect, self.id, chrome, false) {
            self.dock(ui.ctx(), rect, view, panels.left, right, reading_ui);
        }
        self.show_outline_dialog(ui.ctx(), doc);
        if let Some(mut percent) = self.jump_percent {
            egui::Modal::new(egui::Id::unique(("go-text", self.id))).show(ui.ctx(), |ui| {
                ui.heading("跳转到阅读进度");
                ui.add(
                    egui::Slider::new(&mut percent, 0.0..=100.0)
                        .suffix("%")
                        .max_decimals(1),
                );
                self.jump_percent = Some(percent);
                ui.horizontal(|ui| {
                    if ui.button("跳转").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        self.jump(doc.at(percent / 100.));
                        self.jump_percent = None;
                    }
                    if ui.button("取消").clicked() {
                        self.jump_percent = None;
                    }
                });
            });
        }
    }

    pub(in crate::app) fn toggle_bookmark(&mut self, library: &ReadingLibrary) {
        if self.ready()
            && !self.detached
            && let Some(doc) = self.doc.clone()
        {
            self.change_bookmark(&doc, library.personal().text.get(&self.path));
        }
    }
    fn bookmark(&self, doc: &Content, record: Option<&TextRecord>) -> (String, bool) {
        let start = doc.anchor(self.canvas.top);
        let key = format!("{}:{}:{}", start.revision, start.resource, start.offset);
        let saved = record.is_some_and(|r| r.bookmarks.contains_key(&key));
        (key, saved)
    }
    fn change_bookmark(&mut self, doc: &Content, record: Option<&TextRecord>) {
        let (key, saved) = self.bookmark(doc, record);
        let mark = (!saved).then(|| TextMark {
            start: doc.anchor(self.canvas.top),
            quote: doc.excerpt(self.canvas.top),
            ..Default::default()
        });
        self.changes.push(PersonalEdit::Bookmark(key, mark));
    }
    fn navigation(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Content,
        record: Option<&TextRecord>,
        enabled: bool,
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            ui.spacing_mut().button_padding.x = 6.;
            ui.selectable_value(&mut self.bookmarks, false, "目录");
            ui.selectable_value(&mut self.bookmarks, true, "书签");
            if workspace::collapse(ui, Side::Left) {
                self.left = false;
            }
        });
        ui.separator();
        if self.bookmarks {
            let (_, saved) = self.bookmark(doc, record);
            if ui
                .add_enabled(
                    enabled && self.ready(),
                    egui::Button::new(if saved {
                        "移除此处书签"
                    } else {
                        "添加书签"
                    }),
                )
                .clicked()
            {
                self.change_bookmark(doc, record);
            }
            egui::ScrollArea::vertical()
                .id_salt("bookmarks")
                .show(ui, |ui| {
                    for (key, mark) in record.into_iter().flat_map(|r| &r.bookmarks) {
                        let pos = doc.resolve(&mark.start);
                        ui.horizontal(|ui| {
                            let text = if mark.quote.is_empty() {
                                "书签"
                            } else {
                                &mark.quote
                            };
                            let width = (ui.available_width() - 54.).max(48.);
                            let row = egui::Button::selectable(
                                pos == Some(self.canvas.top),
                                (text, egui::Atom::grow()),
                            )
                            .min_size(egui::vec2(width, 32.))
                            .truncate();
                            if ui
                                .allocate_ui(egui::vec2(width, 32.), |ui| {
                                    ui.add_enabled(pos.is_some(), row).on_hover_text(text)
                                })
                                .inner
                                .clicked()
                                && let Some(pos) = pos
                            {
                                self.jump(pos);
                            }
                            if ui
                                .add_enabled(enabled, egui::Button::new("移除").small())
                                .clicked()
                            {
                                self.changes.push(PersonalEdit::Bookmark(key.clone(), None));
                            }
                        });
                    }
                });
        } else {
            self.chapter_list(ui, doc, enabled);
        }
    }
    fn search_panel(&mut self, ui: &mut egui::Ui, doc: &Content) {
        let id = self.search_id();
        let input = ui.add(
            egui::TextEdit::singleline(&mut self.search.query)
                .id(id)
                .hint_text("搜索全文")
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut self.search.focus) {
            input.request_focus();
        }
        if input.changed() {
            self.search.clear_results();
            if !self.search.query.is_empty() {
                let delay = Duration::from_millis(180);
                self.search.due = Some(Instant::now() + delay);
                ui.ctx().request_repaint_after(delay);
            }
        }
        let n = self.search.results.len();
        if self.search.task.is_some() || self.search.due.is_some() {
            ui.spinner();
        } else if !self.search.query.is_empty() {
            ui.horizontal(|ui| {
                let label = if n == content::LIMIT {
                    format!("前 {n} 处")
                } else if let Some(i) = self.search.current {
                    format!("{} / {n}", i + 1)
                } else {
                    format!("{n} 处")
                };
                ui.label(label);
                for (name, prev) in [("上一处", true), ("下一处", false)] {
                    if ui.add_enabled(n > 0, egui::Button::new(name)).clicked() {
                        self.next_result(ui.ctx(), prev);
                    }
                }
            });
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt("hits");
        if std::mem::take(&mut self.search.reveal)
            && let Some(i) = self.search.current
        {
            scroll = scroll.vertical_scroll_offset(
                (i as f32 - 2.).max(0.) * (60. + ui.spacing().item_spacing.y),
            );
        }
        scroll.show_rows(ui, 60., n, |ui, rows| {
            for i in rows {
                let p = self.search.results[i].0;
                let heading = format!("{:.1}%  ·  {}", doc.progress(p) * 100., doc.chapter(p));
                let excerpt = doc.excerpt(p);
                let label = format!("{heading}\n{excerpt}");
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 60.),
                    egui::Sense::click(),
                );
                response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                if self.search.current == Some(i) || response.has_focus() {
                    ui.painter().rect_filled(rect, 7., appearance::selected(ui));
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 7., appearance::chrome(ui));
                }
                let x = rect.left() + 9.;
                let width = rect.width() - 18.;
                appearance::line(
                    ui,
                    egui::pos2(x, rect.top() + 17.),
                    width,
                    egui::RichText::new(heading).color(appearance::muted(ui)),
                );
                appearance::line(
                    ui,
                    egui::pos2(x, rect.top() + 42.),
                    width,
                    egui::RichText::new(excerpt),
                );
                if response.on_hover_text(label).clicked() {
                    self.result(i);
                    self.search.reveal = false;
                }
            }
        });
    }
    pub(in crate::app) fn open_note(&mut self, key: &str, library: &ReadingLibrary) {
        if let Some(mark) = library
            .personal()
            .text
            .get(&self.path)
            .and_then(|r| r.notes.get(key))
        {
            self.select_note(key.into(), mark.clone());
        }
    }
    fn select_note(&mut self, key: String, mark: TextMark) {
        if let Some(doc) = &self.doc {
            let start = doc.resolve(&mark.start);
            let end = mark.end.as_ref().and_then(|a| doc.resolve(a));
            if let Some(p) = start
                && (mark.end.is_none() || end.is_some())
            {
                self.jump(p);
                self.canvas.selection = end.map(|e| (p, e));
            } else {
                self.notice = Some("笔记对应的原文已变化，无法定位。".into());
            }
        }
        self.note = Some((key, mark));
        self.delete_note = false;
        self.show_right(Right::Notes);
    }
    pub(super) fn write_note(&mut self, doc: &Content, record: Option<&TextRecord>) {
        self.canvas.show_actions = false;
        let (a, b) = self
            .canvas
            .selection
            .map_or((self.canvas.top, None), |(a, b)| (a, Some(b)));
        let start = doc.anchor(a);
        let end = b.map(|p| doc.anchor(p));
        let key = serde_json::to_string(&(&start, &end)).expect("text coordinates");
        let mark = record
            .and_then(|r| r.notes.get(&key))
            .cloned()
            .unwrap_or_else(|| TextMark {
                start,
                end,
                body: String::new(),
                quote: if let Some(b) = b {
                    doc.quote((a, b), 240)
                } else {
                    doc.excerpt(a)
                },
            });
        self.note = Some((key, mark));
        self.focus_note = true;
        self.delete_note = false;
        self.show_right(Right::Notes);
    }
    fn notes(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Content,
        record: Option<&TextRecord>,
        enabled: bool,
    ) {
        if self.note.is_some() {
            if ui.button("全部笔记").clicked() {
                self.note = None;
                return;
            }
            let (key, mark) = self.note.as_mut().unwrap();
            let valid = doc.resolve(&mark.start).is_some();
            if !valid {
                ui.label("原文位置已失效");
            }
            let id = egui::Id::unique(("text-note", self.id, &*key));
            egui::ScrollArea::vertical()
                .id_salt(id.with("scroll"))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(&mark.quote).color(appearance::muted(ui)));
                    let editor = ui.add_enabled(
                        enabled && valid,
                        egui::TextEdit::multiline(&mut mark.body)
                            .id(id)
                            .desired_rows(6)
                            .desired_width(f32::INFINITY)
                            .hint_text("写下想法…"),
                    );
                    if std::mem::take(&mut self.focus_note) {
                        editor.request_focus();
                    }
                    if editor.changed() {
                        self.changes
                            .push(PersonalEdit::Note(key.clone(), Some(mark.clone())));
                    }
                    ui.horizontal(|ui| {
                        if self.delete_note {
                            if ui.button("确认删除").clicked() {
                                self.changes.push(PersonalEdit::Note(key.clone(), None));
                            }
                            if ui.button("取消").clicked() {
                                self.delete_note = false;
                            }
                        } else if ui.button("删除笔记").clicked() {
                            self.delete_note = true;
                        }
                    });
                });
            if matches!(self.changes.last(), Some(PersonalEdit::Note(_, None))) {
                self.note = None;
            }
            return;
        }
        let label = if self.canvas.selection.is_some() {
            "写选段笔记"
        } else {
            "在此处写笔记"
        };
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            self.write_note(doc, record);
        }
        egui::ScrollArea::vertical()
            .id_salt("notes")
            .show(ui, |ui| {
                for (key, mark) in record.into_iter().flat_map(|r| &r.notes) {
                    let label = if mark.body.is_empty() {
                        &mark.quote
                    } else {
                        &mark.body
                    };
                    if ui
                        .add(
                            egui::Button::new(label)
                                .truncate()
                                .frame_when_inactive(false),
                        )
                        .on_hover_text(&mark.quote)
                        .clicked()
                    {
                        self.select_note(key.clone(), mark.clone());
                    }
                }
            });
    }
}

impl TextTab {
    fn dock(
        &mut self,
        ctx: &egui::Context,
        rect: egui::Rect,
        view: &TextView<'_>,
        left: bool,
        right: Option<Right>,
        reading_ui: &mut ReadingUi,
    ) {
        let TextView {
            doc,
            record,
            fonts,
            enabled,
        } = *view;
        let narrow = rect.width() < 540.;
        let compact = rect.width() < 390.;
        let id = egui::Id::unique(("flow-dock", self.id));
        let dock = egui::Area::new(id)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(rect.center_bottom() - egui::vec2(0., 10.))
            .constrain_to(rect.shrink(3.))
            .default_width(0.)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(appearance::surface(ui))
                    .corner_radius(14.)
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 2],
                        blur: 12,
                        spread: 1,
                        color: egui::Color32::from_black_alpha(28),
                    })
                    .inner_margin(egui::Margin::symmetric(7, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.;
                            ui.spacing_mut().button_padding.x = if narrow { 5. } else { 9. };
                            ui.visuals_mut().widgets.inactive.weak_bg_fill =
                                egui::Color32::TRANSPARENT;
                            if !self.back.is_empty()
                                && ui.button("←").on_hover_text("返回原文 · Alt+←").clicked()
                            {
                                self.navigate(false);
                            }
                            if ui
                                .selectable_label(left, "目录")
                                .on_hover_text("目录与书签 · F9")
                                .clicked()
                            {
                                self.left = !left;
                                self.prefer_right = false;
                            }
                            let (previous, next) = doc.neighbors(self.canvas.top);
                            let has_chapters = !doc.toc().is_empty();
                            if has_chapters && !compact {
                                self.chapter_button(ui, previous, true, false);
                            }
                            if has_chapters && rect.width() > 660. {
                                let chapter = doc.chapter(self.canvas.top);
                                ui.add_sized([125., 32.], egui::Label::new(chapter).truncate())
                                    .on_hover_text(chapter);
                            }
                            self.progress_popup(ui, doc);
                            if has_chapters && !compact {
                                self.chapter_button(ui, next, false, false);
                            }
                            if !narrow {
                                appearance::divider(ui);
                            }
                            let button = ui.button("Aa 排版");
                            egui::Popup::menu(&button)
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show(|ui| {
                                    ui.set_width(280.);
                                    self.typography(ui, doc, fonts);
                                });
                            let (_, saved) = self.bookmark(doc, record);
                            if workspace::bookmark_button(ui, saved, enabled && self.ready()) {
                                self.change_bookmark(doc, record);
                            }
                            if rect.width() < 470. {
                                ui.menu_button("…", |ui| {
                                    if has_chapters && compact {
                                        self.chapter_button(ui, previous, true, true);
                                        self.chapter_button(ui, next, false, true);
                                        ui.separator();
                                    }
                                    if self.dock_tools(ui, right) {
                                        ui.close();
                                    }
                                });
                            } else {
                                self.dock_tools(ui, right);
                            }
                            reading_ui.pin(ui);
                        })
                    });
            });
        reading_ui.finish(&dock.response);
    }

    fn chapter_button(
        &mut self,
        ui: &mut egui::Ui,
        target: Option<Pos>,
        previous: bool,
        menu: bool,
    ) {
        let (arrow, label) = if previous {
            ("‹", "上一章")
        } else {
            ("›", "下一章")
        };
        let button = if menu {
            egui::Button::new(label)
        } else {
            egui::Button::new(egui::RichText::new(arrow).size(20.)).min_size(egui::vec2(28., 32.))
        };
        let response = ui.add_enabled(target.is_some(), button);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, target.is_some(), label));
        if response.on_hover_text(label).clicked()
            && let Some(pos) = target
        {
            self.jump(pos);
            if menu {
                ui.close();
            }
        }
    }

    fn progress_popup(&mut self, ui: &mut egui::Ui, doc: &Content) {
        let percent = 100. * doc.progress(self.canvas.top);
        let response = ui
            .button(format!("{percent:.1}%"))
            .on_hover_text("跳转到进度 · Ctrl+G");
        if response.clicked() {
            self.preview_percent = percent;
        }
        egui::Popup::from_toggle_button_response(&response)
            .id(egui::Id::unique(("progress-preview", self.id)))
            .align(egui::RectAlign::TOP)
            .gap(10.)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(270.);
                ui.spacing_mut().slider_width = 270.;
                let slider = ui.add(
                    egui::Slider::new(&mut self.preview_percent, 0.0..=100.).show_value(false),
                );
                let target = doc.at(self.preview_percent / 100.);
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [200., 24.],
                        egui::Label::new(doc.chapter(target)).truncate(),
                    );
                    ui.label(format!("{:.1}%", self.preview_percent));
                });
                // Escape while dragging cancels the preview. No transient
                // position or history entry is produced before the release.
                let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                if !cancel
                    && (slider.drag_stopped() || ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    self.jump(target);
                    ui.close();
                }
            });
    }
    fn dock_tools(&mut self, ui: &mut egui::Ui, right: Option<Right>) -> bool {
        let mut clicked = false;
        for (tool, title) in [(Right::Notes, "笔记"), (Right::Search, "搜索")] {
            let selected = right == Some(tool);
            let response = ui.selectable_label(selected, title);
            if response.clicked() {
                if selected {
                    self.right = None;
                } else if tool == Right::Search {
                    self.show_search();
                } else {
                    self.show_right(tool);
                }
                clicked = true;
            }
            if tool == Right::Search {
                response.on_hover_text("搜索全文 · Ctrl+F");
            }
        }
        clicked
    }
    fn typography(&mut self, ui: &mut egui::Ui, doc: &Content, fonts: &FontSettings) {
        ui.horizontal(|ui| {
            ui.label(appearance::emphasis(ui, "正文排版", 18.));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("恢复默认").clicked() {
                    self.style = Default::default();
                }
            });
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for choice in fonts.reading_choices() {
                ui.selectable_value(&mut self.style.font, choice.id.into(), choice.label);
            }
        });
        ui.spacing_mut().slider_width = 142.;
        ui.add(
            egui::Slider::new(&mut self.style.size, 14.0..=40.)
                .integer()
                .text("字号"),
        );
        ui.add(
            egui::Slider::new(&mut self.style.spacing, 1.2..=2.2)
                .step_by(0.1)
                .text("行距"),
        );
        ui.add(
            egui::Slider::new(&mut self.style.width, 380.0..=1100.)
                .integer()
                .text("行宽"),
        );
        ui.horizontal(|ui| {
            for (i, label) in ["白色", "暖纸", "深色"].iter().enumerate() {
                ui.selectable_value(&mut self.style.paper, i as u8, *label);
            }
        });
        if !doc.book.encoding.is_empty() && self.reindex.is_none() {
            ui.separator();
            ui.label(format!("文本编码 · {}", doc.book.encoding));
            ui.horizontal_wrapped(|ui| {
                for label in ["自动", "UTF-8", "GB18030", "Big5"] {
                    if ui
                        .selectable_value(&mut self.encoding, label.to_owned(), label)
                        .changed()
                    {
                        self.load(ui.ctx());
                        ui.close();
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, Rect, vec2};

    #[test]
    fn progress_drag_previews_without_moving_until_release_and_esc_cancels() {
        let doc = Content::new(flow::Book {
            blocks: vec![flow::Block {
                text: "paragraph".repeat(80),
                ..Default::default()
            }],
            ..Default::default()
        })
        .unwrap();
        let mut tab = TextTab::new(8, PathBuf::from("sample.txt"));
        let popup = Id::unique(("progress-preview", tab.id));
        let ctx = egui::Context::default();
        let draw = |tab: &mut TextTab, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 480.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.add_space(300.);
                        ui.horizontal(|ui| {
                            ui.add_space(250.);
                            tab.progress_popup(ui, &doc);
                        });
                    });
                },
            );
            out.textures_delta.clear();
            out
        };
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for cancel in [true, false] {
            let frame = draw(&mut tab, vec![]);
            let button = frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "0.0%" => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .unwrap();
            draw(
                &mut tab,
                vec![Event::PointerMoved(button), pointer(button, true)],
            );
            draw(&mut tab, vec![pointer(button, false)]);
            draw(&mut tab, vec![]);
            let panel = egui::AreaState::load(&ctx, popup).unwrap().rect();
            let start = panel.left_top() + vec2(20., 16.);
            let end = start + vec2(170., 0.);
            draw(
                &mut tab,
                vec![Event::PointerMoved(start), pointer(start, true)],
            );
            draw(&mut tab, vec![Event::PointerMoved(end)]);
            assert!(tab.preview_percent > 50.);
            assert_eq!(tab.canvas.top, Pos::default());
            assert!(tab.back.is_empty());
            if cancel {
                draw(
                    &mut tab,
                    vec![Event::Key {
                        key: Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
            draw(&mut tab, vec![pointer(end, false)]);
            if cancel {
                assert!(tab.back.is_empty());
                assert_eq!(tab.canvas.top, Pos::default());
            } else {
                assert_eq!(tab.canvas.top, doc.at(tab.preview_percent / 100.));
                tab.navigate(false);
                assert_eq!(tab.canvas.top, Pos::default());
            }
        }
    }
}
