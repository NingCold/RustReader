//! Parse the current page only. Decode with lopdf, but splice the selected operation
//! into its original bytes so unrelated content, precision and comments survive.
use super::*;
use crate::editing::original::{OriginalEdit, OriginalKind};
use lopdf::content::{Content, Operation};
use std::ops::Range;

pub(super) struct Found {
    pub op: usize,
    pub kind: OriginalKind,
    pub pdf_bounds: Option<[f32; 4]>,
    pub restriction: Option<String>,
}
struct Part {
    id: ObjectId,
    bytes: Vec<u8>,
    spans: Vec<Range<usize>>,
}
pub(super) struct Program {
    pub page: ObjectId,
    pub ops: Vec<Operation>,
    parts: Vec<Part>,
}
fn delim(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            0 | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}

/// Locate top-level operator tokens *after* strict decoding. Strings, names,
/// comments and container operands may themselves contain words like "Tj".
fn spans(data: &[u8], ops: &[Operation]) -> Result<Vec<Range<usize>>> {
    let mut spans = Vec::with_capacity(ops.len());
    let (mut i, mut depth, mut start) = (0usize, 0usize, None);
    while let Some(&b) = data.get(i) {
        if b.is_ascii_whitespace() || b == 0 {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < data.len() && !matches!(data[i], b'\r' | b'\n') {
                i += 1
            }
            continue;
        }
        let token = i;
        start.get_or_insert(i);
        i += 1;
        match b {
            b'(' => {
                let mut level = 1;
                while i < data.len() && level != 0 {
                    let c = data[i];
                    i += 1;
                    match c {
                        b'\\' => i = (i + 1).min(data.len()),
                        b'(' => level += 1,
                        b')' => level -= 1,
                        _ => {}
                    }
                }
                if level != 0 {
                    return Err("文字串没有结束。".into());
                }
            }
            b'<' if data.get(i) == Some(&b'<') => {
                i += 1;
                depth += 1;
            }
            b'<' => {
                i += data[i..]
                    .iter()
                    .position(|b| *b == b'>')
                    .ok_or("十六进制串没有结束。")?
                    + 1;
            }
            b'>' if data.get(i) == Some(&b'>') => {
                i += 1;
                depth = depth.checked_sub(1).ok_or("字典边界不完整。")?;
            }
            b'[' => depth += 1,
            b']' => depth = depth.checked_sub(1).ok_or("数组边界不完整。")?,
            b'/' => {
                while i < data.len() && !delim(data[i]) {
                    i += 1
                }
            }
            _ => {
                while i < data.len() && !delim(data[i]) {
                    i += 1
                }
                if depth == 0
                    && ops
                        .get(spans.len())
                        .is_some_and(|op| op.operator.as_bytes() == &data[token..i])
                {
                    spans.push(start.take().expect("token start")..i);
                }
            }
        }
    }
    if start.is_some() || depth != 0 || spans.len() != ops.len() {
        return Err("不能安全定位原始绘制指令。".into());
    }
    Ok(spans)
}
impl Program {
    pub(super) fn load(doc: &Document, page: ObjectId) -> Result<Self> {
        let mut p = Self {
            page,
            ops: Vec::new(),
            parts: Vec::new(),
        };
        let Ok(contents) = doc.get_dictionary(page)?.get(b"Contents") else {
            return Ok(p);
        };
        let ids = match resolved(doc, contents)? {
            Object::Stream(_) => vec![contents.as_reference()?],
            Object::Array(a) => a
                .iter()
                .map(Object::as_reference)
                .collect::<lopdf::Result<Vec<_>>>()?,
            Object::Null => Vec::new(),
            _ => return Err("页面内容流结构不支持。".into()),
        };
        let mut capacity = 32 * 1024 * 1024;
        for id in ids {
            let stream = doc.get_object(id)?.as_stream()?;
            if stream
                .dict
                .iter()
                .any(|(k, _)| !matches!(k.as_slice(), b"Length" | b"Filter" | b"DecodeParms"))
            {
                return Err("页面内容流含额外依赖，仅可阅读。".into());
            }
            if stream.dict.has(b"Filter") {
                stream.filters()?;
            }
            let data = stream.get_plain_content_with_limit(capacity)?;
            capacity -= data.len();
            let decoded = Content::decode_strict(&data)
                .map_err(|_| "无法完整解析页面内容流（可能含内联图片），未改动。")?;
            if decoded.operations.iter().any(|op| op.operator == "BI") {
                return Err("本页含内联图片，暂不能安全编辑原内容。".into());
            }
            let spans = spans(&data, &decoded.operations)?;
            p.parts.push(Part {
                id,
                bytes: data,
                spans,
            });
            p.ops.extend(decoded.operations);
        }
        Ok(p)
    }
    pub(super) fn resources<'a>(&self, doc: &'a Document) -> Result<Option<&'a Dictionary>> {
        let mut id = self.page;
        let mut seen = BTreeSet::new();
        while seen.insert(id) {
            let dict = doc.get_dictionary(id)?;
            if let Ok(value) = dict.get(b"Resources") {
                return Ok(Some(resolved(doc, value)?.as_dict()?));
            }
            let Ok(parent) = dict.get(b"Parent") else {
                return Ok(None);
            };
            id = parent.as_reference()?;
        }
        Err("页面资源继承存在循环。".into())
    }
    pub(super) fn rewrite(
        &self,
        doc: &mut Document,
        mut op: usize,
        new: &[Operation],
    ) -> Result<()> {
        for (slot, part) in self.parts.iter().enumerate() {
            if let Some(span) = part.spans.get(op) {
                let mut data = part.bytes[..span.start].to_vec();
                data.push(b'\n');
                data.extend(Content { operations: new }.encode()?);
                data.push(b'\n');
                data.extend_from_slice(&part.bytes[span.end..]);
                let mut stream = Stream::new(Dictionary::new(), data);
                stream.compress()?;
                let new_id = doc.add_object(stream);
                let mut ids: Vec<Object> = self.parts.iter().map(|p| p.id.into()).collect();
                ids[slot] = new_id.into();
                doc.get_dictionary_mut(self.page)?.set(
                    "Contents",
                    if ids.len() == 1 {
                        ids.remove(0)
                    } else {
                        Object::Array(ids)
                    },
                );
                return Ok(());
            }
            op -= part.spans.len();
        }
        Err("所选对象不在当前页面。".into())
    }
    pub(super) fn inspect(&self, doc: &Document) -> Result<Vec<Found>> {
        let mut objects = super::original_text::inspect(doc, self)?;
        objects.extend(super::original_image::inspect(doc, self)?);
        objects.sort_by_key(|o| o.op);
        Ok(objects)
    }
    pub(super) fn apply(&self, doc: &mut Document, edit: OriginalEdit) -> Result<()> {
        let i = edit.id().op;
        let obj = self
            .inspect(doc)?
            .into_iter()
            .find(|f| f.op == i)
            .ok_or("所选对象已不存在。")?;
        if let Some(reason) = obj.restriction {
            return Err(reason.into());
        }
        match (obj.kind, edit) {
            (OriginalKind::Text(_), OriginalEdit::ReplaceText { text, .. }) => {
                super::original_text::apply(doc, self, i, Some(&text))
            }
            (OriginalKind::Text(_), OriginalEdit::Delete { .. }) => {
                super::original_text::apply(doc, self, i, None)
            }
            (OriginalKind::Image { .. }, OriginalEdit::ReplaceImage { image, .. }) => {
                super::original_image::apply(doc, self, i, Some(&image))
            }
            (OriginalKind::Image { .. }, OriginalEdit::Delete { .. }) => {
                super::original_image::apply(doc, self, i, None)
            }
            _ => Err("所选对象与替换内容的类型不一致。".into()),
        }
    }
    pub(super) fn notices(&self, doc: &Document) -> Result<Vec<String>> {
        let Some(xo) = self.resources(doc)?.and_then(|r| r.get(b"XObject").ok()) else {
            return Ok(Vec::new());
        };
        let xobjects = resolved(doc, xo)?.as_dict()?;
        for op in self.ops.iter().filter(|op| op.operator == "Do") {
            if let Some(st) = op
                .operands
                .first()
                .and_then(|n| n.as_name().ok())
                .and_then(|n| xobjects.get(n).ok())
                .and_then(|v| resolved(doc, v).ok())
                .and_then(|o| o.as_stream().ok())
                && st.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form")
            {
                return Ok(vec!["组合对象内的内容未列出。".into()]);
            }
        }
        Ok(Vec::new())
    }
}
/// Editing a tagged page can leave the logical reading text and figure description stale.
pub(super) fn check_page(doc: &Document, page: ObjectId) -> Result<()> {
    let catalog = doc.catalog()?;
    if catalog.has(b"StructTreeRoot") || doc.get_dictionary(page)?.has(b"StructParents") {
        return Err("带结构标签的页面暂不支持改原文或原图，以保留辅助阅读内容。".into());
    }
    if let Some(reason) = super::forms::snapshot(doc).restriction {
        return Err(reason.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splice_only_the_chosen_occurrence_in_an_indirect_array() {
        let mut doc = Document::new();
        let original = b"% Tj /Test << ignored\nq 1.000000000361 0 0 1 10 50 cm BT /F0 11 Tf [( Tj ) <4142> -30 (C\\(D\\))] TJ ET Q\n";
        let st = doc.add_object(Stream::new(Dictionary::new(), original.to_vec()));
        let array = doc.add_object(Object::Array(vec![st.into(), st.into()]));
        let page = doc.add_object(dictionary! {"Type"=>"Page","Contents"=>array});
        let sibling = doc.add_object(dictionary! {"Type"=>"Page","Contents"=>array});
        let p = Program::load(&doc, page).unwrap();
        let target = p.ops.iter().rposition(|op| op.operator == "TJ").unwrap();
        p.rewrite(
            &mut doc,
            target,
            &[Operation::new("Tj", vec![Object::string_literal("next")])],
        )
        .unwrap();
        let a = doc
            .get_dictionary(page)
            .unwrap()
            .get(b"Contents")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(a[0].as_reference().unwrap(), st);
        let modified = resolved(&doc, &a[1])
            .unwrap()
            .as_stream()
            .unwrap()
            .get_plain_content()
            .unwrap();
        let expected = String::from_utf8(original.to_vec())
            .unwrap()
            .replace("[( Tj ) <4142> -30 (C\\(D\\))] TJ", "\n(next)Tj\n");
        // Operand delimiters may be followed by whitespace in the encoder.
        let out = String::from_utf8(modified)
            .unwrap()
            .replace("(next) Tj", "(next)Tj");
        assert_eq!(out, expected);
        assert_eq!(
            doc.get_dictionary(sibling)
                .unwrap()
                .get(b"Contents")
                .unwrap()
                .as_reference()
                .unwrap(),
            array
        );
        assert_eq!(
            doc.get_object(st).unwrap().as_stream().unwrap().content,
            original
        );
    }
    #[test]
    fn never_publish_a_partially_decoded_page() {
        let mut d = Document::new();
        for raw in [
            b"q (ok) Tj ET ) ignored tail".as_slice(),
            b"BI /W 1 /H 1 /BPC 8 /CS /G ID X EI",
        ] {
            let st = d.add_object(Stream::new(Dictionary::new(), raw.to_vec()));
            let page = d.add_object(dictionary! {"Type"=>"Page","Contents"=>st});
            assert!(Program::load(&d, page).is_err());
        }
    }
}
