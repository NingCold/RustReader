//! Explorer starts one process per "open". Hand the paths to the most recently
//! focused window of this installation and profile before creating a GPU device.
use super::RustReaderApp;
use eframe::egui::{Context, ViewportCommand};
use interprocess::local_socket::{
    GenericNamespaced, Listener, ListenerOptions, Stream, prelude::*,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, SystemTime},
};
use tempfile::NamedTempFile;

pub(super) struct Registration {
    marker: NamedTempFile,
    listener: Listener,
}

pub(super) struct Inbox {
    marker: NamedTempFile,
    focused: bool,
    requests: mpsc::Receiver<Request>,
}

struct Request {
    paths: Vec<PathBuf>,
    accepted: mpsc::Sender<()>,
}

pub(super) fn register(paths: &[PathBuf], new_window: bool) -> io::Result<Option<Registration>> {
    let dir = crate::storage::state_path()
        .map_err(io::Error::other)?
        .with_file_name("windows");
    route(&dir, &std::env::current_exe()?, paths, new_window)
}

fn route(
    dir: &Path,
    exe: &Path,
    paths: &[PathBuf],
    new_window: bool,
) -> io::Result<Option<Registration>> {
    fs::create_dir_all(dir)?;
    // Serialize simultaneous shell launches, including the first two when
    // there isn't a window yet. The listener is bound before releasing the lock.
    let gate = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("launch.lock"))?;
    gate.lock()?;
    if !new_window {
        let mut windows = Vec::new();
        for entry in fs::read_dir(dir)?.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|s| s == "window")
                && let Ok(mut file) = File::open(&path)
                && let Ok(time) = file.metadata().and_then(|m| m.modified())
            {
                let mut owner = Vec::new();
                let bytes = exe.as_os_str().as_encoded_bytes();
                if Read::by_ref(&mut file)
                    .take(bytes.len() as u64 + 1)
                    .read_to_end(&mut owner)
                    .is_ok()
                    && owner == bytes
                {
                    windows.push((time, entry.file_name()));
                }
            }
        }
        windows.sort_unstable_by_key(|w| std::cmp::Reverse(w.0));
        if !windows.is_empty() {
            // Relative CLI paths must be resolved by the launching process.
            let absolute = paths
                .iter()
                .map(std::path::absolute)
                .collect::<io::Result<Vec<_>>>()?;
            let payload = serde_json::to_vec(&absolute)?;
            for (_, name) in windows {
                if forward(name, payload.clone()) {
                    return Ok(None);
                }
            }
        }
    }

    // No document paths are stored in the rendezvous directory. Windows
    // removes this marker even on process termination.
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let mut marker = tempfile::Builder::new()
        .prefix(&format!("RustReader-{}-", std::process::id()))
        .rand_bytes(24)
        .suffix(".window")
        .make_in(dir, |path| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
                .open(path)
        })?;
    let name = marker
        .path()
        .file_name()
        .unwrap()
        .to_ns_name::<GenericNamespaced>()?;
    let listener = ListenerOptions::new().name(name).create_sync()?;
    marker.write_all(exe.as_os_str().as_encoded_bytes())?;
    marker.as_file().set_modified(SystemTime::now())?;
    Ok(Some(Registration { marker, listener }))
}

fn forward(name: std::ffi::OsString, payload: Vec<u8>) -> bool {
    // A stalled or exiting reader must not swallow an Explorer open.
    let (done, result) = mpsc::channel();
    thread::spawn(move || -> io::Result<()> {
        let owner = name
            .to_str()
            .and_then(|s| s.split('-').nth(1)?.parse::<u32>().ok());
        let mut pipe = Stream::connect(name.to_ns_name::<GenericNamespaced>()?)?;
        if owner.is_none() || pipe.peer_creds()?.pid() != owner {
            return Ok(());
        }
        pipe.write_all(&(payload.len() as u32).to_le_bytes())?;
        pipe.write_all(&payload)?;
        let mut reply = [0];
        pipe.read_exact(&mut reply)?;
        if reply == [1] {
            let _ = done.send(());
        }
        Ok(())
    });
    result.recv_timeout(Duration::from_secs(8)).is_ok()
}

fn read_paths(mut reader: impl Read) -> io::Result<Vec<PathBuf>> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > 256 * 1024 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut payload = vec![0; len];
    reader.read_exact(&mut payload)?;
    let paths: Vec<PathBuf> = serde_json::from_slice(&payload)?;
    if !paths.iter().all(|p| p.is_absolute()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(paths)
}

impl Registration {
    pub(super) fn listen(self, ctx: Context) -> Inbox {
        let (tx, requests) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(mut pipe) = self.listener.accept() {
                let Ok(paths) = read_paths(&mut pipe) else {
                    continue;
                };
                let (accepted, ack) = mpsc::channel();
                if tx.send(Request { paths, accepted }).is_err() {
                    break;
                }
                ctx.request_repaint();
                let _ = pipe.write_all(&[u8::from(ack.recv().is_ok())]);
            }
        });
        Inbox {
            marker: self.marker,
            focused: false,
            requests,
        }
    }
}

impl RustReaderApp {
    pub(super) fn receive_launches(&mut self, ctx: &Context) {
        let Some(inbox) = &mut self.inbox else { return };
        let focused = ctx.input(|i| i.focused);
        if focused && !inbox.focused {
            let _ = inbox.marker.as_file().set_modified(SystemTime::now());
        }
        inbox.focused = focused;
        if let Ok(request) = inbox.requests.try_recv() {
            if self.exit_requested
                || self.allow_exit
                || ctx.input(|i| i.viewport().close_requested())
                || request.paths.iter().any(|p| self.shelf.busy_path(p))
            {
                return;
            }
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            for path in request.paths {
                self.open(path);
            }
            let _ = request.accepted.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_open_selects_the_last_focused_window_and_waits_for_acceptance() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let exe = dir.join("reader.exe");
        let first = route(dir, &exe, &[], false).unwrap().unwrap();
        let second = route(dir, &exe, &[], true).unwrap().unwrap();
        let other = route(dir, &dir.join("portable.exe"), &[], false)
            .unwrap()
            .unwrap();
        second
            .marker
            .as_file()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        // Both listeners are live; choosing the wrong one will not acknowledge the request.
        let paths = [PathBuf::from("第 一篇.txt"), dir.join("读书.pdf")];
        let (tx, rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let mut pipe = first.listener.accept().unwrap();
            tx.send(read_paths(&mut pipe).unwrap()).unwrap();
            pipe.write_all(&[1]).unwrap();
        });
        assert!(route(dir, &exe, &paths, false).unwrap().is_none());
        assert_eq!(
            rx.recv().unwrap(),
            [std::path::absolute(&paths[0]).unwrap(), paths[1].clone()]
        );
        server.join().unwrap();
        drop(first.marker);
        drop(second);
        assert!(route(dir, &exe, &[], false).unwrap().is_some());
        drop(other);
    }

    #[test]
    fn malformed_or_relative_requests_are_not_opened() {
        for bytes in [b"not a list".as_slice(), br#"["relative.pdf"]"#] {
            let mut request = (bytes.len() as u32).to_le_bytes().to_vec();
            request.extend_from_slice(bytes);
            assert!(read_paths(request.as_slice()).is_err());
        }
        assert!(read_paths(u32::MAX.to_le_bytes().as_slice()).is_err());
    }
}
