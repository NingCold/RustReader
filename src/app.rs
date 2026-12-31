//! Windows reading workspace. One PDF owner and independent document tabs.
mod appearance;
mod creation;
mod font_settings;
mod home;
#[cfg(windows)]
mod launch;
mod lifecycle;
mod picker;
mod reader;
mod reading_history;
mod recovery;
mod shortcuts;
mod tabs;
mod text;
use tabs::Tab;
mod workspace;
use crate::{
    pdf::worker::{PdfWorker, WorkerEvent},
    storage::{ReadingLibrary, StorageEvent, StorageWorker},
};
use eframe::egui::{self, Align2, Vec2};
use picker::{OpenDialog, Picker};
use reader::ReaderTab;
use shortcuts::Command;
use std::{
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
const CACHE_BUDGET: usize = 96 * 1024 * 1024;

pub fn run() -> eframe::Result {
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Starting RustReader");
    let mut args = std::env::args_os().skip(1).peekable();
    let new_window = args.next_if(|s| s == "--new-window").is_some();
    args.next_if(|s| s == "--");
    let paths: Vec<_> = args.map(PathBuf::from).collect();
    #[cfg(windows)]
    let registration = match launch::register(&paths, new_window) {
        Ok(None) => return Ok(()),
        Ok(Some(window)) => Some(window),
        Err(error) => {
            tracing::warn!(%error, "Cannot share window; opening locally");
            None
        }
    };
    let mut create = Some(move |cc: &eframe::CreationContext<'_>| {
        #[cfg(windows)]
        appearance::UiFonts::install_system_fallback(&cc.egui_ctx);
        let mut app = RustReaderApp::with_paths(cc, paths);
        #[cfg(windows)]
        if let Some(window) = registration {
            app.inbox = Some(window.listen(cc.egui_ctx.clone()));
        }
        app
    });

    // Try one backend before enumerating every GPU/API on hybrid laptops.
    // Never retry after the app (and its single PDF owner) has been created.
    let fast = cfg!(windows) && std::env::var_os("WGPU_BACKEND").is_none();
    let result = run_window(fast, &mut create);
    if fast && create.is_some() && matches!(result, Err(eframe::Error::Wgpu(_))) {
        tracing::warn!("OpenGL initialization failed; retrying automatic GPU selection");
        return run_window(false, &mut create);
    }
    result
}

fn run_window(
    fast: bool,
    create: &mut Option<impl FnOnce(&eframe::CreationContext<'_>) -> RustReaderApp>,
) -> eframe::Result {
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(appearance::app_icon())
            .with_decorations(!cfg!(windows))
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([640.0, 480.0]),
        renderer: eframe::Renderer::Wgpu,
        // On Windows we install the same system provider with native text masks.
        system_font_fallback: !cfg!(windows),
        ..Default::default()
    };
    if fast
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup
    {
        setup.instance_descriptor.backends = eframe::wgpu::Backends::GL;
    }
    eframe::run_native(
        "RustReader",
        options,
        Box::new(|cc| Ok(Box::new(create.take().expect("one root window")(cc)))),
    )
}
struct RustReaderApp {
    #[cfg(windows)]
    inbox: Option<launch::Inbox>,
    worker: PdfWorker,
    tabs: Vec<Tab>,
    tab_session: lifecycle::TabSession,
    shelf: home::Shelf,
    pending_notes: std::collections::BTreeMap<u64, String>,
    storage_ready: bool,
    // None displays Home; its open documents stay in tabs.
    active: Option<usize>,
    next_id: u64,
    dialog: Option<OpenDialog>,
    creation: creation::CreationUi,
    recovery: recovery::RecoveryUi,
    unavailable: bool,
    runtime_error: Option<String>,
    reveal_tab: bool,
    storage: StorageWorker,
    library: ReadingLibrary,
    font_settings: font_settings::FontSettings,
    history: reading_history::TabHistory,
    storage_loaded: bool,
    storage_error: Option<String>,
    dirty_since: Option<Instant>,
    fullscreen: bool,
    fullscreen_navigation: bool,
    tools_visible: bool,
    reading_ui: workspace::ReadingUi,
    dock_offset: Vec2,
    help_open: bool,
    info_open: bool,
    frame: u64,
    keyboard_frame: Option<u64>,
    focus_region: u8,
    focus_toolbar: bool,
    last_title: String,
    pending_close: Option<u64>,
    close_after_save: bool,
    exit_requested: bool,
    allow_exit: bool,
}
impl RustReaderApp {
    fn with_paths(
        cc: &eframe::CreationContext<'_>,
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        appearance::install(&cc.egui_ctx);
        let library = ReadingLibrary::default();
        let font_settings = font_settings::FontSettings::new(&cc.egui_ctx, &library);
        let mut app = Self {
            #[cfg(windows)]
            inbox: None,
            worker: PdfWorker::start(cc.egui_ctx.clone()),
            tabs: Vec::new(),
            tab_session: Default::default(),
            shelf: Default::default(),
            pending_notes: Default::default(),
            storage_ready: false,
            active: None,
            next_id: 0,
            dialog: None,
            creation: Default::default(),
            recovery: Default::default(),
            unavailable: false,
            runtime_error: None,
            reveal_tab: false,
            storage: StorageWorker::start(cc.egui_ctx.clone()),
            library,
            font_settings,
            history: Default::default(),
            storage_loaded: false,
            storage_error: None,
            dirty_since: None,
            fullscreen: false,
            fullscreen_navigation: false,
            tools_visible: false,
            reading_ui: Default::default(),
            dock_offset: Vec2::ZERO,
            help_open: false,
            info_open: false,
            frame: 0,
            keyboard_frame: None,
            focus_region: 2,
            focus_toolbar: false,
            last_title: String::new(),
            pending_close: None,
            close_after_save: false,
            exit_requested: false,
            allow_exit: false,
        };
        for path in paths {
            app.open(path);
        }
        app
    }
    fn open(&mut self, path: PathBuf) {
        // Keep legacy PDF keys (including relative CLI paths) intact. New
        // format records use the same absolute key as a folder scan.
        let path = if text::supports(&path) {
            std::path::absolute(&path).unwrap_or(path)
        } else {
            path
        };
        if self.shelf.busy_path(&path) {
            return;
        }
        self.tab_session.opened(&path);
        if let Some(index) = self.tabs.iter().position(|t| t.path() == path) {
            self.activate(index);
            return;
        }
        self.next_id += 1;
        let tab = if text::supports(&path) {
            Tab::Text(Box::new(text::TextTab::new(self.next_id, path)))
        } else {
            let mut pdf = ReaderTab::new(self.next_id, path, self.worker.requests());
            if self.unavailable {
                pdf.loading = false;
            }
            Tab::Pdf(Box::new(pdf))
        };
        self.tabs.push(tab);
        self.activate(self.tabs.len() - 1);
    }
    fn activate(&mut self, index: usize) {
        self.active = Some(index);
        self.reveal_tab = true;
        self.tabs[index].activate();
        if self.storage_loaded
            && self
                .history
                .observe(&mut self.tabs[index], &mut self.library, true)
        {
            self.dirty_since.get_or_insert_with(Instant::now);
        }
    }
    fn show_home(&mut self) {
        self.remember();
        self.reading_ui.reset();
        self.active = None;
        self.info_open = false;
    }
    fn remember(&mut self) {
        if !self.storage_loaded {
            return;
        }
        let controls_changed = self
            .history
            .pending
            .update_controls(&mut self.library, self.reading_ui.preferences);
        if self
            .history
            .observe_all(&mut self.tabs, self.active, &mut self.library)
            || controls_changed
        {
            self.dirty_since.get_or_insert_with(Instant::now);
        }
    }
    fn flush_reading(&mut self) {
        if self.storage_loaded {
            self.storage.save(std::mem::take(&mut self.history.pending));
            self.dirty_since = None;
        }
    }
    fn close_immediately(&mut self, index: usize) {
        self.remember();
        let closed_active = self.active == Some(index);
        let id = self.tabs[index].id();
        if self.tabs[index].pdf().is_some() {
            self.worker.requests().close(id);
        }
        self.pending_notes.remove(&id);
        self.history.forget(id);
        self.tab_session.closed(self.tabs.remove(index).path());
        self.active = if self.tabs.is_empty() {
            None
        } else {
            self.active.map(|active| {
                if closed_active && let Some(survivor) = self.tab_session.survivor(&self.tabs) {
                    return survivor;
                }
                active
                    .saturating_sub(usize::from(index <= active))
                    .min(self.tabs.len() - 1)
            })
        };
        if let Some(active) = self.active {
            if closed_active {
                self.activate(active);
            } else {
                self.tabs[active].activate();
            }
        }
        self.flush_reading();
    }
    fn poll(&mut self, context: &egui::Context) {
        self.poll_shelf(context);
        self.poll_recovery(context);
        if let Some(path) = self.creation.poll(context, &self.worker.requests()) {
            self.open(path);
        }
        while let Ok(event) = self.storage.events.try_recv() {
            self.storage_ready = true;
            match event {
                StorageEvent::Loaded(Ok(mut library)) => {
                    if let Some(theme) = self.history.pending.chosen_theme() {
                        library.theme = theme.to_owned();
                    }
                    if let Some(font) = self.history.pending.chosen_latin_font() {
                        library.latin_font = font.to_owned();
                    }
                    if let Some(font) = self.history.pending.chosen_chinese_font() {
                        library.chinese_font = font.to_owned();
                    }
                    if (library.latin_font.as_str(), library.chinese_font.as_str())
                        != (
                            self.library.latin_font.as_str(),
                            self.library.chinese_font.as_str(),
                        )
                    {
                        self.font_settings.apply(context, &library);
                    }
                    appearance::set_theme(context, &library.theme);
                    self.reading_ui.preferences = library.controls;
                    self.shelf.restore(library.shelf);
                    self.library = library;
                    self.storage_loaded = true;
                }
                StorageEvent::Loaded(Err(e)) | StorageEvent::Failed(e) => {
                    self.storage_error = Some(e)
                }
                StorageEvent::Saved => self.storage_error = None,
                StorageEvent::Relocated { from, to, result } => {
                    self.location_finished(context, from, to, result)
                }
            }
        }
        if !self.shelf.relocating() {
            self.storage
                .refresh_recent(&mut self.library, &self.history.pending);
        }
        while let Ok(event) = self.worker.events.try_recv() {
            if let WorkerEvent::Unavailable(message) = event {
                self.unavailable = true;
                for pdf in self.tabs.iter_mut().filter_map(Tab::pdf_mut) {
                    pdf.loading = false;
                }
                self.runtime_error = Some(message);
                continue;
            }
            if let Some(id) = event.document_id()
                && let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .filter_map(Tab::pdf_mut)
                    .find(|t| t.id == id)
            {
                tab.handle(event, context);
            }
        }
        for tab in self.tabs.iter_mut().filter_map(Tab::pdf_mut) {
            tab.poll_certificates();
            tab.poll_ocr();
            tab.poll_editor(context);
            tab.poll_output(context);
        }
        let extracted = self
            .tabs
            .iter_mut()
            .filter_map(Tab::pdf_mut)
            .filter_map(|t| t.edit.open_extracted.take())
            .collect::<Vec<_>>();
        let copies = self
            .tabs
            .iter_mut()
            .filter_map(Tab::pdf_mut)
            .flat_map(|t| {
                [t.take_signed_copy(), t.take_ocr_copy()]
                    .into_iter()
                    .flatten()
            })
            .collect::<Vec<_>>();
        for path in extracted.into_iter().chain(copies) {
            self.open(path);
        }
        if self.storage_ready {
            let mut restored = false;
            for tab in &mut self.tabs {
                let tab = match tab {
                    Tab::Text(t) => {
                        restored |= t.poll(context, &self.library);
                        continue;
                    }
                    Tab::Pdf(t) => t,
                };
                if tab.opened && !tab.restored {
                    if let Some(view) = self.library.view(&tab.path) {
                        tab.restore(view);
                    } else {
                        tab.restored = true;
                    }
                    restored = true;
                }
            }
            self.follow_notes(context);
            // Capture the restored view before keyboard and canvas changes in
            // this very frame, so a first edit of a known file is not just an MRU touch.
            if restored {
                self.remember();
            }
        }
    }
    fn sync_title(&mut self, context: &egui::Context) {
        let title = self
            .active
            .map(|i| format!("{} — RustReader", self.tabs[i].label()))
            .unwrap_or_else(|| "RustReader".into());
        if title != self.last_title {
            context.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }
    fn dispatch(&mut self, command: Command, context: &egui::Context) {
        match command {
            Command::Create if !self.unavailable => self.creation.open(),
            Command::Open => self.choose(Picker::Files, context),
            Command::Find if self.active.is_none() => {
                context.memory_mut(|m| m.request_focus(self.shelf.search_id()));
            }
            Command::Bookmark => {
                if self.storage_loaded
                    && let Some(i) = self.active
                {
                    match &mut self.tabs[i] {
                        Tab::Text(tab) => tab.toggle_bookmark(&self.library),
                        Tab::Pdf(tab)
                            if tab.opened && tab.edit.mode != reader::WorkspaceMode::Organize =>
                        {
                            let mut marks =
                                self.library.marks(&tab.path).cloned().unwrap_or_default();
                            if !marks.bookmarks.remove(&tab.current_page) {
                                marks.bookmarks.insert(tab.current_page);
                            }
                            if self.history.pending.update_marks(
                                &mut self.library,
                                &tab.path,
                                marks,
                            ) {
                                self.dirty_since.get_or_insert_with(Instant::now);
                            }
                        }
                        _ => return,
                    }
                    self.reading_ui.reveal();
                    context.request_repaint();
                }
            }
            Command::Home => {
                self.show_home();
                self.shelf.continue_reading();
                if let Some((path, _)) = self.library.recent().next() {
                    context.memory_mut(|m| m.request_focus(home::row_id(path)));
                }
            }
            Command::Close => {
                if let Some(i) = self.active {
                    self.close(i);
                }
            }
            Command::Reopen => self.reopen_tab(),
            Command::MoveTab(right) => {
                if let Some(i) = self.active {
                    let to = if right {
                        (i + 1).min(self.tabs.len() - 1)
                    } else {
                        i.saturating_sub(1)
                    };
                    self.move_tab(i, to);
                }
            }
            Command::NextTab | Command::PreviousTab => {
                let n = self.tabs.len();
                if n != 0 {
                    let index = match (self.active, command == Command::NextTab) {
                        (Some(i), true) => (i + 1) % n,
                        (Some(i), false) => (i + n - 1) % n,
                        (None, true) => 0,
                        (None, false) => n - 1,
                    };
                    self.activate(index);
                }
            }
            Command::Help => self.help_open = !self.help_open,
            Command::Fullscreen => {
                self.reading_ui.reset();
                self.fullscreen = !self.fullscreen;
                self.fullscreen_navigation = false;
                self.tools_visible = false;
                context.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            Command::Escape if self.help_open => self.help_open = false,
            Command::Escape if self.info_open => self.info_open = false,
            Command::Escape
                if self.active.is_some_and(|i| match &mut self.tabs[i] {
                    Tab::Text(text) => {
                        (!self.fullscreen || self.tools_visible || text.jumping()) && text.escape()
                    }
                    Tab::Pdf(tab) => {
                        if tab.certificate_dialog_open()
                            || tab.ocr_form_open()
                            || tab.has_original_dialog()
                        {
                            return true;
                        }
                        if tab.has_output_form() {
                            tab.dismiss_output_form();
                        } else if tab.password_required {
                            tab.command(Command::Escape, context);
                        } else if tab.external_url.take().is_none() {
                            return false;
                        }
                        true
                    }
                }) => {}
            Command::Escape if self.fullscreen => {
                self.fullscreen = false;
                self.tools_visible = false;
                context.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            Command::CycleFocus => {
                self.focus_region = (self.focus_region + 1) % 4;
                match self.focus_region {
                    3 if self.active.is_some() => {
                        self.tools_visible = true;
                        self.reading_ui.focus_dock();
                    }
                    0 => {
                        self.tools_visible = true;
                        self.focus_toolbar = true;
                    }
                    1 => {
                        self.tools_visible = true;
                        if let Some(i) = self.active {
                            self.tabs[i].command(Command::GoTo, context);
                        }
                    }
                    _ => {
                        if let Some(id) = context.memory(|m| m.focused()) {
                            context.memory_mut(|m| m.surrender_focus(id));
                        }
                    }
                }
            }
            _ => {
                if let Some(i) = self.active {
                    if command == Command::PdfTools {
                        self.reading_ui.reveal();
                    }
                    if self.fullscreen
                        && command == Command::Sidebar
                        && let Some(tab) = self.tabs[i].pdf_mut()
                    {
                        self.fullscreen_navigation = !self.fullscreen_navigation;
                        tab.view.sidebar_open = true;
                        return;
                    }
                    if matches!(command, Command::Find | Command::PdfTools | Command::GoTo)
                        || (matches!(self.tabs[i], Tab::Text(_))
                            && matches!(
                                command,
                                Command::Outline
                                    | Command::Sidebar
                                    | Command::FindNext
                                    | Command::FindPrevious
                            ))
                    {
                        self.tools_visible = true;
                    }
                    if matches!(
                        command,
                        Command::Find | Command::SearchEnter(_) | Command::Outline
                    ) {
                        self.fullscreen_navigation = true;
                    }
                    self.tabs[i].command(command, context);
                }
            }
        }
    }
    fn keyboard(&mut self, ui: &mut egui::Ui) {
        let frame = ui.ctx().cumulative_frame_nr();
        if self.keyboard_frame == Some(frame) {
            return;
        }
        self.keyboard_frame = Some(frame);
        if self.pending_close.is_some()
            || self.shelf.modal()
            || self.creation.visible
            || self.creation.exit_prompt
            || self.recovery.open()
            || self.font_settings.open
        {
            return;
        }
        let (typing, search) = self
            .active
            .map(|i| self.tabs[i].keyboard_context(ui.ctx()))
            .unwrap_or((ui.ctx().egui_wants_keyboard_input(), false));
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        let blocked = self.active.is_some_and(|i| match &self.tabs[i] {
            Tab::Text(text) => text.jumping(),
            Tab::Pdf(pdf) => pdf.has_edit_dialog(),
        }) || self.help_open
            || self.info_open
            || self.active.is_some_and(|i| {
                self.tabs[i]
                    .pdf()
                    .is_some_and(|tab| tab.external_url.is_some())
            });
        let page_focus = self.active.is_some_and(|i| {
            self.tabs[i]
                .pdf()
                .is_some_and(|t| t.page_thumbnail_focused(ui.ctx()))
        });
        let commands = ui.input_mut(|input| {
            let mut commands = Vec::new();
            input.events.retain(|event| {
                let command = match event {
                    egui::Event::Key {
                        key: egui::Key::Delete,
                        repeat: true,
                        ..
                    } => None,
                    egui::Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        ..
                    } => shortcuts::command(
                        *key,
                        *modifiers,
                        typing
                            && !(page_focus
                                && (*key == egui::Key::Delete
                                    || (modifiers.ctrl
                                        && !modifiers.alt
                                        && matches!(key, egui::Key::Z | egui::Key::Y)))),
                        search,
                    ),
                    egui::Event::Copy if !typing => Some(Command::Copy),
                    _ => None,
                };
                if let Some(command) = command {
                    // Native menus own their arrows, Enter and Escape. Do not
                    // navigate the document behind an open popup.
                    if popup_open
                        && !matches!(
                            command,
                            Command::Open
                                | Command::Close
                                | Command::Reopen
                                | Command::Help
                                | Command::Fullscreen
                        )
                    {
                        return true;
                    }
                    if blocked && !matches!(command, Command::Escape | Command::Help) {
                        return true;
                    }
                    if !commands.contains(&command) {
                        commands.push(command);
                    }
                    return command == Command::Escape;
                }
                true
            });
            commands
        });
        for command in commands {
            self.dispatch(command, ui.ctx());
        }
    }
    fn overlays(&mut self, context: &egui::Context) {
        if self.help_open {
            egui::Window::new("快捷键")
                .open(&mut self.help_open)
                .default_width(540.0)
                .default_height(500.0)
                .show(context, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        egui::Grid::new("shortcut-help")
                            .num_columns(2)
                            .spacing([18.0, 12.0])
                            .show(ui, |ui| {
                                for (key, action) in shortcuts::HELP {
                                    ui.label(egui::RichText::new(*key).monospace());
                                    ui.label(*action);
                                    ui.end_row();
                                }
                            });
                    });
                });
        }
        if let Some(i) = self.active {
            if self.info_open {
                egui::Window::new("文档信息")
                    .open(&mut self.info_open)
                    .show(context, |ui| {
                        ui.label(self.tabs[i].label());
                        ui.label(self.tabs[i].path().display().to_string());
                        match &self.tabs[i] {
                            Tab::Pdf(tab) => {
                                ui.label(format!("当前第 {} 页", tab.current_page + 1));
                            }
                            Tab::Text(tab) => tab.info(ui),
                        }
                    });
            }
            let Some(tab) = self.tabs[i].pdf_mut() else {
                return;
            };
            if tab.password_required {
                let mut unlock = false;
                let mut cancel = false;
                egui::Window::new("输入 PDF 密码")
                    .id(egui::Id::unique(("password", tab.id)))
                    .collapsible(false)
                    .resizable(false)
                    .show(context, |ui| {
                        ui.label(tab.label());
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut tab.password)
                                .password(true)
                                .hint_text("文档密码"),
                        );
                        unlock = ui.button("解锁").clicked()
                            || response.lost_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        cancel = ui.button("取消").clicked();
                    });
                if unlock {
                    tab.retry_password();
                }
                if cancel {
                    tab.password_required = false;
                    tab.password.clear();
                }
            }
            if let Some(url) = tab.external_url.clone() {
                egui::Window::new("打开外部链接？")
                    .collapsible(false)
                    .resizable(false)
                    .show(context, |ui| {
                        ui.label("将使用默认浏览器打开：");
                        ui.label(&url);
                        if ui.button("打开链接").clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                            tab.external_url = None;
                        }
                        if ui.button("取消").clicked() {
                            tab.external_url = None;
                        }
                    });
            }
        }
    }
    fn trim_cache(&mut self) {
        let mut bytes = self
            .tabs
            .iter()
            .filter_map(Tab::pdf)
            .map(|t| t.cache_bytes())
            .sum::<usize>();
        while bytes > CACHE_BUDGET {
            let victim = self
                .tabs
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    t.pdf()?
                        .oldest_cache(self.active == Some(i))
                        .map(|(age, p, thumb)| (age, i, p, thumb))
                })
                .min_by_key(|v| v.0);
            let Some((_, i, page, thumbnail)) = victim else {
                break;
            };
            let Some(tab) = self.tabs[i].pdf_mut() else {
                break;
            };
            let before = tab.cache_bytes();
            tab.evict(page, thumbnail);
            bytes -= before - tab.cache_bytes();
        }
        tracing::trace!(
            texture_bytes = bytes,
            budget_bytes = CACHE_BUDGET,
            "PDF texture cache"
        );
    }
}
impl eframe::App for RustReaderApp {
    #[cfg(windows)]
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Also runs when minimized, unlike ui().
        self.receive_launches(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame += 1;
        self.poll(ui.ctx());
        self.reading_ui.prepare(ui.ctx());
        if ui.input(|i| i.viewport().close_requested()) {
            self.font_settings.open = false;
        }
        // Prevent clicks and dropped files from reaching the shelf while a
        // native picker response is turning into a confirmation this frame.
        if self.shelf.relocating() {
            ui.disable();
        }
        self.keyboard(ui);
        let dropped = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect::<Vec<_>>()
        });
        if self.creation.visible {
            if !dropped.is_empty() {
                self.creation.add_files(dropped);
            }
        } else if !self.shelf.relocating() {
            for path in dropped {
                self.open(path);
            }
        }
        let near_top = ui.input(|i| i.pointer.hover_pos().is_some_and(|p| p.y < 92.0));
        let chrome = self.active.is_none()
            || !self.fullscreen
            || self.tools_visible
            || near_top
            || egui::Popup::is_any_open(ui.ctx());
        if chrome {
            self.document_header(ui);
        } else {
            egui::Area::new(egui::Id::unique("show-reading-tools"))
                .anchor(Align2::RIGHT_TOP, [-12.0, 8.0])
                .show(ui.ctx(), |ui| {
                    if appearance::named_button(ui, "···", "显示阅读工具", true).clicked()
                    {
                        self.tools_visible = true;
                    }
                });
        }
        if let Some(message) = self.storage_error.clone() {
            egui::Panel::top("state-error").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ui.visuals().error_fg_color, message);
                    if ui.button("关闭提示").clicked() {
                        self.storage_error = None;
                    }
                });
            });
        }
        if let Some(i) = self.active {
            if let Some(tab) = self.tabs[i].pdf_mut() {
                if let Some(error) = &self.runtime_error {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(ui.available_height() * 0.32);
                            ui.heading("PDF 运行库不可用");
                            ui.label("请检查便携目录中的 pdfium.dll，重启后再打开 PDF。");
                            ui.collapsing("错误详情", |ui| {
                                ui.label(error);
                            });
                        });
                    });
                } else {
                    tab.frame = self.frame;
                    if tab.has_output_feedback() {
                        egui::Panel::top("output-feedback").show(ui, |ui| tab.output_feedback(ui));
                    }
                    if tab.has_ocr_feedback() {
                        egui::Panel::top("ocr-feedback").show(ui, |ui| tab.ocr_feedback(ui));
                    }
                    if tab.has_edit_feedback() {
                        egui::Panel::top("edit-feedback").show(ui, |ui| tab.edit_feedback(ui));
                    }
                    if let Some(error) = tab.error.clone() {
                        egui::Panel::top("document-error").show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(ui.visuals().error_fg_color, error);
                                if ui.button("关闭提示").clicked() {
                                    tab.error = None;
                                }
                            });
                        });
                    }
                    if let Some(message) = tab.copy_status() {
                        egui::Panel::top("copy-progress").show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(message);
                            });
                        });
                    }
                    self.document_workspace(ui, i, chrome);
                }
            } else {
                self.text_workspace(ui, i, chrome);
            }
        } else {
            self.home(ui);
        }
        #[cfg(windows)]
        if !self.fullscreen {
            Self::window_resize_edges(ui);
        }
        if self.shelf.relocating() && ui.input(|i| i.viewport().close_requested()) {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
        } else {
            self.lifecycle(ui.ctx());
        }
        self.overlays(ui.ctx());
        if self.font_settings.open
            && self
                .font_settings
                .show(ui.ctx(), &mut self.library, &mut self.history.pending)
        {
            self.dirty_since.get_or_insert_with(Instant::now);
        }
        if let Some(tab) = self.active.and_then(|i| self.tabs[i].pdf_mut()) {
            tab.edit_overlays(ui.ctx());
            tab.output_overlay(ui.ctx());
            if self.pending_close.is_none() {
                tab.certificate_dialog(ui.ctx());
                tab.ocr_dialog(ui.ctx());
            }
        }
        if self.creation.visible {
            self.creation
                .show(ui.ctx(), &self.worker.requests(), &self.tabs);
        }
        self.recovery_overlay(ui.ctx());
        self.location_overlay(ui.ctx());
        self.sync_title(ui.ctx());
        self.trim_cache();
        self.remember();
        if let Some(since) = self.dirty_since {
            if since.elapsed() >= Duration::from_millis(700) {
                self.flush_reading();
            } else {
                ui.ctx().request_repaint_after(
                    Duration::from_millis(700).saturating_sub(since.elapsed()),
                );
            }
        }
    }
}
impl Drop for RustReaderApp {
    fn drop(&mut self) {
        self.remember();
        self.flush_reading();
    }
}
