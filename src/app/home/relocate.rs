//! A picker result is a proposal. Only the storage worker may commit a move.
use super::*;

#[derive(Default)]
pub(super) enum Relocation {
    #[default]
    Idle,
    Choosing(PathBuf),
    Confirm(PathBuf, PathBuf),
    Working(PathBuf, PathBuf),
    Failed(String),
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    // A PDF opened by the CLI may have a relative key. Avoid disk access here.
    let absolute = |path: &Path| {
        std::path::absolute(path)
            .unwrap_or_else(|_| path.to_owned())
            .to_string_lossy()
            .to_lowercase()
    };
    absolute(a) == absolute(b)
}

impl Relocation {
    pub(super) fn modal(&self) -> bool {
        !matches!(self, Self::Idle)
    }
}

impl Shelf {
    pub(in crate::app) fn busy_path(&self, path: &Path) -> bool {
        match &self.relocation {
            Relocation::Choosing(from) => same_path(from, path),
            Relocation::Confirm(from, to) | Relocation::Working(from, to) => {
                same_path(from, path) || same_path(to, path)
            }
            _ => false,
        }
    }
    pub(in crate::app) fn relocating(&self) -> bool {
        self.relocation.modal()
    }
}

impl RustReaderApp {
    fn path_in_use(&self, path: &Path) -> bool {
        self.tabs.iter().any(|tab| same_path(tab.path(), path))
    }
    pub(super) fn locate(&mut self, ctx: &egui::Context, from: PathBuf) {
        if self.dialog.is_some() || self.shelf.relocation.modal() {
            return;
        }
        if !self.storage_loaded {
            self.shelf.relocation = Relocation::Failed("阅读记录尚不可用。".into());
            return;
        }
        if self.path_in_use(&from) {
            self.shelf.relocation = Relocation::Failed("请先关闭原文档的标签，再重新定位。".into());
            return;
        }
        let Some(kind) = catalog::format(&from) else {
            return;
        };
        self.shelf.relocation = Relocation::Choosing(from);
        self.choose(Picker::Replacement(kind), ctx);
    }
    pub(in crate::app) fn cancel_location_picker(&mut self) {
        if matches!(self.shelf.relocation, Relocation::Choosing(_)) {
            self.shelf.relocation = Relocation::Idle;
        }
    }
    pub(super) fn confirm_location(&mut self, to: PathBuf) {
        let Relocation::Choosing(from) = &self.shelf.relocation else {
            return;
        };
        self.shelf.relocation = if self.path_in_use(from) || self.path_in_use(&to) {
            Relocation::Failed("文档已打开，请先关闭对应标签。".into())
        } else if same_path(from, &to) || catalog::format(from) != catalog::format(&to) {
            Relocation::Failed("请选择同一格式的原件所在的新位置。".into())
        } else {
            Relocation::Confirm(from.clone(), to)
        };
    }

    fn start_relocation(&mut self) {
        let Relocation::Confirm(from, to) = &self.shelf.relocation else {
            return;
        };
        let (from, to) = (from.clone(), to.clone());
        if self.path_in_use(&from) || self.path_in_use(&to) {
            self.shelf.relocation = Relocation::Failed("文档已打开，请先关闭对应标签。".into());
            return;
        }
        self.remember();
        self.flush_reading();
        self.storage.relocate(from.clone(), to.clone());
        self.shelf.relocation = Relocation::Working(from, to);
    }
    pub(in crate::app) fn location_finished(
        &mut self,
        ctx: &egui::Context,
        from: PathBuf,
        to: PathBuf,
        result: Result<(), String>,
    ) {
        if !matches!(&self.shelf.relocation, Relocation::Working(a, b) if a == &from && b == &to) {
            return;
        }
        if let Err(error) = result {
            self.shelf.relocation = Relocation::Failed(error);
            return;
        }
        self.library.apply_relocation(&from, &to);
        self.tab_session.opened(&from);
        self.shelf.selection.exclude(&from);
        self.shelf.selection.exclude(&to);
        self.shelf.details = None;
        self.shelf.relocation = Relocation::Idle;
        self.refresh_shelf(ctx);
        ctx.request_repaint();
    }

    pub(in crate::app) fn location_overlay(&mut self, ctx: &egui::Context) {
        if !self.shelf.relocation.modal() {
            return;
        }
        let mut confirm = false;
        let mut dismiss = false;
        let modal = egui::Modal::new(egui::Id::unique("locate-document")).show(ctx, |ui| {
            ui.set_width(454.);
            match &self.shelf.relocation {
                Relocation::Idle => {}
                Relocation::Choosing(_) | Relocation::Working(..) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            if matches!(self.shelf.relocation, Relocation::Choosing(_)) {
                                "请在文件选择器中选择原件"
                            } else {
                                "正在核对原件并更新阅读记录…"
                            },
                        );
                    });
                }
                Relocation::Failed(message) => {
                    ui.heading("未更改文档位置");
                    ui.add(egui::Label::new(message.as_str()).wrap());
                    ui.separator();
                    dismiss = ui.button("关闭").clicked();
                }
                Relocation::Confirm(from, to) => {
                    ui.heading("将阅读记录、书签和笔记关联到新位置？");
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(200.)
                        .show(ui, |ui| {
                            for (label, path) in [("原位置", from), ("新位置", to)] {
                                ui.label(RichText::new(label).color(appearance::muted(ui)));
                                let absolute =
                                    std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
                                ui.add(
                                    egui::Label::new(absolute.display().to_string())
                                        .selectable(true)
                                        .wrap(),
                                );
                            }
                        });
                    ui.separator();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        confirm = ui.button("确认重新定位").clicked();
                        dismiss = ui.button("取消").clicked();
                    });
                }
            }
        });
        if confirm {
            self.start_relocation();
            ctx.request_repaint();
        } else if (dismiss || modal.should_close())
            && matches!(
                self.shelf.relocation,
                Relocation::Confirm(..) | Relocation::Failed(_)
            )
        {
            self.shelf.relocation = Relocation::Idle;
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::picker::OpenDialog,
        storage::{Changes, PersonalEdit, ReadingStatus, TextAnchor, TextMark, TextRecord},
    };
    use std::{
        fs,
        time::{Duration, Instant, SystemTime},
    };

    fn poll(app: &mut RustReaderApp, ctx: &egui::Context, done: impl Fn(&RustReaderApp) -> bool) {
        let start = Instant::now();
        loop {
            app.poll(ctx);
            if done(app) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "timeout: {:?}",
                app.storage_error
            );
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    fn choose(app: &mut RustReaderApp, ctx: &egui::Context, from: &Path, to: Option<&Path>) {
        let (sender, dialog) = OpenDialog::channel(Picker::Replacement("TXT"));
        app.shelf.relocation = Relocation::Choosing(from.to_owned());
        app.dialog = Some(dialog);
        sender
            .send(to.map(|p| Picked::Replacement(p.to_owned())))
            .unwrap();
        app.poll_shelf(ctx);
    }

    fn click(app: &mut RustReaderApp, ctx: &egui::Context, label: &str) {
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 480.))),
                    events,
                    ..Default::default()
                },
                |ui| app.location_overlay(ui.ctx()),
            );
            out.textures_delta.clear();
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        frame(vec![]);
        let pos = frame(vec![]).unwrap();
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
    }

    #[test]
    #[ignore = "isolated real workspace; PDFium 8125"]
    fn replacement_picker_cancel_mismatch_and_confirm_preserve_the_right_book() {
        let Some(root) = std::env::var_os("RR_RELOCATION_CHILD") else {
            let dir = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--ignored",
                    "--nocapture",
                ])
                .env("RR_RELOCATION_CHILD", dir.path())
                .env("RUSTREADER_STATE_DIR", dir.path())
                .status()
                .unwrap();
            assert!(status.success());
            assert!(dir.path().join("passed").is_file());
            return;
        };
        assert_eq!(std::env::var_os("RUSTREADER_STATE_DIR"), Some(root.clone()));
        let root = PathBuf::from(root);
        let from = root.join("old.txt");
        let to = root.join("new.txt");
        let wrong = root.join("other").join("old.txt");
        fs::create_dir(wrong.parent().unwrap()).unwrap();
        fs::write(&wrong, b"other").unwrap();
        fs::write(&to, b"alpha").unwrap();
        let state = root.join("reading-state.json");
        let position = TextAnchor {
            revision: crc32fast::hash(b"\0alpha\xff"),
            offset: 2,
            ..Default::default()
        };
        let mut library = ReadingLibrary::default();
        let mut changes = Changes::default();
        changes.edit_personal(
            &mut library,
            &from,
            PersonalEdit::Progress(Box::new(TextRecord {
                title: "alpha".into(),
                position: position.clone(),
                ..Default::default()
            })),
        );
        let mark = TextMark {
            start: position.clone(),
            body: "read again".into(),
            ..Default::default()
        };
        changes.edit_personal(
            &mut library,
            &from,
            PersonalEdit::Note("n".into(), Some(mark.clone())),
        );
        changes.edit_personal(
            &mut library,
            &from,
            PersonalEdit::Bookmark("b".into(), Some(mark)),
        );
        changes.visit(&mut library, &from, SystemTime::now());
        changes.edit_personal(&mut library, &from, PersonalEdit::Favorite(true));
        changes.edit_personal(&mut library, &from, PersonalEdit::Category("观察".into()));
        changes.set_status(&mut library, &from, ReadingStatus::Read);
        fs::write(&state, serde_json::to_vec(&library).unwrap()).unwrap();

        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = RustReaderApp::with_paths(&cc, []);
        poll(&mut app, &ctx, |a| a.storage_loaded);
        choose(&mut app, &ctx, &from, None);
        assert!(!app.shelf.relocating());
        choose(&mut app, &ctx, &from, Some(&to));
        app.open(to.clone());
        assert!(app.tabs.is_empty());
        click(&mut app, &ctx, "取消");
        assert!(!app.shelf.relocating());
        choose(&mut app, &ctx, &from, Some(&wrong));
        click(&mut app, &ctx, "确认重新定位");
        poll(&mut app, &ctx, |a| {
            matches!(a.shelf.relocation, Relocation::Failed(_))
        });
        click(&mut app, &ctx, "关闭");
        assert_eq!(app.library, library);
        assert_eq!(
            serde_json::from_slice::<ReadingLibrary>(&fs::read(&state).unwrap()).unwrap(),
            library
        );
        choose(&mut app, &ctx, &from, Some(&to));
        click(&mut app, &ctx, "确认重新定位");
        app.open(from.clone());
        assert!(app.tabs.is_empty());
        poll(&mut app, &ctx, |a| !a.shelf.relocating());
        let saved: ReadingLibrary = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        for result in [&app.library, &saved] {
            assert_eq!(result.status(&to), ReadingStatus::Read);
            assert_eq!(result.recent().next().unwrap().0, &to);
            assert_eq!(result.personal().text[&to], library.personal().text[&from]);
            assert_eq!(result.personal().categories[&to], "观察");
            assert!(result.personal().favorites.contains(&to));
            assert!(!result.personal().text.contains_key(&from));
        }
        app.open(to.clone());
        app.locate(&ctx, to);
        assert!(matches!(app.shelf.relocation, Relocation::Failed(_)));
        assert!(app.dialog.is_none());
        fs::write(root.join("passed"), b"ok").unwrap();
    }
}
