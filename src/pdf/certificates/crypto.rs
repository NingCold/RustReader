//! Only the Windows-managed helper may invoke a certificate private key.
//! Content and CMS travel by anonymous pipes, never via temporary PDF files.
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub(super) struct Verdict {
    pub integrity: bool,
    pub signer: String,
    pub trusted: Option<bool>,
    pub trust_detail: String,
}
#[cfg(windows)]
mod win {
    use super::Verdict;
    use std::{
        fs,
        io::Write,
        os::windows::process::CommandExt,
        path::Path,
        process::{Command, Output, Stdio},
    };
    const HIDDEN: u32 = 0x08000000;
    pub(super) fn folder() -> Result<tempfile::TempDir, String> {
        let mut b = tempfile::Builder::new();
        b.prefix("rustreader-cert-");
        #[cfg(test)]
        let dir = {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".cache");
            fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            b.tempdir_in(root)
        };
        #[cfg(not(test))]
        let dir = b.tempdir();
        dir.map_err(|e| format!("无法准备证书组件目录：{e}"))
    }
    pub(super) fn run(
        exe: &Path,
        args: &[&str],
        write: impl FnOnce(&mut std::process::ChildStdin) -> std::io::Result<()>,
    ) -> Result<Output, String> {
        let mut child = Command::new(exe)
            .args(args)
            .current_dir(exe.parent().unwrap())
            .creation_flags(HIDDEN)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("无法启动 Windows 证书组件：{e}"))?;
        let input = write(&mut child.stdin.take().unwrap());
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if !output.status.success() && output.status.code() != Some(2) {
            let message = String::from_utf8_lossy(&output.stderr);
            return Err(if message.trim().is_empty() {
                format!("证书组件异常退出：{}", output.status)
            } else {
                message.trim().into()
            });
        }
        if output.status.success() {
            input.map_err(|e| format!("证书组件未读完签名数据：{e}"))?;
        }
        Ok(output)
    }
    fn operation(mode: &str, covered: &[u8], cms: Option<&[u8]>) -> Result<Output, String> {
        if covered.is_empty() || covered.len() > i32::MAX as usize - 128 {
            return Err("待签名或验证的字节范围为空或过大。".into());
        }
        if cms.is_some_and(|c| c.is_empty() || c.len() > 4 * 1024 * 1024) {
            return Err("CMS 为空或超过 4 MiB。".into());
        }
        let dir = folder()?;
        let exe = dir.path().join("RustReader.Cms.exe");
        fs::write(
            &exe,
            include_bytes!(concat!(env!("OUT_DIR"), "/RustReader.Cms.exe")),
        )
        .and_then(|()| {
            fs::write(
                dir.path().join("RustReader.Trust.exe"),
                include_bytes!(concat!(env!("OUT_DIR"), "/RustReader.Trust.exe")),
            )
        })
        .map_err(|e| format!("证书组件未能写入临时目录：{e}"))?;
        run(&exe, &[mode], |input| {
            for blob in std::iter::once(covered).chain(cms) {
                input.write_all(&(blob.len() as u32).to_le_bytes())?;
                input.write_all(blob)?;
            }
            Ok(())
        })
    }
    pub(super) fn sign(covered: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let r = operation("sign", covered, None)?;
        if r.status.code() == Some(2) {
            return Ok(None);
        }
        if r.stdout.is_empty() {
            return Err("Windows 未返回签名。".into());
        }
        Ok(Some(r.stdout))
    }
    pub(super) fn verify(covered: &[u8], cms: &[u8]) -> Result<Verdict, String> {
        let r = operation("verify", covered, Some(cms))?;
        serde_json::from_slice(&r.stdout).map_err(|e| format!("证书组件返回了无效的验证结果：{e}"))
    }
}
pub(super) fn sign(covered: &[u8]) -> Result<Option<Vec<u8>>, String> {
    #[cfg(windows)]
    {
        win::sign(covered)
    }
    #[cfg(not(windows))]
    {
        let _ = covered;
        Err("证书签名需要 Windows。".into())
    }
}
pub(super) fn verify(covered: &[u8], cms: &[u8]) -> Result<Verdict, String> {
    #[cfg(windows)]
    {
        win::verify(covered, cms)
    }
    #[cfg(not(windows))]
    {
        let _ = (covered, cms);
        Err("证书验签需要 Windows。".into())
    }
}
#[cfg(all(test, windows))]
pub(super) fn sign_ephemeral(covered: &[u8]) -> Result<Option<Vec<u8>>, String> {
    use std::{
        io::Write,
        path::{Path, PathBuf},
        process::Command,
    };
    let dir = win::folder()?;
    let exe = dir.path().join("EphemeralCms.exe");
    let csc = PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot 缺失")?)
        .join("Microsoft.NET/Framework64/v4.0.30319/csc.exe");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/certificates");
    let build = Command::new(csc)
        .env_remove("LIB")
        .args([
            "/nologo",
            "/target:exe",
            "/platform:x64",
            "/utf8output",
            "/codepage:65001",
            "/r:System.Security.dll",
            "/r:System.Windows.Forms.dll",
            "/r:System.Drawing.dll",
            "/r:System.Runtime.Serialization.dll",
        ])
        .arg(format!("/out:{}", exe.display()))
        .arg(src.join("Cms.cs"))
        .arg(src.join("Picker.cs"))
        .arg(src.join("qa").join("EphemeralCms.cs"))
        .output()
        .map_err(|e| e.to_string())?;
    if !build.status.success() {
        return Err(String::from_utf8_lossy(&build.stdout).into_owned());
    }
    Ok(Some(
        win::run(&exe, &["--pipe"], |input| input.write_all(covered))?.stdout,
    ))
}
