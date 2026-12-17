//! Real PDFium + transactional editor acceptance. Generated fixtures only.
use pdfium_render::prelude::*;
use rustreader::{
    editing::{AnnotationKind as K, EditAction as A, FileStamp, SaveTarget},
    pdf::{self, editing::session::EditSession},
};
use std::{error::Error, fs, path::PathBuf};
fn main() -> Result<(), Box<dyn Error>> {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".cache/m1-fixed"));
    let out = std::env::args_os()
        .nth(2)
        .map(PathBuf::from)
        .ok_or("Specify a new output directory")?;
    if out.exists() {
        return Err("Output directory must be new; existing evidence is never overwritten".into());
    }
    fs::create_dir_all(&out)?;
    let pdfium = Pdfium::new(Pdfium::bind_to_library(pdf::runtime_path()?)?);
    let source = root.join("input/中文兼容样本.pdf");
    let original = fs::read(&source)?;
    let mut doc = pdfium.load_pdf_from_file(&source, None)?;
    let mut s = EditSession::load(&source)?;
    let before = s.snapshot(&doc, None)?;
    assert_eq!(before.annotations.len(), 2);
    for (kind, needle) in [
        (K::Highlight, "English selection: RustReader"),
        (K::Underline, "跨行选择第一行：从这里开始。"),
        (K::StrikeOut, "跨行选择第二行：到这里结束。"),
        (K::Note, ""),
    ] {
        let action = if kind == K::Note {
            A::Add {
                page: 0,
                kind,
                boxes: vec![[0.7, 0.35, 0.735, 0.38]],
                color: [80, 160, 235],
                comment: "中文评论 · 便签".into(),
            }
        } else {
            let page = doc.pages().get(0)?;
            let t = page.text()?;
            let all = t
                .chars()
                .iter()
                .map(|c| c.unicode_char().unwrap_or(' '))
                .collect::<String>();
            let byte = all.find(needle).ok_or("fixture phrase not found")?;
            let anchor = all[..byte].chars().count();
            A::MarkText {
                page: 0,
                kind,
                anchor,
                focus: anchor + needle.chars().count() - 1,
                color: [80, 160, 235],
                comment: format!("中文评论 · {}", kind.label()),
            }
        };
        let (next, _) = s.apply(&pdfium, &doc, action)?;
        doc = next;
    }
    assert_eq!(s.snapshot(&doc, None)?.annotations.len(), 6);
    // Old highlight recolor no longer uses PDFium's incompatible color fallback.
    let old = before
        .annotations
        .iter()
        .find(|a| a.kind == K::Highlight)
        .unwrap();
    let (next, _) = s.apply(
        &pdfium,
        &doc,
        A::Update {
            page: old.page,
            index: old.index,
            color: Some([230, 100, 140]),
            comment: Some("旧高亮改色，保留原始字典与几何。".into()),
        },
    )?;
    doc = next;
    let annotated = out.join("annotated.pdf");
    s.save(
        &pdfium,
        SaveTarget::As {
            path: annotated.clone(),
            expected: None,
        },
    )?;
    assert!(!s.snapshot(&doc, None)?.dirty);
    // Exercise the public session and savepoint paths on a separate copy; the
    // independent verifier inspects all xref objects, not only page annotations.
    {
        let mut edits = EditSession::load(&annotated)?;
        let native = pdfium.load_pdf_from_file(&annotated, None)?;
        let saved_path = out.join("comment-current.pdf");
        edits.save(
            &pdfium,
            SaveTarget::As {
                path: saved_path,
                expected: None,
            },
        )?;
        let snapshot = edits.snapshot(&native, None)?;
        let note = snapshot
            .annotations
            .iter()
            .find(|a| a.comment == "中文评论 · 便签")
            .unwrap();
        let (deleted, _) = edits.apply(
            &pdfium,
            &native,
            A::DeleteAnnotation {
                page: note.page,
                index: note.index,
            },
        )?;
        edits.save(&pdfium, SaveTarget::Current)?;
        edits.extract(&pdfium, &[0], &out.join("comment-extracted.pdf"))?;
        let (restored, _) = edits.apply(&pdfium, &deleted, A::Undo)?;
        edits.save(
            &pdfium,
            SaveTarget::As {
                path: out.join("comment-restored.pdf"),
                expected: None,
            },
        )?;
        edits.apply(&pdfium, &restored, A::Redo)?;
        edits.save(
            &pdfium,
            SaveTarget::As {
                path: out.join("comment-removed.pdf"),
                expected: None,
            },
        )?;
    }
    let ids = s.snapshot(&doc, None)?.page_ids;
    let (next, _) = s.apply(&pdfium, &doc, A::Arrange(vec![2, 0, 1, 3, 4, 5]))?;
    doc = next;
    assert_eq!(s.snapshot(&doc, None)?.page_ids[1], ids[0]);
    assert!(
        s.snapshot(&doc, None)?
            .annotations
            .iter()
            .all(|a| a.page == 1)
    );
    s.save(
        &pdfium,
        SaveTarget::As {
            path: out.join("reordered.pdf"),
            expected: None,
        },
    )?;
    let (next, _) = s.apply(&pdfium, &doc, A::Undo)?;
    doc = next;
    assert_eq!(s.snapshot(&doc, None)?.page_ids, ids);
    assert!(s.snapshot(&doc, None)?.dirty);
    let (next, _) = s.apply(&pdfium, &doc, A::Redo)?;
    doc = next;
    assert!(!s.snapshot(&doc, None)?.dirty);
    let (next, _) = s.apply(
        &pdfium,
        &doc,
        A::Rotate {
            pages: vec![1, 2],
            turns: 1,
        },
    )?;
    doc = next;
    s.save(
        &pdfium,
        SaveTarget::As {
            path: out.join("rotated.pdf"),
            expected: None,
        },
    )?;
    s.extract(&pdfium, &[1, 3], &out.join("extracted.pdf"))?;
    assert!(
        s.extract(&pdfium, &[1, 3], &out.join("extracted.pdf"))
            .is_err()
    );
    let (next, impact) = s.apply(&pdfium, &doc, A::Arrange(vec![0, 1, 3, 4, 5]))?;
    doc = next;
    println!("deletion_impact={impact:?}");
    s.save(
        &pdfium,
        SaveTarget::As {
            path: out.join("deleted.pdf"),
            expected: None,
        },
    )?;
    let (next, _) = s.apply(
        &pdfium,
        &doc,
        A::Insert {
            path: root.join("input/structures.pdf"),
            password: None,
            pages: Some(vec![0, 1]),
            at: 2,
        },
    )?;
    doc = next;
    assert_eq!(doc.pages().len(), 7);
    s.save(
        &pdfium,
        SaveTarget::As {
            path: out.join("inserted.pdf"),
            expected: None,
        },
    )?;
    let snap = s.snapshot(&doc, None)?;
    assert!(s.apply(&pdfium, &doc, A::Arrange(Vec::new())).is_err());
    assert_eq!(s.snapshot(&doc, None)?.page_ids, snap.page_ids);
    // Failed save, racing target, externally changed file, recovery as new copy.
    let (next, _) = s.apply(
        &pdfium,
        &doc,
        A::Add {
            page: 4,
            kind: K::Note,
            boxes: vec![[0.2, 0.2, 0.24, 0.24]],
            color: [240, 200, 50],
            comment: "扫描页也可以添加便签".into(),
        },
    )?;
    doc = next;
    assert!(
        s.save(
            &pdfium,
            SaveTarget::As {
                path: out.join("missing/failed.pdf"),
                expected: None
            }
        )
        .is_err()
    );
    assert!(s.snapshot(&doc, None)?.dirty);
    let race = out.join("race.pdf");
    fs::write(&race, b"keep racing file")?;
    assert!(
        s.save(
            &pdfium,
            SaveTarget::As {
                path: race.clone(),
                expected: None
            }
        )
        .is_err()
    );
    assert_eq!(fs::read(&race)?, b"keep racing file");
    let current = out.join("inserted.pdf");
    let mut changed = fs::read(&current)?;
    changed.extend(b"\n% external edit\n");
    fs::write(&current, &changed)?;
    assert!(s.save(&pdfium, SaveTarget::Current).is_err());
    assert_eq!(fs::read(&current)?, changed);
    s.save(
        &pdfium,
        SaveTarget::As {
            path: out.join("recovered.pdf"),
            expected: None,
        },
    )?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let locked = out.join("locked.pdf");
        fs::write(&locked, &original)?;
        let stamp = FileStamp::read(&locked)?;
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked)?;
        assert!(
            s.save(
                &pdfium,
                SaveTarget::As {
                    path: locked.clone(),
                    expected: stamp
                }
            )
            .is_err()
        );
        drop(handle);
        assert_eq!(fs::read(&locked)?, original);
        let original_permissions = fs::metadata(&locked)?.permissions();
        let mut permissions = original_permissions.clone();
        permissions.set_readonly(true);
        fs::set_permissions(&locked, permissions)?;
        let result = s.save(
            &pdfium,
            SaveTarget::As {
                path: locked.clone(),
                expected: FileStamp::read(&locked)?,
            },
        );
        fs::set_permissions(&locked, original_permissions)?;
        assert!(result.is_err());
        assert_eq!(fs::read(&locked)?, original);
    }
    for file in ["signed.pdf", "encrypted.pdf", "empty-password.pdf"] {
        assert!(
            EditSession::load(&root.join("input").join(file)).is_err(),
            "{file}"
        );
    }
    for file in ["tagged.pdf", "form.pdf"] {
        let path = root.join("input").join(file);
        let mut restricted = EditSession::load(&path)?;
        let native = pdfium.load_pdf_from_file(&path, None)?;
        assert!(
            restricted
                .snapshot(&native, None)?
                .page_restriction
                .is_some()
        );
        assert!(
            restricted
                .apply(
                    &pdfium,
                    &native,
                    A::Rotate {
                        pages: vec![0],
                        turns: 1
                    }
                )
                .is_err()
        );
    }
    // Rotated/cropped transforms remain in the same displayed-page coordinates.
    let rotated_source = root.join("input/中文兼容样本.pdf");
    let mut transforms = EditSession::load(&rotated_source)?;
    let mut native = pdfium.load_pdf_from_file(&rotated_source, None)?;
    for page in [2, 3, 4] {
        let (next, _) = transforms.apply(
            &pdfium,
            &native,
            A::Add {
                page,
                kind: K::Note,
                boxes: vec![[0.2, 0.2, 0.24, 0.24]],
                color: [240, 200, 50],
                comment: format!("旋转/裁切/扫描，第 {} 页", page + 1),
            },
        )?;
        native = next;
        let snap = transforms.snapshot(&native, None)?;
        let a = snap.annotations.iter().find(|a| a.page == page).unwrap();
        for (v, e) in a.bounds.iter().zip([0.2, 0.2, 0.24, 0.24]) {
            assert!((v - e).abs() < 0.002, "bounds={:?}", a.bounds);
        }
    }
    transforms.save(
        &pdfium,
        SaveTarget::As {
            path: out.join("coordinates.pdf"),
            expected: None,
        },
    )?;
    // Full catalog and unknown annotation preservation through the NEW session
    // writer, not merely the earlier M1 copy-only entry point.
    for (name, action) in [
        ("structures-deleted", A::Arrange(vec![0, 2, 3, 4, 5])),
        ("structures-reordered", A::Arrange(vec![2, 0, 1, 3, 4, 5])),
    ] {
        let path = root.join("input/structures.pdf");
        let native = pdfium.load_pdf_from_file(&path, None)?;
        let mut session = EditSession::load(&path)?;
        let (_, impact) = session.apply(&pdfium, &native, action)?;
        if name == "structures-deleted" {
            assert!(impact.is_some());
        }
        session.save(
            &pdfium,
            SaveTarget::As {
                path: out.join(format!("{name}.pdf")),
                expected: None,
            },
        )?;
    }
    let mut imports = EditSession::load(&source)?;
    let native = pdfium.load_pdf_from_file(&source, None)?;
    imports.apply(
        &pdfium,
        &native,
        A::Insert {
            path: root.join("input/structures.pdf"),
            password: None,
            pages: Some(vec![0, 1, 2]),
            at: 1,
        },
    )?;
    imports.save(
        &pdfium,
        SaveTarget::As {
            path: out.join("structures-inserted.pdf"),
            expected: None,
        },
    )?;
    for page in [2, 3] {
        let p = native.pages().get(page)?;
        let t = p.text()?;
        let all = t
            .chars()
            .iter()
            .map(|c| c.unicode_char().unwrap_or(' '))
            .collect::<String>();
        let needle = "English mixed text";
        let start = all.find(needle).ok_or("rotated phrase missing")?;
        let anchor = all[..start].chars().count();
        let (next, _) = transforms.apply(
            &pdfium,
            &native,
            A::MarkText {
                page: page as usize,
                kind: K::Underline,
                anchor,
                focus: anchor + needle.chars().count() - 1,
                color: [30, 120, 220],
                comment: "旋转/裁切页面的文字标记".into(),
            },
        )?;
        drop(next);
    }
    transforms.save(
        &pdfium,
        SaveTarget::As {
            path: out.join("rotated-text.pdf"),
            expected: None,
        },
    )?;
    assert_eq!(fs::read(source)?, original);
    println!(
        "M3/M4 editor: annotations, old recolor, history/savepoints, page identity, rotation, extraction, deletion, insertion, atomic conflict/lock/readonly recovery and coordinates passed."
    );
    Ok(())
}
