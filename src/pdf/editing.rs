//! Object-graph edits: keep the catalog, page identities, and unrelated objects.
//! No PDFium annotation-handle casts and no page-import-as-document-rebuild.

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    io::Write,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
mod catalog;
mod destinations;
use destinations::{NamedDestinations, destination_array, named_destinations};
pub(in crate::pdf) mod forms;
mod import_guard;
mod original;
mod original_image;
mod original_text;
mod overlay;
pub mod parts;
pub mod session;

#[derive(Default, Debug, Serialize)]
pub struct EditReport {
    pub removed_bookmarks: usize,
    pub removed_links: usize,
    pub removed_named_destinations: usize,
    pub removed_open_action: bool,
    /// Insert is page import, not a merge of the donor's catalog.
    pub donor_catalog_imported: bool,
}

#[derive(Clone)]
pub struct PdfEdit {
    document: Document,
}

impl PdfEdit {
    pub fn load(path: &Path) -> Result<Self> {
        let document = Document::load(path)?;
        Self::from_document(document)
    }

    pub(super) fn from_document(document: Document) -> Result<Self> {
        if document.is_encrypted() || document.was_encrypted() {
            return Err("受密码保护的 PDF 暂只读，不能移除保护后保存。".into());
        }
        if document.objects.values().any(has_signature) {
            return Err("含数字签名的 PDF 只读。".into());
        }
        Ok(Self { document })
    }
    pub(super) fn document(&self) -> &Document {
        &self.document
    }

    fn pages(&self) -> Vec<ObjectId> {
        self.document.get_pages().into_values().collect()
    }

    /// Update a standard text highlight, preserving its dictionary and geometry.
    /// Regenerate a normal appearance from every valid quad with Multiply blend.
    /// Unknown appearance states are rejected, never discarded.
    pub fn recolor_highlight(
        &mut self,
        page: usize,
        annotation: usize,
        rgba: [u8; 4],
    ) -> Result<()> {
        let page_id = *self.pages().get(page).ok_or("页码越界。")?;
        let annots = resolved(
            &self.document,
            self.document.get_dictionary(page_id)?.get(b"Annots")?,
        )?
        .as_array()?;
        let id = annots
            .get(annotation)
            .ok_or("批注索引越界。")?
            .as_reference()?;
        let old = self.document.get_dictionary(id)?.clone();
        if old.get(b"Subtype")?.as_name()? != b"Highlight" {
            return Err("只可对高亮使用此适配器。".into());
        }
        if let Ok(ap) = old.get(b"AP") {
            let ap = resolved(&self.document, ap)?.as_dict()?;
            if ap.iter().any(|(key, _)| key != b"N")
                || matches!(
                    resolved(&self.document, ap.get(b"N")?)?,
                    Object::Dictionary(_)
                )
            {
                return Err("此高亮包含多状态外观，暂不能安全改色。".into());
            }
        }
        let rect = numbers(resolved(&self.document, old.get(b"Rect")?)?, 4)?;
        if rect[2] <= rect[0] || rect[3] <= rect[1] {
            return Err("高亮边界无效。".into());
        }
        let quads = resolved(&self.document, old.get(b"QuadPoints")?)?.as_array()?;
        if quads.is_empty() || quads.len() % 8 != 0 {
            return Err("高亮四边形无效。".into());
        }
        let rgb = rgba[..3]
            .iter()
            .map(|value| *value as f32 / 255.0)
            .collect::<Vec<_>>();
        let opacity = rgba[3] as f32 / 255.0;
        let mut content = format!("q /GS gs {} {} {} rg\n", rgb[0], rgb[1], rgb[2]);
        for quad in quads.as_chunks::<8>().0 {
            let n = quad
                .iter()
                .map(Object::as_float)
                .collect::<std::result::Result<Vec<_>, _>>()?;
            if n.iter().any(|v| !v.is_finite()) {
                return Err("高亮坐标非有限值。".into());
            }
            // Accept both Adobe Z-order and counterclockwise PDF quads, without
            // rewriting the original geometry. Reject malformed/non-convex data.
            let mut polygon = [(n[0], n[1]), (n[2], n[3]), (n[6], n[7]), (n[4], n[5])];
            if !convex_quad(&polygon) {
                polygon.swap(2, 3);
            }
            if !convex_quad(&polygon) {
                return Err("高亮四边形不是有效凸四边形，未修改批注。".into());
            }
            content.push_str(&format!(
                "{} {} m {} {} l {} {} l {} {} l h f\n",
                polygon[0].0 - rect[0],
                polygon[0].1 - rect[1],
                polygon[1].0 - rect[0],
                polygon[1].1 - rect[1],
                polygon[2].0 - rect[0],
                polygon[2].1 - rect[1],
                polygon[3].0 - rect[0],
                polygon[3].1 - rect[1]
            ));
        }
        content.push_str("Q\n");
        let appearance = Stream::new(
            dictionary! {
                "Type"=>"XObject", "Subtype"=>"Form", "FormType"=>1,
                "BBox"=> vec![0.into(),0.into(),(rect[2]-rect[0]).into(),(rect[3]-rect[1]).into()],
                "Resources"=>dictionary!{"ExtGState"=>dictionary!{"GS"=>dictionary!{"Type"=>"ExtGState", "BM"=>"Multiply", "ca"=>opacity, "CA"=>opacity}}},
            },
            content.into_bytes(),
        );
        let ap_id = self.document.add_object(appearance);
        let dict = self.document.get_dictionary_mut(id)?;
        dict.set("C", rgb.into_iter().map(Object::Real).collect::<Vec<_>>());
        dict.set("CA", opacity);
        dict.set("AP", dictionary! {"N"=>ap_id});
        Ok(())
    }

    pub fn set_note_contents(
        &mut self,
        page: usize,
        annotation: usize,
        contents: &str,
    ) -> Result<()> {
        let id = *self.pages().get(page).ok_or("页码越界。")?;
        let annots = resolved(
            &self.document,
            self.document.get_dictionary(id)?.get(b"Annots")?,
        )?
        .as_array()?;
        let id = annots
            .get(annotation)
            .ok_or("批注索引越界。")?
            .as_reference()?;
        let dict = self.document.get_dictionary(id)?;
        if dict.get(b"Subtype")?.as_name()? != b"Text" {
            return Err("批注不是便签。".into());
        }
        session::require_plain_comment(&self.document, dict)?;
        let dict = self.document.get_dictionary_mut(id)?;
        let mut encoded = Vec::new();
        lopdf::encode_utf16_be(contents, &mut encoded);
        dict.set("Contents", Object::string_literal(encoded));
        Ok(())
    }

    /// Zero-based source indices, unique and in the requested output order.
    /// Deletion/extraction removes navigation to omitted pages; children of a
    /// removed bookmark are promoted, never removed with their parent.
    pub fn arrange(&mut self, order: &[usize]) -> Result<EditReport> {
        self.check_page_structures()?;
        let old = self.pages();
        let mut selected = Vec::new();
        let mut unique = BTreeSet::new();
        for index in order {
            let id = *old.get(*index).ok_or("页码越界。")?;
            if !unique.insert(id) {
                return Err("重排/提取不能包含重复页。".into());
            }
            selected.push(id);
        }
        if selected.is_empty() {
            return Err("不能删除所有页面。".into());
        }
        // Work on a candidate: a refusal leaves the editable state unchanged.
        let mut candidate = self.document.clone();
        catalog::arranged_labels(&mut candidate, &self.document, order)?;
        let removed = old
            .into_iter()
            .filter(|id| !unique.contains(id))
            .collect::<BTreeSet<_>>();
        let report = trim_navigation(&mut candidate, &selected, &removed)?;
        set_page_tree(&mut candidate, &selected)?;
        reject_reachable_removed_pages(&candidate, &removed)?;
        candidate.prune_objects();
        self.document = candidate;
        Ok(report)
    }

    /// Import selected donor pages. Retains the recipient catalog in full.
    /// Donor document metadata/attachments/outlines are not merged; page-local
    /// annotations and links between imported pages are imported and remapped.
    pub fn insert_pages(
        &mut self,
        donor: &Self,
        indices: &[usize],
        at: usize,
    ) -> Result<EditReport> {
        self.check_page_structures()?;
        if at > self.pages().len() {
            return Err("插入位置越界。".into());
        }
        import_guard::check(&donor.document, indices)?;
        let labels = catalog::inserted_labels(&self.document, &donor.document, indices, at)?;
        let mut donor = Self {
            document: donor.document.clone(),
        };
        let report = donor.arrange(indices)?;
        inline_named_page_links(&mut donor.document)?;
        let donor_pages = donor.pages();
        materialize_inheritance(&mut donor.document, &donor_pages)?;
        import_guard::isolate_page_defaults(&self.document, &mut donor.document, &donor_pages)?;
        donor
            .document
            .renumber_objects_with(self.document.max_id + 1);
        let imported = donor.pages();
        let mut candidate = self.document.clone();
        let mut pages = self.pages();
        pages.splice(at..at, imported);
        candidate.max_id = donor.document.max_id;
        candidate.objects.extend(donor.document.objects);
        set_page_tree(&mut candidate, &pages)?;
        catalog::write_labels(&mut candidate, &labels)?;
        candidate.prune_objects();
        self.document = candidate;
        Ok(report)
    }

    pub fn rotate_page(&mut self, index: usize, quarter_turns: i32) -> Result<()> {
        let id = *self.pages().get(index).ok_or("页码越界。")?;
        materialize_inheritance(&mut self.document, &[id])?;
        let page = self.document.get_dictionary_mut(id)?;
        let old = page.get(b"Rotate").and_then(Object::as_i64).unwrap_or(0);
        page.set(
            "Rotate",
            (old + i64::from(quarter_turns.rem_euclid(4)) * 90).rem_euclid(360),
        );
        Ok(())
    }

    fn check_page_structures(&self) -> Result<()> {
        // These page-number-dependent structures require their own adapters.
        // Block the affected edit, not reading or unrelated highlight editing.
        let catalog = self.document.catalog()?;
        for key in [b"AcroForm".as_slice(), b"StructTreeRoot", b"Threads"] {
            if catalog.has(key) {
                return Err(format!(
                    "页面操作暂不能安全更新 {}，保留原文档。",
                    String::from_utf8_lossy(key)
                )
                .into());
            }
        }
        catalog::validate_labels(&self.document)
    }

    /// M1 copy-only writer. Stage and parse before publish; never clobbers an
    /// existing file, including the source. Full replace/recovery UI is M3/M4.
    pub fn save_copy(&self, path: &Path) -> Result<()> {
        let mut bytes = Vec::new();
        self.document.clone().save_to(&mut bytes)?;
        let reopened = Document::load_mem(&bytes)?;
        if reopened.get_pages().len() != self.pages().len() {
            return Err("保存重开页数不符。".into());
        }
        let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        staged.write_all(&bytes)?;
        staged.as_file().sync_all()?;
        staged.persist_noclobber(path)?;
        Ok(())
    }
}

fn resolved<'a>(doc: &'a Document, value: &'a Object) -> Result<&'a Object> {
    Ok(doc.dereference(value)?.1)
}
fn convex_quad(points: &[(f32, f32); 4]) -> bool {
    let crosses: [f32; 4] = std::array::from_fn(|i| {
        let (a, b, c) = (points[i], points[(i + 1) % 4], points[(i + 2) % 4]);
        (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)
    });
    crosses.iter().all(|cross| {
        cross.is_finite()
            && *cross != 0.0
            && cross.is_sign_positive() == crosses[0].is_sign_positive()
    })
}
fn has_signature(object: &Object) -> bool {
    match object {
        Object::Array(items) => items.iter().any(has_signature),
        Object::Dictionary(dict) => {
            dict.has(b"ByteRange")
                || dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Sig")
                || dict.iter().any(|(_, value)| has_signature(value))
        }
        Object::Stream(stream) => stream.dict.iter().any(|(_, value)| has_signature(value)),
        _ => false,
    }
}
fn numbers(value: &Object, count: usize) -> Result<Vec<f32>> {
    let values = value
        .as_array()?
        .iter()
        .map(Object::as_float)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if values.len() != count || values.iter().any(|v| !v.is_finite()) {
        return Err("坐标无效。".into());
    }
    Ok(values)
}

fn materialize_inheritance(doc: &mut Document, pages: &[ObjectId]) -> Result<()> {
    for id in pages {
        let mut dict = doc.get_dictionary(*id)?.clone();
        let mut parent = dict.get(b"Parent").ok().cloned();
        let mut visited = BTreeSet::new();
        while let Some(object) = parent {
            let id = object.as_reference()?;
            if !visited.insert(id) {
                return Err("页面树存在循环。".into());
            }
            let ancestor = doc.get_dictionary(id)?;
            for key in [b"Resources".as_slice(), b"MediaBox", b"CropBox", b"Rotate"] {
                if !dict.has(key)
                    && let Ok(value) = ancestor.get(key)
                {
                    dict.set(key, value.clone());
                }
            }
            parent = ancestor.get(b"Parent").ok().cloned();
        }
        doc.objects.insert(*id, Object::Dictionary(dict));
    }
    Ok(())
}

fn set_page_tree(doc: &mut Document, pages: &[ObjectId]) -> Result<()> {
    materialize_inheritance(doc, pages)?;
    let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
    for id in pages {
        doc.get_dictionary_mut(*id)?.set("Parent", root);
    }
    let tree = doc.get_dictionary_mut(root)?;
    tree.set("Count", pages.len() as i64);
    tree.set(
        "Kids",
        pages
            .iter()
            .copied()
            .map(Object::Reference)
            .collect::<Vec<_>>(),
    );
    Ok(())
}

fn target(doc: &Document, value: &Object, names: &NamedDestinations) -> Result<ObjectId> {
    destination_array(doc, value, names, &mut BTreeSet::new())?
        .first()
        .ok_or("目的地为空。")?
        .as_reference()
        .map_err(Into::into)
}
fn destination<'a>(doc: &'a Document, dict: &'a Dictionary) -> Result<Option<&'a Object>> {
    if let Ok(dest) = dict.get(b"Dest") {
        return Ok(Some(dest));
    }
    if let Ok(action) = dict.get(b"A") {
        let action = resolved(doc, action)?.as_dict()?;
        if action.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo") {
            return Ok(Some(action.get(b"D")?));
        }
    }
    Ok(None)
}

fn trim_navigation(
    doc: &mut Document,
    pages: &[ObjectId],
    removed: &BTreeSet<ObjectId>,
) -> Result<EditReport> {
    let names = named_destinations(doc)?;
    let mut report = EditReport::default();
    for page_id in pages {
        let mut page = doc.get_dictionary(*page_id)?.clone();
        if let Ok(annots) = page.get(b"Annots") {
            let mut retained = Vec::new();
            for annotation in resolved(doc, annots)?.as_array()? {
                let dict = resolved(doc, annotation)?.as_dict()?;
                let omit = dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Link")
                    && destination(doc, dict)?
                        .map(|dest| target(doc, dest, &names).map(|id| removed.contains(&id)))
                        .transpose()?
                        .unwrap_or(false);
                if omit {
                    report.removed_links += 1;
                } else {
                    retained.push(annotation.clone());
                }
            }
            page.set("Annots", retained);
            doc.objects.insert(*page_id, page.into());
        }
    }
    if let Ok(outlines) = doc.catalog()?.get(b"Outlines") {
        let root = outlines.as_reference()?;
        let first = doc
            .get_dictionary(root)?
            .get(b"First")
            .ok()
            .map(Object::as_reference)
            .transpose()?;
        let nodes = trim_outline(
            doc,
            first,
            &names,
            removed,
            &mut report,
            &mut BTreeSet::new(),
        )?;
        connect_outline(doc, root, &nodes)?;
    }
    if let Ok(action) = doc.catalog()?.get(b"OpenAction") {
        let action = resolved(doc, action)?;
        let dest = match action {
            Object::Array(_) | Object::Name(_) | Object::String(_, _) => Some(action),
            Object::Dictionary(dict)
                if dict.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo") =>
            {
                Some(dict.get(b"D")?)
            }
            _ => None,
        };
        if dest
            .map(|value| target(doc, value, &names).map(|id| removed.contains(&id)))
            .transpose()?
            .unwrap_or(false)
        {
            doc.catalog_mut()?.remove(b"OpenAction");
            report.removed_open_action = true;
        }
    }
    report.removed_named_destinations = destinations::trim(doc, &names, removed)?;
    Ok(report)
}

fn trim_outline(
    doc: &mut Document,
    first: Option<ObjectId>,
    names: &NamedDestinations,
    removed: &BTreeSet<ObjectId>,
    report: &mut EditReport,
    visited: &mut BTreeSet<ObjectId>,
) -> Result<Vec<ObjectId>> {
    let mut next = first;
    let mut retained = Vec::new();
    while let Some(id) = next {
        if !visited.insert(id) {
            return Err("书签树存在循环。".into());
        }
        let dict = doc.get_dictionary(id)?.clone();
        next = dict
            .get(b"Next")
            .ok()
            .map(Object::as_reference)
            .transpose()?;
        let first = dict
            .get(b"First")
            .ok()
            .map(Object::as_reference)
            .transpose()?;
        let children = trim_outline(doc, first, names, removed, report, visited)?;
        let omit = destination(doc, &dict)?
            .map(|value| target(doc, value, names).map(|id| removed.contains(&id)))
            .transpose()?
            .unwrap_or(false);
        if omit {
            report.removed_bookmarks += 1;
            retained.extend(children);
        } else {
            connect_outline(doc, id, &children)?;
            retained.push(id);
        }
    }
    Ok(retained)
}
fn connect_outline(doc: &mut Document, parent: ObjectId, children: &[ObjectId]) -> Result<()> {
    let old_count = doc
        .get_dictionary(parent)?
        .get(b"Count")
        .and_then(Object::as_i64)
        .unwrap_or(0);
    let mut visible = 0i64;
    for (index, id) in children.iter().enumerate() {
        let dict = doc.get_dictionary_mut(*id)?;
        dict.set("Parent", parent);
        dict.remove(b"Prev");
        dict.remove(b"Next");
        if index > 0 {
            dict.set("Prev", children[index - 1]);
        }
        if index + 1 < children.len() {
            dict.set("Next", children[index + 1]);
        }
        visible += 1 + dict
            .get(b"Count")
            .and_then(Object::as_i64)
            .unwrap_or(0)
            .max(0);
    }
    let dict = doc.get_dictionary_mut(parent)?;
    dict.remove(b"First");
    dict.remove(b"Last");
    dict.remove(b"Count");
    if let (Some(first), Some(last)) = (children.first(), children.last()) {
        dict.set("First", *first);
        dict.set("Last", *last);
        dict.set("Count", if old_count < 0 { -visible } else { visible });
    }
    Ok(())
}
fn inline_named_page_links(doc: &mut Document) -> Result<()> {
    let names = named_destinations(doc)?;
    let mut replacements = Vec::new();
    for id in doc.get_pages().into_values() {
        if let Ok(annots) = doc.get_dictionary(id)?.get(b"Annots") {
            for annotation in resolved(doc, annots)?.as_array()? {
                let id = annotation.as_reference()?;
                let mut dict = doc.get_dictionary(id)?.clone();
                if dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Link")
                    && let Some(dest) = destination(doc, &dict)?
                {
                    let array = destination_array(doc, dest, &names, &mut BTreeSet::new())?;
                    dict.remove(b"A");
                    dict.set("Dest", array);
                    replacements.push((id, dict));
                }
            }
        }
    }
    for (id, dict) in replacements {
        doc.objects.insert(id, dict.into());
    }
    Ok(())
}
fn reject_reachable_removed_pages(doc: &Document, removed: &BTreeSet<ObjectId>) -> Result<()> {
    fn walk(
        doc: &Document,
        object: &Object,
        removed: &BTreeSet<ObjectId>,
        seen: &mut BTreeSet<ObjectId>,
    ) -> Result<()> {
        match object {
            Object::Reference(id) => {
                if removed.contains(id) {
                    return Err("仍有未适配结构引用待删除页，操作已取消。".into());
                }
                if seen.insert(*id) {
                    walk(doc, doc.get_object(*id)?, removed, seen)?;
                }
            }
            Object::Array(items) => {
                for item in items {
                    walk(doc, item, removed, seen)?;
                }
            }
            Object::Dictionary(dict) => {
                for (_, item) in dict {
                    walk(doc, item, removed, seen)?;
                }
            }
            Object::Stream(stream) => {
                for (_, item) in &stream.dict {
                    walk(doc, item, removed, seen)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    walk(
        doc,
        &Object::Dictionary(doc.trailer.clone()),
        removed,
        &mut BTreeSet::new(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture() -> PdfEdit {
        let mut doc = Document::with_version("1.7");
        let root = doc.new_object_id();
        let pages = (0..3)
            .map(|_| doc.add_object(dictionary! {"Type"=>"Page","Parent"=>root}))
            .collect::<Vec<_>>();
        doc.objects.insert(root, dictionary!{"Type"=>"Pages","Kids"=>pages.iter().copied().map(Object::Reference).collect::<Vec<_>>(),"Count"=>3,"MediaBox"=>vec![0.into(),0.into(),595.into(),842.into()],"Rotate"=>90}.into());
        let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
        doc.trailer.set("Root", catalog);
        PdfEdit::from_document(doc).unwrap()
    }
    #[test]
    fn reorder_retains_page_identity_and_inherited_geometry() {
        let mut edit = fixture();
        let ids = edit.pages();
        edit.arrange(&[2, 0, 1]).unwrap();
        assert_eq!(edit.pages(), vec![ids[2], ids[0], ids[1]]);
        for id in edit.pages() {
            let p = edit.document.get_dictionary(id).unwrap();
            assert_eq!(p.get(b"Rotate").unwrap().as_i64().unwrap(), 90);
            assert!(p.has(b"MediaBox"));
        }
    }
    #[test]
    fn invalid_edit_does_not_change_document() {
        let mut edit = fixture();
        let pages = edit.pages();
        for order in [&[][..], &[0, 0], &[99]] {
            assert!(edit.arrange(order).is_err());
            assert_eq!(edit.pages(), pages);
        }
    }
    #[test]
    fn signed_and_protected_structures_are_not_silently_rewritten() {
        let mut edit = fixture();
        edit.document
            .catalog_mut()
            .unwrap()
            .set("StructTreeRoot", dictionary! {});
        assert!(edit.arrange(&[2, 0, 1]).is_err());
        edit.document.add_object(
            dictionary! {"Type"=>"Sig","ByteRange"=>vec![0.into(),1.into(),2.into(),3.into()]},
        );
        assert!(PdfEdit::from_document(edit.document).is_err());
    }
    #[test]
    fn copy_writer_never_overwrites_existing_file() {
        let edit = fixture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.pdf");
        std::fs::write(&path, b"original").unwrap();
        assert!(edit.save_copy(&path).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"original");
    }
    #[test]
    fn unknown_reference_to_removed_page_refuses_transaction() {
        let mut edit = fixture();
        let ids = edit.pages();
        edit.document
            .catalog_mut()
            .unwrap()
            .set("CustomPage", ids[1]);
        assert!(edit.arrange(&[0, 2]).is_err());
        assert_eq!(edit.pages(), ids);
    }

    #[test]
    fn named_destinations_and_nested_bookmarks_follow_surviving_pages() {
        let mut edit = fixture();
        let pages = edit.pages();
        let root = edit.document.add_object(dictionary! {"Type"=>"Outlines"});
        let removed = edit.document.add_object(dictionary!{"Title"=>Object::string_literal("removed"),"Dest"=>vec![pages[1].into(),Object::Name(b"Fit".to_vec())]});
        let child = edit.document.add_object(dictionary!{"Title"=>Object::string_literal("surviving child"),"Dest"=>Object::string_literal("stay")});
        connect_outline(&mut edit.document, removed, &[child]).unwrap();
        connect_outline(&mut edit.document, root, &[removed]).unwrap();
        edit.document.catalog_mut().unwrap().set("Outlines", root);
        let dests = dictionary! {"Names"=>vec![Object::string_literal("gone"),Object::Array(vec![pages[1].into(),Object::Name(b"Fit".to_vec())]),Object::string_literal("stay"),Object::Array(vec![pages[2].into(),Object::Name(b"Fit".to_vec())])]};
        edit.document.catalog_mut().unwrap().set("Names",dictionary!{"Dests"=>dests,"CustomNameTree"=>dictionary!{"Names"=>Vec::<Object>::new()}});
        edit.document.catalog_mut().unwrap().set(
            "OpenAction",
            dictionary! {"S"=>"GoTo","D"=>Object::string_literal("gone")},
        );
        let link = edit.document.add_object(dictionary!{"Subtype"=>"Link","A"=>dictionary!{"S"=>"GoTo","D"=>Object::string_literal("gone")}});
        edit.document
            .get_dictionary_mut(pages[0])
            .unwrap()
            .set("Annots", vec![link.into()]);
        let report = edit.arrange(&[2, 0]).unwrap();
        assert_eq!(
            (
                report.removed_bookmarks,
                report.removed_links,
                report.removed_named_destinations
            ),
            (1, 1, 1)
        );
        assert!(report.removed_open_action);
        let root_dict = edit.document.get_dictionary(root).unwrap();
        assert_eq!(
            root_dict.get(b"First").unwrap().as_reference().unwrap(),
            child
        );
        assert_eq!(
            edit.document
                .get_dictionary(child)
                .unwrap()
                .get(b"Parent")
                .unwrap()
                .as_reference()
                .unwrap(),
            root
        );
        let names = named_destinations(&edit.document).unwrap();
        assert_eq!(names.len(), 1);
        assert_eq!(
            target(&edit.document, &Object::string_literal("stay"), &names).unwrap(),
            pages[2]
        );
        let dict = resolved(
            &edit.document,
            edit.document.catalog().unwrap().get(b"Names").unwrap(),
        )
        .unwrap()
        .as_dict()
        .unwrap();
        assert!(dict.has(b"CustomNameTree"));
    }

    #[test]
    fn inserted_named_link_targets_imported_page_not_recipient_page() {
        let mut recipient = fixture();
        let mut donor = fixture();
        let pages = donor.pages();
        donor.document.catalog_mut().unwrap().set(
            "Dests",
            dictionary! {"next"=>vec![pages[1].into(),Object::Name(b"Fit".to_vec())]},
        );
        let link = donor
            .document
            .add_object(dictionary! {"Subtype"=>"Link","Dest"=>Object::Name(b"next".to_vec())});
        donor
            .document
            .get_dictionary_mut(pages[0])
            .unwrap()
            .set("Annots", vec![link.into()]);
        recipient.insert_pages(&donor, &[0, 1], 1).unwrap();
        let pages = recipient.pages();
        assert_eq!(pages.len(), 5);
        let annotation = resolved(
            &recipient.document,
            recipient
                .document
                .get_dictionary(pages[1])
                .unwrap()
                .get(b"Annots")
                .unwrap(),
        )
        .unwrap()
        .as_array()
        .unwrap()[0]
            .as_reference()
            .unwrap();
        let dest = recipient
            .document
            .get_dictionary(annotation)
            .unwrap()
            .get(b"Dest")
            .unwrap();
        assert_eq!(
            target(&recipient.document, dest, &BTreeMap::new()).unwrap(),
            pages[2]
        );
    }

    #[test]
    fn highlight_rebuild_keeps_all_quads_and_unknown_annotation_fields() {
        let mut edit = fixture();
        let page = edit.pages()[0];
        let quad = vec![
            10, 40, 100, 40, 10, 30, 100, 30, 10, 20, 100, 20, 10, 10, 100, 10,
        ];
        let id=edit.document.add_object(dictionary!{"Subtype"=>"Highlight","Rect"=>vec![10.into(),10.into(),100.into(),40.into()],"QuadPoints"=>quad.into_iter().map(Object::from).collect::<Vec<_>>(),"CustomField"=>Object::string_literal("keep")});
        edit.document
            .get_dictionary_mut(page)
            .unwrap()
            .set("Annots", vec![id.into()]);
        edit.recolor_highlight(0, 0, [40, 160, 240, 128]).unwrap();
        let dict = edit.document.get_dictionary(id).unwrap();
        assert_eq!(
            dict.get(b"QuadPoints").unwrap().as_array().unwrap().len(),
            16
        );
        assert_eq!(dict.get(b"CustomField").unwrap().as_str().unwrap(), b"keep");
        let stream = resolved(
            &edit.document,
            dict.get(b"AP")
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"N")
                .unwrap(),
        )
        .unwrap()
        .as_stream()
        .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&stream.content)
                .matches("h f")
                .count(),
            2
        );
        // The other standard quad ordering must not create a bow-tie path.
        edit.document.get_dictionary_mut(id).unwrap().set(
            "QuadPoints",
            vec![10, 10, 100, 10, 100, 40, 10, 40]
                .into_iter()
                .map(Object::from)
                .collect::<Vec<_>>(),
        );
        edit.recolor_highlight(0, 0, [40, 160, 240, 128]).unwrap();
        let dict = edit.document.get_dictionary(id).unwrap();
        // A later unsupported appearance must fail without changing the color.
        let old = dict.get(b"C").unwrap().clone();
        edit.document
            .get_dictionary_mut(id)
            .unwrap()
            .set("AP", dictionary! {"N"=>dictionary!{"On"=>id}});
        assert!(edit.recolor_highlight(0, 0, [255, 0, 0, 255]).is_err());
        assert_eq!(
            edit.document.get_dictionary(id).unwrap().get(b"C").unwrap(),
            &old
        );
    }
}
