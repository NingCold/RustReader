//! Edit handoff and permission checks share the immutable PDF used for display.
//! pdfium-render 0.9.5 tests accessibility bit 10 instead of general copy bit 5
//! for R3/R4 and does not expose R5/R6 flags.
use super::SharedBytes;
use lopdf::{LoadOptions, Permissions};
use pdfium_render::prelude::*;
use std::{
    fs::File,
    io::{self, Cursor, Read, Seek, Write},
    path::Path,
};

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Access {
    pub copy: bool,
    pub print_limit: u16,
}
/// Avoid retaining large PDFs in memory merely to keep a reading tab open.
/// tempfile's unnamed Windows backing is exclusive and delete-on-close; no
/// sharing restriction or permission change is applied to the user's original.
const MEMORY_LIMIT: usize = 32 * 1024 * 1024;

enum Backing {
    Memory(SharedBytes),
    Disk(File),
}
pub(super) struct Snapshot(Backing);
#[derive(Debug)]
enum CaptureError {
    Source(io::Error),
    Storage(io::Error),
}
impl Snapshot {
    fn copy(
        source: &mut File,
        memory_limit: usize,
        mut spool: tempfile::SpooledTempFile,
    ) -> Result<Self, CaptureError> {
        // Skip filling the memory tier for a known-large file. Spooling still
        // enforces the limit if the length grows while capturing.
        if source.metadata().map_err(CaptureError::Source)?.len() > memory_limit as u64 {
            spool.roll().map_err(CaptureError::Storage)?;
        }
        let mut buffer = [0; 64 * 1024];
        loop {
            let n = match source.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(CaptureError::Source(e)),
            };
            spool
                .write_all(&buffer[..n])
                .map_err(CaptureError::Storage)?;
        }
        let backing = match spool.into_inner() {
            tempfile::SpooledData::InMemory(c) => Backing::Memory(c.into_inner().into()),
            tempfile::SpooledData::OnDisk(f) => Backing::Disk(f),
        };
        Ok(Self(backing))
    }

    fn reader(&self) -> io::Result<Box<dyn PdfiumReader>> {
        match &self.0 {
            Backing::Memory(bytes) => Ok(Box::new(Cursor::new(bytes.clone()))),
            Backing::Disk(file) => {
                // Duplicate handles share position. PDFium seeks to the requested
                // offset for every block; all reads run on the same PDF worker.
                let mut copy = file.try_clone()?;
                copy.rewind()?;
                Ok(Box::new(copy))
            }
        }
    }
    fn matches(&self, bytes: &[u8]) -> io::Result<bool> {
        match &self.0 {
            Backing::Memory(original) => Ok(original.as_ref() == bytes),
            Backing::Disk(file) => {
                if file.metadata()?.len() != bytes.len() as u64 {
                    return Ok(false);
                }
                let mut reader = self.reader()?;
                let mut buf = [0; 16_384];
                for part in bytes.chunks(buf.len()) {
                    let block = &mut buf[..part.len()];
                    reader.read_exact(block)?;
                    if block != part {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
        }
    }
}

pub(super) enum Source {
    Plain(Snapshot),
    Signed(Snapshot),
    Protected,
    ReadingOnly(String),
}
impl Source {
    pub(super) fn can_start_edit(&self) -> Result<(), String> {
        match self {
            Self::Plain(_) => Ok(()),
            Self::ReadingOnly(reason) => Err(reason.clone()),
            Self::Signed(_) => Err("含数字签名的 PDF 只读。".into()),
            Self::Protected => Err("受密码保护的 PDF 暂只读，不能移除保护后保存。".into()),
        }
    }
    pub(super) fn matches(&self, bytes: &[u8]) -> Result<bool, String> {
        match self {
            Self::Protected => Err("受密码保护的 PDF 暂不支持证书操作。".into()),
            Self::ReadingOnly(reason) => Err(reason.clone()),
            Self::Plain(original) | Self::Signed(original) => {
                original.matches(bytes).map_err(|e| e.to_string())
            }
        }
    }
}
impl Access {
    fn unrestricted() -> Self {
        Self {
            copy: true,
            print_limit: u16::MAX,
        }
    }
    fn protected(input: &Snapshot, password: Option<&str>) -> Self {
        let options = LoadOptions::with_password(password.unwrap_or_default());
        let parsed = match &input.0 {
            Backing::Memory(bytes) => {
                lopdf::Document::load_mem_with_options(bytes.as_ref(), options)
            }
            Backing::Disk(_) => input
                .reader()
                .map_err(lopdf::Error::from)
                .and_then(|r| lopdf::Document::load_from_with_options(r, options)),
        };
        let Ok(parsed) = parsed else {
            return Self::default();
        };
        let Some(state) = parsed.encryption_state else {
            return Self::default();
        };
        if !(2..=6).contains(&state.revision()) {
            return Self::default();
        }
        let p = state.permissions();
        Self {
            copy: p.contains(Permissions::COPYABLE),
            print_limit: if !p.contains(Permissions::PRINTABLE) {
                0
            } else if state.revision() == 2 || p.contains(Permissions::PRINTABLE_IN_HIGH_QUALITY) {
                u16::MAX
            } else {
                150
            },
        }
    }
}
pub(super) fn open<'a>(
    pdfium: &'a Pdfium,
    path: &Path,
    password: Option<&str>,
) -> Result<(PdfDocument<'a>, Access, Source), PdfiumError> {
    let file = File::open(path).map_err(PdfiumError::IoError)?;
    open_with_spool(
        pdfium,
        file,
        password,
        MEMORY_LIMIT,
        tempfile::spooled_tempfile(MEMORY_LIMIT),
    )
}

fn open_with_spool<'a>(
    pdfium: &'a Pdfium,
    mut file: File,
    password: Option<&str>,
    memory_limit: usize,
    spool: tempfile::SpooledTempFile,
) -> Result<(PdfDocument<'a>, Access, Source), PdfiumError> {
    let snapshot = match Snapshot::copy(&mut file, memory_limit, spool) {
        Ok(snapshot) => snapshot,
        Err(CaptureError::Source(e)) => return Err(PdfiumError::IoError(e)),
        Err(CaptureError::Storage(e)) => {
            // The legacy reader needs no temporary storage. Only normal reading
            // may use a mutable handle; it never proves the identity of a revision.
            file.rewind().map_err(PdfiumError::IoError)?;
            let probe = pdfium
                .load_pdf_from_reader(file.try_clone().map_err(PdfiumError::IoError)?, password)?;
            if unprotected(&probe) && probe.signatures().is_empty() {
                let reason = format!(
                    "无法核对文档版本，不能执行此操作。请检查临时目录权限和可用空间，再重新打开 PDF。{e}"
                );
                return Ok((probe, Access::unrestricted(), Source::ReadingOnly(reason)));
            }
            // Before snapshots were introduced these two specific input classes
            // already required an immutable in-memory copy for permissions/signatures.
            drop(probe);
            file.rewind().map_err(PdfiumError::IoError)?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(PdfiumError::IoError)?;
            Snapshot(Backing::Memory(bytes.into()))
        }
    };
    let probe =
        pdfium.load_pdf_from_reader(snapshot.reader().map_err(PdfiumError::IoError)?, password)?;
    if unprotected(&probe) {
        let access = Access::unrestricted();
        let source = if probe.signatures().is_empty() {
            Source::Plain(snapshot)
        } else {
            Source::Signed(snapshot)
        };
        return Ok((probe, access, source));
    }
    let access = Access::protected(&snapshot, password);
    Ok((probe, access, Source::Protected))
}
pub(super) fn unprotected(document: &PdfDocument<'_>) -> bool {
    matches!(
        document.permissions().security_handler_revision(),
        Ok(PdfSecurityHandlerRevision::Unprotected)
    )
}

#[cfg(test)]
mod tests;
