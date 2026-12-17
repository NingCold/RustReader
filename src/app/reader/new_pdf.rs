//! Choose a new PDF filename without modifying an existing file.
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};
pub(super) type NewPdfChoice = mpsc::Receiver<Result<Option<PathBuf>, String>>;
pub(super) fn pick_new_pdf(
    ctx: &egui::Context,
    source: &Path,
    title: &'static str,
    suffix: &'static str,
) -> std::io::Result<NewPdfChoice> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    let dir = source.parent().map(Path::to_owned);
    let filename = format!(
        "{}-{suffix}.pdf",
        source.file_stem().unwrap_or_default().to_string_lossy()
    );
    thread::Builder::new()
        .name("new-pdf-destination".into())
        .spawn(move || {
            let mut dlg = rfd::FileDialog::new()
                .set_title(title)
                .add_filter("PDF", &["pdf"])
                .set_file_name(filename);
            if let Some(dir) = dir {
                dlg = dlg.set_directory(dir);
            }
            let result = dlg
                .save_file()
                .map(|mut path| {
                    if path.extension().is_none() {
                        path.set_extension("pdf");
                    }
                    if !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
                    {
                        return Err("请选择扩展名为 .pdf 的新文件。".into());
                    }
                    if path.try_exists().map_err(|e| e.to_string())? {
                        return Err("所选文件已存在，请另选新文件名。".into());
                    }
                    Ok(path)
                })
                .transpose();
            let _ = tx.send(result);
            ctx.request_repaint();
        })?;
    Ok(rx)
}
