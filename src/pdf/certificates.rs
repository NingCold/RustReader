//! PDF envelope work stays with the PDF owner. Only detached byte strings reach
//! Windows' certificate picker and cryptographic providers.
mod crypto;
mod structure;
pub(super) use structure::check_copy_source;
#[cfg(all(test, windows))]
pub(super) mod tests;

use super::{access::Source, editing::session::EditSession, worker::WorkerEvent};
use crate::editing::FileStamp;
use pdfium_render::prelude::{PdfDocument, Pdfium};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, Clone)]
pub struct CertificateReport {
    pub field: String,
    pub signer: String,
    /// None if the envelope, algorithm or cryptographic provider is unsupported.
    pub integrity: Option<bool>,
    pub whole_file: Option<bool>,
    pub trusted: Option<bool>,
    pub detail: String,
}

pub(super) enum Action {
    Sign(PathBuf),
    Verify,
}
type Signer = fn(&[u8]) -> Result<Option<Vec<u8>>, String>;
enum Outcome {
    Signed(PathBuf, Option<Vec<u8>>),
    Verified(Vec<CertificateReport>),
}
enum Step {
    Start,
    Complete {
        disk: Vec<u8>,
        outcome: Result<Outcome, String>,
    },
}
pub(super) struct Task {
    pub id: u64,
    pub active: Arc<AtomicBool>,
    action: Action,
    step: Step,
    signer: Signer,
}

pub(super) struct View<'a, 'p> {
    pub pdfium: &'p Pdfium,
    pub native: Option<&'a PdfDocument<'p>>,
    pub path: Option<&'a PathBuf>,
    pub stamp: Option<&'a FileStamp>,
    pub source: Option<&'a mut Source>,
    pub edit: Option<&'a EditSession>,
}

const CHANGED: &str = "文件自打开后已发生变化。请重新打开，再执行证书操作。";
const CANCELLED: &str = "文档已切换、保存或修改。请对当前版本重新执行证书操作。";

impl Task {
    pub fn new(id: u64, action: Action) -> Self {
        Self {
            id,
            action,
            active: Arc::new(AtomicBool::new(true)),
            step: Step::Start,
            signer: crypto::sign,
        }
    }
    #[cfg(all(test, windows))]
    fn with_test_signer(mut self, signer: Signer) -> Self {
        self.signer = signer;
        self
    }
    pub fn run(
        mut self,
        mut view: View<'_, '_>,
        resume: impl FnOnce(Self) + Send + 'static,
    ) -> Option<WorkerEvent> {
        let id = self.id;
        let signing = matches!(self.action, Action::Sign(_));
        let failure = |e: String| {
            if signing {
                WorkerEvent::CertificateSigned { id, result: Err(e) }
            } else {
                WorkerEvent::CertificatesVerified { id, result: Err(e) }
            }
        };
        let result = (|| -> Result<Option<WorkerEvent>, String> {
            let native = view.native.ok_or("文档已关闭。")?;
            let path = view.path.ok_or("文档已关闭。")?;
            if !self.active.load(Ordering::Acquire) {
                return Err(CANCELLED.into());
            }
            if view.stamp.is_none()
                || FileStamp::read(path).map_err(|e| e.to_string())?.as_ref() != view.stamp
            {
                return Err(CHANGED.into());
            }
            let step = std::mem::replace(&mut self.step, Step::Start);
            if let Step::Complete { disk, outcome } = step {
                let outcome = outcome?;
                if fs::read(path).map_err(|e| e.to_string())? != disk {
                    return Err(CHANGED.into());
                }
                let event = match outcome {
                    Outcome::Verified(reports) => WorkerEvent::CertificatesVerified {
                        id,
                        result: Ok(reports),
                    },
                    Outcome::Signed(destination, bytes) => {
                        let written = if let Some(bytes) = bytes {
                            let expected = native.pages().len();
                            validate_signed_copy(view.pdfium, &bytes, expected as usize)?;
                            publish_new(&destination, &bytes, &self.active)?;
                            Some(destination)
                        } else {
                            None
                        };
                        WorkerEvent::CertificateSigned {
                            id,
                            result: Ok(written),
                        }
                    }
                };
                return Ok(Some(event));
            }
            if matches!(view.source, Some(Source::Protected)) {
                return Err("受密码保护的 PDF 暂不支持证书操作。".into());
            }
            if let Some(Source::ReadingOnly(reason)) = view.source.as_deref() {
                return Err(reason.clone());
            }
            let disk = fs::read(path).map_err(|e| format!("无法读取当前文件：{e}"))?;
            let matches_view = match view.source.as_mut() {
                Some(source) => source.matches(&disk)?,
                None => view.edit.is_some(), // Save As moved the tab to its edit session's bytes.
            };
            if !matches_view || view.edit.is_some_and(|edit| edit.saved_bytes() != disk) {
                return Err(CHANGED.into());
            }
            let work: Box<dyn FnOnce() -> Result<Outcome, String> + Send> = match &self.action {
                Action::Verify => {
                    if view.edit.is_some_and(EditSession::has_unsaved_changes) {
                        return Err("请先保存当前修改，再验证已保存的 PDF。".into());
                    }
                    let envelopes = structure::inspect(&disk)?;
                    if envelopes.is_empty() && !native.signatures().is_empty() {
                        return Err("PDF 包含无法识别或未填写的签名结构，无法验证。".into());
                    }
                    Box::new(move || {
                        Ok(Outcome::Verified(
                            envelopes.into_iter().map(report).collect(),
                        ))
                    })
                }
                Action::Sign(destination) => {
                    if destination.try_exists().map_err(|e| e.to_string())? {
                        return Err("签名副本必须使用新文件名，不能覆盖已有文件。".into());
                    }
                    if !native.signatures().is_empty() {
                        return Err("此 PDF 已含数字签名。可以验证签名，不能再次签署。".into());
                    }
                    let modified = if let Some(edit) = view.edit.filter(|e| e.has_unsaved_changes())
                    {
                        // Re-serializing edits flattens incremental history. Check the
                        // actual original too, before signing the edited snapshot.
                        structure::check_source(&disk)?;
                        Some(edit.revision_bytes().map_err(|e| e.to_string())?)
                    } else {
                        None
                    };
                    let prepared = structure::prepare(modified.as_deref().unwrap_or(&disk))?;
                    let destination = destination.clone();
                    let signer = self.signer;
                    Box::new(move || {
                        let cms = signer(&prepared.covered())?;
                        let bytes = cms.map(|value| prepared.finish(&value)).transpose()?;
                        Ok(Outcome::Signed(destination, bytes))
                    })
                }
            };
            std::thread::Builder::new()
                .name("pdf-certificate".into())
                .spawn(move || {
                    let outcome = if self.active.load(Ordering::Acquire) {
                        work()
                    } else {
                        Err(CANCELLED.into())
                    };
                    self.step = Step::Complete { disk, outcome };
                    resume(self);
                })
                .map_err(|e| format!("无法启动证书操作：{e}"))?;
            Ok(None)
        })();
        result.unwrap_or_else(|e| Some(failure(e)))
    }
}

fn report(envelope: structure::Envelope) -> CertificateReport {
    let mut row = CertificateReport {
        field: envelope.name,
        signer: String::new(),
        integrity: None,
        whole_file: None,
        trusted: None,
        detail: String::new(),
    };
    let verdict = envelope.data.and_then(|v| {
        row.whole_file = Some(v.whole_file);
        crypto::verify(&v.covered, &v.cms)
    });
    match verdict {
        Ok(v) => {
            row.integrity = Some(v.integrity);
            row.signer = v.signer;
            row.trusted = v.trusted;
            row.detail = v.trust_detail;
        }
        Err(e) => row.detail = e,
    }
    row
}

/// Validate the *finished* bytes, not the pre-signing placeholder or a reserialization.
fn validate_signed_copy(pdfium: &Pdfium, bytes: &[u8], pages: usize) -> Result<(), String> {
    let native = pdfium
        .load_pdf_from_byte_slice(bytes, None)
        .map_err(|e| e.to_string())?;
    if native.signatures().len() != 1
        || native
            .pages()
            .page_sizes()
            .map_err(|e| e.to_string())?
            .len()
            != pages
    {
        return Err("签名副本重开后页数或签名字段不符，未写出。".into());
    }
    let mut envelopes = structure::inspect(bytes)?;
    if envelopes.len() != 1 {
        return Err("签名副本的签名数量不符，未写出。".into());
    }
    let result = report(envelopes.remove(0));
    if result.whole_file != Some(true) || result.integrity != Some(true) {
        return Err(format!(
            "签名副本未通过完整性复核，未写出。{}",
            result.detail
        ));
    }
    Ok(())
}

fn publish_new(path: &Path, bytes: &[u8], active: &AtomicBool) -> Result<(), String> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))
        .map_err(|e| format!("无法暂存签名副本：{e}"))?;
    tmp.write_all(bytes)
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|e| format!("签名副本未写出：{e}"))?;
    if !active.load(Ordering::Acquire) {
        return Err(CANCELLED.into());
    }
    tmp.persist_noclobber(path)
        .map_err(|e| format!("无法发布签名副本（目标必须是新文件）：{}", e.error))?;
    Ok(())
}
