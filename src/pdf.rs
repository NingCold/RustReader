//! The only application module allowed to bind directly to PDFium.
//!
//! The PDF worker initializes and owns PDFium on one dedicated thread.
//! Do not expose native document/page handles to the UI or load multiple runtimes.

use std::path::Path;
use std::sync::Arc;

use pdfium_render::prelude::{Pdfium, PdfiumError};

mod access;
mod certificates;
pub use certificates::CertificateReport;
pub mod creation;
mod docx;
pub mod editing;
mod navigation;
pub mod ocr;
pub mod output;
pub mod recovery;
pub mod validation;
pub mod worker;

/// Share the original Vec allocation with owners such as a PDFium reader.
/// Exposes only immutable bytes; snapshots do not copy a document per owner.
#[derive(Clone)]
struct SharedBytes(Arc<Vec<u8>>);
impl From<Vec<u8>> for SharedBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self(Arc::new(bytes))
    }
}
impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}
impl std::ops::Deref for SharedBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.as_ref()
    }
}

pub fn runtime_path() -> std::io::Result<std::path::PathBuf> {
    if cfg!(debug_assertions) {
        Ok(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("native/pdfium/8125/windows-x64/bin/pdfium.dll"))
    } else {
        Ok(std::env::current_exe()?.with_file_name("pdfium.dll"))
    }
}

/// Bind an explicitly selected PDFium DLL and exercise document allocation.
///
/// This bootstrap diagnostic is called once in its own process. It does not open
/// user documents or create files. A successful bind alone does not validate PDF
/// rendering, annotations, or page editing.
pub fn verify_runtime(library_path: &Path) -> Result<(), PdfiumError> {
    let bindings = Pdfium::bind_to_library(library_path)?;
    let pdfium = Pdfium::new(bindings);
    let document = pdfium.create_new_pdf()?;
    drop(document);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::verify_runtime;
    use std::path::Path;

    #[test]
    fn missing_runtime_returns_an_error() {
        // An empty path cannot name a PDFium DLL; no runtime is initialized.
        assert!(verify_runtime(Path::new("")).is_err());
    }
}
