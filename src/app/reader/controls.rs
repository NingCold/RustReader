use super::canvas::paint_texture;
use super::*;

#[derive(Clone, Copy)]
enum ControlIcon {
    Previous,
    Next,
    ZoomOut,
    ZoomIn,
    Search,
}

fn icon_action(ui: &mut egui::Ui, icon: ControlIcon, name: &str, enabled: bool) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        let r = ui.add(
            egui::Button::new(())
                .min_size(Vec2::splat(30.))
                .frame_when_inactive(false),
        );
        let center = r.rect.center();
        let stroke = egui::Stroke::new(1.6, ui.style().interact(&r).fg_stroke.color);
        let point = |x, y| center + egui::vec2(x, y);
        match icon {
            ControlIcon::Search => {
                // Align the lens, not the bounds of the lens plus its light
                // diagonal handle, with the middle of the text line.
                ui.painter().circle_stroke(point(-1.5, 0.), 5.1, stroke);
                ui.painter()
                    .line_segment([point(2.2, 3.7), point(6.6, 8.1)], stroke);
            }
            ControlIcon::ZoomIn | ControlIcon::ZoomOut => {
                ui.painter()
                    .line_segment([point(-5., 0.), point(5., 0.)], stroke);
                if matches!(icon, ControlIcon::ZoomIn) {
                    ui.painter()
                        .line_segment([point(0., -5.), point(0., 5.)], stroke);
                }
            }
            ControlIcon::Previous | ControlIcon::Next => {
                let x = if matches!(icon, ControlIcon::Next) {
                    2.5
                } else {
                    -2.5
                };
                ui.painter().add(egui::Shape::line(
                    vec![point(-x, -4.5), point(x, 0.), point(-x, 4.5)],
                    stroke,
                ));
            }
        }
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
        r.on_hover_text(name)
    })
    .inner
}

const SEARCH_MODE_WIDTH: f32 = 25.;

#[derive(Clone, Copy)]
enum SearchMode {
    Case,
    Word,
    Regex,
}

fn search_mode_button(ui: &mut egui::Ui, mode: SearchMode, active: &mut bool) -> bool {
    let (name, symbol) = match mode {
        SearchMode::Case => ("区分大小写", "Aa"),
        SearchMode::Word => ("全词匹配", "ab"),
        SearchMode::Regex => ("使用正则表达式", ".*"),
    };
    let (rect, mut r) = ui.allocate_exact_size(egui::vec2(SEARCH_MODE_WIDTH, 28.), Sense::click());
    if r.clicked() {
        *active = !*active;
        r.mark_changed();
    }
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *active, name)
    });
    let rect = rect.shrink(1.);
    let face = if *active {
        appearance::accent(ui)
    } else {
        appearance::ink(ui)
    };
    if *active || r.hovered() {
        let fill = if *active {
            appearance::selected(ui)
        } else {
            ui.visuals().widgets.hovered.weak_bg_fill
        };
        ui.painter().rect_filled(rect, 4., fill);
    }
    if r.has_focus() {
        ui.painter().rect_stroke(
            rect,
            4.,
            egui::Stroke::new(1., appearance::accent(ui)),
            egui::StrokeKind::Inside,
        );
    }
    let c = rect.center();
    let word = matches!(mode, SearchMode::Word);
    ui.painter().text(
        c - egui::vec2(0., if word { 2. } else { 0. }),
        Align2::CENTER_CENTER,
        symbol,
        egui::FontId::proportional(14.),
        face,
    );
    if word {
        let stroke = egui::Stroke::new(1.2, face);
        ui.painter().add(egui::Shape::line(
            vec![
                c + egui::vec2(-7., 5.),
                c + egui::vec2(-7., 7.),
                c + egui::vec2(7., 7.),
                c + egui::vec2(7., 5.),
            ],
            stroke,
        ));
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(name)
        .changed()
}

impl ReaderTab {
    pub(in crate::app) fn reading_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("阅读方式").strong());
        if ui
            .selectable_label(self.view.mode == ReadingMode::Scroll, "连续滚动")
            .clicked()
        {
            self.change_mode(ReadingMode::Scroll, self.view.layout);
            ui.close();
        }
        if ui
            .selectable_label(self.view.mode == ReadingMode::Paginated, "翻页阅读")
            .clicked()
        {
            self.change_mode(ReadingMode::Paginated, self.view.layout);
            ui.close();
        }
        if self.view.mode == ReadingMode::Paginated {
            ui.separator();
            ui.label("页面布局");
            for (layout, label) in [(PageLayout::Single, "单页"), (PageLayout::Double, "双页")]
            {
                if ui
                    .selectable_label(self.view.layout == layout, label)
                    .clicked()
                {
                    self.change_mode(self.view.mode, layout);
                    ui.close();
                }
            }
            if self.view.layout == PageLayout::Double
                && ui.checkbox(&mut self.view.cover, "封面单独显示").changed()
            {
                self.pending_anchor = Some(self.anchor().into());
            }
        }
        ui.separator();
        for (label, command) in [
            ("适合整页  Ctrl+0", Command::FitPage),
            ("实际大小  Ctrl+1", Command::ActualSize),
            ("适合宽度  Ctrl+2", Command::FitWidth),
            ("顺时针旋转视图  Ctrl+]", Command::Rotate(1)),
            ("逆时针旋转视图  Ctrl+[", Command::Rotate(-1)),
            ("手形工具  H", Command::Hand),
            ("文字选择  V", Command::Text),
        ] {
            if ui.button(label).clicked() {
                self.command(command, ui.ctx());
                ui.close();
            }
        }
        self.numbering_settings(ui);
    }
    pub(in crate::app) fn copy_menu(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                self.copy_allowed
                    && (self.selection.is_some() || self.select_all)
                    && self.copying.is_none(),
                egui::Button::new("复制所选文字  Ctrl+C"),
            )
            .clicked()
        {
            self.copy(ui.ctx());
            ui.close();
        }
    }
    pub(in crate::app) fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        if icon_action(ui, ControlIcon::ZoomOut, "缩小", true).clicked() {
            self.manual_zoom(self.scale / 1.2);
        }
        let mut percentage = (self.scale / BASE_SCALE * 100.0).round();
        if ui
            .add(
                egui::DragValue::new(&mut percentage)
                    .range(1.0..=400.0)
                    .clamp_existing_to_range(false)
                    .suffix("%")
                    .speed(1.0),
            )
            .on_hover_text("双击输入比例；Ctrl+滚轮缩放")
            .changed()
        {
            self.manual_zoom(BASE_SCALE * percentage / 100.0);
        }
        if icon_action(ui, ControlIcon::ZoomIn, "放大", true).clicked() {
            self.manual_zoom(self.scale * 1.2);
        }
    }
    pub(in crate::app) fn reading_status(&self) -> Option<&'static str> {
        if !self.copy_allowed {
            Some("复制受限")
        } else if self
            .cache
            .get(&self.current_page)
            .is_some_and(|p| p.text.as_ref().is_ok_and(|t| t.glyphs.is_empty()))
        {
            Some("此页无文字层")
        } else {
            None
        }
    }
    pub(in crate::app) fn page_navigation(&mut self, ui: &mut egui::Ui) {
        let numbered = self.has_book_pages();
        let book = numbered && !self.numbering.file_mode;
        let total = format!("/ {}", self.pages.len());
        let secondary = if book { "书页" } else { &total };
        let font = egui::TextStyle::Body.resolve(ui.style());
        let secondary_width = ui
            .painter()
            .layout_no_wrap(secondary.to_owned(), font, appearance::muted(ui))
            .size()
            .x;
        let width = ui.available_width();
        let preferred_width = if book {
            58.
        } else {
            (self.pages.len().to_string().len() as f32 * 9. + 14.).clamp(34., 60.)
        };
        let field_width = preferred_width.min((width - 64. - secondary_width).max(32.));
        // Equal space beside the page readout keeps the number optically centred
        // even when the two arrows change enabled state or the digit count grows.
        let gap = ((width - 60. - field_width - 4. - secondary_width) / 2.).max(0.);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            if icon_action(ui, ControlIcon::Previous, "上一页", self.current_page > 0).clicked()
            {
                self.next_page(true);
            }
            ui.add_space(gap);
            if book {
                ui.label(egui::RichText::new(secondary).color(appearance::muted(ui)));
                ui.add_space(4.);
            }
            let mut page_font = egui::TextStyle::Heading.resolve(ui.style());
            page_font.size = 16.;
            let response = ui.add_sized(
                [field_width, 32.],
                egui::TextEdit::singleline(&mut self.page_input)
                    .id(egui::Id::unique(("page-number", self.id)))
                    .font(page_font)
                    .desired_width(field_width)
                    .align(Align2::CENTER_CENTER)
                    .hint_text("页码"),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::TextInput,
                    true,
                    if book { "书页" } else { "页码" },
                )
            });
            if self.focus_page {
                self.focus_page = false;
                response.request_focus();
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) {
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(self.page_input.chars().count()),
                        )));
                    state.store(ui.ctx(), response.id);
                }
            }
            if response.changed() {
                self.page_error = None;
            }
            if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let page = if book {
                    self.book_index(&self.page_input)
                } else {
                    page_index(&self.page_input, self.pages.len())
                };
                match page {
                    Ok(page) => self.go(page, true),
                    Err(e) => self.page_error = Some(e),
                }
            } else if response.lost_focus() {
                self.page_error = None;
                self.refresh_page_input();
            }
            if !book {
                ui.add_space(4.);
                ui.label(egui::RichText::new(secondary).color(appearance::muted(ui)));
            }
            ui.add_space(gap);
            if icon_action(
                ui,
                ControlIcon::Next,
                "下一页",
                self.current_page + 1 < self.pages.len(),
            )
            .clicked()
            {
                self.next_page(false);
            }
        });
        if numbered {
            let switch = if book {
                format!("文件页 {} / {}", self.current_page + 1, self.pages.len())
            } else {
                format!(
                    "书页 {}",
                    self.book_name(self.current_page).as_deref().unwrap_or("—")
                )
            };
            if ui
                .vertical_centered(|ui| {
                    ui.add(
                        egui::Button::new(egui::RichText::new(switch).color(appearance::muted(ui)))
                            .truncate()
                            .frame_when_inactive(false),
                    )
                    .on_hover_text(if book {
                        "改按文件页跳转"
                    } else {
                        "改按书页跳转"
                    })
                    .clicked()
                })
                .inner
            {
                self.numbering.file_mode = !self.numbering.file_mode;
                self.page_error = None;
                self.refresh_page_input();
                self.focus_page = true;
            }
        }
        if let Some(error) = &self.page_error {
            ui.add(
                egui::Label::new(egui::RichText::new(error).color(ui.visuals().error_fg_color))
                    .truncate(),
            )
            .on_hover_text(error);
        }
    }
    pub(in crate::app) fn page_control_active(&self) -> bool {
        self.focus_page || self.page_error.is_some()
    }
    pub(in crate::app) fn select_navigation(&mut self, kind: SidebarView) {
        self.auto_pages = false;
        if kind != SidebarView::Pages {
            self.clear_thumbnail_selection();
        }
        self.view.sidebar = kind;
        self.reveal_page = true;
        self.outline_nav.reveal = true;
        self.prefer_tools = false;
    }
    pub(in crate::app) fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        marks: Option<&mut crate::storage::PersonalMarks>,
    ) {
        if self.selected_sidebar_page().is_some() {
            egui::Panel::bottom(("nav-footer", self.id))
                .exact_size(ui.spacing().interact_size.y + 14.)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 7)))
                .show(ui, |ui| self.sidebar_delete_button(ui));
        }
        let (clicked, collapse) = panel_switch::navigation(ui, self.view.sidebar);
        match self.view.sidebar {
            SidebarView::Outline | SidebarView::Search => self.outline_ui(ui),
            SidebarView::Pages => self.pages_ui(ui),
            SidebarView::Bookmarks => match marks {
                Some(marks) => self.bookmarks_ui(ui, marks),
                None => {
                    ui.label("无法读取个人书签");
                }
            },
        }
        if collapse {
            self.view.sidebar_open = false;
            self.clear_thumbnail_selection();
            ui.ctx().request_repaint();
        } else if let Some(kind) = clicked {
            self.select_navigation(kind);
            ui.ctx().request_repaint();
        }
    }

    pub(in crate::app) fn tools_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        marks: Option<&mut crate::storage::PersonalMarks>,
    ) {
        let (clicked, collapse) = panel_switch::tools(ui, self.view.tools);
        match self.view.tools {
            ToolView::Search => self.search_ui(ui),
            ToolView::Notes => {
                if let Some(marks) = marks {
                    self.notes_ui(ui, marks);
                } else {
                    ui.label("无法读取个人笔记");
                }
            }
            ToolView::Annotations => {
                self.ensure_editor();
                self.document_tools(ui);
            }
        }
        if collapse {
            self.hide_tools();
            ui.ctx().request_repaint();
        } else if let Some(kind) = clicked {
            self.show_tools(kind);
            self.search.focus_sidebar = kind == ToolView::Search;
            ui.ctx().request_repaint();
        }
    }

    fn pages_ui(&mut self, ui: &mut egui::Ui) {
        let mut plan = Vec::new();
        let mut target = None;
        let row_height = 180.0;
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("thumbs", self.id))
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.reveal_page) {
            area = area.vertical_scroll_offset(
                self.current_page.saturating_sub(1) as f32
                    * (row_height + ui.spacing().item_spacing.y),
            );
        }
        area.show_rows(ui, row_height, self.pages.len(), |ui, rows| {
            for page in rows {
                let selected = page == self.current_page;
                let size = reading::rotated_size(self.pages[page], self.view.rotation);
                let factor = (136.0 / size.height).min((ui.available_width() - 24.0) / size.width);
                let display = Vec2::new(size.width * factor, size.height * factor);
                let (_, cell) = ui.allocate_space(Vec2::new(ui.available_width(), row_height));
                let response =
                    ui.interact(cell, Self::page_thumbnail_id(self.id, page), Sense::click());
                let paper =
                    Rect::from_center_size(Pos2::new(cell.center().x, cell.top() + 74.0), display);
                if selected || response.hovered() {
                    let fill = if selected {
                        appearance::selected(ui)
                    } else {
                        appearance::chrome(ui)
                    };
                    ui.painter().rect_filled(cell.shrink(1.), 8., fill);
                }
                if response.has_focus() {
                    ui.painter().rect_stroke(
                        cell.shrink(1.),
                        8.,
                        egui::Stroke::new(1.5, appearance::accent(ui)),
                        egui::StrokeKind::Inside,
                    );
                }
                ui.painter().rect_filled(paper, 0.0, Color32::WHITE);
                if let Some(cached) = self.thumbnails.get_mut(&page) {
                    cached.touched = self.frame;
                    paint_texture(ui, cached.texture.id(), paper, self.view.rotation);
                } else if self.thumb_failures.contains_key(&page) {
                    ui.painter().text(
                        paper.center(),
                        Align2::CENTER_CENTER,
                        "点击重试",
                        egui::FontId::proportional(13.0),
                        Color32::DARK_GRAY,
                    );
                } else {
                    plan.push(RenderKey { page, width: 200 });
                }
                ui.painter().rect_stroke(
                    paper,
                    0.0,
                    egui::Stroke::new(1.0, appearance::border(ui)),
                    egui::StrokeKind::Outside,
                );
                ui.painter().text(
                    Pos2::new(cell.center().x, cell.bottom() - 16.0),
                    Align2::CENTER_CENTER,
                    format!(
                        "{}{}",
                        self.reading_page_caption(page),
                        if selected { " · 当前" } else { "" }
                    ),
                    egui::FontId::proportional(14.0),
                    if selected {
                        appearance::accent(ui)
                    } else {
                        appearance::ink(ui)
                    },
                );
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        true,
                        selected,
                        format!("第 {} 页缩略图", page + 1),
                    )
                });
                if response.clicked() {
                    if self.thumb_failures.remove(&page).is_some() {
                        self.thumb_plan.clear();
                    } else {
                        self.focus_page_thumbnail(page, &response);
                        target = Some(page);
                    }
                }
            }
        });
        if plan != self.thumb_plan {
            self.worker.thumbnails(self.id, &plan);
            self.thumb_plan = plan;
        }
        if let Some(p) = target {
            self.go(p, true);
        }
    }
    pub(in crate::app) fn dock_search(&mut self, ui: &mut egui::Ui, width: f32) -> bool {
        self.search_field(ui, SearchField::Dock, width)
    }

    // Both editors share the query, not their text cursor, selection, or focus.
    fn search_field(&mut self, ui: &mut egui::Ui, field: SearchField, width: f32) -> bool {
        let sidebar = field == SearchField::Sidebar;
        let mode_width = if sidebar { 3. * SEARCH_MODE_WIDTH } else { 0. };
        let input_width = (width - 36. - mode_width).max(28.);
        let fill = ui
            .visuals()
            .text_edit_bg_color
            .unwrap_or_else(|| appearance::chrome(ui));
        let (submit, input, modes_changed) = egui::Frame::new()
            .fill(fill)
            .corner_radius(7.)
            .inner_margin(egui::Margin::symmetric(2, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    let submit = icon_action(
                        ui,
                        ControlIcon::Search,
                        if sidebar {
                            "提交搜索"
                        } else {
                            "搜索文档 · Ctrl+F"
                        },
                        true,
                    )
                    .clicked();
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut self.search.query)
                            .id(field.id(self.id))
                            .hint_text("搜索文档")
                            .align(Align2::LEFT_CENTER)
                            .frame(egui::Frame::NONE)
                            .desired_width(input_width)
                            .min_size(egui::vec2(input_width, ui.spacing().interact_size.y)),
                    );
                    let modes_changed = sidebar
                        && (search_mode_button(ui, SearchMode::Case, &mut self.search.case)
                            | search_mode_button(ui, SearchMode::Word, &mut self.search.word)
                            | search_mode_button(ui, SearchMode::Regex, &mut self.search.regex));
                    (submit, input, modes_changed)
                })
                .inner
            })
            .inner;
        input.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::TextInput,
                true,
                if sidebar {
                    "侧栏搜索文字"
                } else {
                    "搜索文字"
                },
            )
        });
        if modes_changed {
            self.start_search();
        } else if input.changed() && self.search.submitted != self.search.needle() {
            self.discard_search_results();
        }
        let focus_requested = sidebar && self.search.focus_sidebar;
        if focus_requested || submit {
            if sidebar {
                self.search.focus_sidebar = false;
            }
            input.request_focus();
            if focus_requested
                && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), input.id)
            {
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(self.search.query.chars().count()),
                    )));
                state.store(ui.ctx(), input.id);
            }
        }
        if submit && !self.search.needle().is_empty() {
            self.command(Command::SearchEnter(false), ui.ctx());
            return true;
        }
        false
    }

    fn search_ui(&mut self, ui: &mut egui::Ui) {
        self.search_field(ui, SearchField::Sidebar, ui.available_width());
        if let SearchStatus::Invalid(ref message) = self.search.status {
            ui.colored_label(ui.visuals().error_fg_color, message);
            return;
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.search.matches.is_empty(),
                    egui::Button::new("上一处").frame_when_inactive(false),
                )
                .clicked()
            {
                self.find_result(true);
            }
            if ui
                .add_enabled(
                    !self.search.matches.is_empty(),
                    egui::Button::new("下一处").frame_when_inactive(false),
                )
                .clicked()
            {
                self.find_result(false);
            }
        });
        match self.search.status {
            SearchStatus::Idle | SearchStatus::Invalid(_) => {}
            SearchStatus::Running => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!(
                        "搜索 {}/{} 页",
                        self.search.scanned, self.search.total
                    ));
                    if ui.button("停止").clicked() {
                        self.stop_search();
                    }
                });
            }
            SearchStatus::Complete => {
                if self.search.matches.is_empty() {
                    if self.search.total > 0
                        && self.search.failed == 0
                        && self.search.without_text == self.search.total
                    {
                        ui.label("此文档没有可搜索的文字层。");
                        self.ocr_entry(ui, "识别扫描文字…");
                    } else if self.search.failed > 0 {
                        ui.label("部分页面搜索失败，当前没有匹配。");
                    } else {
                        ui.label("没有匹配结果。");
                    }
                }
            }
            SearchStatus::Stopped => {
                ui.label(format!(
                    "已停止 · 搜索了 {} 页，结果未完成",
                    self.search.scanned
                ));
            }
            SearchStatus::Limited => {
                ui.label("已达 10000 处，结果未完成；请缩小关键词。");
            }
        }
        if self.search.failed > 0 {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("{} 页文字提取失败；可重新搜索。", self.search.failed),
            );
        }
        if !self.search.matches.is_empty() {
            ui.label(
                egui::RichText::new(format!(
                    "第 {} / {} 处",
                    self.search.active.map_or(0, |i| i + 1),
                    self.search.matches.len()
                ))
                .color(appearance::muted(ui)),
            );
        }
        let mut target = None;
        egui::ScrollArea::vertical()
            .id_salt(("search-results", self.id))
            .auto_shrink([false, false])
            .show_rows(ui, 80.0, self.search.matches.len(), |ui, rows| {
                for index in rows {
                    let result = &self.search.matches[index];
                    let active = self.search.active == Some(index);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        &format!("{}\n", self.reading_page_caption(result.page)),
                        0.,
                        egui::TextFormat::simple(
                            egui::FontId::proportional(14.),
                            if active {
                                appearance::accent(ui)
                            } else {
                                appearance::muted(ui)
                            },
                        ),
                    );
                    job.append(
                        &result.excerpt,
                        0.,
                        egui::TextFormat::simple(
                            egui::FontId::proportional(14.),
                            appearance::ink(ui),
                        ),
                    );
                    job.wrap.max_width = (ui.available_width() - 24.).max(40.);
                    job.wrap.max_rows = 3;
                    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                    if ui
                        .add_sized(
                            [ui.available_width(), 80.0],
                            egui::Button::selectable(
                                active,
                                (egui::WidgetText::Galley(galley), egui::Atom::grow()),
                            )
                            .wrap(),
                        )
                        .clicked()
                    {
                        target = Some(index);
                    }
                }
            });
        if let Some(index) = target {
            self.show_result(index);
        }
    }
}
fn page_index(input: &str, count: usize) -> Result<usize, String> {
    input
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|p| *p > 0 && *p <= count)
        .map(|p| p - 1)
        .ok_or_else(|| format!("页码须在 1–{count} 之间。"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::reader::{interaction_tests::button, tests::tab};

    #[test]
    fn dock_search_centres_the_hint_and_query_with_the_magnifier() {
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            appearance::install(&ctx);
            let mut tab = tab();
            for (width, query) in [(112., ""), (112., "渡口"), (182., ""), (182., "PDF 23")] {
                tab.search.query = query.into();
                let mut input = egui::RawInput::default();
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(ppp);
                let mut out = ctx.run_ui(input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        tab.dock_search(ui, width);
                    });
                });
                out.textures_delta.clear();
                let shown = if query.is_empty() {
                    "搜索文档"
                } else {
                    query
                };
                let mut icon_y = None;
                let mut text_y = None;
                for clipped in out.shapes {
                    match clipped.shape {
                        egui::Shape::Circle(c) if (c.radius - 5.1).abs() < 0.01 => {
                            icon_y = Some(c.center.y);
                        }
                        egui::Shape::Text(t) if t.galley.text() == shown => {
                            text_y = Some(t.pos.y + t.galley.rect.center().y);
                        }
                        _ => {}
                    }
                }
                let offset_px = (text_y.expect("search text") - icon_y.expect("magnifier")) * ppp;
                assert!(
                    offset_px.abs() <= 1.,
                    "{shown}, {ppp}×: centres differ by {offset_px}px"
                );
            }
        }
    }

    #[test]
    fn right_tabs_restore_search_focus_without_changing_left_navigation() {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut t = tab();
        t.view.sidebar = SidebarView::Bookmarks;
        t.view.sidebar_open = true;
        t.show_tools(ToolView::Notes);
        t.search.query = "合同".into();
        let mut marks = crate::storage::PersonalMarks::default();
        let mut draw = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(202., 540.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| t.tools_sidebar(ui, Some(&mut marks)));
                },
            );
            out.textures_delta.clear();
            out
        };
        for title in ["搜索", "笔记", "搜索"] {
            let frame = draw(vec![]);
            let point = frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == title => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .unwrap();
            for e in [
                egui::Event::PointerMoved(point),
                button(point, true),
                button(point, false),
            ] {
                draw(vec![e]);
            }
            draw(vec![]);
            assert_eq!(
                ctx.memory(|m| m.has_focus(SearchField::Sidebar.id(1))),
                title == "搜索"
            );
        }
        assert_eq!(t.view.tools, ToolView::Search);
        assert!(t.view.sidebar_open);
        assert_eq!(t.view.sidebar, SidebarView::Bookmarks);
        assert_eq!(t.search.query, "合同");
        assert!(!t.dirty());
    }

    #[test]
    fn both_editors_share_the_query_and_sidebar_modes_fit_at_minimum_width() {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut tab = tab();
        tab.command(Command::Find, &ctx);
        let draw = |tab: &mut ReaderTab, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(205., 320.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        tab.search_field(ui, SearchField::Sidebar, 184.);
                        tab.dock_search(ui, 156.);
                    });
                },
            );
            out.textures_delta.clear();
            out
        };
        draw(&mut tab, vec![]);
        assert!(ctx.memory(|m| m.has_focus(SearchField::Sidebar.id(tab.id))));
        draw(&mut tab, vec![egui::Event::Text("水".into())]);
        assert_eq!(tab.search.query, "水");
        let out = draw(&mut tab, vec![]);
        let text_rects = |out: &egui::FullOutput, label: &str| {
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        let rect = t.galley.rect.translate(t.pos.to_vec2());
                        assert!(s.clip_rect.contains_rect(rect), "clipped {label}");
                        Some(rect)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(text_rects(&out, "水").len(), 2);
        for symbol in ["Aa", "ab", ".*"] {
            let button_pos = text_rects(&out, symbol)[0].center();
            for e in [
                egui::Event::PointerMoved(button_pos),
                button(button_pos, true),
                button(button_pos, false),
            ] {
                draw(&mut tab, vec![e]);
            }
        }
        assert!(tab.search.case && tab.search.word && tab.search.regex);
        assert_eq!(tab.search.generation, 3);
        ctx.memory_mut(|m| m.request_focus(SearchField::Dock.id(tab.id)));
        draw(&mut tab, vec![egui::Event::Text("1".into())]);
        assert!(tab.search.query.contains("1") && tab.search.query.chars().count() == 2);
        assert!(tab.search.status == SearchStatus::Idle && tab.keyboard_context(&ctx).1);
        let query = tab.search.query.clone();
        assert_eq!(text_rects(&draw(&mut tab, vec![]), &query).len(), 2);
    }

    #[test]
    fn invalid_regex_preserves_the_input_and_late_errors_do_not_overwrite_new_results() {
        let ctx = egui::Context::default();
        let mut tab = tab();
        tab.search.regex = true;
        tab.search.query = " ( ".into();
        tab.command(Command::SearchEnter(false), &ctx);
        assert_eq!(tab.search.submitted, " ( ");
        let invalid = |n| WorkerEvent::SearchInvalid {
            id: 1,
            generation: n,
            message: "正则表达式有误：缺少右括号".into(),
        };
        tab.handle(invalid(1), &ctx);
        assert!(matches!(tab.search.status, SearchStatus::Invalid(_)));
        assert!(tab.search.matches.is_empty() && tab.search.active.is_none());
        let mut out = ctx.run_ui(Default::default(), |ui| tab.search_ui(ui));
        out.textures_delta.clear();
        assert!(out.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("缺少右括号"))
        ));
        assert!(!out.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text()=="没有匹配结果。")
        ));
        assert_eq!(tab.search.query, " ( ");
        tab.search.query = " ".into();
        tab.command(Command::SearchEnter(false), &ctx);
        assert_eq!(tab.search.submitted, " ");
        tab.handle(invalid(1), &ctx);
        assert!(tab.search.status == SearchStatus::Running);
    }
    #[test]
    fn submitting_the_dock_field_opens_results_without_restarting_the_same_query() {
        let ctx = egui::Context::default();
        let mut t = tab();
        t.view.tools_open = false;
        t.command(Command::SearchEnter(false), &ctx);
        assert!(!t.view.tools_open);
        t.search.query = " 目标 ".into();
        t.command(Command::SearchEnter(false), &ctx);
        assert_eq!(t.view.tools, ToolView::Search);
        assert!(t.view.tools_open && t.search.status == SearchStatus::Running);
        assert_eq!(t.search.submitted, "目标");
        assert_eq!(t.search.generation, 1);
        t.command(Command::SearchEnter(false), &ctx);
        assert_eq!(t.search.generation, 1);
        t.command(Command::Escape, &ctx);
        assert!(t.search.status == SearchStatus::Stopped);
        t.command(Command::Escape, &ctx);
        assert!(!t.view.tools_open);
        // Stopped results may cover only part of the document. A fresh submit
        // must search the whole PDF instead of silently cycling through those.
        t.command(Command::SearchEnter(false), &ctx);
        assert_eq!(t.search.generation, 2);
        assert!(t.view.tools_open && t.search.status == SearchStatus::Running);
    }

    #[test]
    fn page_jump_focus_is_independent_of_sidebars_and_keeps_book_numbering() {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let mut tab = tab();
        tab.view.sidebar_open = false;
        tab.show_tools(ToolView::Notes);
        tab.view.book_start = Some(2);
        tab.refresh_page_input();
        tab.command(Command::GoTo, &ctx);
        assert!(tab.page_control_active());
        assert!(!tab.view.sidebar_open && tab.view.tools_open);
        let draw = |tab: &mut ReaderTab, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(165., 180.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tab.page_navigation(ui);
                    assert!(
                        ui.min_rect().width() <= 166.,
                        "page controls exceed dock: {:?}",
                        ui.min_rect()
                    );
                },
            );
            out.textures_delta.clear();
        };
        draw(&mut tab, vec![]);
        assert!(ctx.memory(|m| m.has_focus(egui::Id::unique(("page-number", tab.id)))));
        draw(&mut tab, vec![egui::Event::Text("1".into())]);
        draw(
            &mut tab,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: Some(egui::Key::Enter),
                modifiers: egui::Modifiers::NONE,
                repeat: false,
                pressed: true,
            }],
        );
        assert_eq!(tab.current_page, 2);
        assert!(!tab.page_control_active());
        assert!(!tab.view.sidebar_open && tab.view.tools_open);
    }

    #[test]
    fn physical_page_numbers_are_checked() {
        assert_eq!(page_index(" 12 ", 128), Ok(11));
        for value in ["0", "129", "-1", "", "abc", "1.5"] {
            assert!(page_index(value, 128).is_err());
        }
    }
}
