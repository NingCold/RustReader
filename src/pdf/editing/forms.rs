//! Standard AcroForms only. Resolve field hierarchy separately from widget annotations.
//! Write the canonical terminal field and each of its widgets as a single transaction.
use super::{Result, resolved};
use crate::editing::forms::*;
use lopdf::{Document, Object, ObjectId};
use std::collections::{BTreeMap, BTreeSet};
mod appearance;
mod text;
pub(in crate::pdf) use text::text_form;

fn string(o: &Object) -> Result<String> {
    Ok(lopdf::decode_text_string(o)?)
}
fn prop<'a>(doc: &'a Document, id: ObjectId, key: &[u8]) -> Result<Option<&'a Object>> {
    let mut id = id;
    let mut seen = BTreeSet::new();
    while seen.insert(id) && seen.len() < 100 {
        let d = doc.get_dictionary(id)?;
        if let Ok(v) = d.get(key) {
            return Ok(Some(resolved(doc, v)?));
        }
        let Ok(p) = d.get(b"Parent") else {
            return Ok(None);
        };
        id = p.as_reference()?;
    }
    Err("字段继承存在循环或过深。".into())
}
fn flag(doc: &Document, id: ObjectId, key: &[u8]) -> Result<i64> {
    Ok(prop(doc, id, key)?
        .map(Object::as_i64)
        .transpose()?
        .unwrap_or(0))
}
fn has_script(o: &Object) -> bool {
    match o {
        Object::Dictionary(d) => {
            d.has(b"JS")
                || d.get(b"S").and_then(Object::as_name).ok() == Some(b"JavaScript")
                || d.iter().any(|(_, v)| has_script(v))
        }
        Object::Stream(s) => s.dict.iter().any(|(_, v)| has_script(v)),
        Object::Array(a) => a.iter().any(has_script),
        _ => false,
    }
}
// Submit/reset/navigation on a push button runs only when that button is
// activated. Leave the button and its action intact; sibling fields remain usable.
fn unsupported_action(doc: &Document, owner: ObjectId, d: &lopdf::Dictionary) -> Result<bool> {
    if d.has(b"AA") {
        return Ok(true);
    }
    let Ok(action) = d.get(b"A") else {
        return Ok(false);
    };
    let a = resolved(doc, action)?.as_dict()?;
    let push = prop(doc, owner, b"FT")?.and_then(|v| v.as_name().ok()) == Some(b"Btn")
        && flag(doc, owner, b"Ff")? & 65536 != 0;
    Ok(!(push
        && !a.has(b"Next")
        && matches!(
            a.get(b"S")?.as_name()?,
            b"SubmitForm" | b"ResetForm" | b"URI" | b"GoTo"
        )))
}
struct Node {
    field: Field,
    widgets: Vec<ObjectId>,
    exports: Vec<String>,
    states: Vec<Vec<u8>>,
    maxlen: Option<usize>,
}
struct Tree<'a> {
    doc: &'a Document,
    pages: BTreeMap<ObjectId, (usize, ObjectId)>,
    seen: BTreeSet<ObjectId>,
    widgets: BTreeSet<ObjectId>,
    nodes: Vec<Node>,
}
impl Tree<'_> {
    fn field(
        &mut self,
        id: ObjectId,
        parent: Option<ObjectId>,
        prefix: &str,
        depth: usize,
    ) -> Result<()> {
        let doc = self.doc;
        if depth > 64 || !self.seen.insert(id) {
            return Err("字段树循环或重复引用。".into());
        }
        let d = doc.get_dictionary(id)?;
        if d.get(b"Parent")
            .ok()
            .map(Object::as_reference)
            .transpose()?
            != parent
        {
            return Err("字段树父项不一致。".into());
        }
        if unsupported_action(doc, id, d)? {
            return Err("字段含事件动作，无法安全执行填写。".into());
        }
        let part = d
            .get(b"T")
            .ok()
            .map(|v| string(resolved(doc, v)?))
            .transpose()?
            .unwrap_or_default();
        let path = if prefix.is_empty() {
            part
        } else if part.is_empty() {
            prefix.into()
        } else {
            format!("{prefix}.{part}")
        };
        let mut widget_ids = Vec::new();
        let mut kids = Vec::new();
        if d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget") {
            widget_ids.push(id);
        }
        if let Ok(k) = d.get(b"Kids") {
            for child in resolved(doc, k)?.as_array()? {
                let cid = child.as_reference()?;
                let c = doc.get_dictionary(cid)?;
                if c.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget")
                    && !c.has(b"T")
                    && !c.has(b"Kids")
                    && !c.has(b"V")
                    && (!c.has(b"FT") || c.get(b"FT").ok() == prop(doc, id, b"FT")?)
                {
                    if c.has(b"Ff") && c.get(b"Ff")?.as_i64()? != flag(doc, id, b"Ff")? {
                        return Err("同一字段的控件标志不一致。".into());
                    }
                    if c.get(b"Parent")?.as_reference()? != id {
                        return Err("控件父字段不一致。".into());
                    }
                    widget_ids.push(cid)
                } else {
                    kids.push(cid)
                }
            }
        }
        if !kids.is_empty() {
            if !widget_ids.is_empty() {
                return Err("字段树混有子字段和控件。".into());
            }
            for k in kids {
                self.field(k, Some(id), &path, depth + 1)?
            }
            return Ok(());
        }
        let mut pages = Vec::new();
        let mut restriction = None;
        for w in &widget_ids {
            if !self.widgets.insert(*w) {
                return Err("一个控件由多个字段使用。".into());
            }
            let wd = doc.get_dictionary(*w)?;
            if unsupported_action(doc, id, wd)? {
                return Err("控件含事件动作，无法安全执行填写。".into());
            }
            let &(p, pid) = self.pages.get(w).ok_or("字段控件不在页面上。")?;
            if let Ok(owner) = wd.get(b"P")
                && owner.as_reference()? != pid
            {
                return Err("字段控件的页面引用不一致。".into());
            }
            if wd
                .get(b"F")
                .ok()
                .map(Object::as_i64)
                .transpose()?
                .unwrap_or(0)
                & (64 | 128 | 512)
                != 0
            {
                restriction = Some("控件已锁定。".into());
            }
            if !pages.contains(&p) {
                pages.push(p);
            }
        }
        let name = d
            .get(b"TU")
            .ok()
            .map(|v| string(resolved(doc, v)?))
            .transpose()?
            .filter(|s| !s.is_empty())
            .unwrap_or(path);
        let field = Field {
            id,
            name,
            pages,
            kind: FieldKind::Other,
            value: Value::None,
            restriction,
        };
        let mut n = Node {
            field,
            widgets: widget_ids,
            exports: vec![],
            states: vec![],
            maxlen: None,
        };
        if let Err(e) = n.describe(doc) {
            n.field.restriction = Some(e.to_string())
        }
        self.nodes.push(n);
        Ok(())
    }
}
impl Node {
    fn describe(&mut self, doc: &Document) -> Result<()> {
        let id = self.field.id;
        let flags = flag(doc, id, b"Ff")?;
        if flags & 1 != 0 {
            self.field.restriction = Some("字段为只读。".into());
        }
        if self.widgets.is_empty() {
            return Err("字段没有可填写的可视控件。".into());
        }
        let val = prop(doc, id, b"V")?;
        match prop(doc, id, b"FT")?.ok_or("缺少字段类型。")?.as_name()? {
            b"Tx" => {
                if flags & (8192 | 1048576 | 16777216 | 33554432) != 0
                    || prop(doc, id, b"RV")?.is_some()
                {
                    return Err("密码、文件、分格或富文本字段暂只读。".into());
                }
                self.field.kind = FieldKind::Text {
                    multiline: flags & 4096 != 0,
                };
                self.field.value = Value::Text(
                    val.map(string)
                        .transpose()?
                        .unwrap_or_default()
                        .replace("\r\n", "\n")
                        .replace('\r', "\n"),
                );
                self.maxlen = prop(doc, id, b"MaxLen")?
                    .map(Object::as_i64)
                    .transpose()?
                    .map(usize::try_from)
                    .transpose()?;
            }
            b"Btn" => {
                if flags & 65536 != 0 {
                    return Err("按钮动作不属于可填写字段。".into());
                }
                let radio = flags & 32768 != 0;
                for &w in &self.widgets {
                    let wd = doc.get_dictionary(w)?;
                    let ap = resolved(doc, wd.get(b"AP")?)?.as_dict()?;
                    let states = resolved(doc, ap.get(b"N")?)?.as_dict()?;
                    let mut on = Vec::new();
                    for (k, v) in states {
                        resolved(doc, v)?.as_stream()?;
                        if k != b"Off" {
                            on.push(k.clone())
                        }
                    }
                    if !states.has(b"Off") || on.len() != 1 {
                        return Err("按钮缺少明确的开启/关闭外观。".into());
                    }
                    self.states.push(on.remove(0));
                }
                let selected = val.map(Object::as_name).transpose()?.unwrap_or(b"Off");
                if selected != b"Off" && !self.states.iter().any(|n| n == selected) {
                    return Err("按钮当前值与外观不一致。".into());
                }
                if radio {
                    if self.states.iter().collect::<BTreeSet<_>>().len() != self.states.len() {
                        return Err("同值联动的单选组暂只读。".into());
                    }
                    let options = prop(doc, id, b"Opt")?.map(Object::as_array).transpose()?;
                    if let Some(o) = options
                        && o.len() != self.widgets.len()
                    {
                        return Err("单选组的选项与控件数量不符。".into());
                    }
                    let labels = self
                        .states
                        .iter()
                        .enumerate()
                        .map(|(i, n)| {
                            if let Some(o) = options {
                                string(resolved(doc, &o[i])?)
                            } else {
                                string(&Object::string_literal(n.clone()))
                            }
                        })
                        .collect::<Result<_>>()?;
                    self.field.kind = FieldKind::Radio(labels);
                    self.field.value = self
                        .states
                        .iter()
                        .position(|n| n == selected)
                        .map_or(Value::None, Value::Pick)
                } else {
                    if self.states.iter().any(|n| n != &self.states[0]) {
                        return Err("多控件复选框使用不同的开启值。".into());
                    }
                    self.field.kind = FieldKind::Check;
                    self.field.value = Value::Check(selected != b"Off");
                }
            }
            b"Ch" => {
                if flags & 131072 == 0 || flags & 2097152 != 0 {
                    return Err("仅支持单选下拉框，列表框暂只读。".into());
                }
                let editable = flags & 262144 != 0;
                let mut labels = Vec::new();
                for opt in prop(doc, id, b"Opt")?
                    .ok_or("下拉框没有选项。")?
                    .as_array()?
                {
                    let opt = resolved(doc, opt)?;
                    let (export, label) = if let Object::Array(a) = opt {
                        if a.len() != 2 {
                            return Err("下拉选项格式无法识别。".into());
                        }
                        (
                            string(resolved(doc, &a[0])?)?,
                            string(resolved(doc, &a[1])?)?,
                        )
                    } else {
                        let s = string(opt)?;
                        (s.clone(), s)
                    };
                    labels.push(label);
                    self.exports.push(export);
                }
                let v = val.map(string).transpose()?;
                let index = match prop(doc, id, b"I")? {
                    Some(o) => {
                        let a = o.as_array()?;
                        if a.len() > 1 {
                            return Err("检测到多个选中项。".into());
                        }
                        a.first()
                            .map(Object::as_i64)
                            .transpose()?
                            .map(usize::try_from)
                            .transpose()?
                    }
                    None => None,
                };
                if let Some(i) = index
                    && self.exports.get(i) != v.as_ref()
                {
                    return Err("下拉框索引与字段值不一致。".into());
                }
                self.field.value = if let Some(v) = v {
                    if let Some(i) = index.or_else(|| self.exports.iter().position(|x| *x == v)) {
                        Value::Pick(i)
                    } else if editable {
                        Value::Text(v)
                    } else if v.is_empty() {
                        Value::None
                    } else {
                        return Err("下拉框值不是有效选项。".into());
                    }
                } else {
                    Value::None
                };
                self.field.kind = FieldKind::Combo { labels, editable };
            }
            _ => return Err("此字段类型暂只读。".into()),
        }
        Ok(())
    }
}
fn inspect(doc: &Document) -> Result<Vec<Node>> {
    let cat = doc.catalog()?;
    if let Ok(v) = cat.get(b"NeedsRendering")
        && !matches!(resolved(doc, v)?, Object::Boolean(false))
    {
        return Err("文档要求动态页面渲染，暂只读。".into());
    }
    if doc.objects.values().any(has_script) {
        return Err("文档包含脚本，暂只读。".into());
    }
    let Ok(form) = cat.get(b"AcroForm") else {
        return Ok(vec![]);
    };
    let form = resolved(doc, form)?.as_dict()?;
    if form.has(b"XFA") {
        return Err("XFA 动态表单只读。".into());
    }
    if form
        .get(b"NeedAppearances")
        .ok()
        .is_some_and(|v| !matches!(v, Object::Boolean(false)))
    {
        return Err("此表单要求动态重建所有外观，暂只读。".into());
    }
    if let Ok(v) = form.get(b"CO")
        && !resolved(doc, v)?.as_array()?.is_empty()
    {
        return Err("此表单包含字段计算，暂只读。".into());
    }
    let mut pages = BTreeMap::new();
    for (p, id) in doc.get_pages().into_values().enumerate() {
        if let Ok(a) = doc.get_dictionary(id)?.get(b"Annots") {
            for v in resolved(doc, a)?.as_array()? {
                if let Ok(w) = v.as_reference()
                    && doc
                        .get_dictionary(w)?
                        .get(b"Subtype")
                        .and_then(Object::as_name)
                        .ok()
                        == Some(b"Widget")
                    && pages.insert(w, (p, id)).is_some()
                {
                    return Err("同一表单控件出现在多个位置。".into());
                }
            }
        }
    }
    let mut tree = Tree {
        doc,
        pages,
        seen: BTreeSet::new(),
        widgets: BTreeSet::new(),
        nodes: vec![],
    };
    for root in resolved(doc, form.get(b"Fields")?)?.as_array()? {
        tree.field(root.as_reference()?, None, "", 0)?
    }
    Ok(tree.nodes)
}
pub(super) fn snapshot(doc: &Document) -> FormState {
    match inspect(doc) {
        Ok(n) => FormState {
            fields: n.into_iter().map(|n| n.field).collect(),
            restriction: None,
        },
        Err(e) => FormState {
            fields: vec![],
            restriction: Some(e.to_string()),
        },
    }
}
pub(super) fn apply(doc: &mut Document, change: FieldEdit) -> Result<()> {
    let n = inspect(doc)?
        .into_iter()
        .find(|n| n.field.id == change.field)
        .ok_or("字段已变更，请重新选择。")?;
    if let Some(r) = n.field.restriction {
        return Err(r.into());
    }
    if n.field.value == change.value {
        return Err("字段值没有更改。".into());
    }
    let id = change.field;
    match (&n.field.kind, change.value) {
        (FieldKind::Text { multiline }, Value::Text(s)) => {
            let s = s.replace("\r\n", "\n").replace('\r', "\n");
            if !multiline && s.contains('\n') {
                return Err("单行文本不能包含换行。".into());
            }
            if n.maxlen.is_some_and(|max| s.encode_utf16().count() > max) {
                return Err("超过字段允许的最大长度。".into());
            }
            for w in n.widgets {
                appearance::value(doc, id, w, &s, *multiline)?
            }
            doc.get_dictionary_mut(id)?
                .set("V", lopdf::text_string(&s.replace('\n', "\r")));
        }
        (FieldKind::Check, Value::Check(on)) => {
            let state = if on {
                n.states[0].clone()
            } else {
                b"Off".to_vec()
            };
            for w in n.widgets {
                doc.get_dictionary_mut(w)?
                    .set("AS", Object::Name(state.clone()))
            }
            doc.get_dictionary_mut(id)?.set("V", Object::Name(state));
        }
        (FieldKind::Radio(_), Value::Pick(i)) => {
            let state = n.states.get(i).ok_or("单选项不存在。")?.clone();
            for (k, w) in n.widgets.iter().enumerate() {
                doc.get_dictionary_mut(*w)?.set(
                    "AS",
                    Object::Name(if k == i {
                        state.clone()
                    } else {
                        b"Off".to_vec()
                    }),
                )
            }
            doc.get_dictionary_mut(id)?.set("V", Object::Name(state));
        }
        (FieldKind::Combo { labels, editable }, choice) => {
            let (show, v, i) = match choice {
                Value::Pick(i) => (
                    labels.get(i).ok_or("下拉选项不存在。")?.clone(),
                    n.exports[i].clone(),
                    Some(i),
                ),
                Value::Text(s) if *editable => (s.clone(), s, None),
                _ => return Err("下拉值无效。".into()),
            };
            for w in n.widgets {
                appearance::value(doc, id, w, &show, false)?
            }
            let d = doc.get_dictionary_mut(id)?;
            d.set("V", lopdf::text_string(&v));
            if let Some(i) = i {
                d.set("I", vec![Object::Integer(i as i64)])
            } else {
                d.remove(b"I");
            }
        }
        _ => return Err("字段值与控件类型不符。".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Dictionary, content::Content, dictionary};
    fn tree() -> (Document, ObjectId, ObjectId, Vec<ObjectId>) {
        let mut doc = super::super::tests::fixture().document;
        let pages = doc.get_pages().into_values().collect::<Vec<_>>();
        let parent = doc.new_object_id();
        let leaf = doc.new_object_id();
        let mut widgets = Vec::new();
        for p in &pages[..2] {
            let w=doc.add_object(dictionary!{"Subtype"=>"Widget","P"=>*p,"Parent"=>leaf,"Rect"=>vec![4.into(),10.into(),200.into(),42.into()]});
            doc.get_dictionary_mut(*p)
                .unwrap()
                .set("Annots", vec![w.into()]);
            widgets.push(w);
        }
        doc.set_object(parent,dictionary!{"FT"=>"Tx","T"=>Object::string_literal("customer"),"Kids"=>vec![leaf.into()]});
        doc.set_object(leaf,dictionary!{"Parent"=>parent,"T"=>Object::string_literal("name"),"Kids"=>widgets.iter().copied().map(Object::Reference).collect::<Vec<_>>()});
        let form = doc.add_object(dictionary! {"Fields"=>vec![parent.into()]});
        doc.catalog_mut().unwrap().set("AcroForm", form);
        (doc, parent, leaf, widgets)
    }
    #[test]
    fn editing_inherited_field_updates_every_widget_with_direct_unicode_text() {
        let (mut doc, parent, leaf, widgets) = tree();
        let state = snapshot(&doc);
        assert!(state.restriction.is_none());
        assert_eq!(state.fields[0].pages, [0, 1]);
        assert_eq!(state.fields[0].name, "customer.name");
        apply(
            &mut doc,
            FieldEdit {
                field: leaf,
                value: Value::Text("收件人".into()),
            },
        )
        .unwrap();
        assert!(!doc.get_dictionary(parent).unwrap().has(b"V"));
        assert_eq!(
            string(doc.get_dictionary(leaf).unwrap().get(b"V").unwrap()).unwrap(),
            "收件人"
        );
        for w in widgets {
            let ap = doc
                .get_dictionary(w)
                .unwrap()
                .get(b"AP")
                .unwrap()
                .as_dict()
                .unwrap();
            let n = resolved(&doc, ap.get(b"N").unwrap())
                .unwrap()
                .as_stream()
                .unwrap();
            let content = Content::decode(&n.get_plain_content().unwrap()).unwrap();
            assert!(content.operations.iter().any(|op| op.operator == "Tj"));
            assert!(!content.operations.iter().any(|op| op.operator == "Do"));
            let fonts = n
                .dict
                .get(b"Resources")
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"Font")
                .unwrap()
                .as_dict()
                .unwrap();
            assert!(fonts.iter().all(|(_, v)| {
                resolved(&doc, v)
                    .unwrap()
                    .as_dict()
                    .unwrap()
                    .has(b"ToUnicode")
            }));
        }
    }
    #[test]
    fn script_and_dynamic_pages_are_read_only_without_touching_fields() {
        let (mut doc, _, leaf, _) = tree();
        let cmd = FieldEdit {
            field: leaf,
            value: Value::Text("blocked".into()),
        };
        doc.catalog_mut().unwrap().set("NeedsRendering", true);
        let before = doc.objects.clone();
        assert!(apply(&mut doc, cmd.clone()).is_err());
        assert_eq!(before, doc.objects);
        doc.catalog_mut().unwrap().set("NeedsRendering", false);
        let mut script = Dictionary::new();
        script.set("S", "JavaScript");
        script.set("JS", Object::string_literal("event.rc = true;"));
        doc.catalog_mut().unwrap().set("OpenAction", script);
        assert!(snapshot(&doc).restriction.is_some());
        assert!(apply(&mut doc, cmd).is_err());
        assert!(!doc.get_dictionary(leaf).unwrap().has(b"V"));
    }
}
