use super::{OcrLanguage, OcrWord};
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const LIMIT: usize = 12_000_000;
const RESPONSE: usize = 12 * 1024 * 1024;

fn folder() -> Result<PathBuf, String> {
    if cfg!(debug_assertions) {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("native/ocr/5.5.2/windows-x64"))
    } else {
        Ok(std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("ocr"))
    }
}

pub(super) fn recognize(
    rgba: &[u8],
    width: u32,
    height: u32,
    lang: OcrLanguage,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<OcrWord>, String> {
    let cancel = || "已取消文字识别，未创建副本。".to_owned();
    if cancelled() {
        return Err(cancel());
    }
    if width == 0
        || height == 0
        || width > 4096
        || height > 4096
        || width as usize * height as usize > LIMIT
        || rgba.len() != width as usize * height as usize * 4
    {
        return Err("识别图像无效：长边限 4096 像素，单页限 1200 万像素。".into());
    }
    let dir = folder()?;
    let mut cmd = Command::new(dir.join("RustReader.Ocr.exe"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .arg(match lang {
            OcrLanguage::Chinese => "zh",
            OcrLanguage::English => "en",
        })
        .current_dir(&dir)
        .env_remove("TESSDATA_PREFIX")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动离线识别组件（{}）：{e}", dir.display()))?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    // Both pipes must drain independently: a large page, or cancellation
    // before the child reads stdin, must never pin the PDF/app thread.
    thread::scope(|s| {
        let sender = s.spawn(move || -> std::io::Result<()> {
            input.write_all(&width.to_le_bytes())?;
            input.write_all(&height.to_le_bytes())?;
            let mut row = Vec::with_capacity(width as usize);
            for pixels in rgba.chunks_exact(width as usize * 4) {
                row.clear();
                for pixel in pixels.as_chunks::<4>().0 {
                    let gray = (77 * u32::from(pixel[0])
                        + 150 * u32::from(pixel[1])
                        + 29 * u32::from(pixel[2])
                        + 128)
                        >> 8;
                    let alpha = u32::from(pixel[3]);
                    row.push(((gray * alpha + 255 * (255 - alpha) + 127) / 255) as u8);
                }
                input.write_all(&row)?;
            }
            Ok(())
        });
        let reader = s.spawn(move || -> std::io::Result<Vec<u8>> {
            let mut bytes = Vec::new();
            output.take(RESPONSE as u64 + 1).read_to_end(&mut bytes)?;
            Ok(bytes)
        });
        let status = loop {
            if cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(cancel());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("无法等待识别组件：{e}"));
                }
            }
        };
        if !status.success() {
            return Err(match status.code() {
                Some(3) => {
                    "缺少或无法读取所选 OCR 语言模型，请补全便携包的 ocr/tessdata 目录。".into()
                }
                Some(4) => "离线识别组件未收到完整的页面图像。".into(),
                Some(6) => "检测到竖排、倾斜或无法定位的文字，请先将扫描页转正再识别。".into(),
                _ => format!("离线识别组件未能完成此页（{status}）。"),
            });
        }
        sender
            .join()
            .map_err(|_| "识别图像传输中断。")?
            .map_err(|e| e.to_string())?;
        let data = reader
            .join()
            .map_err(|_| "接收文字识别结果失败。")?
            .map_err(|e| e.to_string())?;
        decode(&data, width, height)
    })
}

fn decode(data: &[u8], width: u32, height: u32) -> Result<Vec<OcrWord>, String> {
    let invalid = || "离线识别组件返回了无效的文字或位置。".to_owned();
    if data.len() > RESPONSE {
        return Err("单页识别结果过大。".into());
    }
    let mut records = data.strip_prefix(b"RRW1").ok_or_else(invalid)?;
    let mut words = Vec::new();
    let mut previous = 0;
    while !records.is_empty() {
        let (hdr, rest) = records.split_at_checked(24).ok_or_else(invalid)?;
        let u = |i: usize| u32::from_le_bytes(hdr[i * 4..i * 4 + 4].try_into().unwrap());
        let (line, l, t, r, b, n) = (u(0) as usize, u(1), u(2), u(3), u(4), u(5) as usize);
        if line < previous
            || l >= r
            || t >= b
            || r > width
            || b > height
            || !(1..=65536).contains(&n)
        {
            return Err(invalid());
        }
        let (txt, next) = rest.split_at_checked(n).ok_or_else(invalid)?;
        let text = std::str::from_utf8(txt).map_err(|_| invalid())?.trim();
        // Tesseract may label a horizontal rule as a single space. It has
        // no searchable characters; it is not a corrupted page response.
        if text.is_empty() {
            previous = line;
            records = next;
            continue;
        }
        if text.chars().any(char::is_control) {
            return Err(invalid());
        }
        words.push(OcrWord {
            text: text.to_owned(),
            bounds: [l as f32, t as f32, r as f32, b as f32],
            line,
        });
        previous = line;
        records = next;
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(out: &mut Vec<u8>, line: u32, bounds: [u32; 4], word: &str) {
        for n in [
            line,
            bounds[0],
            bounds[1],
            bounds[2],
            bounds[3],
            word.len() as u32,
        ] {
            out.extend(n.to_le_bytes());
        }
        out.extend(word.as_bytes());
    }
    #[test]
    fn separator_rule_is_not_text_or_an_invalid_document() {
        let mut data = b"RRW1".to_vec();
        record(&mut data, 0, [3, 4, 9, 12], "档案");
        record(&mut data, 1, [1, 14, 59, 16], " ");
        record(&mut data, 2, [4, 19, 29, 30], "Reference");
        let words = decode(&data, 60, 32).unwrap();
        assert_eq!(
            words
                .iter()
                .map(|w| (w.line, w.text.as_str()))
                .collect::<Vec<_>>(),
            [(0, "档案"), (2, "Reference")]
        );
        assert_eq!(words[1].bounds, [4., 19., 29., 30.]);
        record(&mut data, 3, [3, 4, 70, 12], "bad bounds");
        assert!(decode(&data, 60, 32).is_err());
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires the native runtime from scripts/setup-ocr.ps1"]
    fn active_page_cancellation_returns_before_recognition_finishes() {
        use std::time::Instant;
        let (w, h) = (3200, 3200);
        let mut rgba = vec![255; w * h * 4];
        for y in (60..h - 10).step_by(32) {
            for x in (40..w - 26).step_by(64) {
                for dy in 0..10 {
                    rgba[((y + dy) * w + x) * 4..((y + dy) * w + x + 25) * 4].fill(0);
                }
            }
        }
        let now = Instant::now();
        let result = recognize(&rgba, w as u32, h as u32, OcrLanguage::Chinese, &|| {
            now.elapsed() >= Duration::from_millis(120)
        });
        assert!(result.unwrap_err().contains("取消"));
        assert!(now.elapsed() < Duration::from_secs(3));
    }
}
