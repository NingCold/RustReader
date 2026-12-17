//! Real-file edit transaction/recovery and graph edge-case regressions.
use rustreader::pdf::editing::PdfEdit;
use std::{error::Error, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".cache/m1"));
    let input = root.join("input");
    let temp = tempfile::tempdir_in(&root)?;
    let original = input.join("中文兼容样本.pdf");
    let before = fs::read(&original)?;
    let mut edit = PdfEdit::load(&original)?;
    edit.recolor_highlight(0, 1, [40, 160, 240, 128])?;
    assert!(edit.save_copy(&original).is_err());
    assert_eq!(fs::read(&original)?, before);
    assert!(
        edit.save_copy(&temp.path().join("missing/target.pdf"))
            .is_err()
    );
    edit.save_copy(&temp.path().join("retry.pdf"))?;
    for file in ["encrypted.pdf", "empty-password.pdf", "signed.pdf"] {
        assert!(
            PdfEdit::load(&input.join(file)).is_err(),
            "must be read-only: {file}"
        );
    }
    for file in ["tagged.pdf", "form.pdf"] {
        let mut document = PdfEdit::load(&input.join(file))?;
        assert!(document.arrange(&[1, 0, 2, 3, 4, 5]).is_err());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let locked = temp.path().join("locked.pdf");
        fs::write(&locked, b"owned lock fixture")?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked)?;
        assert!(edit.save_copy(&locked).is_err());
        drop(lock);
        assert_eq!(fs::read(locked)?, b"owned lock fixture");
    }
    let mut structures = PdfEdit::load(&input.join("structures.pdf"))?;
    let report = structures.arrange(&[0, 2, 3, 4, 5])?;
    assert_eq!(
        (
            report.removed_bookmarks,
            report.removed_links,
            report.removed_named_destinations
        ),
        (1, 1, 1)
    );
    assert!(report.removed_open_action);
    structures.save_copy(&root.join("structures-deleted.pdf"))?;
    let mut reorder = PdfEdit::load(&input.join("structures.pdf"))?;
    reorder.arrange(&[2, 0, 1, 3, 4, 5])?;
    reorder.save_copy(&root.join("structures-reordered.pdf"))?;
    let mut insert = PdfEdit::load(&original)?;
    let donor = PdfEdit::load(&input.join("structures.pdf"))?;
    insert.insert_pages(&donor, &[0, 1, 2], 1)?;
    insert.save_copy(&root.join("structures-inserted.pdf"))?;
    println!(
        "PASS: copy-only writer, failed-save retry, occupied target, encrypted/empty-password/signed guards, tagged/form refusal, named destinations, nested bookmarks and page imports."
    );
    Ok(())
}
