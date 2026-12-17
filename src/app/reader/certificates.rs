//! Certificate operations are bound to the active file revision at the user's request.
//! A signed output is a new file, never an implicit Save As for the source tab.
use super::new_pdf::{NewPdfChoice, pick_new_pdf};
use super::*;
use crate::pdf::CertificateReport;
use std::{path::Path, sync::mpsc};

enum Job {
    Picking(NewPdfChoice),
    Signing,
    Verifying,
}
#[derive(Default)]
enum Panel {
    #[default]
    Closed,
    Sign {
        notice: Option<(String, bool)>,
    },
    Signed(PathBuf),
    Verify {
        result: Option<Result<Vec<CertificateReport>, String>>,
    },
}
#[derive(Default)]
pub(super) struct CertificateUi {
    panel: Panel,
    job: Option<Job>,
    source: Option<PathBuf>,
    signed_source: bool,
    open_copy: Option<PathBuf>,
}
impl CertificateUi {
    pub(super) fn open(&self) -> bool {
        !matches!(self.panel, Panel::Closed)
    }
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub(super) fn invalidate(&mut self) {
        // A worker event carries the tab ID, not a generation. Drain an obsolete
        // in-flight job before allowing another request on the same tab.
        self.panel = Panel::Closed;
        self.source = None;
        self.signed_source = false;
        self.open_copy = None;
    }
    fn sign_panel(&mut self, text: impl Into<String>, error: bool) {
        self.panel = Panel::Sign {
            notice: Some((text.into(), error)),
        };
    }
    pub(super) fn signed(&mut self, path: &Path, result: Result<Option<PathBuf>, String>) {
        if !matches!(self.job, Some(Job::Signing)) {
            return;
        }
        self.job = None;
        if self.source.as_deref() != Some(path) || !matches!(self.panel, Panel::Sign { .. }) {
            return;
        }
        match result {
            Ok(Some(new)) => self.panel = Panel::Signed(new),
            Ok(None) => self.sign_panel("已取消签名，未创建副本。", false),
            Err(reason) => self.sign_panel(reason, true),
        }
    }
    pub(super) fn verified(&mut self, path: &Path, result: Result<Vec<CertificateReport>, String>) {
        if !matches!(self.job, Some(Job::Verifying)) {
            return;
        }
        self.job = None;
        if self.source.as_deref() != Some(path) || !matches!(self.panel, Panel::Verify { .. }) {
            return;
        }
        if let Ok(reports) = &result {
            self.signed_source = !reports.is_empty();
        }
        self.panel = Panel::Verify {
            result: Some(result),
        };
    }
    fn start_verify(&mut self, path: &Path) {
        self.source = Some(path.to_owned());
        self.panel = Panel::Verify { result: None };
        self.job = Some(Job::Verifying);
    }
}
impl ReaderTab {
    pub(in crate::app) fn certificate_dialog_open(&self) -> bool {
        self.certificates.open()
    }
    pub(in crate::app) fn take_signed_copy(&mut self) -> Option<PathBuf> {
        self.certificates.open_copy.take()
    }
    pub(super) fn known_document_restriction(&self) -> Option<&str> {
        if self.certificates.signed_source {
            return Some("此文件已有证书签名，保持只读。");
        }
        self.edit.snapshot.as_ref()?.read_only.as_deref()
    }
    pub(in crate::app) fn certificate_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("证书签名", |ui| {
            let ready = self.applied_job_block();
            let sign_reason = ready.or_else(|| self.known_document_restriction());
            if ui
                .add_enabled(sign_reason.is_none(), egui::Button::new("签署新副本…"))
                .on_disabled_hover_text(sign_reason.unwrap_or_default())
                .clicked()
            {
                self.certificates.source = Some(self.path.clone());
                self.certificates.panel = Panel::Sign { notice: None };
                self.ensure_editor();
                ui.close();
            }
            let verify_reason =
                ready.or_else(|| self.dirty().then_some("先保存当前修改，再验证这份 PDF。"));
            if ui
                .add_enabled(verify_reason.is_none(), egui::Button::new("验证当前文件…"))
                .on_disabled_hover_text(verify_reason.unwrap_or_default())
                .clicked()
            {
                self.certificates.start_verify(&self.path);
                self.worker.verify_certificates(self.id);
                ui.close();
            }
            if self.dirty() {
                ui.label("验签前请先保存修改。");
            }
        });
    }
    pub(in crate::app) fn poll_certificates(&mut self) {
        let Some(Job::Picking(rx)) = &self.certificates.job else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("选择文件的窗口已关闭，请重新选择。".into()),
        };
        self.certificates.job = None;
        if self.certificates.source.as_deref() != Some(&self.path)
            || !matches!(self.certificates.panel, Panel::Sign { .. })
        {
            return;
        }
        match result {
            Ok(Some(dest)) => {
                self.certificates.job = Some(Job::Signing);
                self.worker.sign_certificate(self.id, dest);
            }
            Ok(None) => self
                .certificates
                .sign_panel("未选择保存位置，未创建副本。", false),
            Err(reason) => self.certificates.sign_panel(reason, true),
        }
    }
    pub(in crate::app) fn certificate_dialog(&mut self, ctx: &egui::Context) {
        if !self.certificates.open() {
            return;
        }
        let sign_block = self.known_document_restriction().map(str::to_owned);
        let dirty = self.dirty();
        let ready = self.edit.pending == 0 && self.edit.snapshot.is_some();
        let label = self.label();
        let id = self.id;
        let mut close = false;
        let mut pick = false;
        let mut verify = false;
        let mut open = None;
        let state = &self.certificates;
        let modal = egui::Modal::new(egui::Id::unique(("certificate", id))).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 64.).clamp(274., 520.));
            match &state.panel {
                Panel::Closed => {}
                Panel::Sign { notice } => {
                    ui.heading("签署新副本");
                    ui.label(&label);
                    ui.separator();
                    match &state.job {
                        Some(Job::Picking(_)) => {
                            busy(ui, "正在选择新文件的位置…");
                        }
                        Some(Job::Signing) => {
                            busy(ui, "正在签名…");
                            ui.label("请在 Windows 证书窗口中选择证书或取消。");
                        }
                        _ if !ready => {
                            busy(ui, "正在检查文档…");
                        }
                        _ if sign_block.is_some() => {
                            ui.label(sign_block.as_deref().unwrap_or_default());
                            ui.horizontal_wrapped(|ui| {
                                verify = ui
                                    .add_enabled(!dirty, egui::Button::new("验证当前文件"))
                                    .clicked();
                                close = ui.button("关闭").clicked();
                            });
                        }
                        _ => {
                            ui.label("选择新 PDF 的位置，然后从 Windows 证书中选择签名者。");
                            if dirty {
                                ui.label("副本包含当前已应用的修改；原标签仍保留未保存状态。");
                            }
                            if let Some((message, error)) = notice {
                                if *error {
                                    ui.colored_label(ui.visuals().error_fg_color, message);
                                } else {
                                    ui.label(message);
                                }
                            }
                            ui.add_space(4.);
                            ui.horizontal_wrapped(|ui| {
                                pick = ui.button("选择位置并签名…").clicked();
                                close = ui.button("返回").clicked();
                            });
                        }
                    }
                    if !ready && state.job.is_none() {
                        close = ui.button("返回").clicked();
                    }
                }
                Panel::Signed(path) => {
                    ui.heading("已创建签名副本");
                    ui.label(path.display().to_string());
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("打开签名副本").clicked() {
                            open = Some(path.clone());
                        }
                        close = ui.button("完成").clicked();
                    });
                }
                Panel::Verify { result } => {
                    ui.heading("验证证书签名");
                    ui.label(&label);
                    ui.separator();
                    match result {
                        None => busy(ui, "正在检查签名字节与本机证书链…"),
                        Some(Err(e)) => {
                            ui.strong("未能完成验证");
                            ui.colored_label(ui.visuals().error_fg_color, e);
                            ui.horizontal_wrapped(|ui| {
                                verify = ui.button("重新验证").clicked();
                                close = ui.button("关闭").clicked();
                            });
                        }
                        Some(Ok(reports)) if reports.is_empty() => {
                            ui.strong("未发现证书签名");
                            ui.label("页面上的手写或图片签名不属于证书签名。");
                            close = ui.button("完成").clicked();
                        }
                        Some(Ok(reports)) => {
                            if reports.len() > 1 {
                                ui.label(format!("共 {} 个签名", reports.len()));
                            }
                            egui::ScrollArea::vertical()
                                .id_salt(("certificate-report", id))
                                .max_height((ctx.content_rect().height() - 250.).clamp(100., 440.))
                                .show(ui, |ui| {
                                    for (i, report) in reports.iter().enumerate() {
                                        if i > 0 {
                                            ui.separator();
                                        }
                                        draw_report(ui, i, report);
                                    }
                                });
                            ui.separator();
                            ui.label("证书信任以本机 Windows 为准；吊销状态未检查。");
                            close = ui.button("完成").clicked();
                        }
                    }
                }
            }
        });
        close |= !state.busy()
            && modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if let Some(path) = open {
            self.certificates.open_copy = Some(path);
            close = true;
        }
        if close {
            self.certificates.panel = Panel::Closed;
            return;
        }
        if pick {
            match pick_new_pdf(ctx, &self.path, "保存新的证书签名副本", "已签名") {
                Ok(rx) => self.certificates.job = Some(Job::Picking(rx)),
                Err(e) => self.certificates.sign_panel(e.to_string(), true),
            }
        } else if verify && !dirty {
            self.certificates.start_verify(&self.path);
            self.worker.verify_certificates(self.id);
        }
    }
}
fn busy(ui: &mut egui::Ui, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spinner();
        ui.label(text);
    });
}
fn draw_report(ui: &mut egui::Ui, index: usize, report: &CertificateReport) {
    ui.strong(if report.field.trim().is_empty() {
        format!("签名 {}", index + 1)
    } else {
        report.field.clone()
    });
    ui.label(if report.signer.trim().is_empty() {
        "无法识别签名证书的主体".into()
    } else {
        format!("签名证书：{}", report.signer)
    });
    egui::Grid::new(("certificate-status", index))
        .spacing([20., 8.])
        .show(ui, |ui| {
            ui.label("已签字节完整性");
            match report.integrity {
                Some(true) => {
                    ui.strong("验证通过");
                }
                Some(false) => {
                    ui.colored_label(ui.visuals().error_fg_color, "验证未通过");
                }
                None => {
                    ui.label("无法验证");
                }
            }
            ui.end_row();
            ui.label("此签名覆盖范围");
            match report.whole_file {
                Some(true) => {
                    ui.label("整个当前文件");
                }
                Some(false) => {
                    ui.colored_label(ui.visuals().warn_fg_color, "签名后还有未覆盖的数据");
                }
                None => {
                    ui.label("无法确定");
                }
            }
            ui.end_row();
            ui.label("Windows 证书链");
            match report.trusted {
                Some(true) => {
                    ui.label("本机信任");
                }
                Some(false) => {
                    ui.colored_label(ui.visuals().warn_fg_color, "本机不信任");
                }
                None => {
                    ui.label("未能判定信任");
                }
            }
            ui.end_row();
        });
    if !report.detail.trim().is_empty() {
        ui.label(&report.detail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::EditSnapshot;

    fn frame(
        ctx: &egui::Context,
        tab: &mut ReaderTab,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 630.))),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |_| {});
                tab.certificate_dialog(ui.ctx());
            },
        );
        out.textures_delta.clear();
        out
    }
    fn painted(output: &egui::FullOutput, label: &str) -> Pos2 {
        output
            .shapes
            .iter()
            .find_map(|p| match &p.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text: {label}"))
    }
    fn report() -> CertificateReport {
        CertificateReport {
            field: "审核".into(),
            signer: "CN=RustReader Test".into(),
            integrity: Some(true),
            whole_file: Some(false),
            trusted: Some(false),
            detail: "".into(),
        }
    }
    #[test]
    fn signed_copy_only_opens_on_explicit_click_and_keeps_source_dirty() {
        let ctx = egui::Context::default();
        let mut tab = super::super::tests::tab();
        tab.edit.snapshot = Some(EditSnapshot {
            dirty: true,
            ..Default::default()
        });
        tab.certificates.source = Some(tab.path.clone());
        tab.certificates.panel = Panel::Sign { notice: None };
        tab.certificates.job = Some(Job::Signing);
        let copy = PathBuf::from("new-signed.pdf");
        tab.handle(
            WorkerEvent::CertificateSigned {
                id: tab.id,
                result: Ok(Some(copy.clone())),
            },
            &ctx,
        );
        assert!(tab.dirty());
        assert!(!tab.edit.saved_copy);
        assert_eq!(tab.path, Path::new("fixture.pdf"));
        assert!(tab.take_signed_copy().is_none());
        frame(&ctx, &mut tab, vec![]);
        let out = frame(&ctx, &mut tab, vec![]);
        let at = painted(&out, "打开签名副本");
        let button = super::super::interaction_tests::button;
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut tab, vec![button(at, true)]);
        frame(&ctx, &mut tab, vec![button(at, false)]);
        assert_eq!(tab.take_signed_copy(), Some(copy));
        assert!(tab.take_signed_copy().is_none());
        assert!(tab.dirty() && !tab.certificate_dialog_open());
        assert_eq!(tab.path, Path::new("fixture.pdf"));
    }
    #[test]
    fn report_lists_bytes_unsigned_tail_and_chain_as_independent_results() {
        let ctx = egui::Context::default();
        let mut tab = super::super::tests::tab();
        tab.edit.snapshot = Some(EditSnapshot {
            read_only: Some("已签名".into()),
            ..Default::default()
        });
        assert!(tab.applied_job_block().is_none());
        assert!(tab.known_document_restriction().is_some());
        for (integrity, trusted, bytes_label, trust_label) in [
            (true, false, "验证通过", "本机不信任"),
            (false, true, "验证未通过", "本机信任"),
        ] {
            tab.certificates.start_verify(&tab.path);
            tab.handle(
                WorkerEvent::CertificatesVerified {
                    id: tab.id,
                    result: Ok(vec![CertificateReport {
                        integrity: Some(integrity),
                        trusted: Some(trusted),
                        ..report()
                    }]),
                },
                &ctx,
            );
            frame(&ctx, &mut tab, vec![]);
            let out = frame(&ctx, &mut tab, vec![]);
            for text in [
                "审核",
                "签名证书：CN=RustReader Test",
                bytes_label,
                "签名后还有未覆盖的数据",
                trust_label,
                "证书信任以本机 Windows 为准；吊销状态未检查。",
            ] {
                painted(&out, text);
            }
        }
        assert!(tab.certificates.signed_source);
    }
    #[test]
    fn canceled_picked_path_and_signer_failure_leave_sign_dialog_retryable() {
        let ctx = egui::Context::default();
        let mut tab = super::super::tests::tab();
        tab.certificates.panel = Panel::Sign { notice: None };
        tab.certificates.source = Some(tab.path.clone());
        let (tx, rx) = mpsc::channel();
        tab.certificates.job = Some(Job::Picking(rx));
        tx.send(Ok(None)).unwrap();
        tab.poll_certificates();
        assert!(matches!(
            tab.certificates.panel,
            Panel::Sign {
                notice: Some((_, false))
            }
        ));
        for result in [Ok(None), Err("测试证书不可用".to_owned())] {
            let error = result.is_err();
            tab.certificates.job = Some(Job::Signing);
            tab.handle(WorkerEvent::CertificateSigned { id: tab.id, result }, &ctx);
            assert!(matches!(&tab.certificates.panel,Panel::Sign{notice:Some((_,e))} if *e==error));
            assert!(!tab.edit_busy() && tab.take_signed_copy().is_none());
        }
    }
    #[test]
    fn reload_releases_the_old_ticket_even_when_the_open_fails() {
        let ctx = egui::Context::default();
        let mut tab = super::super::tests::tab();
        for event in [
            WorkerEvent::Opened {
                id: tab.id,
                path: tab.path.clone(),
                pages: tab.pages.as_ref().clone(),
                copy_allowed: true,
                elapsed_ms: 0,
            },
            WorkerEvent::OpenFailed {
                id: tab.id,
                message: "重载失败".into(),
                password_required: false,
            },
        ] {
            tab.certificates.start_verify(&tab.path);
            tab.handle(event, &ctx);
            assert!(!tab.certificate_dialog_open() && !tab.edit_busy());
            assert!(tab.applied_job_block().is_none());
            tab.certificates.start_verify(&tab.path);
            tab.handle(
                WorkerEvent::CertificatesVerified {
                    id: tab.id,
                    result: Ok(vec![report()]),
                },
                &ctx,
            );
            assert!(tab.certificates.signed_source);
        }
    }
    #[test]
    fn stale_result_cannot_replace_current_document_report() {
        let ctx = egui::Context::default();
        let mut tab = super::super::tests::tab();
        tab.certificates.start_verify(&tab.path);
        tab.certificates.invalidate();
        assert!(tab.edit_busy());
        tab.handle(
            WorkerEvent::CertificatesVerified {
                id: tab.id,
                result: Ok(vec![report()]),
            },
            &ctx,
        );
        assert!(!tab.edit_busy() && !tab.certificates.open() && !tab.certificates.signed_source);
        for (answer, heading) in [
            (Ok(vec![]), "未发现证书签名"),
            (Err("损坏的签名字段".into()), "未能完成验证"),
        ] {
            tab.certificates.start_verify(&tab.path);
            tab.handle(
                WorkerEvent::CertificatesVerified {
                    id: tab.id,
                    result: answer,
                },
                &ctx,
            );
            frame(&ctx, &mut tab, vec![]);
            let out = frame(&ctx, &mut tab, vec![]);
            painted(&out, heading);
        }
    }
}
