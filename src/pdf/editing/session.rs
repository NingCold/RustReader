//! Transactional editor on the PDF owner thread. History stores changed objects,
//! not whole-document copies. A failed edit or save never commits the candidate.
use super::*;
use crate::editing::original::{OriginalId, OriginalObject, OriginalPage};
use crate::editing::{
    Annotation, AnnotationKind, CommentFormat, EditAction, EditSnapshot, FileStamp, SaveTarget,
};
use crate::model::PageSize;
use crate::pdf::SharedBytes;
use pdfium_render::prelude::*;
use std::{fs, path::PathBuf};

struct Delta {
    objects: Vec<(ObjectId, Option<Object>, Option<Object>)>,
    before: (u32, Dictionary),
    after: (u32, Dictionary),
    revisions: (u64, u64),
}
impl Delta {
    fn between(a: &Document, b: &Document, revisions: (u64, u64)) -> Self {
        let ids = a
            .objects
            .keys()
            .chain(b.objects.keys())
            .copied()
            .collect::<BTreeSet<_>>();
        Self {
            objects: ids
                .into_iter()
                .filter_map(|id| {
                    let (a, b) = (a.objects.get(&id), b.objects.get(&id));
                    (a != b).then(|| (id, a.cloned(), b.cloned()))
                })
                .collect(),
            before: (a.max_id, a.trailer.clone()),
            after: (b.max_id, b.trailer.clone()),
            revisions,
        }
    }
    fn apply(&self, doc: &mut Document, forward: bool) {
        for (id, a, b) in &self.objects {
            match if forward { b } else { a } {
                Some(o) => {
                    doc.objects.insert(*id, o.clone());
                }
                None => {
                    doc.objects.remove(id);
                }
            }
        }
        let (max, trailer) = if forward { &self.after } else { &self.before };
        doc.max_id = *max;
        doc.trailer = trailer.clone();
    }
}
pub struct EditSession {
    instance: u64,
    edit: PdfEdit,
    undo: Vec<Delta>,
    redo: Vec<Delta>,
    revision: u64,
    next_revision: u64,
    saved_revision: u64,
    path: PathBuf,
    // Exact last-known disk bytes, even before this editor has serialized anything.
    expected: SharedBytes,
    // The current serialized graph. All owners share the buffer; undo history
    // retains object deltas, not encodings of every intermediate version.
    encoded: Option<SharedBytes>,
    stamp: Option<FileStamp>,
    pub saved_copy: bool,
}
impl EditSession {
    pub fn load(path: &Path) -> Result<Self> {
        let expected = fs::read(path)?;
        Self::from_source(path, expected, FileStamp::read(path)?)
    }
    pub(in crate::pdf) fn from_source(
        path: &Path,
        expected: Vec<u8>,
        stamp: Option<FileStamp>,
    ) -> Result<Self> {
        let edit = PdfEdit::from_document(Document::load_mem(&expected)?)?;
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Ok(Self {
            instance: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            edit,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            next_revision: 0,
            saved_revision: 0,
            path: path.into(),
            expected: expected.into(),
            encoded: None,
            stamp,
            saved_copy: false,
        })
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        match &self.encoded {
            Some(current) => Ok(current.to_vec()),
            None => bytes(&self.edit),
        }
    }
    pub(in crate::pdf) fn revision_bytes(&self) -> Result<SharedBytes> {
        match &self.encoded {
            Some(current) => Ok(current.clone()),
            // Standalone callers may save a just-loaded, unmodified session;
            // preserve its original object-graph encoding contract.
            None => Ok(bytes(&self.edit)?.into()),
        }
    }
    pub(in crate::pdf) fn saved_bytes(&self) -> &[u8] {
        &self.expected
    }
    pub(in crate::pdf) fn has_unsaved_changes(&self) -> bool {
        self.revision != self.saved_revision
    }
    pub fn original_objects(&self, current: &PdfDocument<'_>, page: usize) -> Result<OriginalPage> {
        let mut result = OriginalPage {
            page,
            objects: Vec::new(),
            restriction: None,
            notices: Vec::new(),
        };
        let get = || -> Result<_> {
            if !current
                .permissions()
                .can_modify_document_content()
                .unwrap_or(false)
            {
                return Err("文档权限不允许修改页面内容。".into());
            }
            let page_id = *self.edit.pages().get(page).ok_or("文件页不存在。")?;
            let doc = &self.edit.document;
            super::original::check_page(doc, page_id)?;
            let p = super::original::Program::load(doc, page_id)?;
            let t = Transform::new(&current.pages().get(i32::try_from(page)?)?)?;
            let objects = p
                .inspect(doc)?
                .into_iter()
                .map(|f| OriginalObject {
                    id: OriginalId {
                        session: self.instance,
                        revision: self.revision,
                        page,
                        op: f.op,
                    },
                    kind: f.kind,
                    bounds: f.pdf_bounds.map(|b| t.bounds(b)),
                    restriction: f.restriction,
                })
                .collect();
            Ok((objects, p.notices(doc)?))
        };
        match get() {
            Ok((objects, notices)) => {
                result.objects = objects;
                result.notices = notices;
            }
            Err(e) => result.restriction = Some(e.to_string()),
        }
        Ok(result)
    }
    pub fn snapshot(&self, doc: &PdfDocument<'_>, impact: Option<String>) -> Result<EditSnapshot> {
        let pages = doc
            .pages()
            .page_sizes()?
            .into_iter()
            .map(|s| PageSize {
                width: s.width().value,
                height: s.height().value,
            })
            .collect();
        let mut annotations = Vec::new();
        for (page, page_id) in self.edit.pages().iter().enumerate() {
            let dictionary = self.edit.document.get_dictionary(*page_id)?;
            let Ok(value) = dictionary.get(b"Annots") else {
                continue;
            };
            let native = doc.pages().get(page as i32)?;
            let transform = Transform::new(&native)?;
            let text = super::super::worker::extract_text(&native).ok();
            for (index, object) in resolved(&self.edit.document, value)?
                .as_array()?
                .iter()
                .enumerate()
            {
                let Ok(d) = resolved(&self.edit.document, object).and_then(|o| Ok(o.as_dict()?))
                else {
                    continue;
                };
                let subtype = d
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .unwrap_or_default();
                if subtype == b"Link" || subtype == b"Popup" || subtype == b"Widget" {
                    continue;
                }
                let kind = kind(d);
                let rect = d
                    .get(b"Rect")
                    .ok()
                    .and_then(|o| resolved(&self.edit.document, o).ok())
                    .and_then(|o| numbers(o, 4).ok());
                let bounds = rect
                    .map(|r| transform.bounds([r[0], r[1], r[2], r[3]]))
                    .unwrap_or([0.0, 0.0, 0.03, 0.03]);
                let color = d
                    .get(b"C")
                    .ok()
                    .and_then(|o| resolved(&self.edit.document, o).ok())
                    .and_then(|o| numbers(o, 3).ok())
                    .map(|v| {
                        std::array::from_fn(|i| (v[i] * 255.0).round().clamp(0.0, 255.0) as u8)
                    })
                    .unwrap_or([247, 205, 62]);
                annotations.push(Annotation {
                    page,
                    index,
                    kind,
                    comment_format: comment_format(&self.edit.document, d),
                    comment: d
                        .get(b"Contents")
                        .ok()
                        .and_then(|o| resolved(&self.edit.document, o).ok())
                        .and_then(|o| o.as_str().ok())
                        .map(decode)
                        .unwrap_or_default(),
                    quote: if kind == AnnotationKind::Note {
                        String::new()
                    } else {
                        text.as_ref()
                            .map(|t| {
                                t.glyphs
                                    .iter()
                                    .filter(|g| {
                                        g.bounds.is_some_and(|r| {
                                            let (x, y) = ((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
                                            x >= bounds[0]
                                                && x <= bounds[2]
                                                && y >= bounds[1]
                                                && y <= bounds[3]
                                        })
                                    })
                                    .map(|g| g.character)
                                    .collect::<String>()
                            })
                            .unwrap_or_default()
                    },
                    color,
                    bounds,
                    read_only: annotation_restriction(&self.edit.document, d),
                });
            }
        }
        Ok(EditSnapshot {
            revision: self.revision,
            catalog: super::catalog::snapshot(&self.edit.document),
            forms: super::forms::snapshot(&self.edit.document),
            pages,
            page_ids: self.edit.pages().iter().map(|id| id.0).collect(),
            annotations,
            read_only: None,
            page_restriction: self
                .edit
                .check_page_structures()
                .err()
                .map(|e| e.to_string()),
            dirty: self.revision != self.saved_revision,
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            impact,
        })
    }
    /// Validate native reopen before publishing an edit. Return an owned native
    /// document; the owner swaps it only after this transaction succeeds.
    pub fn apply<'a>(
        &mut self,
        pdfium: &'a Pdfium,
        current: &PdfDocument<'_>,
        action: EditAction,
    ) -> Result<(PdfDocument<'a>, Option<String>)> {
        let action = match action {
            EditAction::InsertRange {
                path,
                password,
                range,
                at,
            } => {
                let native = pdfium.load_pdf_from_file(&path, password.as_deref())?;
                let pages = if range.trim().is_empty() {
                    None
                } else {
                    Some(crate::editing::parse_pages(
                        &range,
                        native.pages().len() as usize,
                    )?)
                };
                EditAction::Insert {
                    path,
                    password,
                    pages,
                    at,
                }
            }
            other => other,
        };
        let mut candidate = self.edit.clone();
        match action {
            EditAction::Undo | EditAction::Redo => {
                let forward = matches!(action, EditAction::Redo);
                let delta = if forward {
                    self.redo.last()
                } else {
                    self.undo.last()
                }
                .ok_or("没有可撤销/重做的操作。")?;
                delta.apply(&mut candidate.document, forward);
                let encoded = bytes(&candidate)?.into();
                let reopened = reopen_revision(pdfium, &encoded, candidate.pages().len())?;
                let delta = if forward {
                    self.redo.pop()
                } else {
                    self.undo.pop()
                }
                .expect("history exists");
                self.revision = if forward {
                    delta.revisions.1
                } else {
                    delta.revisions.0
                };
                if forward {
                    self.undo.push(delta)
                } else {
                    self.redo.push(delta)
                };
                self.edit = candidate;
                self.encoded = Some(encoded);
                return Ok((reopened, None));
            }
            _ => {}
        }
        let mut impact = None;
        let cleanup_detached = matches!(
            action,
            EditAction::Original(_)
                | EditAction::Fill(_)
                | EditAction::MarkText { .. }
                | EditAction::Add { .. }
                | EditAction::Update { .. }
                | EditAction::ConvertRichComment { .. }
                | EditAction::DeleteAnnotation { .. }
        );
        let mut must_detach = Vec::new();
        match action {
            EditAction::Original(edit) => {
                let id = edit.id();
                if id.session != self.instance || id.revision != self.revision {
                    return Err("文档已变化，请重新选择对象。".into());
                }
                if !current
                    .permissions()
                    .can_modify_document_content()
                    .unwrap_or(false)
                {
                    return Err("文档权限不允许修改页面内容。".into());
                }
                let page = *candidate.pages().get(id.page).ok_or("文件页不存在。")?;
                super::original::check_page(&candidate.document, page)?;
                let program = super::original::Program::load(&candidate.document, page)?;
                program.apply(&mut candidate.document, edit)?;
            }
            EditAction::PlaceOverlay(placement) => {
                placement.validate()?;
                if !current
                    .permissions()
                    .can_modify_document_content()
                    .unwrap_or(false)
                {
                    return Err("文档权限不允许添加页面内容。".into());
                }
                let page = current.pages().get(i32::try_from(placement.page)?)?;
                let transform = Transform::new(&page)?;
                let [l, t, r, b] = placement.bounds;
                let corners = [
                    transform.point(l, b),
                    transform.point(r, b),
                    transform.point(l, t),
                ];
                candidate.place_overlay(placement, corners)?;
            }
            EditAction::MarkText {
                page,
                kind,
                anchor,
                focus,
                color,
                comment,
            } => {
                if !current
                    .permissions()
                    .can_add_or_modify_text_annotations()
                    .unwrap_or(false)
                {
                    return Err("文档权限不允许批注。".into());
                }
                let native = current.pages().get(page as i32)?;
                let text = native.text()?;
                let chars = text.chars();
                if anchor.max(focus) >= chars.len() {
                    return Err("文字选区已过期，请重新选择。".into());
                }
                let mut boxes: Vec<[f32; 4]> = Vec::new();
                for c in chars
                    .iter()
                    .skip(anchor.min(focus))
                    .take(anchor.abs_diff(focus) + 1)
                {
                    if c.unicode_char().is_none_or(|c| c.is_control()) {
                        continue;
                    }
                    let r = c.loose_bounds().or_else(|_| c.tight_bounds())?;
                    let b = [
                        r.left().value,
                        r.bottom().value,
                        r.right().value,
                        r.top().value,
                    ];
                    if b[2] <= b[0] || b[3] <= b[1] {
                        continue;
                    }
                    if let Some(last) = boxes.last_mut()
                        && (last[1] - b[1]).abs() < 0.5
                        && (last[3] - b[3]).abs() < 0.5
                        && b[0] >= last[0]
                        && b[0] - last[2] < 5.0
                    {
                        last[2] = last[2].max(b[2]);
                    } else {
                        boxes.push(b);
                    }
                }
                if boxes.is_empty() || matches!(kind, AnnotationKind::Note | AnnotationKind::Other)
                {
                    return Err("此页无可靠文字坐标，不能添加文字标记。".into());
                }
                let mut rect = [
                    f32::INFINITY,
                    f32::INFINITY,
                    f32::NEG_INFINITY,
                    f32::NEG_INFINITY,
                ];
                let mut quads = Vec::new();
                for b in boxes {
                    rect[0] = rect[0].min(b[0]);
                    rect[1] = rect[1].min(b[1]);
                    rect[2] = rect[2].max(b[2]);
                    rect[3] = rect[3].max(b[3]);
                    quads
                        .extend([b[0], b[3], b[2], b[3], b[0], b[1], b[2], b[1]].map(Object::Real));
                }
                candidate.append_annotation(page, kind, rect, quads, color, &comment)?;
            }
            EditAction::Add {
                page,
                kind,
                boxes,
                color,
                comment,
            } => {
                if !current
                    .permissions()
                    .can_add_or_modify_text_annotations()
                    .unwrap_or(false)
                {
                    return Err("文档权限不允许批注。".into());
                }
                let transform = Transform::new(&current.pages().get(page as i32)?)?;
                candidate.add_annotation(page, kind, &boxes, color, &comment, &transform)?;
            }
            EditAction::Update {
                page,
                index,
                color,
                comment,
            } => {
                if !current
                    .permissions()
                    .can_add_or_modify_text_annotations()
                    .unwrap_or(false)
                {
                    return Err("文档权限不允许批注。".into());
                }
                candidate.update_annotation(page, index, color, comment.as_deref())?;
            }
            EditAction::ConvertRichComment {
                page,
                index,
                revision,
                comment,
            } => {
                if !current
                    .permissions()
                    .can_add_or_modify_text_annotations()
                    .unwrap_or(false)
                {
                    return Err("文档权限不允许批注。".into());
                }
                if revision != self.revision {
                    return Err("文档已变化，请重新选择批注。".into());
                }
                candidate.convert_rich_comment(page, index, &comment)?;
            }
            EditAction::DeleteAnnotation { page, index } => {
                if !current
                    .permissions()
                    .can_add_or_modify_text_annotations()
                    .unwrap_or(false)
                {
                    return Err("文档权限不允许批注。".into());
                }
                must_detach = candidate.delete_annotation(page, index)?;
            }
            EditAction::Fill(change) => {
                if !current
                    .permissions()
                    .can_fill_existing_interactive_form_fields()
                    .unwrap_or(false)
                {
                    return Err("文档权限不允许填写表单。".into());
                }
                super::forms::apply(&mut candidate.document, change)?;
            }
            EditAction::Catalog(change) => {
                require_assembly(current)?;
                super::catalog::apply(&mut candidate.document, change)?;
            }
            EditAction::Arrange(order) => {
                require_assembly(current)?;
                impact = report(candidate.arrange(&order)?);
            }
            EditAction::Rotate { pages, turns } => {
                require_assembly(current)?;
                candidate.check_page_structures()?;
                if pages.is_empty() {
                    return Err("请先选择页面。".into());
                }
                for p in pages {
                    candidate.rotate_page(p, turns)?;
                }
            }
            EditAction::ReplacePages {
                targets,
                path,
                range,
            } => {
                require_assembly(current)?;
                let loaded;
                let donor = if paths_equal(&path, &self.path) {
                    &self.edit
                } else {
                    let bytes = fs::read(&path)?;
                    let document = Document::load_mem(&bytes)?;
                    loaded = PdfEdit::from_document(document)?;
                    let native = pdfium.load_pdf_from_byte_vec(bytes, None)?;
                    require_assembly(&native)?;
                    &loaded
                };
                let count = donor.pages().len();
                let source = if range.trim().is_empty() {
                    (0..count).collect()
                } else {
                    crate::editing::parse_pages(&range, count)?
                };
                impact = Some(candidate.replace_pages(&targets, donor, &source)?);
            }
            EditAction::Insert {
                path,
                password,
                pages,
                at,
            } => {
                require_assembly(current)?;
                // Protected donor pages cannot be imported without a protection
                // preservation adapter, even if the reading password is known.
                let donor_native = pdfium.load_pdf_from_file(&path, password.as_deref())?;
                if !donor_native
                    .permissions()
                    .can_assemble_document()
                    .unwrap_or(false)
                {
                    return Err("来源文档权限不允许提取页面。".into());
                }
                let donor = PdfEdit::load(&path)?;
                let indices = pages.unwrap_or_else(|| (0..donor.pages().len()).collect());
                let r = candidate.insert_pages(&donor, &indices, at)?;
                impact=(r.removed_links>0).then(||format!("来源页中有 {} 个链接指向未插入的页面，这些链接未导入。接收文档的目录和元数据保留。",r.removed_links));
            }
            EditAction::Undo | EditAction::Redo | EditAction::InsertRange { .. } => unreachable!(),
        }
        if cleanup_detached {
            candidate.finish_object_edit(&mut self.edit, &must_detach)?;
        }
        let next = self.next_revision + 1;
        let delta = Delta::between(
            &self.edit.document,
            &candidate.document,
            (self.revision, next),
        );
        let changed = !delta.objects.is_empty();
        let encoded = if changed {
            bytes(&candidate)?.into()
        } else {
            self.revision_bytes()?
        };
        let reopened = reopen_revision(pdfium, &encoded, candidate.pages().len())?;
        self.next_revision = next;
        if changed {
            self.revision = next;
            self.undo.push(delta);
            self.redo.clear();
            self.edit = candidate;
        }
        self.encoded = Some(encoded);
        Ok((reopened, impact))
    }
    pub fn save(&mut self, pdfium: &Pdfium, target: SaveTarget) -> Result<PathBuf> {
        let (path, expected, existing) = match target {
            SaveTarget::Current => {
                if !self.saved_copy {
                    return Err("首次保存请另存副本。".into());
                }
                (self.path.clone(), self.stamp.clone(), true)
            }
            SaveTarget::As { path, expected } => {
                if path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("epub")
                }) {
                    return Err("不能将 PDF 保存为 TXT 或 EPUB。请选择 PDF 文件名。".into());
                }
                let existing = expected.is_some();
                (path, expected, existing)
            }
        };
        // A save-as to a different file is the recovery route after an external edit.
        let same = paths_equal(&path, &self.path);
        if same
            && (FileStamp::read(&self.path)? != self.stamp
                || fs::read(&self.path)?.as_slice() != self.expected.as_ref())
        {
            return Err("文件已被其他程序修改。请另存到新文件，或重新加载后再编辑。".into());
        }
        let bytes = self.revision_bytes()?;
        validate_and_publish(
            pdfium,
            &bytes,
            self.edit.pages().len(),
            &path,
            expected,
            existing,
        )?;
        self.expected = bytes.clone();
        self.encoded = Some(bytes);
        self.stamp = FileStamp::read(&path)?;
        self.path = path.clone();
        self.saved_revision = self.revision;
        self.saved_copy = true;
        Ok(path)
    }
    pub fn extract(&self, pdfium: &Pdfium, selected: &[usize], path: &Path) -> Result<()> {
        self.extract_report(pdfium, selected, path).map(|_| ())
    }
    pub fn extract_report(
        &self,
        pdfium: &Pdfium,
        selected: &[usize],
        path: &Path,
    ) -> Result<Option<String>> {
        let r = self.extract_objects(pdfium, selected, path)?;
        Ok((r.removed_bookmarks+r.removed_links+r.removed_named_destinations+usize::from(r.removed_open_action)>0).then(||format!("提取文件移除了指向未提取页面的 {} 个书签、{} 个链接、{} 个命名目的地{}；源文档未改变。",r.removed_bookmarks,r.removed_links,r.removed_named_destinations,if r.removed_open_action{"及打开动作"}else{""})))
    }
    pub(in crate::pdf) fn extract_objects(
        &self,
        pdfium: &Pdfium,
        selected: &[usize],
        path: &Path,
    ) -> Result<EditReport> {
        let mut copy = self.edit.clone();
        let r = copy.arrange(selected)?;
        validate_and_publish(pdfium, &bytes(&copy)?, selected.len(), path, None, false)?;
        Ok(r)
    }
    pub(in crate::pdf) fn prepare_split(
        &self,
        current: &PdfDocument<'_>,
        plan: &crate::editing::SplitPlan,
        directory: PathBuf,
    ) -> Result<parts::SplitStage> {
        require_assembly(current)?;
        let outline = if matches!(plan, crate::editing::SplitPlan::Bookmarks { .. }) {
            crate::pdf::navigation::outline(current)
        } else {
            Vec::new()
        };
        let groups = plan.groups(current.pages().len() as usize, &outline)?;
        parts::SplitStage::new(directory, groups)
    }
}
fn require_assembly(doc: &PdfDocument<'_>) -> Result<()> {
    if doc.permissions().can_assemble_document().unwrap_or(false) {
        Ok(())
    } else {
        Err("文档权限不允许页面整理。".into())
    }
}
fn bytes(edit: &PdfEdit) -> Result<Vec<u8>> {
    #[cfg(test)]
    REVISION_ENCODINGS.with(|n| n.set(n.get() + 1));
    let mut b = Vec::new();
    edit.document.clone().save_to(&mut b)?;
    Ok(b)
}
#[cfg(test)]
std::thread_local! { static REVISION_ENCODINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
fn reopen_revision<'a>(
    pdfium: &'a Pdfium,
    bytes: &SharedBytes,
    pages: usize,
) -> Result<PdfDocument<'a>> {
    let native = pdfium.load_pdf_from_reader(std::io::Cursor::new(bytes.clone()), None)?;
    if native.pages().len() as usize != pages {
        return Err("编辑后重开验证失败，未应用修改。".into());
    }
    Ok(native)
}
fn paths_equal(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}
fn validate_and_publish(
    pdfium: &Pdfium,
    bytes: &[u8],
    count: usize,
    path: &Path,
    expected: Option<FileStamp>,
    existing: bool,
) -> Result<()> {
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    let reparsed = Document::load(staged.path())?;
    let native = pdfium.load_pdf_from_byte_vec(fs::read(staged.path())?, None)?;
    if reparsed.get_pages().len() != count || native.pages().len() as usize != count {
        return Err("保存验证页数不符，目标未替换。".into());
    }
    // Reading each page dictionary/size catches a broken page tree before replace.
    if native.pages().page_sizes()?.len() != count {
        return Err("保存验证页面尺寸失败。".into());
    }
    drop(native);
    if FileStamp::read(path)? != expected {
        return Err("目标文件在保存前发生变化，请重新选择保存位置。".into());
    }
    if existing {
        staged.persist(path)?;
    } else {
        staged.persist_noclobber(path)?;
    }
    Ok(())
}
fn report(r: EditReport) -> Option<String> {
    (r.removed_bookmarks
        + r.removed_links
        + r.removed_named_destinations
        + usize::from(r.removed_open_action)
        > 0)
    .then(|| {
        format!(
            "已移除指向被删页面的 {} 个书签、{} 个链接、{} 个命名目的地{}。可撤销恢复。",
            r.removed_bookmarks,
            r.removed_links,
            r.removed_named_destinations,
            if r.removed_open_action {
                "及打开动作"
            } else {
                ""
            }
        )
    })
}
fn kind(d: &Dictionary) -> AnnotationKind {
    match d
        .get(b"Subtype")
        .and_then(Object::as_name)
        .unwrap_or_default()
    {
        b"Highlight" => AnnotationKind::Highlight,
        b"Underline" => AnnotationKind::Underline,
        b"StrikeOut" => AnnotationKind::StrikeOut,
        b"Text" => AnnotationKind::Note,
        _ => AnnotationKind::Other,
    }
}
fn decode(b: &[u8]) -> String {
    if b.starts_with(&[254, 255]) {
        String::from_utf16_lossy(
            &b[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&bytes| u16::from_be_bytes(bytes))
                .collect::<Vec<_>>(),
        )
    } else {
        lopdf::decode_text_string(&Object::string_literal(b.to_vec()))
            .unwrap_or_else(|_| String::from_utf8_lossy(b).into_owned())
    }
}
fn comment_format(doc: &Document, d: &Dictionary) -> CommentFormat {
    use CommentFormat::{Plain, Rich, Unsupported};
    if let Ok(popup) = d.get(b"Popup") {
        match resolved(doc, popup).ok().and_then(|o| o.as_dict().ok()) {
            Some(p) if p.has(b"RC") || (d.has(b"RC") && p.has(b"Contents")) => {
                return Unsupported("弹窗含独立的评论内容，暂不能改写正文。");
            }
            None if d.has(b"RC") => return Unsupported("无法读取富文本批注的弹窗。"),
            _ => {}
        }
    }
    if d.get(b"Contents")
        .is_ok_and(|c| !matches!(resolved(doc, c), Ok(Object::String(..))))
    {
        return Unsupported("批注正文格式异常，不能安全改写。");
    }
    let Ok(rc) = d.get(b"RC") else { return Plain };
    match resolved(doc, rc) {
        Ok(Object::String(..)) => Rich,
        // No parsing of active XML, external streams or unknown extensions.
        Ok(Object::Stream(s))
            if s.dict.iter().all(|(k, _)| {
                matches!(k.as_slice(), b"Length" | b"Filter" | b"DecodeParms" | b"DL")
            }) =>
        {
            Rich
        }
        _ => Unsupported("此富文本格式不受支持，原内容保留。"),
    }
}
pub(super) fn require_plain_comment(doc: &Document, d: &Dictionary) -> Result<()> {
    match comment_format(doc, d) {
        CommentFormat::Plain => Ok(()),
        CommentFormat::Rich => Err("编辑此批注的正文需要显式转换富文本。".into()),
        CommentFormat::Unsupported(reason) => Err(reason.into()),
    }
}
fn annotation_restriction(doc: &Document, d: &Dictionary) -> Option<String> {
    if kind(d) == AnnotationKind::Other {
        return Some("此批注类型暂只读，原样保留。".into());
    }
    if d.get(b"F").and_then(Object::as_i64).unwrap_or(0) & (64 | 128 | 512) != 0 {
        return Some("此批注已锁定。".into());
    }
    if d.has(b"IRT") || d.has(b"RT") {
        return Some("含回复关系的批注暂只读。".into());
    }
    if let Ok(ap) = d.get(b"AP") {
        let simple = resolved(doc, ap)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .is_some_and(|ap| {
                ap.iter().all(|(k, _)| k == b"N")
                    && ap
                        .get(b"N")
                        .ok()
                        .and_then(|o| resolved(doc, o).ok())
                        .is_some_and(|o| matches!(o, Object::Stream(_)))
            });
        if !simple {
            return Some("多状态或异常外观暂只读。".into());
        }
    }
    None
}
struct Transform {
    o: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}
impl Transform {
    fn new(page: &PdfPage<'_>) -> Result<Self> {
        let c = PdfRenderConfig::new().set_target_width(10_000);
        let (ox, oy) = page.points_to_pixels(PdfPoints::ZERO, PdfPoints::ZERO, &c)?;
        let (xx, xy) = page.points_to_pixels(PdfPoints::new(100.0), PdfPoints::ZERO, &c)?;
        let (yx, yy) = page.points_to_pixels(PdfPoints::ZERO, PdfPoints::new(100.0), &c)?;
        let h = (10_000.0 * page.height().value / page.width().value).round();
        Ok(Self {
            o: [ox as f32 / 10_000.0, oy as f32 / h],
            x: [
                (xx - ox) as f32 / 1_000_000.0,
                (xy - oy) as f32 / (100.0 * h),
            ],
            y: [
                (yx - ox) as f32 / 1_000_000.0,
                (yy - oy) as f32 / (100.0 * h),
            ],
        })
    }
    fn normalized(&self, x: f32, y: f32) -> [f32; 2] {
        [
            self.o[0] + x * self.x[0] + y * self.y[0],
            self.o[1] + x * self.x[1] + y * self.y[1],
        ]
    }
    fn point(&self, x: f32, y: f32) -> [f32; 2] {
        let (x, y) = (x - self.o[0], y - self.o[1]);
        let det = self.x[0] * self.y[1] - self.x[1] * self.y[0];
        [
            (x * self.y[1] - y * self.y[0]) / det,
            (y * self.x[0] - x * self.x[1]) / det,
        ]
    }
    fn bounds(&self, r: [f32; 4]) -> [f32; 4] {
        let a = self.normalized(r[0], r[1]);
        let b = self.normalized(r[2], r[3]);
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[0].max(b[0]),
            a[1].max(b[1]),
        ]
    }
}
impl PdfEdit {
    fn annotation(&self, page: usize, index: usize) -> Result<(Object, Dictionary)> {
        let p = *self.pages().get(page).ok_or("页码越界。")?;
        let a = resolved(
            &self.document,
            self.document.get_dictionary(p)?.get(b"Annots")?,
        )?
        .as_array()?
        .get(index)
        .ok_or("批注不存在。")?
        .clone();
        let d = resolved(&self.document, &a)?.as_dict()?.clone();
        if let Some(reason) = annotation_restriction(&self.document, &d) {
            return Err(reason.into());
        }
        Ok((a, d))
    }
    fn put_annotation(
        &mut self,
        page: usize,
        index: usize,
        object: Object,
        dict: Dictionary,
    ) -> Result<()> {
        match object {
            Object::Reference(id) => {
                self.document.objects.insert(id, Object::Dictionary(dict));
            }
            _ => {
                let p = self.pages()[page];
                let mut a = resolved(
                    &self.document,
                    self.document.get_dictionary(p)?.get(b"Annots")?,
                )?
                .as_array()?
                .clone();
                a[index] = Object::Dictionary(dict);
                self.document.get_dictionary_mut(p)?.set("Annots", a);
            }
        }
        Ok(())
    }
    fn add_annotation(
        &mut self,
        page: usize,
        k: AnnotationKind,
        boxes: &[[f32; 4]],
        color: [u8; 3],
        comment: &str,
        t: &Transform,
    ) -> Result<()> {
        if k == AnnotationKind::Other || boxes.is_empty() {
            return Err("没有可用的文字选区或便签位置。".into());
        }
        if k == AnnotationKind::Note && comment.trim().is_empty() {
            return Err("便签内容不能为空。".into());
        }
        let mut quads = Vec::new();
        let mut rect = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for b in boxes {
            if b.iter().any(|v| !v.is_finite()) || b[2] <= b[0] || b[3] <= b[1] {
                return Err("批注坐标无效。".into());
            }
            for [x, y] in [
                t.point(b[0], b[1]),
                t.point(b[2], b[1]),
                t.point(b[0], b[3]),
                t.point(b[2], b[3]),
            ] {
                rect[0] = rect[0].min(x);
                rect[1] = rect[1].min(y);
                rect[2] = rect[2].max(x);
                rect[3] = rect[3].max(y);
                quads.extend([Object::Real(x), Object::Real(y)]);
            }
        }
        self.append_annotation(page, k, rect, quads, color, comment)
    }
    fn append_annotation(
        &mut self,
        page: usize,
        k: AnnotationKind,
        rect: [f32; 4],
        quads: Vec<Object>,
        color: [u8; 3],
        comment: &str,
    ) -> Result<()> {
        let p = *self.pages().get(page).ok_or("页码越界。")?;
        let mut encoded = Vec::new();
        lopdf::encode_utf16_be(comment, &mut encoded);
        let mut d = dictionary! {"Type"=>"Annot","Subtype"=>k.pdf_name(),"Rect"=>rect.into_iter().map(Object::Real).collect::<Vec<_>>(),"F"=>4,"P"=>p,"Contents"=>Object::string_literal(encoded),"C"=>color.into_iter().map(|c|Object::Real(c as f32/255.0)).collect::<Vec<_>>()};
        if k == AnnotationKind::Note {
            d.set("Name", "Comment");
            d.set("Open", false);
        } else {
            d.set("QuadPoints", quads);
        }
        self.appearance(&mut d, color)?;
        let id = self.document.add_object(d);
        let page = self.document.get_dictionary(p)?;
        let mut a = match page.get(b"Annots") {
            Ok(o) => resolved(&self.document, o)?.as_array()?.clone(),
            Err(_) => Vec::new(),
        };
        a.push(id.into());
        self.document.get_dictionary_mut(p)?.set("Annots", a);
        Ok(())
    }
    fn update_annotation(
        &mut self,
        page: usize,
        index: usize,
        color: Option<[u8; 3]>,
        comment: Option<&str>,
    ) -> Result<()> {
        let (o, mut d) = self.annotation(page, index)?;
        if comment.is_some() {
            require_plain_comment(&self.document, &d)?;
        }
        if let Some(c) = color {
            self.appearance(&mut d, c)?;
            d.set(
                "C",
                c.into_iter()
                    .map(|v| Object::Real(v as f32 / 255.0))
                    .collect::<Vec<_>>(),
            );
        }
        if let Some(c) = comment {
            let mut b = Vec::new();
            lopdf::encode_utf16_be(c, &mut b);
            d.set("Contents", Object::string_literal(b));
        }
        self.put_annotation(page, index, o, d)
    }
    fn convert_rich_comment(&mut self, page: usize, index: usize, comment: &str) -> Result<()> {
        let (object, mut d) = self.annotation(page, index)?;
        match comment_format(&self.document, &d) {
            CommentFormat::Plain => return Err("所选批注不再是富文本。".into()),
            CommentFormat::Unsupported(reason) => return Err(reason.into()),
            CommentFormat::Rich => {}
        }
        let before = d
            .get(b"Contents")
            .ok()
            .map(|o| -> Result<_> { Ok(decode(resolved(&self.document, o)?.as_str()?)) })
            .transpose()?
            .unwrap_or_default();
        if before == comment {
            return Err("正文没有更改，已保留富文本。".into());
        }
        // A single indirect annotation may occur in more than one page's
        // Annots. Replacing that dictionary would change all occurrences.
        if let Object::Reference(id) = &object {
            let mut owners = 0;
            for pid in self.pages() {
                if let Ok(a) = self.document.get_dictionary(pid)?.get(b"Annots") {
                    for entry in resolved(&self.document, a)?.as_array()? {
                        if self.document.dereference(entry)?.0 == Some(*id) {
                            owners += 1;
                        }
                    }
                }
            }
            if owners != 1 {
                return Err("此批注由多个位置共用，不能安全转换。".into());
            }
        }
        // Do not edit the rich string/stream in place. The transaction
        // collects only detached objects, keeping shared payloads and undo data.
        d.remove(b"RC");
        let mut bytes = Vec::new();
        lopdf::encode_utf16_be(comment, &mut bytes);
        d.set("Contents", Object::string_literal(bytes));
        self.put_annotation(page, index, object, d)
    }
    fn delete_annotation(&mut self, page: usize, index: usize) -> Result<Vec<ObjectId>> {
        let (o, d) = self.annotation(page, index)?;
        if let Ok(target) = o.as_reference()
            && self.document.objects.values().any(|v| {
                v.as_dict()
                    .ok()
                    .and_then(|d| d.get(b"IRT").ok())
                    .and_then(|o| o.as_reference().ok())
                    == Some(target)
            })
        {
            return Err("此批注含回复，暂不能删除。".into());
        }
        let popup = d.get(b"Popup").ok();
        let p = self.pages()[page];
        let annots = self.document.get_dictionary(p)?.get(b"Annots")?;
        let entries = resolved(&self.document, annots)?.as_array()?;
        let popup_dict = popup
            .map(|obj| resolved(&self.document, obj).and_then(|o| Ok(o.as_dict()?)))
            .transpose()?;
        if let Some(dict) = popup_dict
            && (dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Popup")
                || dict.get(b"Parent").is_ok_and(|parent| parent != &o)
                || popup.is_some_and(|obj| {
                    !matches!(obj, Object::Reference(_)) && entries.contains(obj)
                }))
        {
            return Err("无法确认批注弹窗的归属，未删除批注。".into());
        }
        let mut must_detach = Vec::new();
        for obj in [
            Some(annots),
            Some(&o),
            popup,
            d.get(b"Contents").ok(),
            d.get(b"RC").ok(),
            popup_dict.and_then(|d| d.get(b"Contents").ok()),
            popup_dict.and_then(|d| d.get(b"RC").ok()),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(id) = self.document.dereference(obj)?.0 {
                must_detach.push(id);
            }
        }
        let a = entries
            .iter()
            .enumerate()
            .filter(|(i, entry)| {
                *i != index
                    && !matches!(popup, Some(Object::Reference(id)) if entry.as_reference().ok() == Some(*id))
            })
            .map(|(_, o)| o.clone())
            .collect::<Vec<_>>();
        self.document.get_dictionary_mut(p)?.set("Annots", a);
        Ok(must_detach)
    }
    fn finish_object_edit(&mut self, previous: &mut Self, must_detach: &[ObjectId]) -> Result<()> {
        // lopdf serializes unreferenced objects too. Remove only those this edit
        // detached, including replaced indirect arrays, appearances and strings.
        // Traversal starts at the trailer and follows unknown fields as well.
        let previously_live: BTreeSet<_> = previous
            .document
            .traverse_objects(|_| {})
            .into_iter()
            .collect();
        let mut live: BTreeSet<_> = self.document.traverse_objects(|_| {}).into_iter().collect();
        // Unrelated, already-unreachable dictionaries are kept on save. A
        // payload they still reference is shared, not exclusively detached.
        let orphan_roots: Vec<Object> = previous
            .document
            .objects
            .keys()
            .filter(|id| !previously_live.contains(id))
            .map(|id| Object::Reference(*id))
            .collect();
        if !orphan_roots.is_empty() {
            let trailer = std::mem::replace(
                &mut self.document.trailer,
                dictionary! {"Roots"=>orphan_roots},
            );
            live.extend(self.document.traverse_objects(|_| {}));
            self.document.trailer = trailer;
        }
        if must_detach.iter().any(|id| live.contains(id)) {
            return Err("文档中的其他结构仍引用此批注或评论，无法安全删除；未应用修改。".into());
        }
        for id in previously_live {
            if !live.contains(&id) {
                self.document.objects.remove(&id);
            }
        }
        Ok(())
    }
    fn appearance(&mut self, d: &mut Dictionary, color: [u8; 3]) -> Result<()> {
        let k = kind(d);
        if k == AnnotationKind::Underline {
            let q = resolved(&self.document, d.get(b"QuadPoints")?)?.as_array()?;
            let mut r = numbers(resolved(&self.document, d.get(b"Rect")?)?, 4)?;
            for [x, y] in q.as_chunks::<2>().0 {
                let x = x.as_float()?;
                let y = y.as_float()?;
                r[0] = r[0].min(x - 1.5);
                r[1] = r[1].min(y - 1.5);
                r[2] = r[2].max(x + 1.5);
                r[3] = r[3].max(y + 1.5);
            }
            d.set("Rect", r.into_iter().map(Object::Real).collect::<Vec<_>>());
        }
        let r = numbers(resolved(&self.document, d.get(b"Rect")?)?, 4)?;
        let [red, green, blue] = color.map(|v| v as f32 / 255.0);
        let opacity = if k == AnnotationKind::Highlight {
            d.get(b"CA").and_then(Object::as_float).unwrap_or(0.4)
        } else {
            1.0
        };
        let mut c = format!("q /GS gs {red} {green} {blue} rg {red} {green} {blue} RG 1 w\n");
        if k == AnnotationKind::Note {
            let (w, h) = (r[2] - r[0], r[3] - r[1]);
            c.push_str(&format!("0 0 {w} {h} re f 0.25 0.25 0.25 RG 1 1 {} {} re S 3 {} m {} {} l S 3 {} m {} {} l S\n",w-2.0,h-2.0,h*0.65,w-3.0,h*0.65,h*0.35,w-3.0,h*0.35));
        } else {
            let q = resolved(&self.document, d.get(b"QuadPoints")?)?.as_array()?;
            if q.is_empty() || q.len() % 8 != 0 {
                return Err("文字标记四边形无效。".into());
            }
            for q in q.as_chunks::<8>().0 {
                let q = q
                    .iter()
                    .map(Object::as_float)
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                if q.iter().any(|v| !v.is_finite()) {
                    return Err("文字标记坐标无效。".into());
                }
                let mut p = [
                    (q[0] - r[0], q[1] - r[1]),
                    (q[2] - r[0], q[3] - r[1]),
                    (q[6] - r[0], q[7] - r[1]),
                    (q[4] - r[0], q[5] - r[1]),
                ];
                if !convex_quad(&p) {
                    p.swap(2, 3);
                }
                if !convex_quad(&p) {
                    return Err("无法安全更新非凸文字标记。".into());
                }
                if k == AnnotationKind::Highlight {
                    c.push_str(&format!(
                        "{} {} m {} {} l {} {} l {} {} l h f\n",
                        p[0].0, p[0].1, p[1].0, p[1].1, p[2].0, p[2].1, p[3].0, p[3].1
                    ));
                } else {
                    let fraction = if k == AnnotationKind::Underline {
                        1.0
                    } else {
                        0.5
                    };
                    let mut a = (
                        p[0].0 + (p[3].0 - p[0].0) * fraction,
                        p[0].1 + (p[3].1 - p[0].1) * fraction,
                    );
                    let mut b = (
                        p[1].0 + (p[2].0 - p[1].0) * fraction,
                        p[1].1 + (p[2].1 - p[1].1) * fraction,
                    );
                    if k == AnnotationKind::Underline {
                        let down = (p[3].0 - p[0].0, p[3].1 - p[0].1);
                        let len = down.0.hypot(down.1).max(0.01);
                        let offset = (0.75 * down.0 / len, 0.75 * down.1 / len);
                        a.0 += offset.0;
                        a.1 += offset.1;
                        b.0 += offset.0;
                        b.1 += offset.1;
                    }
                    c.push_str(&format!("{} {} m {} {} l S\n", a.0, a.1, b.0, b.1));
                }
            }
        }
        c.push_str("Q\n");
        let ap=self.document.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","FormType"=>1,"BBox"=>vec![0.into(),0.into(),(r[2]-r[0]).into(),(r[3]-r[1]).into()],"Resources"=>dictionary!{"ExtGState"=>dictionary!{"GS"=>dictionary!{"Type"=>"ExtGState","BM"=>if k==AnnotationKind::Highlight{"Multiply"}else{"Normal"},"ca"=>opacity,"CA"=>opacity}}}},c.into_bytes()));
        d.set("AP", dictionary! {"N"=>ap});
        d.set("CA", opacity);
        Ok(())
    }
}

#[cfg(test)]
mod revision_tests;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rich_comment_plain_writers_refuse_and_color_or_delete_do_not_convert() {
        let mut edit = super::super::tests::fixture();
        let page = edit.pages()[0];
        let rc = edit
            .document
            .add_object(Object::string_literal("exclusive comment markup"));
        let note = edit.document.add_object(dictionary!{"Subtype"=>"Text","Rect"=>vec![0.into(),0.into(),18.into(),18.into()],"RC"=>rc,"Contents"=>Object::string_literal("fallback")});
        edit.document
            .get_dictionary_mut(page)
            .unwrap()
            .set("Annots", vec![Object::from(note)]);
        for payload in [Object::from(rc), Object::Integer(99)] {
            edit.document
                .get_dictionary_mut(note)
                .unwrap()
                .set("RC", payload);
            let before = edit.document.objects.clone();
            assert!(edit.set_note_contents(0, 0, "implicit").is_err());
            assert!(
                edit.update_annotation(0, 0, Some([10, 20, 30]), Some("implicit"))
                    .is_err()
            );
            assert_eq!(edit.document.objects, before);
        }
        edit.document
            .get_dictionary_mut(note)
            .unwrap()
            .set("RC", rc);
        edit.update_annotation(0, 0, Some([10, 20, 30]), None)
            .unwrap();
        assert_eq!(
            edit.document
                .get_dictionary(note)
                .unwrap()
                .get(b"RC")
                .unwrap(),
            &Object::Reference(rc)
        );
        let mut deleted = edit.clone();
        let ids = deleted.delete_annotation(0, 0).unwrap();
        deleted.finish_object_edit(&mut edit, &ids).unwrap();
        assert!(!deleted.document.objects.contains_key(&rc));
        edit.document
            .get_dictionary_mut(note)
            .unwrap()
            .remove(b"RC");
        edit.set_note_contents(0, 0, "plain").unwrap();
        assert_eq!(
            decode(
                edit.document
                    .get_dictionary(note)
                    .unwrap()
                    .get(b"Contents")
                    .unwrap()
                    .as_str()
                    .unwrap()
            ),
            "plain"
        );
    }
    #[test]
    fn rich_comment_shared_annotation_and_ambiguous_popup_are_not_overwritten() {
        let mut edit = super::super::tests::fixture();
        let pages = edit.pages();
        let note=edit.document.add_object(dictionary!{"Subtype"=>"Text","RC"=>Object::string_literal("shared"),"Contents"=>Object::string_literal("old")});
        for page in &pages[..2] {
            edit.document
                .get_dictionary_mut(*page)
                .unwrap()
                .set("Annots", vec![Object::from(note)]);
        }
        let original = edit.document.objects.clone();
        assert!(edit.convert_rich_comment(0, 0, "new").is_err());
        assert_eq!(edit.document.objects, original);
        edit.document.get_dictionary_mut(note).unwrap().set(
            "Popup",
            dictionary! {"Subtype"=>"Popup","RC"=>Object::string_literal("popup")},
        );
        assert!(matches!(
            comment_format(&edit.document, edit.document.get_dictionary(note).unwrap()),
            CommentFormat::Unsupported(_)
        ));
    }
    #[test]
    fn rich_comment_unrelated_retained_object_keeps_its_shared_payload() {
        let mut original = super::super::tests::fixture();
        let page = original.pages()[0];
        let rc = original
            .document
            .add_object(Object::string_literal("shared"));
        let note = original
            .document
            .add_object(dictionary! {"Subtype"=>"Text","RC"=>rc});
        let orphan = original
            .document
            .add_object(dictionary! {"PrivateExtension"=>rc});
        original
            .document
            .get_dictionary_mut(page)
            .unwrap()
            .set("Annots", vec![Object::from(note)]);
        let mut candidate = original.clone();
        candidate.convert_rich_comment(0, 0, "new").unwrap();
        candidate.finish_object_edit(&mut original, &[]).unwrap();
        assert!(!candidate.document.get_dictionary(note).unwrap().has(b"RC"));
        for id in [orphan, rc] {
            assert_eq!(
                candidate.document.objects.get(&id),
                original.document.objects.get(&id)
            );
        }
    }
    #[test]
    fn deletion_collects_only_detached_annotation_objects_and_undo_restores_them() {
        for indirect_note in [false, true] {
            for indirect_array in [false, true] {
                let mut original = super::super::tests::fixture();
                let page = original.pages()[0];
                let doc = &mut original.document;
                let contents = doc.add_object(Object::string_literal("private contents"));
                let popup = doc.add_object(dictionary! {"Subtype"=>"Popup","Contents"=>Object::string_literal("popup comment")});
                let shared = doc.add_object(Object::string_literal("shared custom resource"));
                let unrelated = doc.add_object(Object::string_literal("pre-existing orphan"));
                let note = Object::Dictionary(
                    dictionary! {"Subtype"=>"Text","Contents"=>contents,"Popup"=>popup,"CustomResource"=>shared},
                );
                let note = if indirect_note {
                    Object::Reference(doc.add_object(note))
                } else {
                    note
                };
                let other = doc.add_object(dictionary! {"Subtype"=>"Square","CustomField"=>shared});
                let entries = Object::Array(vec![note.clone(), popup.into(), other.into()]);
                let entries = if indirect_array {
                    Object::Reference(doc.add_object(entries))
                } else {
                    entries
                };
                doc.get_dictionary_mut(page).unwrap().set("Annots", entries);
                let mut candidate = original.clone();
                let detached = candidate.delete_annotation(0, 0).unwrap();
                candidate
                    .finish_object_edit(&mut original, &detached)
                    .unwrap();
                assert!(!candidate.document.has_object(contents));
                assert!(!candidate.document.has_object(popup));
                if let Ok(id) = note.as_reference() {
                    assert!(!candidate.document.has_object(id));
                }
                for id in [other, shared, unrelated] {
                    assert_eq!(
                        candidate.document.objects.get(&id),
                        original.document.objects.get(&id)
                    );
                }
                let after = candidate.document.objects.clone();
                let delta = Delta::between(&original.document, &candidate.document, (0, 1));
                delta.apply(&mut candidate.document, false);
                assert_eq!(candidate.document.objects, original.document.objects);
                delta.apply(&mut candidate.document, true);
                assert_eq!(candidate.document.objects, after);
            }
        }
    }
    #[test]
    fn deletion_refuses_a_live_external_reference_to_the_note_comment_or_array() {
        for referenced in 0..3 {
            let mut original = super::super::tests::fixture();
            let page = original.pages()[0];
            let doc = &mut original.document;
            let contents = doc.add_object(Object::string_literal("shared private contents"));
            let note = doc.add_object(dictionary! {"Subtype"=>"Text","Contents"=>contents});
            let array = doc.add_object(Object::Array(vec![note.into()]));
            doc.get_dictionary_mut(page).unwrap().set("Annots", array);
            doc.catalog_mut()
                .unwrap()
                .set("UnknownExtension", [note, contents, array][referenced]);
            let mut candidate = original.clone();
            let detached = candidate.delete_annotation(0, 0).unwrap();
            assert!(
                candidate
                    .finish_object_edit(&mut original, &detached)
                    .is_err()
            );
            assert!(original.annotation(0, 0).is_ok());
        }
    }
    #[test]
    fn delta_restores_streams_removed_objects_trailer_and_max_id() {
        let mut before = Document::with_version("1.7");
        let stream = before.add_object(Stream::new(dictionary! {}, vec![1, 2, 3]));
        before.trailer.set("Root", stream);
        let mut after = before.clone();
        after.objects.remove(&stream);
        let added = after.add_object(dictionary! {"Value"=>42});
        after.trailer.set("Root", added);
        let delta = Delta::between(&before, &after, (3, 4));
        let mut actual = after.clone();
        delta.apply(&mut actual, false);
        assert_eq!(actual.objects, before.objects);
        assert_eq!(actual.trailer, before.trailer);
        assert_eq!(actual.max_id, before.max_id);
        delta.apply(&mut actual, true);
        assert_eq!(actual.objects, after.objects);
        assert_eq!(actual.trailer, after.trailer);
        assert_eq!(actual.max_id, after.max_id);
    }
    #[test]
    fn underline_is_below_glyphs_and_recolor_does_not_expand_it_repeatedly() {
        let mut edit = PdfEdit {
            document: Document::with_version("1.7"),
        };
        let mut d = dictionary! {"Subtype"=>"Underline","Rect"=>vec![10.into(),30.into(),100.into(),40.into()],"QuadPoints"=>vec![10,40,100,40,10,30,100,30].into_iter().map(Object::from).collect::<Vec<_>>()};
        edit.appearance(&mut d, [50, 100, 200]).unwrap();
        let rect = d.get(b"Rect").unwrap().clone();
        let ap = d
            .get(b"AP")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"N")
            .unwrap()
            .as_reference()
            .unwrap();
        let content = &edit
            .document
            .get_object(ap)
            .unwrap()
            .as_stream()
            .unwrap()
            .content;
        assert!(String::from_utf8_lossy(content).contains("1.5 0.75 m 91.5 0.75 l S"));
        assert_eq!(numbers(&rect, 4).unwrap(), vec![8.5, 28.5, 101.5, 41.5]);
        edit.appearance(&mut d, [200, 100, 50]).unwrap();
        assert_eq!(d.get(b"Rect").unwrap(), &rect);
    }
    #[test]
    fn unknown_locked_reply_and_multistate_annotations_are_readonly() {
        let doc = Document::with_version("1.7");
        for d in [
            dictionary! {"Subtype"=>"Ink"},
            dictionary! {"Subtype"=>"Highlight","F"=>128},
            dictionary! {"Subtype"=>"Text","IRT"=>(3,0)},
            dictionary! {"Subtype"=>"Highlight","AP"=>dictionary!{"N"=>dictionary!{}}},
        ] {
            assert!(annotation_restriction(&doc, &d).is_some());
        }
        assert!(annotation_restriction(&doc, &dictionary! {"Subtype"=>"Text","F"=>4}).is_none());
    }
    #[test]
    fn pdf_text_string_decoding_preserves_chinese_and_pdfdocencoding() {
        let mut b = Vec::new();
        lopdf::encode_utf16_be("中文评论与标点。", &mut b);
        assert_eq!(decode(&b), "中文评论与标点。");
        assert_eq!(decode(b"plain text"), "plain text");
    }
}
