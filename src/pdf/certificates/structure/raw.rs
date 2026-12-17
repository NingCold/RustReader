//! Raw offsets are authenticated data. Follow the real xref entry; never search
//! for the first /Contents token or trust offsets claimed by a signature alone.
use super::Result;
use lopdf::{Document, ObjectId, xref::XrefEntry};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
type Dict = BTreeMap<Vec<u8>, Range<usize>>;
fn ws(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}
fn delim(b: u8) -> bool {
    ws(b) || b"()<>[]{}/%".contains(&b)
}
fn hex(b: u8) -> Result<u8> {
    (b as char)
        .to_digit(16)
        .map(|v| v as u8)
        .ok_or_else(|| "无效的十六进制 PDF 字符。".into())
}
#[derive(Clone)]
struct Lex<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Lex<'a> {
    fn new(b: &'a [u8], p: usize) -> Self {
        Self { b, p }
    }
    fn space(&mut self) {
        while self.b.get(self.p).is_some_and(|c| ws(*c)) {
            self.p += 1
        }
    }
    fn skip(&mut self) {
        loop {
            self.space();
            if self.b.get(self.p) != Some(&b'%') {
                break;
            }
            while self.b.get(self.p).is_some_and(|c| !matches!(c, 10 | 13)) {
                self.p += 1
            }
        }
    }
    fn take(&mut self, s: &[u8]) -> bool {
        if self.b.get(self.p..).is_some_and(|v| v.starts_with(s)) {
            self.p += s.len();
            true
        } else {
            false
        }
    }
    fn token(&mut self) -> Result<&'a [u8]> {
        self.skip();
        let k = self.p;
        while self.b.get(self.p).is_some_and(|c| !delim(*c)) {
            self.p += 1
        }
        if k == self.p {
            return Err("缺少 PDF 标记。".into());
        }
        Ok(&self.b[k..self.p])
    }
    fn uint(&mut self) -> Result<usize> {
        decimal(self.token()?)
    }
    fn name(&mut self) -> Result<Vec<u8>> {
        self.skip();
        if !self.take(b"/") {
            return Err("签名字典键不是名称。".into());
        }
        let mut n = vec![];
        while let Some(&c) = self.b.get(self.p) {
            if delim(c) {
                break;
            }
            self.p += 1;
            if c == b'#' {
                let h = self
                    .b
                    .get(self.p..self.p + 2)
                    .ok_or("不完整的 PDF 名称。")?;
                n.push(hex(h[0])? * 16 + hex(h[1])?);
                self.p += 2
            } else {
                n.push(c)
            }
        }
        Ok(n)
    }
    fn value(&mut self, depth: usize) -> Result<()> {
        if depth > 96 {
            return Err("签名相关对象嵌套过深。".into());
        }
        self.skip();
        if self.take(b"<<") {
            self.dict_body(depth + 1, false)?;
            return Ok(());
        }
        if self.take(b"[") {
            loop {
                self.skip();
                if self.take(b"]") {
                    return Ok(());
                }
                self.value(depth + 1)?
            }
        }
        if self.take(b"(") {
            let mut n = 1usize;
            while let Some(&c) = self.b.get(self.p) {
                self.p += 1;
                match c {
                    b'\\' => {
                        if self.p >= self.b.len() {
                            break;
                        }
                        self.p += 1
                    }
                    b'(' => n += 1,
                    b')' => {
                        n -= 1;
                        if n == 0 {
                            return Ok(());
                        }
                    }
                    _ => {}
                }
            }
            return Err("PDF 字符串未闭合。".into());
        }
        if self.take(b"<") {
            while let Some(&c) = self.b.get(self.p) {
                self.p += 1;
                if c == b'>' {
                    return Ok(());
                }
                if !ws(c) {
                    hex(c)?;
                }
            }
            return Err("签名十六进制字串未闭合。".into());
        }
        if self.b.get(self.p) == Some(&b'/') {
            self.name()?;
            return Ok(());
        }
        let word = self.token()?;
        if word.iter().all(u8::is_ascii_digit) {
            let mut tail = self.clone();
            if tail.uint().is_ok() && tail.token().ok() == Some(b"R") {
                self.p = tail.p;
            }
        }
        Ok(())
    }
    fn dict_body(&mut self, depth: usize, collect: bool) -> Result<Dict> {
        let mut d = Dict::new();
        loop {
            self.skip();
            if self.take(b">>") {
                return Ok(d);
            }
            let k = self.name()?;
            self.skip();
            let start = self.p;
            self.value(depth + 1)?;
            if collect && d.insert(k, start..self.p).is_some() {
                return Err("签名相关字典包含重复键。".into());
            }
        }
    }
    fn dict(&mut self) -> Result<Dict> {
        self.skip();
        if !self.take(b"<<") {
            return Err("未找到直接 PDF 字典。".into());
        }
        self.dict_body(0, true)
    }
    fn obj_header(&mut self) -> Result<ObjectId> {
        let a = self.uint()?.try_into()?;
        let g = self.uint()?.try_into()?;
        if self.token()? != b"obj" {
            return Err("交叉引用位置不是间接对象。".into());
        }
        Ok((a, g))
    }
}
fn decimal(s: &[u8]) -> Result<usize> {
    if s.is_empty() || !s.iter().all(u8::is_ascii_digit) {
        return Err("签名覆盖范围不是非负整数。".into());
    }
    Ok(std::str::from_utf8(s)?.parse()?)
}
pub(super) fn offset(d: &Document, id: ObjectId) -> Result<usize> {
    match d.reference_table.entries.get(&id.0) {
        Some(XrefEntry::Normal { offset, generation }) if *generation == id.1 => {
            Ok(*offset as usize)
        }
        _ => Err("签名字典必须是具有精确文件偏移的独立间接对象。".into()),
    }
}
pub(super) struct Signature {
    pub gap: Range<usize>,
    pub nums: [Range<usize>; 4],
}
pub(super) fn signature(b: &[u8], pos: usize, id: ObjectId) -> Result<Signature> {
    if pos >= b.len() || !b[pos].is_ascii_digit() {
        return Err("签名字典偏移不精确。".into());
    }
    let mut p = Lex::new(b, pos);
    if p.obj_header()? != id {
        return Err("签名字典编号与交叉引用不符。".into());
    }
    let d = p.dict()?;
    if p.token()? != b"endobj" {
        return Err("签名字典未正常结束。".into());
    }
    let gap = d
        .get(b"Contents".as_slice())
        .ok_or("缺少 /Contents。")?
        .clone();
    if b[gap.start] != b'<' || b.get(gap.start + 1) == Some(&b'<') || b[gap.end - 1] != b'>' {
        return Err("仅支持直接十六进制签名容器。".into());
    }
    let br = d.get(b"ByteRange".as_slice()).ok_or("缺少 /ByteRange。")?;
    p.p = br.start;
    if !p.take(b"[") {
        return Err("签名必须有四项直接字节范围。".into());
    }
    let mut nums = vec![];
    for _ in 0..4 {
        p.skip();
        let s = p.p;
        p.uint()?;
        nums.push(s..p.p);
    }
    p.skip();
    if !p.take(b"]") || p.p != br.end {
        return Err("仅支持恰好排除签名容器的四项字节范围。".into());
    }
    Ok(Signature {
        gap,
        nums: nums.try_into().unwrap(),
    })
}
pub(super) fn checked_end(b: &[u8], s: &Signature) -> Result<usize> {
    let n = s
        .nums
        .iter()
        .map(|r| decimal(&b[r.clone()]))
        .collect::<Result<Vec<_>>>()?;
    if n[0] != 0 || n[1] != s.gap.start || n[2] != s.gap.end || n[3] == 0 {
        return Err("签名只允许排除自身 /Contents；字节范围与实际对象不符。".into());
    }
    n[2].checked_add(n[3])
        .filter(|&v| v <= b.len())
        .ok_or_else(|| "签名范围超出文件。".into())
}
pub(super) fn contents(b: &[u8], r: Range<usize>) -> Result<Vec<u8>> {
    if r.len() > 4 * 1024 * 1024 {
        return Err("签名容器过大。".into());
    }
    let mut out = vec![];
    let mut high = None;
    for &c in &b[r.start + 1..r.end - 1] {
        if ws(c) {
            continue;
        }
        let n = hex(c)?;
        if let Some(h) = high.take() {
            out.push(h * 16 + n)
        } else {
            high = Some(n)
        }
    }
    if high.is_some() {
        return Err("签名容器的十六进制长度为奇数。".into());
    }
    Ok(out)
}
/// Authenticate the advertised end: a complete EOF and matching startxref, not
/// merely a parser which silently repairs a truncated/suffixed input.
pub(super) fn eof_xref(b: &[u8]) -> Result<usize> {
    let mut end = b.len();
    while end > 0 && ws(b[end - 1]) {
        end -= 1
    }
    let prefix = b
        .get(..end)
        .and_then(|s| s.strip_suffix(b"%%EOF"))
        .ok_or("签名修订没有完整的 %%EOF。")?;
    if prefix.last().is_none_or(|c| !ws(*c)) {
        return Err("PDF 修订的 EOF 边界无效。".into());
    }
    let mut i = prefix.len();
    while i > 0 && ws(prefix[i - 1]) {
        i -= 1
    }
    let last = i;
    while i > 0 && prefix[i - 1].is_ascii_digit() {
        i -= 1
    }
    let x = decimal(&prefix[i..last])?;
    if i == 0 || !ws(prefix[i - 1]) {
        return Err("PDF 修订缺少 startxref。".into());
    }
    while i > 0 && ws(prefix[i - 1]) {
        i -= 1
    }
    if !prefix[..i].ends_with(b"startxref") || i <= 9 || !ws(prefix[i - 10]) {
        return Err("PDF 修订的 startxref 不正确。".into());
    }
    Ok(x)
}
fn section(b: &[u8], offset: usize) -> Result<(Option<usize>, usize)> {
    let mut p = Lex::new(b, offset);
    let d = if p.b.get(p.p..).is_some_and(|s| s.starts_with(b"xref")) {
        if p.token()? != b"xref" {
            return Err("交叉引用表头无效。".into());
        }
        loop {
            let t = p.token()?;
            if t == b"trailer" {
                break;
            }
            decimal(t)?;
            let count = p.uint()?;
            if count > b.len() / 4 {
                return Err("交叉引用条数越界。".into());
            }
            for _ in 0..count {
                p.uint()?;
                p.uint()?;
                if !matches!(p.token()?, b"f" | b"n") {
                    return Err("交叉引用条目未知。".into());
                }
            }
        }
        p.dict()?
    } else {
        p.obj_header()?;
        let d = p.dict()?;
        let ty = d.get(b"Type".as_slice()).ok_or("交叉引用流缺少类型。")?;
        if Lex::new(b, ty.start).name()? != b"XRef" {
            return Err("交叉引用位置不是 XRef 流。".into());
        }
        let len = decimal(
            &b[d.get(b"Length".as_slice())
                .ok_or("交叉引用流缺少直接长度。")?
                .clone()],
        )?;
        if p.token()? != b"stream" {
            return Err("交叉引用流未开始。".into());
        }
        if !(p.take(b"\r\n") || p.take(b"\n") || p.take(b"\r")) {
            return Err("交叉引用流边界无效。".into());
        }
        p.p =
            p.p.checked_add(len)
                .filter(|v| *v <= b.len())
                .ok_or("交叉引用流长度越界。")?;
        if p.token()? != b"endstream" || p.token()? != b"endobj" {
            return Err("交叉引用流未结束。".into());
        }
        d
    };
    if d.contains_key(b"XRefStm".as_slice()) {
        return Err("混合交叉引用修订暂不支持严格签名验证。".into());
    }
    let prev = d
        .get(b"Prev".as_slice())
        .map(|r| decimal(&b[r.clone()]))
        .transpose()?;
    // Read the revision terminator from the *end* of the xref structure: bytes
    // inside a binary xref stream cannot masquerade as an earlier EOF.
    if p.token()? != b"startxref" || p.uint()? != offset {
        return Err("交叉引用未被本修订的 startxref 正确终结。".into());
    }
    p.space();
    if !p.take(b"%%EOF") || eof_xref(&b[..p.p])? != offset {
        return Err("修订缺少合法的 EOF。".into());
    }
    Ok((prev, p.p))
}
pub(super) fn revisions(b: &[u8], latest: usize) -> Result<Vec<(usize, usize)>> {
    let mut revs = vec![];
    let mut seen = BTreeSet::new();
    let mut cur = Some(latest);
    let mut upper = b.len();
    while let Some(x) = cur {
        if x >= upper || !seen.insert(x) || seen.len() > 64 {
            return Err("修订链回跳、线性化布局或超过 64 版，不能严格核验。".into());
        }
        let (prev, eof) = section(b, x)?;
        if eof > upper {
            return Err("相邻 PDF 修订互相重叠。".into());
        }
        revs.push((x, eof));
        upper = x;
        cur = prev;
    }
    Ok(revs)
}
