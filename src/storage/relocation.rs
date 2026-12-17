//! A missing file can be rebound only after explicit confirmation and content
//! verification. Never perform large file reads in the UI, PDF or JSON worker.
use super::*;
use crate::editing::FileStamp;
use std::io::Read;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Identity {
    len: u64,
    modified: SystemTime,
    crc: u32,
}
impl Identity {
    fn inspect(path: &Path, previous: Option<Self>) -> Result<Self, String> {
        let stamp = FileStamp::read(path)
            .map_err(|e| e.to_string())?
            .ok_or("文件不存在。")?;
        if let Some(cached) = previous
            && cached.matches_stamp(&stamp)
        {
            return Ok(cached);
        }
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut crc = crc32fast::Hasher::new();
        let mut buffer = vec![0; 128 * 1024];
        let mut len = 0;
        loop {
            let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            len += n as u64;
            crc.update(&buffer[..n]);
        }
        let id = Self {
            len,
            modified: stamp.modified,
            crc: crc.finalize(),
        };
        if len != stamp.len || !id.current(path) {
            return Err("核对时文件已更改，请重试。".into());
        }
        Ok(id)
    }

    fn matches_stamp(&self, stamp: &FileStamp) -> bool {
        self.len == stamp.len && self.modified == stamp.modified
    }
    fn current(&self, path: &Path) -> bool {
        FileStamp::read(path)
            .ok()
            .flatten()
            .is_some_and(|stamp| self.matches_stamp(&stamp))
    }
}
impl TextAnchor {
    // The same resource and block boundaries used when saving a text anchor.
    pub(crate) fn update_revision(crc: &mut crc32fast::Hasher, block: &crate::flow::Block) {
        crc.update(block.resource.as_bytes());
        crc.update(&[0]);
        crc.update(block.text.as_bytes());
        crc.update(&[0xff]);
    }
}

pub(super) enum Job {
    Capture(BTreeSet<PathBuf>),
    Relocate(PathBuf, PathBuf),
}

pub(super) fn start(
    state: Result<PathBuf, String>,
    events: mpsc::Sender<StorageEvent>,
    context: egui::Context,
) -> (mpsc::Sender<Job>, thread::JoinHandle<()>) {
    let (files, queue) = mpsc::channel();
    let verifier = thread::Builder::new()
        .name("reading-file-check".into())
        .spawn(move || {
            for job in queue {
                match job {
                    Job::Capture(paths) => {
                        if let Ok(state) = &state
                            && let Err(e) = capture(state, paths)
                        {
                            // The reading state has already been saved. Lack of a
                            // fingerprint must never turn a save into a false failure.
                            tracing::warn!("无法保存文件核对信息：{e}");
                        }
                    }
                    Job::Relocate(from, to) => {
                        let result = state
                            .as_ref()
                            .map_err(Clone::clone)
                            .and_then(|path| relocate(path, &from, &to));
                        let _ = events.send(StorageEvent::Relocated { from, to, result });
                        context.request_repaint();
                    }
                }
            }
        })
        .expect("could not start file verification worker");
    (files, verifier)
}

impl Changes {
    pub(super) fn capture_paths(&self) -> BTreeSet<PathBuf> {
        self.recent
            .iter()
            .filter_map(|(path, action)| matches!(action, RecentEdit::Visit(_)).then_some(path))
            .chain(self.personal.capture_paths())
            .cloned()
            .collect()
    }
}

fn capture(state: &Path, paths: BTreeSet<PathBuf>) -> Result<(), String> {
    let snapshot = load(state)?;
    let mut updates = Vec::new();
    for path in paths {
        let previous = snapshot.personal.identities.get(&path).copied();
        if snapshot.has_record(&path)
            && let Ok(next) = Identity::inspect(&path, previous)
            && Some(next) != previous
        {
            updates.push((path, previous, next));
        }
    }
    if updates.is_empty() {
        return Ok(());
    }
    locked_update(state, |library| {
        for (path, previous, next) in updates {
            if library.has_record(&path)
                && library.personal.identities.get(&path).copied() == previous
                && next.current(&path)
            {
                library.personal.identities.insert(path, next);
            }
        }
        Ok(())
    })
}

#[derive(PartialEq)]
enum Proof<'a> {
    Bytes(Identity),
    Body(u32, &'a str),
}
impl Proof<'_> {
    fn matches(&self, path: &Path, candidate: Identity) -> Result<bool, String> {
        match self {
            Self::Bytes(id) => Ok(id.len == candidate.len && id.crc == candidate.crc),
            Self::Body(expected, encoding) => {
                let (book, _) = crate::flow::read_body(path, encoding)?;
                let mut crc = crc32fast::Hasher::new();
                for block in &book.blocks {
                    TextAnchor::update_revision(&mut crc, block);
                }
                Ok(*expected == crc.finalize())
            }
        }
    }
}

impl ReadingLibrary {
    #[cfg(test)]
    pub(crate) fn has_identity(&self, path: &Path) -> bool {
        self.personal.identities.contains_key(path)
    }

    fn has_record(&self, path: &Path) -> bool {
        self.views.contains_key(path)
            || self.marks.contains_key(path)
            || self.personal.text.contains_key(path)
            || self.personal.categories.contains_key(path)
            || self.personal.statuses.contains_key(path)
            || self.personal.favorites.contains(path)
    }

    fn target_conflict(&self, to: &Path) -> bool {
        if self.has_record(to) {
            return true;
        }
        // The same PDF can be addressed by a relative command-line key and
        // an absolute picker path. Do not overwrite either spelling.
        let normalized = |p: &Path| {
            std::path::absolute(p)
                .unwrap_or_else(|_| p.to_owned())
                .to_string_lossy()
                .to_lowercase()
        };
        let key = normalized(to);
        self.views
            .keys()
            .chain(self.marks.keys())
            .chain(self.personal.text.keys())
            .chain(self.personal.categories.keys())
            .chain(self.personal.statuses.keys())
            .chain(&self.personal.favorites)
            .chain(self.last_read.keys())
            .chain(self.removed_at.keys())
            .chain(self.personal.identities.keys())
            .any(|p| normalized(p) == key)
    }

    fn proof(&self, from: &Path, to: &Path) -> Result<Proof<'_>, String> {
        if from.try_exists().map_err(|e| e.to_string())? {
            return Err("原路径已有文件，请先核对原件。".into());
        }
        let format = |p: &Path| {
            p.extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
        };
        if format(from) != format(to)
            || !matches!(format(from).as_deref(), Some("pdf" | "txt" | "epub"))
        {
            return Err("请选择与原件格式相同的文档。".into());
        }
        if !self.has_record(from) {
            return Err("原记录已变化，请重新打开阅读记录。".into());
        }
        if self.target_conflict(to) {
            return Err("所选位置已有个人记录，未覆盖任何记录。".into());
        }
        if let Some(id) = self.personal.identities.get(from) {
            return Ok(Proof::Bytes(*id));
        }
        if let Some(record) = self.personal.text.get(from)
            && record.position.revision != 0
        {
            return Ok(Proof::Body(record.position.revision, &record.encoding));
        }
        Err("旧记录缺少原件校验信息。请将原件放回原路径并重开，核对后再移动。".into())
    }

    /// Apply in memory only on receipt of a successful Relocated event.
    pub fn apply_relocation(&mut self, from: &Path, to: &Path) {
        fn rekey<T>(map: &mut BTreeMap<PathBuf, T>, from: &Path, to: &Path) {
            if let Some(value) = map.remove(from) {
                map.insert(to.to_owned(), value);
            }
        }
        if self.has_record(to) {
            return;
        }
        rekey(&mut self.views, from, to);
        rekey(&mut self.marks, from, to);
        rekey(&mut self.last_read, from, to);
        rekey(&mut self.removed_at, from, to);
        let p = &mut self.personal;
        rekey(&mut p.statuses, from, to);
        rekey(&mut p.identities, from, to);
        rekey(&mut p.text, from, to);
        rekey(&mut p.categories, from, to);
        rekey(&mut p.favorited_at, from, to);
        if p.favorites.remove(from) {
            p.favorites.insert(to.to_owned());
        }
        for path in self.recent.iter_mut().chain(&mut p.order) {
            if path.as_path() == from {
                *path = to.to_owned();
            }
        }
    }
}

fn relocate(state: &Path, from: &Path, to: &Path) -> Result<(), String> {
    let snapshot = load(state)?;
    let expected = snapshot.proof(from, to)?;
    let candidate = Identity::inspect(to, None)?;
    if !expected.matches(to, candidate)? {
        return Err("所选文件与原件内容不符，已保留原记录。".into());
    }
    commit(state, from, to, expected, candidate)
}
fn commit(
    state: &Path,
    from: &Path,
    to: &Path,
    expected: Proof<'_>,
    candidate: Identity,
) -> Result<(), String> {
    // A concurrent editor may have saved a new mark at the source or read the
    // destination since confirmation. Move the latest source, never the snapshot.
    locked_update(state, |latest| {
        if latest.proof(from, to)? != expected || !candidate.current(to) {
            return Err("核对时文件或记录已变化，已保留原记录。".into());
        }
        latest.apply_relocation(from, to);
        latest.personal.identities.insert(to.to_owned(), candidate);
        Ok(())
    })
}

#[cfg(test)]
mod tests;
