use super::*;
use chardetng::EncodingDetector;
use encoding_rs::{BIG5, Encoding, GB18030, UTF_8};
use std::{fs::File, io::Read};

mod headings;
#[cfg(test)]
mod tests;

const MAX_BYTES: u64 = 128 * 1024 * 1024;

pub(super) fn preset(book: &mut Book, rule: &super::OutlineRule) {
    if matches!(rule, OutlineRule::Chapters | OutlineRule::Numbered) {
        book.toc.clear();
        for block in &mut book.blocks {
            block.heading = 0;
        }
        headings::detect(book, rule);
    }
}

pub(super) fn read(path: &Path, requested: &str) -> Result<Book, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("无法读取 TXT：{e}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("TXT 文件超过 128 MiB。".into());
    }
    let mut book = Book {
        title: file_title(path),
        ..Default::default()
    };
    let enc = match requested {
        "Big5" => BIG5,
        "GB18030" => GB18030,
        "UTF-8" => UTF_8,
        _ => detect(&bytes),
    };
    book.encoding = match enc {
        _ if enc == GB18030 => "GB18030",
        _ if enc == BIG5 => "Big5",
        _ => enc.name(),
    }
    .into();
    let (decoded, errors) = enc.decode_with_bom_removal(&bytes);
    if errors {
        book.warnings
            .push("部分文字无法解码，请在「Aa 排版」切换编码。".into());
    }
    let normalized = if decoded.contains('\r') {
        decoded.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        decoded
    };
    let mut offset = 0;
    let resource: Arc<str> = "".into();
    for line in normalized.split('\n') {
        book.paragraph(
            Block {
                resource: resource.clone(),
                text: line.into(),
                ..Default::default()
            },
            &mut offset,
        )?;
    }
    if normalized.trim().is_empty() {
        book.warnings.push("文档没有正文。".into());
    } else {
        headings::detect(&mut book, &OutlineRule::Smart);
    }
    Ok(book)
}

fn detect(bytes: &[u8]) -> &'static Encoding {
    if let Some((enc, _)) = Encoding::for_bom(bytes) {
        return enc;
    }
    if std::str::from_utf8(bytes).is_ok() {
        return UTF_8;
    }
    let mut detector = EncodingDetector::new();
    detector.feed(
        &bytes[..bytes.len().min(256 * 1024)],
        bytes.len() <= 256 * 1024,
    );
    if detector.guess(None, false) == BIG5 {
        BIG5
    } else {
        GB18030
    }
}
