//! A single page address even when the navigation panel is closed.
use super::*;
use egui::{Ui, vec2};
pub(super) struct PdfDock {
    pub width: f32,
    pub sidebar: bool,
    pub tools: bool,
    pub bookmark: Option<bool>,
    pub reveal: bool,
    pub toggle: bool,
}

impl PdfDock {
    pub(super) fn show(&mut self, ui: &mut Ui, tab: &mut ReaderTab, controls: &mut ReadingUi) {
        egui::Frame::new()
            .fill(appearance::surface(ui))
            .corner_radius(14.)
            .shadow(egui::epaint::Shadow {
                offset: [0, 2],
                blur: 12,
                spread: 1,
                color: egui::Color32::from_black_alpha(if ui.visuals().dark_mode {
                    92
                } else {
                    32
                }),
            })
            .inner_margin(egui::Margin::symmetric(7, 4))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(3., 2.);
                ui.spacing_mut().button_padding.x = if self.width < 470. { 5. } else { 7. };
                ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                let organize = tab.edit.mode == WorkspaceMode::Organize;
                let stacked = self.width < 650. && !organize;
                ui.horizontal(|ui| {
                    grip(ui);
                    if !organize {
                        self.navigation(ui, tab);
                        if stacked
                            && self.width >= 465.
                            && let Some(status) = tab.reading_status()
                        {
                            ui.label(status);
                        }
                    }
                    if !stacked {
                        self.actions(ui, tab, controls);
                    }
                });
                if stacked {
                    ui.horizontal(|ui| self.actions(ui, tab, controls));
                }
            });
    }
    fn navigation(&mut self, ui: &mut Ui, tab: &mut ReaderTab) {
        if tab.can_go_back() && ui.button("←").on_hover_text("返回原处 · Alt+←").clicked()
        {
            tab.command(Command::Back, ui.ctx());
        }
        if ui
            .selectable_label(self.sidebar, "目录")
            .on_hover_text("导航 · F9")
            .clicked()
        {
            tab.view.sidebar_open = self.sidebar;
            tab.command(Command::Sidebar, ui.ctx());
            self.reveal = true;
        }
        ui.allocate_ui_with_layout(
            vec2(178., 32.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(178.);
                tab.page_navigation(ui);
            },
        );
    }
    fn actions(&mut self, ui: &mut Ui, tab: &mut ReaderTab, controls: &mut ReadingUi) {
        if tab.edit.mode != WorkspaceMode::Organize {
            if self.width >= 752. || (525. ..650.).contains(&self.width) {
                tab.zoom_controls(ui);
                fit_buttons(ui, tab);
            } else {
                ui.menu_button("缩放", |ui| {
                    ui.horizontal(|ui| tab.zoom_controls(ui));
                    ui.horizontal(|ui| fit_buttons(ui, tab));
                });
            }
            appearance::divider(ui);
            self.toggle =
                bookmark_button(ui, self.bookmark.unwrap_or(false), self.bookmark.is_some());
            if self.width < 395. {
                ui.menu_button("…", |ui| self.quick_tools(ui, tab));
            } else {
                self.quick_tools(ui, tab);
            }
            appearance::divider(ui);
        }
        tab.mode_picker(ui);
        controls.pin(ui);
    }
    fn quick_tools(&mut self, ui: &mut Ui, tab: &mut ReaderTab) {
        for (kind, label) in [(ToolView::Notes, "笔记"), (ToolView::Search, "搜索")] {
            // Very wide canvases can still accommodate the inline PDF query.
            if kind == ToolView::Search && self.width >= 970. {
                self.reveal |= tab.dock_search(ui, 140.);
                continue;
            }
            let active = self.tools && tab.view.tools == kind;
            if ui.selectable_label(active, label).clicked() {
                if active {
                    tab.hide_tools();
                } else if kind == ToolView::Search {
                    tab.command(Command::Find, ui.ctx());
                } else {
                    tab.show_tools(kind);
                }
                self.reveal = true;
                if self.width < 395. {
                    ui.close();
                }
            }
        }
    }
}
fn fit_buttons(ui: &mut Ui, tab: &mut ReaderTab) {
    for (label, mode, cmd) in [
        ("适宽", FitMode::Width, Command::FitWidth),
        ("整页", FitMode::Page, Command::FitPage),
    ] {
        if ui.selectable_label(tab.view.fit == mode, label).clicked() {
            tab.command(cmd, ui.ctx());
        }
    }
}
fn grip(ui: &mut Ui) {
    let (grip, r) = ui.allocate_exact_size(vec2(14., 28.), egui::Sense::hover());
    for x in [-2., 2.] {
        for y in [-5., 0., 5.] {
            ui.painter()
                .circle_filled(grip.center() + vec2(x, y), 1.1, appearance::muted(ui));
        }
    }
    r.on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text("拖动浮动工具栏");
}
