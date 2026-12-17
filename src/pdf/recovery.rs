//! Local crash recovery on the PDF owner. Opening a PDF or entering a
//! password never creates a draft; only committed, editable revisions do.
mod store;
use super::editing::session::EditSession;
use pdfium_render::prelude::Pdfium;
use std::{
    error::Error,
    path::{Path, PathBuf},
    sync::mpsc,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
#[derive(Clone, Debug)]
pub struct Draft {
    pub key: String,
    pub source: Option<PathBuf>,
    pub modified: u64,
    pub pages: usize,
    pub problem: Option<String>,
}
impl Draft {
    fn broken(key: String, why: String) -> Self {
        Self {
            key,
            source: None,
            modified: 0,
            pages: 0,
            problem: Some(why),
        }
    }
}
pub enum Notice {
    List(std::result::Result<Vec<Draft>, String>),
    Warning(String),
    Restored(std::result::Result<(PathBuf, Option<String>), String>),
    Deleted(std::result::Result<(), String>),
}
pub(super) enum Request {
    Start(PathBuf, mpsc::Sender<Notice>),
    Scan,
    Delete(String),
    Restore(String, PathBuf),
    Discard(u64, mpsc::Sender<std::result::Result<(), String>>),
}
#[derive(Default)]
pub(super) struct Owner {
    state: Option<(store::Store, mpsc::Sender<Notice>)>,
}
impl Owner {
    pub(super) fn run(&mut self, request: Request, pdfium: &Pdfium) {
        if let Request::Start(root, notice) = request {
            if self.state.is_some() {
                let _ = notice.send(Notice::Warning("草稿恢复服务已启动。".into()));
                return;
            }
            self.state = Some((store::Store::new(root), notice));
            self.run(Request::Scan, pdfium);
            return;
        }
        let Some((s, notice)) = &mut self.state else {
            if let Request::Discard(_, tx) = request {
                let _ = tx.send(Ok(()));
            }
            return;
        };
        let event = match request {
            Request::Scan => Notice::List(s.scan().map_err(|e| e.to_string())),
            Request::Delete(key) => Notice::Deleted(s.delete(&key).map_err(|e| e.to_string())),
            Request::Restore(key, dest) => Notice::Restored(
                s.restore(&key, &dest, |bytes, pages| {
                    let doc = lopdf::Document::load_mem(bytes)?;
                    if doc.is_encrypted() || doc.was_encrypted() {
                        return Err("受保护的文档不是可恢复草稿。".into());
                    }
                    let native = pdfium.load_pdf_from_byte_slice(bytes, None)?;
                    if doc.get_pages().len() != pages || native.pages().page_sizes()?.len() != pages
                    {
                        return Err("草稿重开验证失败，未写入副本。".into());
                    }
                    Ok(())
                })
                .map(|w| (dest, w))
                .map_err(|e| e.to_string()),
            ),
            Request::Discard(id, tx) => {
                let _ = tx.send(s.clear(id).map_err(|e| e.to_string()));
                return;
            }
            Request::Start(..) => unreachable!(),
        };
        let _ = notice.send(event);
    }
    pub(super) fn edited(&mut self, id: u64, path: &Path, session: &EditSession, pages: usize) {
        let Some((store, notice)) = &mut self.state else {
            return;
        };
        let r = if session.has_unsaved_changes() {
            session
                .revision_bytes()
                .and_then(|b| store.write(id, path, pages, &b))
        } else {
            store.clear(id)
        };
        if let Err(e) = r {
            let _ = notice.send(Notice::Warning(format!(
                "{}：本次草稿更新失败，文档修改仍在窗口中。请另存副本。{e}",
                path.display()
            )));
        }
    }
    pub(super) fn saved(&mut self, id: u64) {
        if let Some((s, notice)) = &mut self.state
            && let Err(e) = s.clear(id)
        {
            let _ = notice.send(Notice::Warning(format!(
                "文件已保存或重载，旧草稿未能清除：{e}"
            )));
        }
    }
    pub(super) fn close(&mut self, id: u64) {
        if let Some((s, _)) = &mut self.state {
            s.release(id);
        }
    }
}
