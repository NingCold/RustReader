//! Page replacement retains receiver page object IDs (the targets of its navigation).
//! Split publishes the finished directory, never a partially written set of PDFs.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::{fs, ops::Range, path::PathBuf, sync::mpsc};

#[derive(Debug)]
pub struct SplitReport {
    pub directory: PathBuf,
    pub files: usize,
    pub removed_links: usize,
    pub removed_bookmarks: usize,
    pub removed_named_destinations: usize,
    pub removed_open_actions: usize,
}

#[derive(Debug)]
pub enum SplitEvent {
    Progress { done: usize, total: usize },
    Finished(std::result::Result<SplitReport, String>),
}

pub const CANCELLED: &str = "拆分已取消，没有发布文件夹。";
pub struct SplitHandle {
    pub events: mpsc::Receiver<SplitEvent>,
    cancel: Arc<AtomicBool>,
}
impl SplitHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Drop for SplitHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}
pub(in crate::pdf) struct SplitChannel {
    events: mpsc::Sender<SplitEvent>,
    cancel: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    revision: u64,
}
impl SplitChannel {
    pub(in crate::pdf) fn new(epoch: Arc<AtomicU64>) -> (Self, SplitHandle) {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let revision = epoch.load(Ordering::Acquire);
        (
            Self {
                events: tx,
                cancel: cancel.clone(),
                epoch,
                revision,
            },
            SplitHandle { events: rx, cancel },
        )
    }
    fn check(&self) -> Result<()> {
        if self.cancel.load(Ordering::Acquire)
            || self.epoch.load(Ordering::Acquire) != self.revision
        {
            return Err(CANCELLED.into());
        }
        Ok(())
    }
    pub(in crate::pdf) fn finish(self, result: std::result::Result<SplitReport, String>) {
        let _ = self.events.send(SplitEvent::Finished(result));
    }
}
pub(in crate::pdf) struct SplitStage {
    temp: tempfile::TempDir,
    report: SplitReport,
    groups: Vec<Range<usize>>,
    next: usize,
}
pub(in crate::pdf) enum SplitStep {
    More(SplitStage),
    Done(SplitReport),
}
impl SplitStage {
    pub(super) fn new(directory: PathBuf, groups: Vec<Range<usize>>) -> Result<Self> {
        if directory.try_exists()? {
            return Err("目标已存在，请另取新文件夹名称。".into());
        }
        let temp = tempfile::Builder::new()
            .prefix(".rustreader-split-")
            .tempdir_in(directory.parent().ok_or("请选择输出位置。")?)?;
        let report = SplitReport {
            directory,
            files: groups.len(),
            removed_links: 0,
            removed_bookmarks: 0,
            removed_named_destinations: 0,
            removed_open_actions: 0,
        };
        Ok(Self {
            temp,
            report,
            groups,
            next: 0,
        })
    }
    /// One validated segment per scheduling quantum. Even publication gets its
    /// own turn so cancellation and a visible render can preempt the last step.
    pub(in crate::pdf) fn step(
        mut self,
        channel: &SplitChannel,
        write: impl FnOnce(&[usize], &Path) -> Result<EditReport>,
    ) -> Result<SplitStep> {
        channel.check()?;
        let Some(group) = self.groups.get(self.next) else {
            if self.report.directory.try_exists()? {
                return Err("目标已存在，未覆盖。".into());
            }
            // On Windows rename refuses existing files and directories.
            fs::rename(self.temp.path(), &self.report.directory)?;
            return Ok(SplitStep::Done(self.report));
        };
        let digits = self.groups.len().to_string().len().max(2);
        let file = format!(
            "{:0digits$}_p{}-{}.pdf",
            self.next + 1,
            group.start + 1,
            group.end
        );
        let r = write(
            &group.clone().collect::<Vec<_>>(),
            &self.temp.path().join(file),
        )?;
        self.report.removed_links += r.removed_links;
        self.report.removed_bookmarks += r.removed_bookmarks;
        self.report.removed_named_destinations += r.removed_named_destinations;
        self.report.removed_open_actions += usize::from(r.removed_open_action);
        self.next += 1;
        channel
            .events
            .send(SplitEvent::Progress {
                done: self.next,
                total: self.groups.len(),
            })
            .map_err(|_| CANCELLED)?;
        Ok(SplitStep::More(self))
    }
}

impl PdfEdit {
    pub(super) fn replace_pages(
        &mut self,
        targets: &[usize],
        donor: &Self,
        source: &[usize],
    ) -> Result<String> {
        let original = self.pages();
        if targets.is_empty() || targets.len() != source.len() {
            return Err(format!(
                "选中 {} 个目标页，但来源有 {} 页；替换需要一一对应。",
                targets.len(),
                source.len()
            )
            .into());
        }
        if targets.windows(2).any(|w| w[0] >= w[1]) || targets.iter().any(|p| *p >= original.len())
        {
            return Err("目标页须按实际页序排列且不重复。".into());
        }
        let mut old_annotations = BTreeSet::new();
        let mut annotations = 0;
        let mut links = 0;
        for &page in targets {
            let dict = self.document.get_dictionary(original[page])?;
            if let Ok(values) = dict.get(b"Annots") {
                for a in resolved(&self.document, values)?.as_array()? {
                    let d = resolved(&self.document, a)?.as_dict()?;
                    let flags = d.get(b"F").and_then(Object::as_i64).unwrap_or(0);
                    if flags & (64 | 128 | 512) != 0
                        || d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget")
                    {
                        return Err(format!(
                            "实际第 {} 页含受保护批注或表单控件，未替换。",
                            page + 1
                        )
                        .into());
                    }
                    if d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Link") {
                        links += 1;
                    } else {
                        annotations += 1;
                    }
                    if let Ok(id) = a.as_reference() {
                        old_annotations.insert(id);
                    }
                }
            }
        }
        let mut candidate = self.clone();
        let report = candidate.insert_pages(donor, source, original.len())?;
        let imported = candidate.pages().split_off(original.len());
        let moves: BTreeMap<_, _> = imported
            .into_iter()
            .zip(targets.iter().map(|p| original[*p]))
            .collect();
        set_page_tree(&mut candidate.document, &original)?;
        super::catalog::restore_labels(&mut candidate.document, &self.document)?;
        for (&src, &dst) in &moves {
            let page = candidate
                .document
                .objects
                .remove(&src)
                .ok_or("替换页对象缺失。")?;
            candidate.document.objects.insert(dst, page);
        }
        for obj in candidate.document.objects.values_mut() {
            redirect(obj, &moves);
        }
        candidate.document.prune_objects();
        if old_annotations
            .iter()
            .any(|id| candidate.document.objects.contains_key(id))
        {
            return Err("文档的其他对象仍引用目标页批注，不能安全替换。".into());
        }
        *self = candidate;
        Ok(format!(
            "已替换 {} 页，原页上的 {annotations} 个批注和 {links} 个链接已随页替换。来源页中 {} 个指向未选页的链接未导入；原文档目录及指向目标页的链接保留。可撤销。",
            targets.len(),
            report.removed_links
        ))
    }
}

fn redirect(obj: &mut Object, moves: &BTreeMap<ObjectId, ObjectId>) {
    match obj {
        Object::Reference(id) => {
            if let Some(dst) = moves.get(id) {
                *id = *dst;
            }
        }
        Object::Array(items) => items.iter_mut().for_each(|v| redirect(v, moves)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, v)| redirect(v, moves)),
        Object::Stream(s) => s.dict.iter_mut().for_each(|(_, v)| redirect(v, moves)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::SplitPlan;
    use crate::reading::OutlineEntry;
    #[test]
    fn split_refuses_omissions_overlaps_and_external_or_duplicate_bookmarks() {
        for s in [
            "1-2,2-5", "2,3-5", "1-2,4-5", "1-4", "1-5", "1,2-6", "1,2-3,",
        ] {
            assert!(SplitPlan::Ranges(s.into()).groups(5, &[]).is_err(), "{s}");
        }
        assert_eq!(
            SplitPlan::Ranges("1–2；3，4-5".into())
                .groups(5, &[])
                .unwrap(),
            [0..2, 2..3, 3..5]
        );
        let entries = [
            (1, Some(2)),
            (0, Some(3)),
            (0, Some(3)),
            (0, None),
            (0, Some(99)),
        ]
        .map(|(depth, page)| OutlineEntry {
            title: String::new(),
            depth,
            page,
            view: None,
        });
        assert_eq!(
            SplitPlan::Bookmarks { max_depth: 0 }
                .groups(5, &entries)
                .unwrap(),
            [0..3, 3..5]
        );
        assert_eq!(
            SplitPlan::Bookmarks { max_depth: 1 }
                .groups(5, &entries)
                .unwrap(),
            [0..2, 2..3, 3..5]
        );
    }
    #[test]
    fn late_split_error_discards_the_whole_set_and_never_publishes_part_one() {
        let parent = tempfile::tempdir().unwrap();
        let target = parent.path().join("new");
        let (channel, _handle) = SplitChannel::new(Arc::default());
        let stage = SplitStage::new(target.clone(), vec![0..1, 1..2]).unwrap();
        let SplitStep::More(stage) = stage
            .step(&channel, |_, path| {
                fs::write(path, b"first")?;
                Ok(EditReport::default())
            })
            .unwrap()
        else {
            panic!()
        };
        assert!(!target.exists());
        let result = stage.step(&channel, |_, _| {
            Err("second segment contains unsupported navigation".into())
        });
        assert!(result.is_err() && !target.exists());
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }
    #[test]
    fn cancellation_or_epoch_change_after_the_last_piece_never_publishes() {
        for explicit in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("never");
            let epoch = Arc::<AtomicU64>::default();
            let (channel, handle) = SplitChannel::new(epoch.clone());
            let mut stage = SplitStage::new(target.clone(), vec![0..1, 1..2]).unwrap();
            for _ in 0..2 {
                let SplitStep::More(next) = stage
                    .step(&channel, |_, file| {
                        fs::write(file, b"staged")?;
                        Ok(EditReport::default())
                    })
                    .unwrap()
                else {
                    panic!()
                };
                stage = next;
            }
            assert!(!target.exists());
            if explicit {
                handle.cancel()
            } else {
                epoch.fetch_add(1, Ordering::Release);
            }
            let failure = stage.step(&channel, |_, _| {
                panic!("publication never writes a segment")
            });
            assert_eq!(failure.err().unwrap().to_string(), CANCELLED);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }
    #[test]
    fn replacement_rejects_a_shared_or_protected_annotation_without_mutation() {
        let mut edit = super::super::tests::fixture();
        let donor = super::super::tests::fixture();
        let pages = edit.pages();
        let annot = edit
            .document
            .add_object(dictionary! {"Subtype"=>"Text","F"=>128});
        edit.document
            .get_dictionary_mut(pages[1])
            .unwrap()
            .set("Annots", vec![Object::Reference(annot)]);
        let protected = edit.document.objects.clone();
        assert!(
            edit.replace_pages(&[1], &donor, &[0])
                .unwrap_err()
                .to_string()
                .contains("受保护")
        );
        assert_eq!(protected, edit.document.objects);
        edit.document
            .get_dictionary_mut(annot)
            .unwrap()
            .remove(b"F");
        edit.document.catalog_mut().unwrap().set("CustomRef", annot);
        let shared = edit.document.objects.clone();
        assert!(
            edit.replace_pages(&[1], &donor, &[0])
                .unwrap_err()
                .to_string()
                .contains("仍引用")
        );
        assert_eq!(shared, edit.document.objects);
    }
}
