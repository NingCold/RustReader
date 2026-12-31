//! Application menus and document tabs share a single, flat header.
use super::*;
mod glyphs;
mod tab_strip;
mod window;
use glyphs::{Glyph, icon_button, icon_menu};

const BAR_HEIGHT: f32 = 48.;

struct BarColors {
    background: egui::Color32,
    tab: egui::Color32,
    hover: egui::Color32,
    ink: egui::Color32,
    secondary: egui::Color32,
    separator: egui::Color32,
    focus: egui::Color32,
}

impl BarColors {
    fn for_ui(ui: &egui::Ui) -> Self {
        use egui::Color32;
        if ui.visuals().dark_mode {
            let tab = Color32::from_rgb(72, 83, 91);
            Self {
                background: Color32::from_rgb(27, 32, 36),
                tab,
                hover: Color32::from_rgb(64, 75, 83),
                ink: Color32::from_rgb(249, 249, 246),
                secondary: Color32::from_rgb(222, 228, 231),
                separator: tab,
                focus: Color32::from_rgb(187, 214, 237),
            }
        } else {
            Self {
                background: Color32::from_rgb(240, 241, 242),
                tab: appearance::surface(ui),
                hover: ui.visuals().widgets.hovered.weak_bg_fill,
                ink: appearance::ink(ui),
                secondary: appearance::muted(ui),
                separator: Color32::from_rgb(201, 205, 208),
                focus: appearance::accent(ui),
            }
        }
    }
}

fn shortcut<'a>(ui: &egui::Ui, label: &'a str, keys: &'a str) -> egui::Button<'a> {
    egui::Button::new(label).right_text(egui::RichText::new(keys).color(appearance::muted(ui)))
}

enum DocumentAction {
    Home,
    Choose,
    Open(PathBuf),
    Close(usize),
    Activate(usize),
    Move(usize, usize),
    CloseOthers(usize),
    CloseRight(usize),
    Reopen,
    Reveal(usize),
    CopyPath(usize),
}

impl RustReaderApp {
    pub(in crate::app) fn document_header(&mut self, ui: &mut egui::Ui) {
        let fill = BarColors::for_ui(ui).background;
        egui::Panel::top("document-header")
            .exact_size(BAR_HEIGHT)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(fill))
            .show(ui, |ui| self.header(ui));
        if let Some(error) = &self.tab_session.file_error {
            let dismissed = egui::Panel::top("tab-file-error")
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                        ui.button("关闭提示").clicked()
                    })
                    .inner
                })
                .inner;
            if dismissed {
                self.tab_session.file_error = None;
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        let mut tools = ui.max_rect();
        if cfg!(windows) && !self.fullscreen {
            // Register the caption first: subsequently added controls win hit-testing.
            window::caption_drag(ui, tools);
            let buttons = tools
                .split_left_right_at_x(tools.right() - window::BUTTONS_WIDTH)
                .1;
            window::caption_buttons(ui, buttons);
            tools.max.x = buttons.left();
        }
        tools.min.x += 12.;
        let mut tools_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(tools)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        {
            let ui = &mut tools_ui;
            ui.spacing_mut().item_spacing.x = 2.;
            appearance::app_mark(ui, 28.);
            ui.add_space(7.);
            let menu = icon_menu(ui, Glyph::Menu, "菜单", |ui| {
                ui.set_width(252.);
                let max_height = (ui.ctx().content_rect().height() - BAR_HEIGHT - 12.).max(100.);
                egui::ScrollArea::vertical()
                    .id_salt("file-menu-scroll")
                    .max_height(max_height)
                    .show(ui, |ui| action = self.file_menu(ui));
            });
            if self.focus_toolbar {
                menu.request_focus();
                self.focus_toolbar = false;
            }
            self.settings_menu(ui);

            let (gap, _) = ui.allocate_exact_size(Vec2::new(16., 18.), egui::Sense::hover());
            ui.painter().vline(
                gap.center().x,
                gap.y_range(),
                egui::Stroke::new(1., BarColors::for_ui(ui).separator),
            );
            if glyphs::home_button(ui, self.active.is_none()).clicked() {
                action = Some(DocumentAction::Home);
            }
            if !self.tabs.is_empty() {
                if let Some(selected) = tab_strip::show(
                    ui,
                    &self.tabs,
                    self.active,
                    self.reveal_tab,
                    self.tab_session.can_reopen(),
                ) {
                    action = Some(selected);
                }
                if ui
                    .add_enabled_ui(self.dialog.is_none(), |ui| {
                        icon_button(ui, Glyph::Plus, "打开文件 · Ctrl+O", Vec2::splat(32.))
                    })
                    .inner
                    .clicked()
                {
                    action = Some(DocumentAction::Choose);
                }
            }
        }
        self.reveal_tab = false;
        match action {
            Some(DocumentAction::Home) => self.show_home(),
            Some(DocumentAction::Choose) => self.choose(Picker::Files, ui.ctx()),
            Some(DocumentAction::Open(path)) => self.open(path),
            Some(DocumentAction::Activate(index)) => self.activate(index),
            Some(DocumentAction::Close(index)) => self.close(index),
            Some(DocumentAction::CloseOthers(i)) => self.close_group(i, false),
            Some(DocumentAction::CloseRight(i)) => self.close_group(i, true),
            Some(DocumentAction::Move(from, to)) => self.move_tab(from, to),
            Some(DocumentAction::Reopen) => self.reopen_tab(),
            Some(DocumentAction::Reveal(i)) => self.tab_session.reveal_path(self.tabs[i].path()),
            Some(DocumentAction::CopyPath(i)) => {
                self.tab_session.copy_path(ui.ctx(), self.tabs[i].path())
            }
            None => {}
        }
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) -> Option<DocumentAction> {
        use DocumentAction::*;
        let mut action = None;
        ui.spacing_mut().item_spacing.y = 2.;
        if ui
            .add_enabled(self.dialog.is_none(), shortcut(ui, "打开文件…", "Ctrl+O"))
            .clicked()
        {
            action = Some(Choose);
            ui.close();
        }
        if ui.button("新建窗口").clicked() {
            self.tab_session.file_error = std::env::current_exe()
                .and_then(|exe| std::process::Command::new(exe).arg("--new-window").spawn())
                .err()
                .map(|error| format!("无法新建窗口：{error}"));
            ui.close();
        }
        if ui
            .add_enabled(!self.unavailable, shortcut(ui, "创建与合并 PDF…", "Ctrl+N"))
            .clicked()
        {
            self.creation.open();
            ui.close();
        }
        if ui
            .add_enabled(
                self.tab_session.can_reopen(),
                shortcut(ui, "重新打开关闭的标签", "Ctrl+Shift+T"),
            )
            .clicked()
        {
            action = Some(Reopen);
            ui.close();
        }
        ui.add_enabled_ui(self.library.recent().len() > 0, |ui| {
            ui.menu_button("阅读记录", |ui| {
                for (path, _) in self.library.recent() {
                    let label = path.file_name().unwrap_or_default().to_string_lossy();
                    if ui
                        .add(egui::Button::new(label).truncate())
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        action = Some(Open(path.clone()));
                        ui.close();
                    }
                }
            });
        });
        if let Some(i) = self.active {
            ui.separator();
            let path = self.tabs[i].path().to_owned();
            let favorite = self.library.personal().favorites.contains(&path);
            if ui
                .add_enabled(
                    self.storage_loaded,
                    egui::Button::new(if favorite {
                        "取消收藏"
                    } else {
                        "加入收藏"
                    }),
                )
                .clicked()
            {
                self.set_favorite(path, !favorite);
                ui.close();
            }
            if let Some(tab) = self.tabs[i].pdf_mut() {
                for (copy, label, keys) in [
                    (false, "保存", "Ctrl+S"),
                    (true, "另存副本…", "Ctrl+Shift+S"),
                ] {
                    if ui
                        .add_enabled(tab.can_request_save(), shortcut(ui, label, keys))
                        .clicked()
                    {
                        tab.request_save(copy);
                        ui.close();
                    }
                }
                let (undo, redo) = tab.history_available();
                for (enabled, cmd, label, keys) in [
                    (undo, Command::Undo, "撤销", "Ctrl+Z"),
                    (redo, Command::Redo, "重做", "Ctrl+Y"),
                ] {
                    if ui.add_enabled(enabled, shortcut(ui, label, keys)).clicked() {
                        tab.command(cmd, ui.ctx());
                        ui.close();
                    }
                }
                tab.copy_menu(ui);
                ui.separator();
                for (cmd, button) in [
                    (Command::Print, shortcut(ui, "打印…", "Ctrl+P")),
                    (Command::Export, egui::Button::new("导出…")),
                ] {
                    if ui
                        .add_enabled(tab.can_start_document_job(), button)
                        .clicked()
                    {
                        tab.command(cmd, ui.ctx());
                        ui.close();
                    }
                }
                tab.certificate_menu(ui);
                tab.ocr_menu(ui);
            } else if ui.add(shortcut(ui, "查找文字", "Ctrl+F")).clicked() {
                self.dispatch(Command::Find, ui.ctx());
                ui.close();
            }
            ui.separator();
            if ui.button("文档信息").clicked() {
                self.info_open = true;
                ui.close();
            }
            if let Some(tab) = self.tabs[i].pdf_mut()
                && ui
                    .add_enabled(!tab.edit_busy(), egui::Button::new("重新加载…"))
                    .clicked()
            {
                tab.reload_confirmation();
                ui.close();
            }
            if ui.add(shortcut(ui, "关闭当前标签", "Ctrl+W")).clicked() {
                action = Some(Close(i));
                ui.close();
            }
        }
        ui.separator();
        if ui.button("恢复本地草稿…").clicked() {
            self.show_recovery();
            ui.close();
        }
        if ui
            .add_enabled(self.storage_loaded, egui::Button::new("重试保存阅读记录"))
            .clicked()
        {
            self.remember();
            self.flush_reading();
            ui.close();
        }
        action
    }

    fn settings_menu(&mut self, ui: &mut egui::Ui) {
        icon_menu(ui, Glyph::Settings, "设置", |ui| {
            if let Some(tab) = self
                .active
                .and_then(|i| self.tabs[i].pdf_mut())
                .filter(|t| t.opened)
            {
                ui.menu_button("阅读设置", |ui| tab.reading_settings(ui));
            }
            ui.menu_button("界面主题", |ui| {
                for (value, label) in [("system", "跟随系统"), ("light", "浅色"), ("dark", "深色")]
                {
                    if ui
                        .selectable_label(self.library.theme == value, label)
                        .clicked()
                    {
                        if self.library.theme != value {
                            self.library.theme = value.into();
                            self.history.pending.theme(value);
                            appearance::set_theme(ui.ctx(), value);
                            self.dirty_since = Some(Instant::now());
                        }
                        ui.close();
                    }
                }
            });
            if ui.button("界面字体…").clicked() {
                self.font_settings.open = true;
                ui.close();
            }
            if ui.add(shortcut(ui, "沉浸全屏", "F11")).clicked() {
                self.dispatch(Command::Fullscreen, ui.ctx());
                ui.close();
            }
            if ui.add(shortcut(ui, "快捷键帮助", "F1")).clicked() {
                self.help_open = true;
                ui.close();
            }
        });
    }
}

#[cfg(test)]
mod palette_tests {
    use super::*;

    #[test]
    fn light_chrome_sits_just_below_the_canvas_and_controls_remain_legible() {
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let luminance = |color: egui::Color32| {
            let c = egui::Rgba::from(color);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
        };
        for theme in [egui::ThemePreference::Light, egui::ThemePreference::Dark] {
            ctx.set_theme(theme);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let colors = BarColors::for_ui(ui);
                if !ui.visuals().dark_mode {
                    let chrome = luminance(colors.background);
                    let canvas = luminance(appearance::canvas(ui));
                    assert!(chrome < canvas && canvas - chrome < 0.1);
                    assert!(canvas <= luminance(appearance::surface(ui)));
                }
                assert_ne!(colors.tab, colors.background);
                for background in [colors.background, colors.tab, colors.hover] {
                    let bg = luminance(background);
                    for color in [colors.ink, colors.secondary] {
                        let fg = luminance(color);
                        let contrast = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
                        assert!(contrast >= 4.5, "{theme:?}: {color:?} on {background:?}");
                    }
                }
            });
            output.textures_delta.clear();
        }
    }
}
