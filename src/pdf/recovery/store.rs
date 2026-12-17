//! An OS lease protects one tab, even when multiple RustReader processes use
//! the same storage root. A single atomic file contains both path and PDF bytes.
use super::{Draft, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAGIC: &[u8; 8] = b"RRDRAFT1";
const PAYLOAD: &str = "checkpoint";
const STAGE: &str = "writing";
const LOCK: &str = "owner.lock";
#[derive(Serialize, Deserialize)]
struct Header {
    source: PathBuf,
    modified: u64,
    pages: usize,
    bytes: u64,
}
pub(super) struct Store {
    root: PathBuf,
    live: HashMap<u64, Lease>,
}
struct Lease {
    dir: PathBuf,
    file: File,
}
impl Lease {
    fn new(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        let dir = tempfile::Builder::new().prefix("draft-").tempdir_in(root)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.path().join(LOCK))?;
        file.try_lock()?;
        Ok(Self {
            dir: dir.keep(),
            file,
        })
    }
    fn take(root: &Path, key: &str) -> Result<Option<Self>> {
        if !key.starts_with("draft-")
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err("草稿标识无效。".into());
        }
        let dir = root.join(key);
        safe(&dir, true)?;
        let lock = dir.join(LOCK);
        safe(&lock, false)?;
        let file = OpenOptions::new().read(true).write(true).open(lock)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { dir, file })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn checkpoint(&self, source: &Path, pages: usize, bytes: &[u8]) -> Result<()> {
        let source = std::path::absolute(source)?;
        let meta = serde_json::to_vec(&Header {
            source,
            modified: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            pages,
            bytes: bytes.len() as u64,
        })?;
        if meta.len() > 65536 {
            return Err("草稿来源路径太长。".into());
        }
        let stage = self.dir.join(STAGE);
        let target = self.dir.join(PAYLOAD);
        ensure_regular_if_present(&stage)?;
        ensure_regular_if_present(&target)?;
        let mut f = File::create(&stage)?;
        f.write_all(MAGIC)?;
        f.write_all(&(meta.len() as u32).to_le_bytes())?;
        f.write_all(&meta)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(stage, target)?;
        Ok(())
    }
    fn open(&self) -> Result<(Header, File)> {
        let primary = self.dir.join(PAYLOAD);
        // A crash during a tab's first-ever commit may leave only the stage.
        // Never prefer an uncommitted stage over a published checkpoint.
        let path = if primary.try_exists()? {
            primary
        } else {
            self.dir.join(STAGE)
        };
        safe(&path, false)?;
        let mut file = File::open(path)?;
        let mut prefix = [0; 12];
        file.read_exact(&mut prefix)?;
        if &prefix[..8] != MAGIC {
            return Err("不支持的草稿格式。".into());
        }
        let n = u32::from_le_bytes(prefix[8..].try_into()?) as usize;
        if n > 65536 {
            return Err("草稿头损坏。".into());
        }
        let mut header = vec![0; n];
        file.read_exact(&mut header)?;
        let h: Header = serde_json::from_slice(&header)?;
        if h.pages == 0
            || h.bytes == 0
            || h.bytes.checked_add((12 + n) as u64) != Some(file.metadata()?.len())
        {
            return Err("草稿不完整。".into());
        }
        Ok((h, file))
    }
    fn clear(&self) -> Result<()> {
        // Remove the uncommitted data first. If this fails, the published
        // checkpoint remains intact and the user can retry.
        for name in [STAGE, PAYLOAD] {
            let file = self.dir.join(name);
            if ensure_regular_if_present(&file)? {
                fs::remove_file(file)?;
            }
        }
        Ok(())
    }
    fn retire(self) {
        // No content remains. Other readers only inspect directories containing
        // a checkpoint. Do not recurse/delete unexpected files in this directory.
        drop(self.file);
        let _ = fs::remove_file(self.dir.join(LOCK));
        let _ = fs::remove_dir(self.dir);
    }
}
fn safe(p: &Path, directory: bool) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("草稿路径不能是重解析点。".into());
        }
    }
    if m.file_type().is_symlink() || (directory && !m.is_dir()) || (!directory && !m.is_file()) {
        return Err("草稿路径类型无效。".into());
    }
    Ok(())
}
fn ensure_regular_if_present(p: &Path) -> Result<bool> {
    match fs::symlink_metadata(p) {
        Ok(_) => {
            safe(p, false)?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
impl Store {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            live: HashMap::new(),
        }
    }
    pub(super) fn write(
        &mut self,
        id: u64,
        source: &Path,
        pages: usize,
        bytes: &[u8],
    ) -> Result<()> {
        if let std::collections::hash_map::Entry::Vacant(e) = self.live.entry(id) {
            e.insert(Lease::new(&self.root)?);
        }
        self.live[&id].checkpoint(source, pages, bytes)
    }
    pub(super) fn clear(&mut self, id: u64) -> Result<()> {
        if let Some(lease) = self.live.get(&id) {
            lease.clear()?;
        }
        if let Some(lease) = self.live.remove(&id) {
            lease.retire();
        }
        Ok(())
    }
    pub(super) fn release(&mut self, id: u64) {
        self.live.remove(&id);
    }
    pub(super) fn scan(&self) -> Result<Vec<Draft>> {
        if !self.root.try_exists()? {
            return Ok(vec![]);
        }
        let mut found = Vec::new();
        for e in fs::read_dir(&self.root)? {
            let e = e?;
            let key = e.file_name().to_string_lossy().to_string();
            if !key.starts_with("draft-") || !e.file_type()?.is_dir() {
                continue;
            }
            if !e.path().join(PAYLOAD).try_exists()? && !e.path().join(STAGE).try_exists()? {
                continue;
            }
            let lease = match Lease::take(&self.root, &key) {
                Ok(Some(lease)) => lease,
                Ok(None) => continue,
                Err(error) => {
                    if e.path().exists() {
                        found.push(Draft::broken(key, error.to_string()));
                    }
                    continue;
                }
            };
            match lease.open() {
                Ok((h, _)) => found.push(Draft {
                    key,
                    source: Some(h.source),
                    modified: h.modified,
                    pages: h.pages,
                    problem: None,
                }),
                Err(error) => found.push(Draft::broken(key, error.to_string())),
            }
        }
        found.sort_by_key(|d| std::cmp::Reverse(d.modified));
        Ok(found)
    }
    fn claimed(&self, key: &str) -> Result<Lease> {
        Lease::take(&self.root, key)?.ok_or_else(|| "这份草稿正在另一窗口使用。".into())
    }
    pub(super) fn delete(&self, key: &str) -> Result<()> {
        let lease = self.claimed(key)?;
        lease.clear()?;
        lease.retire();
        Ok(())
    }
    pub(super) fn restore(
        &self,
        key: &str,
        dest: &Path,
        validate: impl FnOnce(&[u8], usize) -> Result<()>,
    ) -> Result<Option<String>> {
        let lease = self.claimed(key)?;
        let (header, mut file) = lease.open()?;
        if !dest
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        {
            return Err("请选择新的 PDF 文件。".into());
        }
        if dest.try_exists()? {
            return Err("目标已存在，请为恢复副本选择新名称。".into());
        }
        let parent = dest.parent().ok_or("恢复位置无效。")?;
        let absolute = parent
            .canonicalize()?
            .join(dest.file_name().ok_or("恢复文件名无效。")?);
        let source = header
            .source
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .and_then(|p| header.source.file_name().map(|n| p.join(n)))
            .unwrap_or(header.source);
        if absolute
            .to_string_lossy()
            .eq_ignore_ascii_case(&source.to_string_lossy())
            || absolute.starts_with(self.root.canonicalize()?)
        {
            return Err("请在草稿目录外另取文件名，不能写回原件。".into());
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        drop(file);
        validate(&bytes, header.pages)?;
        let mut out = tempfile::NamedTempFile::new_in(parent)?;
        out.write_all(&bytes)?;
        out.as_file().sync_all()?;
        out.persist_noclobber(dest)?;
        if let Err(e) = lease.clear() {
            return Ok(Some(format!("恢复副本已保存，原草稿未能清除：{e}")));
        }
        lease.retire();
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_leases_exclude_same_and_other_instances_and_discard_is_per_tab() {
        let tmp = tempfile::tempdir().unwrap();
        let mut one = Store::new(tmp.path().join("drafts"));
        let two = Store::new(one.root.clone());
        one.write(1, Path::new("one.pdf"), 1, b"one-a").unwrap();
        one.write(2, Path::new("two.pdf"), 2, b"two-b").unwrap();
        let key = one.live[&1]
            .dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert!(one.scan().unwrap().is_empty() && two.scan().unwrap().is_empty());
        assert!(
            two.delete(&key)
                .unwrap_err()
                .to_string()
                .contains("另一窗口")
        );
        one.clear(2).unwrap();
        one.release(1);
        let found = two.scan().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, key);
        assert!(two.delete("../not-a-draft").is_err());
        two.delete(&key).unwrap();
        assert!(two.scan().unwrap().is_empty());
    }
    #[test]
    fn failed_atomic_update_keeps_previous_bytes_and_failed_restore_never_discards() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("original.pdf");
        fs::write(&src, b"original").unwrap();
        let mut store = Store::new(tmp.path().join("drafts"));
        store.write(7, &src, 2, b"applied-one").unwrap();
        let dir = store.live[&7].dir.clone();
        fs::create_dir(dir.join(STAGE)).unwrap();
        assert!(store.write(7, &src, 2, b"new revision").is_err());
        let (_, mut f) = store.live[&7].open().unwrap();
        let mut payload = Vec::new();
        f.read_to_end(&mut payload).unwrap();
        assert_eq!(payload, b"applied-one");
        drop(f);
        fs::remove_dir(dir.join(STAGE)).unwrap();
        store.release(7);
        let key = store.scan().unwrap().pop().unwrap().key;
        let dest = tmp.path().join("fresh.pdf");
        assert!(store.restore(&key, &src, |_, _| panic!()).is_err());
        assert!(
            store
                .restore(&key, &dest, |_, _| Err("invalid PDF".into()))
                .is_err()
        );
        assert!(!dest.exists() && dir.join(PAYLOAD).is_file());
        fs::remove_file(&src).unwrap();
        assert!(store.restore(&key, &src, |_, _| panic!()).is_err());
        store
            .restore(&key, &dest, |b, p| {
                assert_eq!(b, payload);
                assert_eq!(p, 2);
                Ok(())
            })
            .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"applied-one");
        assert!(!src.exists());
        assert!(store.scan().unwrap().is_empty());
    }
    #[test]
    fn damaged_drafts_remain_visible_and_are_not_deleted_by_discovery() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = Store::new(tmp.path().join("drafts"));
        s.write(1, Path::new("a.pdf"), 1, b"bytes").unwrap();
        let dir = s.live[&1].dir.clone();
        s.release(1);
        fs::write(dir.join(PAYLOAD), b"oops").unwrap();
        let found = s.scan().unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].problem.is_some());
        assert!(dir.join(PAYLOAD).is_file());
        s.delete(&found[0].key).unwrap();
    }
}
