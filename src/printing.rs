//! Hand prepared page images to the native Windows print preview. The caller
//! keeps their temporary directory alive until this blocking call returns.
use crate::pdf::output::PrintPage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintScale {
    Actual,
    Fit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintOutcome {
    Submitted,
    Cancelled,
}

pub fn preview_and_print(
    title: &str,
    pages: &[PrintPage],
    scale: PrintScale,
) -> Result<PrintOutcome, String> {
    #[cfg(windows)]
    {
        use serde::Serialize;
        use std::{fs, path::Path, process::Command};

        #[derive(Serialize)]
        struct Page<'a> {
            file: &'a Path,
            width: f32,
            height: f32,
            number: usize,
        }
        #[derive(Serialize)]
        struct Job<'a> {
            title: &'a str,
            fit: bool,
            pages: Vec<Page<'a>>,
        }
        let parent = pages
            .first()
            .and_then(|p| p.file.parent())
            .ok_or("没有可供打印的页面")?;
        let job = Job {
            title,
            fit: scale == PrintScale::Fit,
            pages: pages
                .iter()
                .map(|p| Page {
                    file: &p.file,
                    width: p.width_pt,
                    height: p.height_pt,
                    number: p.page + 1,
                })
                .collect(),
        };
        let folder = tempfile::Builder::new()
            .prefix("print-preview-")
            .tempdir_in(parent)
            .map_err(|e| format!("无法创建打印预览目录：{e}"))?;
        let exe = folder.path().join("RustReader.Print.exe");
        let manifest = folder.path().join("job.json");
        let payload = serde_json::to_vec(&job).map_err(|e| format!("打印页清单无效：{e}"))?;
        fs::write(&manifest, payload)
            .and_then(|()| {
                fs::write(
                    &exe,
                    include_bytes!(concat!(env!("OUT_DIR"), "/RustReader.Print.exe")),
                )
            })
            .map_err(|e| format!("无法准备打印预览：{e}"))?;
        let result = Command::new(&exe)
            .arg(&manifest)
            .output()
            .map_err(|e| format!("无法启动 Windows 打印预览：{e}"))?;
        match result.status.code() {
            Some(0) => Ok(PrintOutcome::Submitted),
            Some(2) => Ok(PrintOutcome::Cancelled),
            _ => {
                let detail = String::from_utf8_lossy(&result.stderr);
                Err(if detail.trim().is_empty() {
                    format!("Windows 打印预览异常退出：{}", result.status)
                } else {
                    format!("Windows 打印预览失败：{}", detail.trim())
                })
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (title, pages, scale);
        Err("打印预览需要 Windows。".to_owned())
    }
}
