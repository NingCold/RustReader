//! Strict, bounded fixed-width ToUnicode maps. Do not accept a lossy fallback to Latin.
use super::Result;
use std::collections::BTreeMap;

enum Token<'a> {
    Hex(&'a [u8]),
    Word(&'a [u8]),
    Open,
    Close,
}
fn tokens(bytes: &[u8]) -> Result<Vec<Token<'_>>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        i += 1;
        match c {
            c if c.is_ascii_whitespace() || c == 0 => {}
            b'%' => {
                while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                    i += 1
                }
            }
            b'(' => {
                let mut depth = 1;
                while i < bytes.len() && depth > 0 {
                    let c = bytes[i];
                    i += 1;
                    match c {
                        b'\\' => i = (i + 1).min(bytes.len()),
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                }
                if depth > 0 {
                    return Err("字体字符映射字串未闭合。".into());
                }
            }
            b'<' if bytes.get(i) == Some(&b'<') => i += 1,
            b'<' => {
                let j = i;
                i += bytes[i..]
                    .iter()
                    .position(|b| *b == b'>')
                    .ok_or("字符映射十六进制字串未闭合。")?;
                out.push(Token::Hex(&bytes[j..i]));
                i += 1
            }
            b'[' => out.push(Token::Open),
            b']' => out.push(Token::Close),
            b'>' | b'/' | b'{' | b'}' => {}
            _ => {
                let start = i - 1;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !b"%()<>[]{}/".contains(&bytes[i])
                {
                    i += 1
                }
                out.push(Token::Word(&bytes[start..i]));
            }
        }
        if out.len() > 400_000 {
            return Err("字体字符映射过大。".into());
        }
    }
    Ok(out)
}
fn hex(t: Option<&Token>) -> Result<Vec<u8>> {
    let Some(Token::Hex(data)) = t else {
        return Err("字体映射缺少十六进制代码。".into());
    };
    let mut v = Vec::new();
    for &c in *data {
        if c.is_ascii_whitespace() {
            continue;
        }
        v.push(
            (c as char)
                .to_digit(16)
                .ok_or("字体映射含无效十六进制数字。")? as u8,
        )
    }
    if !v.len().is_multiple_of(2) || v.is_empty() || v.len() > 64 {
        return Err("字体映射代码长度不支持。".into());
    }
    Ok(v.as_chunks::<2>()
        .0
        .iter()
        .map(|[hi, lo]| hi * 16 + lo)
        .collect())
}
fn source(t: Option<&Token>, n: usize) -> Result<u16> {
    let v = hex(t)?;
    if v.len() != n {
        return Err("混合字节长度的字体映射暂只读。".into());
    }
    Ok(if n == 1 {
        u16::from(v[0])
    } else {
        u16::from_be_bytes([v[0], v[1]])
    })
}
fn one(v: &[u8]) -> Option<char> {
    if !v.len().is_multiple_of(2) {
        return None;
    }
    let u = v
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&bytes| u16::from_be_bytes(bytes))
        .collect::<Vec<_>>();
    let s = String::from_utf16(&u).ok()?;
    let mut it = s.chars();
    let c = it.next()?;
    it.next().is_none().then_some(c)
}
pub(super) fn parse(data: &[u8], n: usize) -> Result<BTreeMap<u16, Option<char>>> {
    let t = tokens(data)?;
    let mut map = BTreeMap::new();
    let mut codespaces = Vec::new();
    let mut i = 0;
    while i < t.len() {
        let mode = match &t[i] {
            Token::Word(b"usecmap") => return Err("继承的字符映射暂只读。".into()),
            Token::Word(m @ (b"begincodespacerange" | b"beginbfchar" | b"beginbfrange")) => *m,
            _ => {
                i += 1;
                continue;
            }
        };
        let count = if i > 0
            && let Token::Word(num) = &t[i - 1]
        {
            std::str::from_utf8(num)?.parse::<usize>()?
        } else {
            return Err("字体映射缺少条数。".into());
        };
        if count > 65_536 {
            return Err("字体映射过大。".into());
        }
        i += 1;
        for _ in 0..count {
            let first = source(t.get(i), n)?;
            i += 1;
            if mode == b"begincodespacerange" {
                let last = source(t.get(i), n)?;
                i += 1;
                if first > last {
                    return Err("字体代码区间倒置。".into());
                }
                codespaces.push((first, last));
                continue;
            }
            let last = if mode == b"beginbfrange" {
                let v = source(t.get(i), n)?;
                i += 1;
                v
            } else {
                first
            };
            if last < first {
                return Err("字体字符区间倒置。".into());
            }
            let array = matches!(t.get(i), Some(Token::Open));
            if array {
                i += 1;
            }
            let mut dst = hex(t.get(i))?;
            i += 1;
            for code in first..=last {
                if code > first {
                    if array {
                        dst = hex(t.get(i))?;
                        i += 1;
                    } else {
                        let d = dst.last_mut().ok_or("空映射。")?;
                        *d = d.checked_add(1).ok_or("跨字节的字体映射不明确。")?;
                    }
                }
                if map.insert(code, one(&dst)).is_some() {
                    return Err("字体存在重复的字符映射。".into());
                }
            }
            if array {
                if !matches!(t.get(i), Some(Token::Close)) {
                    return Err("字体字符数组长度不符。".into());
                }
                i += 1;
            }
        }
        let end = if mode == b"beginbfchar" {
            b"endbfchar".as_slice()
        } else if mode == b"beginbfrange" {
            b"endbfrange".as_slice()
        } else {
            b"endcodespacerange".as_slice()
        };
        if !matches!(t.get(i),Some(Token::Word(w)) if *w==end) {
            return Err("字体映射段没有正常结束。".into());
        }
        i += 1;
    }
    if map.is_empty()
        || codespaces.is_empty()
        || map
            .keys()
            .any(|c| !codespaces.iter().any(|(a, b)| a <= c && c <= b))
    {
        return Err("字体代码不在声明的编码范围。".into());
    }
    Ok(map)
}
