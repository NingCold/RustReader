//! Only standard label number trees may be rebuilt. Bookmark edits keep the original
//! item dictionaries, target objects and action dictionaries unless the user retargets.
use super::*;
use crate::editing::catalog::*;

fn label_style(name: &[u8]) -> Result<LabelStyle> {
    Ok(match name {
        b"D" => LabelStyle::Decimal,
        b"r" => LabelStyle::RomanLower,
        b"R" => LabelStyle::RomanUpper,
        b"a" => LabelStyle::AlphaLower,
        b"A" => LabelStyle::AlphaUpper,
        _ => return Err("页码标签含未知编号样式。".into()),
    })
}
fn style_name(style: LabelStyle) -> Option<&'static str> {
    Some(match style {
        LabelStyle::Decimal => "D",
        LabelStyle::RomanLower => "r",
        LabelStyle::RomanUpper => "R",
        LabelStyle::AlphaLower => "a",
        LabelStyle::AlphaUpper => "A",
        LabelStyle::Prefix => return None,
    })
}
fn parse_labels(doc: &Document) -> Result<Vec<LabelRange>> {
    let Ok(root) = doc.catalog()?.get(b"PageLabels") else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    fn read(
        doc: &Document,
        node: &Object,
        seen: &mut BTreeSet<ObjectId>,
        out: &mut Vec<LabelRange>,
        depth: usize,
    ) -> Result<()> {
        if depth > 128 || node.as_reference().is_ok_and(|id| !seen.insert(id)) {
            return Err("页码标签树循环、重复引用或过深。".into());
        }
        let d = resolved(doc, node)?.as_dict()?;
        if d.iter()
            .any(|(k, _)| !matches!(k.as_slice(), b"Nums" | b"Kids" | b"Limits"))
            || d.has(b"Nums") == d.has(b"Kids")
        {
            return Err("不支持的页码标签树，保留原结构。".into());
        }
        let begin = out.len();
        if let Ok(nums) = d.get(b"Nums") {
            let a = resolved(doc, nums)?.as_array()?;
            if a.is_empty() || a.len() % 2 != 0 {
                return Err("页码分段缺少键值。".into());
            }
            for [index, label] in a.as_chunks::<2>().0 {
                let page = usize::try_from(index.as_i64()?)?;
                if out.last().is_some_and(|s| s.page >= page) {
                    return Err("页码分段无序或重复。".into());
                }
                let s = resolved(doc, label)?.as_dict()?;
                if s.iter()
                    .any(|(k, _)| !matches!(k.as_slice(), b"Type" | b"S" | b"P" | b"St"))
                    || (s.has(b"Type")
                        && resolved(doc, s.get(b"Type")?)?.as_name()? != b"PageLabel")
                {
                    return Err("页码分段含未知字段，不能安全重写。".into());
                }
                let style = s
                    .get(b"S")
                    .ok()
                    .map(|o| label_style(resolved(doc, o)?.as_name()?))
                    .transpose()?
                    .unwrap_or(LabelStyle::Prefix);
                let prefix = s
                    .get(b"P")
                    .ok()
                    .map(|o| -> Result<_> { Ok(lopdf::decode_text_string(resolved(doc, o)?)?) })
                    .transpose()?
                    .unwrap_or_default();
                let start = s
                    .get(b"St")
                    .ok()
                    .map(|o| -> Result<_> { Ok(u32::try_from(resolved(doc, o)?.as_i64()?)?) })
                    .transpose()?
                    .unwrap_or(1);
                if start == 0 {
                    return Err("页码起始值必须大于零。".into());
                }
                out.push(LabelRange {
                    page,
                    style,
                    prefix,
                    start,
                });
            }
        } else {
            let kids = resolved(doc, d.get(b"Kids")?)?.as_array()?;
            if kids.is_empty() {
                return Err("页码标签树子节点为空。".into());
            }
            for kid in kids {
                read(doc, kid, seen, out, depth + 1)?;
            }
        }
        if let Ok(limits) = d.get(b"Limits") {
            let limits = resolved(doc, limits)?.as_array()?;
            if limits.len() != 2
                || limits[0].as_i64()? != out[begin].page as i64
                || limits[1].as_i64()? != out.last().unwrap().page as i64
            {
                return Err("页码标签树边界与内容不符。".into());
            }
        }
        Ok(())
    }
    read(doc, root, &mut BTreeSet::new(), &mut out, 0)?;
    let count = doc.get_pages().len();
    if out.first().is_none_or(|r| r.page != 0) || out.last().is_some_and(|r| r.page >= count) {
        return Err("页码分段必须从首页开始且不得超出文档。".into());
    }
    for (i, r) in out.iter().enumerate() {
        let last = out.get(i + 1).map_or(count, |v| v.page) - r.page - 1;
        if r.style != LabelStyle::Prefix
            && r.start
                .checked_add(last.try_into()?)
                .is_none_or(|n| n > i32::MAX as u32)
        {
            return Err("页码分段编号超出支持范围。".into());
        }
    }
    Ok(out)
}
pub(super) fn validate_labels(doc: &Document) -> Result<()> {
    parse_labels(doc)
        .map(|_| ())
        .map_err(|e| format!("页码标签：{e}").into())
}
impl PdfEdit {
    // Assembly may select/reorder unlabelled source pages before encountering its first
    // labelled source. Carry the source numbers until the whole batch is known.
    pub(in crate::pdf) fn materialize_file_labels(&mut self) -> Result<bool> {
        let has_labels = !parse_labels(&self.document)?.is_empty();
        if !has_labels {
            write_labels(&mut self.document, &[LabelRange::decimal(0)])?;
        }
        Ok(has_labels)
    }
    pub(in crate::pdf) fn omit_file_labels(&mut self) -> Result<()> {
        write_labels(&mut self.document, &[])
    }
}
pub(super) fn write_labels(doc: &mut Document, ranges: &[LabelRange]) -> Result<()> {
    if ranges.is_empty() {
        doc.catalog_mut()?.remove(b"PageLabels");
        return Ok(());
    }
    let mut nums = Vec::with_capacity(2 * ranges.len());
    for r in ranges {
        let mut d = Dictionary::new();
        if let Some(n) = style_name(r.style) {
            d.set("S", n)
        }
        if !r.prefix.is_empty() {
            d.set("P", lopdf::text_string(&r.prefix))
        }
        if r.start != 1 {
            d.set("St", i64::from(r.start))
        }
        nums.extend([Object::Integer(r.page as i64), Object::Dictionary(d)]);
    }
    let root = doc.add_object(dictionary! {"Nums"=>nums});
    doc.catalog_mut()?.set("PageLabels", root);
    Ok(())
}
pub(super) fn restore_labels(dest: &mut Document, source: &Document) -> Result<()> {
    write_labels(dest, &parse_labels(source)?)
}

// When mixing labelled and unlabelled sources, the latter keep their source file numbers.
fn at(ranges: &[LabelRange], page: usize) -> Result<LabelRange> {
    let idx = ranges.partition_point(|r| r.page <= page);
    let mut r = idx
        .checked_sub(1)
        .map(|i| ranges[i].clone())
        .unwrap_or_else(|| LabelRange::decimal(0));
    if r.style != LabelStyle::Prefix {
        r.start = r
            .start
            .checked_add((page - r.page).try_into()?)
            .ok_or("书页编号溢出。")?;
    }
    Ok(r)
}
fn push_page(out: &mut Vec<LabelRange>, mut r: LabelRange, page: usize) {
    if out.last().is_some_and(|p| {
        p.style == r.style
            && p.prefix == r.prefix
            && (r.style == LabelStyle::Prefix
                || u64::from(p.start) + (page - p.page) as u64 == u64::from(r.start))
    }) {
        return;
    }
    r.page = page;
    out.push(r)
}
pub(super) fn arranged_labels(
    dest: &mut Document,
    source: &Document,
    order: &[usize],
) -> Result<()> {
    let labels = parse_labels(source)?;
    if !labels.is_empty() {
        let mut ranges = Vec::new();
        for (i, p) in order.iter().enumerate() {
            push_page(&mut ranges, at(&labels, *p)?, i)
        }
        if ranges != labels {
            write_labels(dest, &ranges)?;
        }
    }
    Ok(())
}
pub(super) fn inserted_labels(
    base: &Document,
    donor: &Document,
    indices: &[usize],
    pos: usize,
) -> Result<Vec<LabelRange>> {
    let (a, b) = (parse_labels(base)?, parse_labels(donor)?);
    if a.is_empty() && b.is_empty() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    let total = base.get_pages().len();
    let n = donor.get_pages().len();
    if indices.iter().any(|p| *p >= n) {
        return Err("来源页码越界。".into());
    }
    for (i, (ranges, page)) in (0..pos)
        .map(|p| (&a, p))
        .chain(indices.iter().map(|p| (&b, *p)))
        .chain((pos..total).map(|p| (&a, p)))
        .enumerate()
    {
        push_page(&mut result, at(ranges, page)?, i);
    }
    Ok(result)
}
fn edit_labels(
    doc: &mut Document,
    previous: Option<usize>,
    range: Option<LabelRange>,
) -> Result<()> {
    let mut ranges = parse_labels(doc)?;
    let count = doc.get_pages().len();
    if let (Some(p), Some(r)) = (previous, &range)
        && ranges.iter().any(|old| old.page == p && old == r)
    {
        return Ok(());
    }
    if let Some(page) = previous {
        let idx = ranges
            .iter()
            .position(|r| r.page == page)
            .ok_or("找不到该页码分段。")?;
        if range.is_none() && page == 0 && ranges.len() > 1 {
            return Err("文档必须保留从首页开始的分段；可修改其样式。".into());
        }
        ranges.remove(idx);
    }
    if let Some(r) = range {
        if r.page >= count || r.start == 0 || r.start > i32::MAX as u32 {
            return Err("页码分段的文件页或起始编号无效。".into());
        }
        if r.style == LabelStyle::Prefix && r.prefix.is_empty() {
            return Err("仅前缀样式需要填写前缀。".into());
        }
        if ranges.iter().any(|old| old.page == r.page) {
            return Err("该文件页已有分段，请选择该段进行修改。".into());
        }
        ranges.push(r);
        ranges.sort_by_key(|r| r.page);
        if ranges[0].page != 0 {
            ranges.insert(0, LabelRange::decimal(0));
        }
    }
    write_labels(doc, &ranges)?;
    validate_labels(doc)
}

fn link(d: &Dictionary, key: &[u8]) -> Result<Option<ObjectId>> {
    Ok(d.get(key).ok().map(Object::as_reference).transpose()?)
}
struct Tree {
    root: Option<ObjectId>,
    rows: Vec<Bookmark>,
    children: BTreeMap<ObjectId, Vec<ObjectId>>,
}
impl Tree {
    fn read(doc: &Document) -> Result<Self> {
        let mut tree = Self {
            root: None,
            rows: Vec::new(),
            children: BTreeMap::new(),
        };
        tree.root = link(doc.catalog()?, b"Outlines")?;
        if let Some(root) = tree.root {
            let pages = doc
                .get_pages()
                .into_iter()
                .map(|(n, id)| (id, n as usize - 1))
                .collect();
            tree.visit(
                doc,
                root,
                0,
                &mut BTreeSet::from([root]),
                &pages,
                &named_destinations(doc)?,
            )?;
        }
        Ok(tree)
    }
    fn visit(
        &mut self,
        doc: &Document,
        parent: ObjectId,
        depth: usize,
        seen: &mut BTreeSet<ObjectId>,
        pages: &BTreeMap<ObjectId, usize>,
        names: &NamedDestinations,
    ) -> Result<()> {
        if depth > 128 {
            return Err("目录层级过深，不能安全编辑。".into());
        }
        let branch = doc.get_dictionary(parent)?;
        if let Ok(count) = branch.get(b"Count") {
            count.as_i64()?;
        }
        let mut current = link(branch, b"First")?;
        let mut children = Vec::new();
        while let Some(id) = current {
            let d = doc.get_dictionary(id)?;
            if !seen.insert(id)
                || link(d, b"Parent")? != Some(parent)
                || link(d, b"Prev")? != children.last().copied()
            {
                return Err("目录的父项或同级链接不一致，不能安全编辑。".into());
            }
            let title = lopdf::decode_text_string(resolved(doc, d.get(b"Title")?)?)?;
            let dest = destination(doc, d)?;
            let array =
                dest.and_then(|v| destination_array(doc, v, names, &mut BTreeSet::new()).ok());
            let page = array
                .as_ref()
                .and_then(|a| a.first()?.as_reference().ok())
                .and_then(|id| pages.get(&id).copied());
            let can_retarget = (!d.has(b"A") && !d.has(b"Dest"))
                || (page.is_some()
                    && !(d.has(b"A") && d.has(b"Dest"))
                    && array
                        .as_ref()
                        .and_then(|a| a.get(1)?.as_name().ok())
                        .is_some_and(|mode| {
                            matches!(
                                mode,
                                b"XYZ"
                                    | b"Fit"
                                    | b"FitH"
                                    | b"FitV"
                                    | b"FitR"
                                    | b"FitB"
                                    | b"FitBH"
                                    | b"FitBV"
                            )
                        }));
            self.rows.push(Bookmark {
                id,
                parent: (Some(parent) != self.root).then_some(parent),
                depth,
                title,
                page,
                can_retarget,
            });
            children.push(id);
            self.visit(doc, id, depth + 1, seen, pages, names)?;
            current = link(d, b"Next")?;
        }
        if children.last().copied() != link(branch, b"Last")? {
            return Err("目录末尾链接不一致，不能安全编辑。".into());
        }
        self.children.insert(parent, children);
        Ok(())
    }
    fn require(&self, id: ObjectId) -> Result<&Bookmark> {
        self.rows
            .iter()
            .find(|r| r.id == id)
            .ok_or_else(|| "目录项已不存在。".into())
    }
    fn parent(&self, id: ObjectId) -> Result<ObjectId> {
        self.require(id)?
            .parent
            .or(self.root)
            .ok_or_else(|| "目录项没有父项。".into())
    }
    fn write_branch(&self, doc: &mut Document, id: ObjectId, depth: usize) -> Result<()> {
        if depth > 128 {
            return Err("目录层级超过编辑器支持的深度，未修改。".into());
        }
        let children = &self.children[&id];
        for &kid in children {
            self.write_branch(doc, kid, depth + 1)?;
        }
        connect_outline(doc, id, children)
    }
    fn move_item(&mut self, id: ObjectId, direction: BookmarkMove) -> Result<()> {
        let parent = self.parent(id)?;
        let siblings = self.children.get_mut(&parent).unwrap();
        let i = siblings.iter().position(|v| *v == id).unwrap();
        match direction {
            BookmarkMove::Up if i > 0 => siblings.swap(i - 1, i),
            BookmarkMove::Down if i + 1 < siblings.len() => siblings.swap(i, i + 1),
            BookmarkMove::Indent if i > 0 => {
                let new_parent = siblings[i - 1];
                siblings.remove(i);
                self.children.get_mut(&new_parent).unwrap().push(id);
            }
            BookmarkMove::Outdent if self.root != Some(parent) => {
                siblings.remove(i);
                let grand = self.parent(parent)?;
                let seq = self.children.get_mut(&grand).unwrap();
                let pos = seq.iter().position(|v| *v == parent).unwrap();
                seq.insert(pos + 1, id);
            }
            _ => return Err("目录项不能再向该方向移动。".into()),
        }
        Ok(())
    }
}
pub(super) fn snapshot(doc: &Document) -> CatalogState {
    let mut state = CatalogState::default();
    match Tree::read(doc) {
        Ok(t) => state.bookmarks = t.rows,
        Err(e) => state.outline_error = Some(format!("目录只读：{e}")),
    }
    match parse_labels(doc) {
        Ok(r) => state.labels = r,
        Err(e) => state.labels_error = Some(format!("页码标签只读：{e}")),
    }
    state
}
fn checked_title(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.is_empty() {
        Err("请输入目录标题。".into())
    } else {
        Ok(s)
    }
}
fn page_id(doc: &Document, page: usize) -> Result<ObjectId> {
    doc.get_pages()
        .values()
        .nth(page)
        .copied()
        .ok_or_else(|| "目标文件页超出文档。".into())
}
pub(super) fn apply(doc: &mut Document, change: CatalogEdit) -> Result<()> {
    match change {
        CatalogEdit::SetLabel { previous, range } => {
            return edit_labels(doc, previous, Some(range));
        }
        CatalogEdit::DeleteLabel(p) => return edit_labels(doc, Some(p), None),
        _ => {}
    }
    let mut t = Tree::read(doc)?;
    match change {
        CatalogEdit::Add {
            parent,
            title,
            page,
        } => {
            let title = checked_title(&title)?;
            let page = page_id(doc, page)?;
            if let Some(parent) = parent {
                t.require(parent)?;
            }
            let root = if let Some(root) = t.root {
                root
            } else {
                let root = doc.add_object(dictionary! {"Type"=>"Outlines"});
                doc.catalog_mut()?.set("Outlines", root);
                t.root = Some(root);
                t.children.insert(root, Vec::new());
                root
            };
            let id=doc.add_object(dictionary!{"Title"=>lopdf::text_string(title),"Dest"=>vec![page.into(),Object::Name(b"Fit".to_vec())]});
            t.children
                .get_mut(&parent.unwrap_or(root))
                .unwrap()
                .push(id);
            t.children.insert(id, Vec::new());
        }
        CatalogEdit::Update {
            id,
            title,
            new_page,
        } => {
            let title = checked_title(&title)?;
            let entry = t.require(id)?;
            let mut d = doc.get_dictionary(id)?.clone();
            if title != entry.title {
                d.set("Title", lopdf::text_string(title));
            }
            if let Some(page) = new_page {
                if !entry.can_retarget {
                    return Err("此目录项含外部或未知动作，已保留原目标。".into());
                }
                let page = page_id(doc, page)?;
                let mut array = if let Some(old) = destination(doc, &d)? {
                    destination_array(doc, old, &named_destinations(doc)?, &mut BTreeSet::new())?
                } else {
                    vec![Object::Null, Object::Name(b"Fit".to_vec())]
                };
                // A new explicit target changes this bookmark only, never the shared named destination.
                array[0] = Object::Reference(page);
                if let Ok(a) = d.get(b"A") {
                    let mut action = resolved(doc, a)?.as_dict()?.clone();
                    action.set("D", array);
                    d.set("A", action);
                } else {
                    d.set("Dest", array);
                }
            }
            doc.objects.insert(id, Object::Dictionary(d));
            return Ok(());
        }
        CatalogEdit::Move { id, direction } => t.move_item(id, direction)?,
        CatalogEdit::Delete(id) => {
            let parent = t.parent(id)?;
            let d = doc.get_dictionary(id)?;
            if d.iter().any(|(k, _)| {
                !matches!(
                    k.as_slice(),
                    b"Parent"
                        | b"Title"
                        | b"First"
                        | b"Last"
                        | b"Prev"
                        | b"Next"
                        | b"Count"
                        | b"Dest"
                        | b"A"
                        | b"C"
                        | b"F"
                )
            }) || ((d.has(b"A") || d.has(b"Dest")) && !t.require(id)?.can_retarget)
            {
                return Err("此目录项含外部动作或未适配字段，不能安全删除。".into());
            }
            let children = t.children.remove(&id).unwrap();
            let seq = t.children.get_mut(&parent).unwrap();
            let i = seq.iter().position(|v| *v == id).unwrap();
            seq.splice(i..=i, children);
            t.write_branch(doc, t.root.unwrap(), 0)?;
            if reject_reachable_removed_pages(doc, &BTreeSet::from([id])).is_err() {
                return Err("仍有其他结构引用该目录项，未删除。".into());
            }
            doc.objects.remove(&id);
            return Ok(());
        }
        _ => unreachable!(),
    }
    t.write_branch(doc, t.root.unwrap(), 0)
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    #[test]
    fn accepts_number_tree_with_kids_but_rejects_extensions_without_affecting_bookmarks() {
        let mut edit = fixture();
        let a=edit.document.add_object(dictionary!{"Nums"=>vec![0.into(),dictionary!{"S"=>"r"}.into()],"Limits"=>vec![0.into(),0.into()]});
        let b=edit.document.add_object(dictionary!{"Nums"=>vec![2.into(),dictionary!{"P"=>lopdf::text_string("图"),"S"=>"A","St"=>3}.into()],"Limits"=>vec![2.into(),2.into()]});
        edit.document
            .catalog_mut()
            .unwrap()
            .set("PageLabels", dictionary! {"Kids"=>vec![a.into(),b.into()]});
        assert_eq!(
            parse_labels(&edit.document).unwrap()[1],
            LabelRange {
                page: 2,
                prefix: "图".into(),
                start: 3,
                style: LabelStyle::AlphaUpper
            }
        );
        let mut ordered = edit.clone();
        ordered.arrange(&[2, 1, 0]).unwrap();
        let ranges = parse_labels(&ordered.document).unwrap();
        assert_eq!(
            ranges
                .iter()
                .map(|r| (r.page, r.start, r.style))
                .collect::<Vec<_>>(),
            [
                (0, 3, LabelStyle::AlphaUpper),
                (1, 2, LabelStyle::RomanLower),
                (2, 1, LabelStyle::RomanLower)
            ]
        );
        edit.document
            .get_dictionary_mut(a)
            .unwrap()
            .set("VendorKey", "Keep");
        let old = edit.document.objects.clone();
        let pages = edit.pages();
        assert!(snapshot(&edit.document).labels_error.is_some());
        assert!(edit.arrange(&[1, 0]).is_err());
        assert_eq!(edit.pages(), pages);
        assert!(apply(&mut edit.document, CatalogEdit::DeleteLabel(2)).is_err());
        assert_eq!(edit.document.objects, old);
        apply(
            &mut edit.document,
            CatalogEdit::Add {
                parent: None,
                title: "新目录".into(),
                page: 2,
            },
        )
        .unwrap();
        assert_eq!(snapshot(&edit.document).bookmarks[0].page, Some(2));
        assert_eq!(
            edit.document
                .get_dictionary(a)
                .unwrap()
                .get(b"VendorKey")
                .unwrap()
                .as_name()
                .unwrap(),
            b"Keep"
        );
    }
    #[test]
    fn moving_or_renaming_preserves_shared_named_target_and_changing_page_keeps_view() {
        let mut edit = fixture();
        let pages = edit.pages();
        let d = &mut edit.document;
        let dest = vec![
            Object::Reference(pages[1]),
            "XYZ".into(),
            Object::Null,
            250.into(),
            Object::Real(1.5),
        ];
        let name = Object::string_literal("beacon");
        d.catalog_mut().unwrap().set("Names",dictionary!{"Dests"=>dictionary!{"Names"=>vec![name.clone(),Object::Array(dest.clone())]}});
        let root = d.add_object(dictionary! {"Type"=>"Outlines"});
        let action = d.add_object(dictionary! {"S"=>"GoTo","D"=>name.clone(),"RRProperty"=>7});
        let one = d.add_object(dictionary! {"Title"=>lopdf::text_string("甲"),"A"=>action,"F"=>2});
        let two = d.add_object(dictionary! {"Title"=>lopdf::text_string("乙"),"A"=>action});
        connect_outline(d, root, &[one, two]).unwrap();
        d.catalog_mut().unwrap().set("Outlines", root);
        apply(
            d,
            CatalogEdit::Move {
                id: two,
                direction: BookmarkMove::Indent,
            },
        )
        .unwrap();
        apply(
            d,
            CatalogEdit::Update {
                id: two,
                title: "乙一".into(),
                new_page: None,
            },
        )
        .unwrap();
        assert_eq!(
            d.get_dictionary(two).unwrap().get(b"A").unwrap(),
            &Object::Reference(action)
        );
        apply(
            d,
            CatalogEdit::Update {
                id: two,
                title: "乙一".into(),
                new_page: Some(2),
            },
        )
        .unwrap();
        let dict = d
            .get_dictionary(two)
            .unwrap()
            .get(b"A")
            .unwrap()
            .as_dict()
            .unwrap();
        assert_eq!(dict.get(b"RRProperty").unwrap().as_i64().unwrap(), 7);
        let a = dict.get(b"D").unwrap().as_array().unwrap();
        assert_eq!(a[0], Object::Reference(pages[2]));
        assert_eq!(a[1..], dest[1..]);
        assert_eq!(d.get_dictionary(action).unwrap().get(b"D").unwrap(), &name);
        let rows = snapshot(d).bookmarks;
        assert_eq!(
            (rows[0].page, rows[1].page, rows[1].parent),
            (Some(1), Some(2), Some(one))
        );
    }
    #[test]
    fn external_outline_action_is_not_silently_replaced_or_removed() {
        let mut edit = fixture();
        let d = &mut edit.document;
        let root = d.add_object(dictionary! {"Type"=>"Outlines"});
        let item=d.add_object(dictionary!{"Title"=>lopdf::text_string("外部"),"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal("https://example.org/")}});
        connect_outline(d, root, &[item]).unwrap();
        d.catalog_mut().unwrap().set("Outlines", root);
        assert!(!snapshot(d).bookmarks[0].can_retarget);
        assert!(
            apply(
                d,
                CatalogEdit::Update {
                    id: item,
                    title: "外部".into(),
                    new_page: Some(0)
                }
            )
            .is_err()
        );
        assert!(apply(d, CatalogEdit::Delete(item)).is_err());
        apply(
            d,
            CatalogEdit::Update {
                id: item,
                title: "外链".into(),
                new_page: None,
            },
        )
        .unwrap();
        assert!(d.get_dictionary(item).unwrap().has(b"A"));
        d.get_dictionary_mut(item).unwrap().set("Next", item);
        assert!(snapshot(d).outline_error.is_some());
        assert!(snapshot(d).labels_error.is_none());
    }
}
