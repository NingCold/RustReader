//! Byte-accurate PDF envelope for an external detached CMS signer. No signer
//! identity, certificate trust or signing time is inferred from PDF metadata.
use lopdf::{
    Dictionary, Document, IncrementalDocument, LoadOptions, Object, ObjectId, StringFormat,
    dictionary,
};
use std::{collections::BTreeSet, ops::Range};
mod raw;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Public<T> = std::result::Result<T, String>;
const CAPACITY: usize = 64 * 1024;
const WORK_LIMIT: usize = 1024 * 1024 * 1024;
pub(super) struct Prepared {
    bytes: Vec<u8>,
    gap: Range<usize>,
}
pub(super) struct Envelope {
    pub name: String,
    pub data: Public<Payload>,
}
pub(super) struct Payload {
    pub covered: Vec<u8>,
    pub cms: Vec<u8>,
    pub whole_file: bool,
}
fn covered(bytes: &[u8], gap: &Range<usize>, end: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(end - gap.len());
    v.extend_from_slice(&bytes[..gap.start]);
    v.extend_from_slice(&bytes[gap.end..end]);
    v
}
impl Prepared {
    pub(super) fn covered(&self) -> Vec<u8> {
        covered(&self.bytes, &self.gap, self.bytes.len())
    }
    pub(super) fn finish(mut self, cms: &[u8]) -> Public<Vec<u8>> {
        if cms.len() > CAPACITY {
            return Err("证书链及签名超过预留的 64 KiB，未生成文件。".into());
        }
        let end = der_len(cms).map_err(|e| e.to_string())?;
        if end != cms.len() {
            return Err("签名服务返回了附加的非 CMS 数据。".into());
        }
        let alphabet = b"0123456789ABCDEF";
        for (i, &v) in cms.iter().enumerate() {
            let at = self.gap.start + 1 + 2 * i;
            self.bytes[at] = alphabet[(v >> 4) as usize];
            self.bytes[at + 1] = alphabet[(v & 15) as usize]
        }
        Ok(self.bytes)
    }
}
fn der_len(bytes: &[u8]) -> Result<usize> {
    if bytes.first() != Some(&0x30) {
        return Err("签名容器不是 DER SEQUENCE。".into());
    }
    let n = *bytes.get(1).ok_or("CMS 长度不完整。")?;
    let (head, size) = if n < 128 {
        (2, usize::from(n))
    } else {
        let count = usize::from(n & 127);
        if count == 0 || count > 4 {
            return Err("CMS 长度不是受支持的确定 DER 长度。".into());
        }
        let part = bytes.get(2..2 + count).ok_or("CMS 长度截断。")?;
        let mut size = 0usize;
        for &b in part {
            size = (size << 8) | usize::from(b)
        }
        if part[0] == 0 || size < 128 {
            return Err("CMS 长度编码非最短。".into());
        }
        (2 + count, size)
    };
    if size == 0 || head + size > bytes.len() {
        return Err("CMS 序列不完整或为空。".into());
    }
    Ok(head + size)
}
fn load(b: &[u8]) -> Result<Document> {
    if !b.starts_with(b"%PDF-") {
        return Err("PDF 文件头之前有其他数据，无法可靠核对文档结构。".into());
    }
    let d = Document::load_mem_with_options(
        b,
        LoadOptions {
            strict: true,
            ..Default::default()
        },
    )?;
    if d.is_encrypted() || d.was_encrypted() {
        return Err("此操作不支持受密码保护的 PDF。".into());
    }
    if d.xref_recovery.is_some() {
        return Err("交叉引用需要修复，无法可靠核对文档结构。".into());
    }
    Ok(d)
}
fn signed_dict(d: &Dictionary) -> bool {
    d.has(b"ByteRange")
        || matches!(
            d.get(b"Type").and_then(Object::as_name).ok(),
            Some(b"Sig" | b"DocTimeStamp")
        )
}
fn suspect(v: &Object) -> bool {
    match v {
        Object::Dictionary(d) => signed_dict(d) || d.iter().any(|(_, v)| suspect(v)),
        Object::Array(a) => a.iter().any(suspect),
        Object::Stream(s) => signed_dict(&s.dict) || s.dict.iter().any(|(_, v)| suspect(v)),
        _ => false,
    }
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Link {
    field: ObjectId,
    name: String,
    sig: ObjectId,
    pos: Option<usize>,
}
struct Item {
    link: Link,
    profile: Public<()>,
}
fn profile(d: &Document, id: ObjectId) -> Result<()> {
    let f = d.get_dictionary(id)?;
    if let Ok(ty) = f.get(b"Type")
        && ty.as_name()? != b"Sig"
    {
        return Err("不支持时间戳或此类签名对象。".into());
    }
    f.get(b"Filter")?.as_name()?;
    if !matches!(
        f.get(b"SubFilter")?.as_name()?,
        b"adbe.pkcs7.detached" | b"ETSI.CAdES.detached"
    ) {
        return Err("仅支持分离式 PKCS#7 / CAdES 签名。".into());
    }
    if f.iter().any(|(_, v)| matches!(v, Object::Reference(_))) {
        return Err("签名字典的关键数据必须直接存储。".into());
    }
    Ok(())
}
struct Fields {
    names: BTreeSet<String>,
    items: Vec<Item>,
    seen: BTreeSet<ObjectId>,
}
impl Fields {
    fn read(d: &Document) -> Result<Self> {
        let mut s = Self {
            names: BTreeSet::new(),
            items: vec![],
            seen: BTreeSet::new(),
        };
        if let Ok(f) = d.catalog()?.get(b"AcroForm") {
            let f = d.dereference(f)?.1.as_dict()?;
            if let Ok(a) = f.get(b"Fields") {
                for v in d.dereference(a)?.1.as_array()? {
                    s.walk(d, v.as_reference()?, None, "", false, 0)?;
                }
            }
        }
        Ok(s)
    }
    fn walk(
        &mut self,
        doc: &Document,
        id: ObjectId,
        expected: Option<ObjectId>,
        prefix: &str,
        is_sig: bool,
        depth: usize,
    ) -> Result<()> {
        if !self.seen.insert(id) || depth > 96 {
            return Err("表单字段层级循环或重复。".into());
        }
        let d = doc.get_dictionary(id)?;
        if d.get(b"Parent")
            .ok()
            .map(Object::as_reference)
            .transpose()?
            != expected
        {
            return Err("表单字段 Parent/Kids 不一致。".into());
        }
        let part = d
            .get(b"T")
            .ok()
            .map(lopdf::decode_text_string)
            .transpose()?
            .unwrap_or_default();
        let name = if prefix.is_empty() {
            part
        } else if part.is_empty() {
            prefix.to_owned()
        } else {
            format!("{prefix}.{part}")
        };
        self.names.insert(name.clone());
        let sig = match d.get(b"FT") {
            Ok(v) => v.as_name()? == b"Sig",
            Err(_) => is_sig,
        };
        if sig
            && let Ok(v) = d.get(b"V")
            && !matches!(v, Object::Null)
        {
            let sig = v
                .as_reference()
                .map_err(|_| "签名字段值不是独立的间接签名字典。")?;
            self.items.push(Item {
                profile: profile(doc, sig).map_err(|e| e.to_string()),
                link: Link {
                    field: id,
                    name: name.clone(),
                    sig,
                    pos: raw::offset(doc, sig).ok(),
                },
            });
        }
        if let Ok(k) = d.get(b"Kids") {
            for v in doc.dereference(k)?.1.as_array()? {
                self.walk(doc, v.as_reference()?, Some(id), &name, sig, depth + 1)?;
            }
        }
        Ok(())
    }
}
fn writable(doc: &Document) -> Result<()> {
    if doc.objects.values().any(suspect)
        || doc.catalog()?.has(b"Perms")
        || !Fields::read(doc)?.items.is_empty()
    {
        return Err("文档已有签名、认证或使用权限记录，保持只读。".into());
    }
    Ok(())
}
fn read_array(doc: &Document, d: &Dictionary, k: &[u8]) -> Result<Vec<Object>> {
    if let Ok(v) = d.get(k) {
        Ok(doc.dereference(v)?.1.as_array()?.clone())
    } else {
        Ok(vec![])
    }
}
fn writable_source(bytes: &[u8]) -> Result<Document> {
    let doc = load(bytes)?;
    let x = raw::eof_xref(bytes)?;
    if x != doc.xref_start {
        return Err("PDF 结束位置与交叉引用不符。".into());
    }
    let revs = raw::revisions(bytes, x)?;
    if !proper_tail(&bytes[revs[0].1..]) {
        return Err("最后一次 PDF 修订后还有未识别的数据。".into());
    }
    writable(&doc)?;
    let mut work = bytes.len();
    for &(x, eof) in &revs[1..] {
        work = work.checked_add(eof).ok_or("文档过大。")?;
        if work > WORK_LIMIT {
            return Err("历史修订过多或过大，不能完整检查。".into());
        }
        let prev = load(&bytes[..eof])?;
        if prev.xref_start != x {
            return Err("前一修订的交叉引用不匹配。".into());
        }
        writable(&prev)?;
    }
    Ok(doc)
}
/// A new editable copy must not discard security records. A linearized
/// single revision needs no signed-byte-range reconstruction.
pub(in crate::pdf) fn check_copy_source(bytes: &[u8]) -> Public<()> {
    let doc = load(bytes).map_err(|e| e.to_string())?;
    if doc.revision_count() == 1 {
        writable(&doc).map_err(|e| e.to_string())
    } else {
        drop(doc);
        check_source(bytes)
    }
}
pub(super) fn check_source(bytes: &[u8]) -> Public<()> {
    writable_source(bytes)
        .map(|_| ())
        .map_err(|e| e.to_string())
}
fn prepare_inner(bytes: &[u8]) -> Result<Prepared> {
    let doc = writable_source(bytes)?;
    let names = Fields::read(&doc)?.names;
    let name = (1..)
        .map(|n| format!("RustReader_Signature_{n}"))
        .find(|n| !names.contains(n))
        .unwrap();
    let page = doc
        .get_pages()
        .into_values()
        .next()
        .ok_or("空 PDF 无可绑定的签名页。")?;
    let cat_id = doc.trailer.get(b"Root")?.as_reference()?;
    let mut cat = doc.get_dictionary(cat_id)?.clone();
    let mut pag = doc.get_dictionary(page)?.clone();
    let mut annots = read_array(&doc, &pag, b"Annots")?;
    let form_ref = cat
        .get(b"AcroForm")
        .ok()
        .and_then(|v| v.as_reference().ok());
    let mut form = match cat.get(b"AcroForm") {
        Ok(v) => doc.dereference(v)?.1.as_dict()?.clone(),
        Err(_) => Dictionary::new(),
    };
    if form.has(b"XFA")
        || form
            .get(b"NeedAppearances")
            .is_ok_and(|v| !matches!(v, Object::Boolean(false)))
    {
        return Err("动态表单须先由原制作工具定稿，再签署。".into());
    }
    let mut fields = read_array(&doc, &form, b"Fields")?;
    let flags = form
        .get(b"SigFlags")
        .ok()
        .map(Object::as_i64)
        .transpose()?
        .unwrap_or(0);
    let mut delta = IncrementalDocument::create_from(bytes.to_vec(), doc);
    let sig=delta.new_document.add_object(dictionary!{"Type"=>"Sig","Filter"=>"Adobe.PPKLite","SubFilter"=>"adbe.pkcs7.detached","ByteRange"=>vec![0.into(),1_111_111_111_i64.into(),2_222_222_222_i64.into(),3_333_333_333_i64.into()],"Contents"=>Object::String(vec![0;CAPACITY],StringFormat::Hexadecimal)});
    let widget=delta.new_document.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Sig","T"=>lopdf::text_string(&name),"Rect"=>vec![0.into(),0.into(),0.into(),0.into()],"F"=>4,"P"=>page,"V"=>sig});
    fields.push(widget.into());
    form.set("Fields", fields);
    form.set("SigFlags", flags | 3);
    if let Some(f) = form_ref {
        delta.new_document.set_object(f, form);
    } else {
        let f = delta.new_document.add_object(form);
        cat.set("AcroForm", f);
        delta.new_document.set_object(cat_id, cat);
    }
    annots.push(widget.into());
    pag.set("Annots", annots);
    delta.new_document.set_object(page, pag);
    let mut out = Vec::new();
    delta.save_to(&mut out)?;
    drop(delta);
    let written = load(&out)?;
    let raw = raw::signature(&out, raw::offset(&written, sig)?, sig)?;
    drop(written);
    let gap = raw.gap;
    if gap.len() != 2 * CAPACITY + 2 {
        return Err("写入签名容器长度不符。".into());
    }
    let count = out.len() - gap.end;
    for (range, val) in raw.nums[1..].iter().zip([gap.start, gap.end, count]) {
        let s = format!("{val:>10}");
        if s.len() != range.len() {
            return Err("签名偏移超出预留空间。".into());
        }
        out[range.clone()].copy_from_slice(s.as_bytes());
    }
    Ok(Prepared { bytes: out, gap })
}
pub(super) fn prepare(bytes: &[u8]) -> Public<Prepared> {
    prepare_inner(bytes).map_err(|e| e.to_string())
}
struct Revision {
    x: usize,
    eof: usize,
    items: Vec<Item>,
    orphan: bool,
}
fn snapshot(d: &Document, x: usize, eof: usize) -> Result<Revision> {
    let fields = Fields::read(d)?;
    let known = fields
        .items
        .iter()
        .map(|i| i.link.sig)
        .collect::<BTreeSet<_>>();
    let orphan = d
        .objects
        .iter()
        .any(|(id, v)| !known.contains(id) && suspect(v));
    Ok(Revision {
        x,
        eof,
        items: fields.items,
        orphan,
    })
}
fn proper_tail(s: &[u8]) -> bool {
    matches!(s, b"" | b"\r" | b"\n" | b"\r\n")
}
fn extract(b: &[u8], r: &[Revision], item: &Item, budget: &mut usize) -> Result<Payload> {
    item.profile.as_ref().map_err(String::as_str)?;
    let l = &item.link;
    let raw = raw::signature(b, l.pos.ok_or("签名字典偏移不可验证。")?, l.sig)?;
    let end = raw::checked_end(b, &raw)?;
    let x = raw::eof_xref(&b[..end])?;
    let index = r
        .iter()
        .position(|v| v.x == x && v.eof <= end && proper_tail(&b[v.eof..end]))
        .ok_or("签名没有覆盖关联修订的完整 PDF。")?;
    if r.get(index + 1)
        .is_some_and(|older| raw.gap.start < older.eof)
    {
        return Err("签名字典不在所声明的修订中。".into());
    }
    let rev = &r[index];
    if !rev.items.iter().any(|i| i.link == *l) {
        return Err("此字段或签名字典与已签修订中的对象不一致。".into());
    }
    let other = rev.items.iter().filter(|i| i.link.sig == l.sig).count();
    if other != 1 {
        return Err("多个字段引用同一签名，无法唯一关联。".into());
    }
    let bytes = raw::contents(b, raw.gap.clone())?;
    let n = der_len(&bytes)?;
    if bytes[n..].iter().any(|v| *v != 0) {
        return Err("CMS 后含非零附加数据。".into());
    }
    let len = end - raw.gap.len();
    *budget = budget
        .checked_sub(len)
        .ok_or("签名覆盖数据总量超出处理上限。")?;
    Ok(Payload {
        covered: covered(b, &raw.gap, end),
        cms: bytes[..n].to_vec(),
        whole_file: end == b.len() && x == r[0].x,
    })
}
fn inspect_inner(bytes: &[u8]) -> Result<Vec<Envelope>> {
    let cur = load(bytes)?;
    let chain = raw::revisions(bytes, cur.xref_start)?;
    let mut work = bytes.len();
    let mut revs = vec![snapshot(&cur, chain[0].0, chain[0].1)?];
    drop(cur);
    for &(x, eof) in &chain[1..] {
        work = work.checked_add(eof).ok_or("修订过大。")?;
        if work > WORK_LIMIT {
            return Err("历史修订过大，不能完整核对。".into());
        }
        let prev = load(&bytes[..eof])?;
        if prev.xref_start != x {
            return Err("历史修订的交叉引用不匹配。".into());
        }
        revs.push(snapshot(&prev, x, eof)?);
    }
    let mut result = vec![];
    let mut seen = BTreeSet::new();
    let mut budget = WORK_LIMIT;
    for (i, rev) in revs.iter().enumerate() {
        for item in &rev.items {
            if seen.insert(item.link.clone()) {
                let label = if item.link.name.is_empty() {
                    "未命名签名字段".into()
                } else {
                    item.link.name.clone()
                };
                result.push(Envelope {
                    name: if i == 0 {
                        label
                    } else {
                        format!("{label}（历史字段）")
                    },
                    data: extract(bytes, &revs, item, &mut budget).map_err(|e| e.to_string()),
                });
            }
        }
    }
    if revs.iter().any(|r| r.orphan) {
        result.push(Envelope {
            name: "未关联的签名记录".into(),
            data: Err("存在未绑定到签名字段的记录，不能验证为文档签名。".into()),
        });
    }
    Ok(result)
}
pub(super) fn inspect(bytes: &[u8]) -> Public<Vec<Envelope>> {
    inspect_inner(bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
