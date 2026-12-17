use super::*;
use crate::{
    editing::SplitPlan,
    pdf::editing::parts::{CANCELLED, SplitEvent, SplitHandle},
};
use std::path::Path;

enum Form {
    Split {
        bookmarks: bool,
        ranges: String,
        depth: usize,
        folder: String,
    },
    Replace {
        targets: Vec<usize>,
        donor: Option<PathBuf>,
        range: String,
    },
}
enum Pick {
    Donor,
    Split(SplitPlan, String),
}
#[derive(Default)]
pub(super) struct PartsUi {
    form: Option<Form>,
    picker: Option<(Pick, mpsc::Receiver<Option<PathBuf>>)>,
    job: Option<SplitHandle>,
    cancelling: bool,
    progress: (usize, usize),
    replace_pending: bool,
    error: Option<String>,
    result: Option<String>,
}
impl PartsUi {
    pub(super) fn busy(&self) -> bool {
        self.picker.is_some() || self.job.is_some()
    }
    pub(super) fn open(&self) -> bool {
        self.form.is_some() && self.job.is_none()
    }
    pub(super) fn has_feedback(&self) -> bool {
        self.job.is_some() || self.result.is_some()
    }
    pub(super) fn replace_finished(
        &mut self,
        result: &Result<EditSnapshot, String>,
        changed: bool,
    ) {
        if self.replace_pending {
            self.replace_pending = false;
            if let Err(e) = result {
                self.error = Some(e.clone());
            } else if changed {
                self.form = None;
            }
        }
    }
}

impl ReaderTab {
    pub(super) fn parts_toolbar(&mut self, ui: &mut egui::Ui) {
        let available = self.editable()
            && self
                .edit
                .snapshot
                .as_ref()
                .is_some_and(|s| s.page_restriction.is_none());
        if ui
            .add_enabled(available && self.pages.len() > 1, egui::Button::new("拆分"))
            .clicked()
        {
            self.flush_comment();
            let n = self.pages.len();
            let split = (self.current_page + 1).min(n - 1);
            let format_range = |a, b| {
                if a == b {
                    format!("{a}")
                } else {
                    format!("{a}-{b}")
                }
            };
            self.edit.parts.form = Some(Form::Split {
                bookmarks: false,
                ranges: format!("{},{}", format_range(1, split), format_range(split + 1, n)),
                depth: 0,
                folder: format!(
                    "{}-拆分",
                    self.path.file_stem().unwrap_or_default().to_string_lossy()
                ),
            });
            self.edit.parts.error = None;
            if !self.outline_requested {
                self.outline_requested = true;
                self.worker.outline(self.id);
            }
        }
        if ui
            .add_enabled(
                available && !self.edit.selected.is_empty(),
                egui::Button::new("替换"),
            )
            .clicked()
        {
            self.flush_comment();
            self.edit.parts.form = Some(Form::Replace {
                targets: self.edit.selected.iter().copied().collect(),
                donor: None,
                range: String::new(),
            });
            self.edit.parts.error = None;
        }
    }

    pub(super) fn parts_overlay(&mut self, ctx: &egui::Context) {
        let ready = self.editable() && !self.has_unapplied_comment();
        let ui_state = &mut self.edit.parts;
        if ui_state.job.is_some() {
            return;
        }
        let Some(form) = &mut ui_state.form else {
            return;
        };
        let mut close = false;
        let mut pick = None;
        let mut replace = None;
        let mut available = ready;
        let draw = |ui: &mut egui::Ui| {
            ui.set_width(396.);
            match form {
                Form::Split {
                    bookmarks,
                    ranges,
                    depth,
                    folder,
                } => {
                    ui.heading("拆分 PDF");
                    ui.horizontal(|ui| {
                        ui.selectable_value(bookmarks, false, "按范围");
                        ui.selectable_value(bookmarks, true, "按书签");
                    });
                    let plan = if *bookmarks {
                        ui.horizontal(|ui| {
                            ui.label("书签层级");
                            egui::ComboBox::from_id_salt("split-depth")
                                .selected_text(if *depth == 0 {
                                    "仅一级"
                                } else {
                                    "包含下级"
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(depth, 0, "仅一级");
                                    ui.selectable_value(depth, usize::MAX, "包含下级");
                                });
                        });
                        SplitPlan::Bookmarks { max_depth: *depth }
                    } else {
                        ui.label("每份文件的实际页范围");
                        text_box(ui, ranges, "例如 1–3,4–5,6", "拆分页段");
                        SplitPlan::Ranges(ranges.clone())
                    };
                    let plan_result = plan.groups(self.pages.len(), &self.outline);
                    if *bookmarks && !self.outline_loaded {
                        ui.label("正在读取书签…");
                        available = false;
                    } else {
                        match &plan_result {
                            Ok(groups) => {
                                let first = groups
                                    .iter()
                                    .take(4)
                                    .map(|r| {
                                        if r.len() == 1 {
                                            format!("{}", r.end)
                                        } else {
                                            format!("{}–{}", r.start + 1, r.end)
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" / ");
                                ui.label(format!(
                                    "{} 份 PDF  ·  {}{}",
                                    groups.len(),
                                    first,
                                    if groups.len() > 4 { " / …" } else { "" }
                                ));
                            }
                            Err(e) => {
                                ui.colored_label(ui.visuals().error_fg_color, e);
                                available = false;
                            }
                        }
                    }
                    ui.add_space(6.);
                    ui.label("新文件夹名称");
                    text_box(ui, folder, "拆分文件夹", "新文件夹名称");
                    if !valid_folder(folder) {
                        available = false;
                        ui.colored_label(ui.visuals().error_fg_color, "请输入有效的新文件夹名称。");
                    }
                    ui.label("各份保留文档级附件。指向段外的书签、链接及命名目标会移除。");
                    if let Some(error) = &ui_state.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(available, egui::Button::new("选择上级文件夹…"))
                            .clicked()
                        {
                            pick = Some(Pick::Split(plan, folder.trim().to_owned()));
                        }
                        close = ui
                            .add_enabled(ui_state.picker.is_none(), egui::Button::new("取消"))
                            .clicked();
                    });
                }
                Form::Replace {
                    targets,
                    donor,
                    range,
                } => {
                    ui.heading("替换页面");
                    let shown = targets
                        .iter()
                        .take(12)
                        .map(|p| (p + 1).to_string())
                        .collect::<Vec<_>>()
                        .join("、");
                    ui.label(format!(
                        "目标：实际第 {shown}{} 页 · 共 {} 页",
                        if targets.len() > 12 { "…" } else { "" },
                        targets.len()
                    ));
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(available, egui::Button::new("选择来源 PDF…"))
                            .clicked()
                        {
                            pick = Some(Pick::Donor);
                        }
                        if let Some(file) = donor {
                            ui.label(file.file_name().unwrap_or_default().to_string_lossy())
                                .on_hover_text(file.display().to_string());
                        }
                    });
                    ui.label("来源文件的实际页范围");
                    text_box(ui, range, "留空使用全部来源页", "来源页范围");
                    ui.label("按页序一一替换。原页的批注和链接随页替换，已有目录和指向目标页的链接保留。来源目录和附件不导入。");
                    if let Some(error) = &ui_state.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                available && donor.is_some(),
                                egui::Button::new("替换所选页"),
                            )
                            .clicked()
                        {
                            replace = Some(EditAction::ReplacePages {
                                targets: targets.clone(),
                                path: donor.clone().unwrap(),
                                range: range.clone(),
                            });
                        }
                        close = ui
                            .add_enabled(
                                ui_state.picker.is_none() && !ui_state.replace_pending,
                                egui::Button::new("取消"),
                            )
                            .clicked();
                    });
                }
            }
        };
        egui::Modal::new(egui::Id::unique(("parts", self.id))).show(ctx, draw);
        if close {
            self.edit.parts.form = None;
        }
        if let Some(pick) = pick {
            self.parts_pick(pick, ctx);
        }
        if let Some(action) = replace {
            self.edit.selected_annotation = None;
            self.edit.parts.error = None;
            self.submit_edit(action);
            self.edit.parts.replace_pending = true;
        }
    }
    fn parts_pick(&mut self, pick: Pick, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let parent = self.path.parent().unwrap_or(Path::new(".")).to_owned();
        let donor = matches!(pick, Pick::Donor);
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("parts-picker".into())
            .spawn(move || {
                let dialog = rfd::FileDialog::new().set_directory(parent);
                let path = if donor {
                    dialog
                        .set_title("选择替换页面的来源 PDF")
                        .add_filter("PDF", &["pdf"])
                        .pick_file()
                } else {
                    dialog
                        .set_title("选择上级文件夹，新建拆分文件夹")
                        .pick_folder()
                };
                let _ = tx.send(path);
                ctx.request_repaint();
            }) {
            Ok(_) => self.edit.parts.picker = Some((pick, rx)),
            Err(e) => self.edit.parts.error = Some(e.to_string()),
        }
    }
    pub(super) fn poll_parts(&mut self) {
        if let Some(reply) = self.edit.parts.picker.as_ref().map(|(_, r)| r.try_recv())
            && !matches!(reply, Err(mpsc::TryRecvError::Empty))
        {
            let (pick, _) = self.edit.parts.picker.take().unwrap();
            match reply {
                Ok(Some(path)) => match pick {
                    Pick::Donor => {
                        if let Some(Form::Replace { donor, .. }) = &mut self.edit.parts.form {
                            *donor = Some(path);
                            self.edit.parts.error = None;
                        }
                    }
                    Pick::Split(plan, folder) => {
                        self.edit.parts.progress = (0, 0);
                        self.edit.parts.cancelling = false;
                        self.edit.parts.result = None;
                        self.edit.parts.job =
                            Some(self.worker.split(self.id, plan, path.join(folder)));
                    }
                },
                Err(_) => self.edit.parts.error = Some("文件选择器已退出。".into()),
                Ok(None) => {}
            }
        }
        while let Some(job) = &self.edit.parts.job {
            match job.events.try_recv() {
                Ok(SplitEvent::Progress { done, total }) => {
                    self.edit.parts.progress = (done, total)
                }
                Ok(SplitEvent::Finished(Ok(r))) => {
                    self.edit.parts.job = None;
                    self.edit.parts.form = None;
                    let removed = [
                        (r.removed_links, "链接"),
                        (r.removed_bookmarks, "书签"),
                        (r.removed_named_destinations, "命名目标"),
                        (r.removed_open_actions, "打开动作"),
                    ]
                    .into_iter()
                    .filter(|(n, _)| *n > 0)
                    .map(|(n, kind)| format!("{n} 个{kind}"))
                    .collect::<Vec<_>>();
                    let mut summary =
                        format!("已拆分 {} 份 PDF：{}", r.files, r.directory.display());
                    if !removed.is_empty() {
                        summary
                            .push_str(&format!("。各份共移除了指向段外的{}。", removed.join("、")));
                    }
                    self.edit.parts.result = Some(summary);
                }
                Ok(SplitEvent::Finished(Err(e))) => {
                    if e == CANCELLED {
                        self.edit.parts.form = None;
                        self.edit.parts.result = Some(e);
                    } else {
                        self.edit.parts.error = Some(e);
                    }
                    self.edit.parts.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.edit.parts.error = Some("拆分任务已中断。".into());
                    self.edit.parts.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
    }
    pub(super) fn parts_feedback(&mut self, ui: &mut egui::Ui) {
        if let Some(job) = &self.edit.parts.job {
            let (done, total) = self.edit.parts.progress;
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if self.edit.parts.cancelling {
                    "正在取消拆分…".into()
                } else if total == 0 {
                    "正在准备拆分…".into()
                } else {
                    format!("正在拆分 PDF：{done}/{total}")
                });
                if ui
                    .add_enabled(!self.edit.parts.cancelling, egui::Button::new("取消拆分"))
                    .clicked()
                {
                    self.edit.parts.cancelling = true;
                    job.cancel();
                }
            });
        }
        if let Some(msg) = &self.edit.parts.result
            && ui
                .horizontal_wrapped(|ui| {
                    ui.label(msg);
                    ui.button("知道了").clicked()
                })
                .inner
        {
            self.edit.parts.result = None;
        }
    }
}
pub(super) fn text_box(ui: &mut egui::Ui, value: &mut String, hint: &str, name: &str) {
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    )
    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
}
fn valid_folder(folder: &str) -> bool {
    let n = folder.trim();
    !n.is_empty()
        && Path::new(n).file_name() == Some(std::ffi::OsStr::new(n))
        && !n.ends_with('.')
        && !n.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        && !n.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::reader::{interaction_tests::button, tests::tab};
    fn frame(c: &egui::Context, t: &mut ReaderTab, events: Vec<egui::Event>) -> egui::FullOutput {
        let mut output = c.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900., 580.))),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.horizontal(|ui| t.parts_toolbar(ui));
                    t.parts_feedback(ui);
                });
                t.parts_overlay(ui.ctx());
            },
        );
        output.textures_delta.clear();
        output
    }
    fn click(c: &egui::Context, t: &mut ReaderTab, s: &str) {
        frame(c, t, vec![]);
        let o = frame(c, t, vec![]);
        let p = o
            .shapes
            .iter()
            .find_map(|x| match &x.shape {
                egui::Shape::Text(a) if a.galley.text() == s => {
                    Some(a.pos + a.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("not visible: {s}"));
        frame(c, t, vec![egui::Event::PointerMoved(p)]);
        frame(c, t, vec![button(p, true)]);
        frame(c, t, vec![button(p, false)]);
    }
    #[test]
    fn organizer_buttons_open_real_forms_and_do_not_submit_invalid_ranges_or_absent_donors() {
        let c = egui::Context::default();
        appearance::install(&c);
        let mut t = tab();
        t.edit.snapshot = Some(EditSnapshot::default());
        t.edit.requested = true;
        t.edit.selected = [1, 3].into_iter().collect();
        click(&c, &mut t, "拆分");
        let Some(Form::Split { ranges, .. }) = &mut t.edit.parts.form else {
            panic!()
        };
        *ranges = "1,3-5".into();
        click(&c, &mut t, "选择上级文件夹…");
        assert!(t.edit.parts.picker.is_none());
        click(&c, &mut t, "按书签");
        assert!(matches!(
            t.edit.parts.form,
            Some(Form::Split {
                bookmarks: true,
                ..
            })
        ));
        click(&c, &mut t, "取消");
        click(&c, &mut t, "替换");
        click(&c, &mut t, "替换所选页");
        assert_eq!(t.edit.pending, 0);
        let Some(Form::Replace {
            targets,
            donor,
            range,
        }) = &mut t.edit.parts.form
        else {
            panic!()
        };
        assert_eq!(targets, &[1, 3]);
        *donor = Some("source.pdf".into());
        *range = "1-2".into();
        click(&c, &mut t, "替换所选页");
        assert!(t.edit.parts.replace_pending && t.edit.pending == 1);
        t.edit_result(Err("来源页数不符".into()), false);
        assert!(
            t.edit.parts.form.is_some() && t.edit.parts.error.as_deref() == Some("来源页数不符")
        );
        click(&c, &mut t, "取消");
        assert!(!t.has_edit_dialog());
    }
}
