//! Exercise split and replacement on actual PDFium pages through the application worker.
//! An optional NEW directory retains the synthetic inputs and outputs for inspection.
use lopdf::{Document, Object, Stream, dictionary};
use rustreader::{
    editing::{AnnotationKind, EditAction, EditSnapshot, SaveTarget, SplitPlan},
    model::RenderKey,
    pdf::{
        editing::parts::{SplitEvent, SplitReport},
        worker::{OpenRequest, PdfWorker, WorkerEvent},
    },
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const WAIT: Duration = Duration::from_secs(60);

fn fixture(path: &Path, name: &str, count: usize) -> Result<()> {
    let mut d = Document::with_version("1.7");
    let tree = d.new_object_id();
    let p: Vec<_> = (0..count).map(|_| d.new_object_id()).collect();
    let font =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    for (i, &id) in p.iter().enumerate() {
        let content = d.add_object(Stream::new(
            dictionary! {},
            format!("BT /F 20 Tf 24 150 Td ({name}-{}) Tj ET", i + 1).into_bytes(),
        ));
        let note=d.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Text","P"=>id,"Rect"=>vec![20.into(),50.into(),40.into(),70.into()],"Contents"=>Object::string_literal(format!("{name}-note-{}",i+1))});
        let to = [2, 2, 0, 1][i % 4];
        let link=d.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Link","P"=>id,"Rect"=>vec![24.into(),130.into(),90.into(),152.into()],"Dest"=>vec![p[to].into(),Object::Name(b"XYZ".to_vec()),24.into(),150.into(),1.into()]});
        let mut annotations = vec![Object::Reference(note), link.into()];
        if i == 0 {
            let uri=d.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Link","P"=>id,"Rect"=>vec![10.into(),10.into(),80.into(),20.into()],"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal("https://example.invalid/reader")}});
            annotations.push(uri.into());
        }
        d.objects.insert(id,dictionary!{"Type"=>"Page","Parent"=>tree,"Contents"=>content,"Resources"=>dictionary!{"Font"=>dictionary!{"F"=>font}},"Annots"=>annotations}.into());
    }
    d.objects.insert(tree,dictionary!{"Type"=>"Pages","Count"=>count as i64,"Kids"=>p.iter().copied().map(Object::Reference).collect::<Vec<_>>(),"MediaBox"=>vec![0.into(),0.into(),360.into(),240.into()]}.into());
    let outline = d.new_object_id();
    let a = d.new_object_id();
    let b = d.new_object_id();
    d.objects.insert(
        outline,
        dictionary! {"Type"=>"Outlines","First"=>a,"Last"=>b,"Count"=>2}.into(),
    );
    d.objects.insert(a,dictionary!{"Title"=>Object::string_literal("Chapter 1"),"Parent"=>outline,"Next"=>b,"Dest"=>vec![p[0].into(),Object::Name(b"Fit".to_vec())]}.into());
    d.objects.insert(b,dictionary!{"Title"=>Object::string_literal("Chapter 2"),"Parent"=>outline,"Prev"=>a,"Dest"=>vec![p[2].into(),Object::Name(b"Fit".to_vec())]}.into());
    let labels = d.add_object(dictionary! {"Nums"=>vec![0.into(),dictionary!{"S"=>"D","P"=>Object::string_literal(format!("{name}-"))}.into()]});
    let attachment = d.add_object(Stream::new(
        dictionary! {"Type"=>"EmbeddedFile"},
        format!("{name}-attachment").into_bytes(),
    ));
    let spec=d.add_object(dictionary!{"Type"=>"Filespec","F"=>Object::string_literal("notes.txt"),"EF"=>dictionary!{"F"=>attachment}});
    let names=d.add_object(dictionary!{"EmbeddedFiles"=>dictionary!{"Names"=>vec![Object::string_literal("notes.txt"),spec.into()]}});
    let root = d.add_object(
        dictionary! {"Type"=>"Catalog","Pages"=>tree,"Outlines"=>outline,"PageLabels"=>labels,"Names"=>names},
    );
    d.trailer.set("Root", root);
    d.save(path)?;
    Ok(())
}
fn next(w: &PdfWorker, accept: impl Fn(&WorkerEvent) -> bool) -> Result<WorkerEvent> {
    loop {
        let e = w.events.recv_timeout(WAIT)?;
        match &e {
            WorkerEvent::Unavailable(m)
            | WorkerEvent::OpenFailed { message: m, .. }
            | WorkerEvent::RenderFailed { message: m, .. } => return Err(m.clone().into()),
            _ => {}
        }
        if accept(&e) {
            return Ok(e);
        }
    }
}
fn open(w: &PdfWorker, id: u64, path: &Path) -> Result<()> {
    w.open(OpenRequest {
        id,
        path: path.into(),
        password: None,
    });
    next(w, |e| matches!(e,WorkerEvent::Opened{id:i,..} if *i==id))?;
    Ok(())
}
fn snapshot(w: &PdfWorker, action: Option<EditAction>) -> Result<EditSnapshot> {
    let req = w.requests();
    if let Some(a) = action {
        req.edit(1, a);
    } else {
        req.prepare_edit(1);
    }
    match next(w, |e| matches!(e, WorkerEvent::EditReady { id: 1, .. }))? {
        WorkerEvent::EditReady { result, .. } => Ok(result?),
        _ => unreachable!(),
    }
}
fn page(w: &PdfWorker, id: u64, p: usize) -> Result<(String, Vec<usize>)> {
    w.render(
        id,
        &[RenderKey {
            page: p,
            width: 300,
        }],
    );
    match next(
        w,
        |e| matches!(e,WorkerEvent::Rendered{id:i,key,..} if *i==id && key.page==p),
    )? {
        WorkerEvent::Rendered { text, links, .. } => Ok((
            text?.glyphs.iter().map(|g| g.character).collect(),
            links.iter().filter_map(|l| l.target.page()).collect(),
        )),
        _ => unreachable!(),
    }
}
fn split(w: &PdfWorker, plan: SplitPlan, path: &Path) -> Result<SplitReport> {
    let rx = w.requests().split(1, plan, path.into());
    loop {
        if let SplitEvent::Finished(r) = rx.events.recv_timeout(WAIT)? {
            return Ok(r?);
        }
    }
}
fn main() -> Result<()> {
    let temp = tempfile::tempdir_in(std::env::current_dir()?)?;
    let root = if let Some(arg) = std::env::args_os().nth(1) {
        let p = PathBuf::from(arg);
        fs::create_dir(&p)?;
        p
    } else {
        temp.path().to_owned()
    };
    let a = root.join("receiver.pdf");
    let b = root.join("donor.pdf");
    fixture(&a, "RECEIVER", 4)?;
    fixture(&b, "DONOR", 4)?;
    let initial = fs::read(&a)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    open(&w, 1, &a)?;
    w.render(
        1,
        &[RenderKey {
            page: 0,
            width: 300,
        }],
    );
    let WorkerEvent::Rendered { links, .. } =
        next(&w, |e| matches!(e, WorkerEvent::Rendered { id: 1, .. }))?
    else {
        unreachable!()
    };
    assert_eq!(
        links.len(),
        2,
        "a non-link annotation must not duplicate the following link"
    );
    assert!(links.iter().any(|l| matches!(&l.target,rustreader::reading::LinkTarget::Uri(url) if url=="https://example.invalid/reader")));
    assert_eq!(page(&w, 1, 1)?, ("RECEIVER-2".into(), vec![2]));
    let ids = snapshot(&w, None)?.page_ids;
    let mismatch = snapshot(
        &w,
        Some(EditAction::ReplacePages {
            targets: vec![1],
            path: b.clone(),
            range: "1-2".into(),
        }),
    )
    .unwrap_err();
    assert!(mismatch.to_string().contains("一一对应"));
    assert!(!snapshot(&w, None)?.dirty);
    let s = snapshot(
        &w,
        Some(EditAction::ReplacePages {
            targets: vec![1, 2],
            path: b,
            range: "2-3".into(),
        }),
    )?;
    assert_eq!(ids, s.page_ids);
    assert!(s.dirty && s.can_undo);
    assert!(s.impact.unwrap().contains("1 个指向未选页"));
    assert!(
        s.annotations
            .iter()
            .any(|a| a.page == 1 && a.comment == "DONOR-note-2")
    );
    assert_eq!(page(&w, 1, 1)?, ("DONOR-2".into(), vec![2]));
    assert_eq!(page(&w, 1, 2)?, ("DONOR-3".into(), vec![]));
    assert_eq!(page(&w, 1, 0)?.1, vec![2]);
    w.requests().outline(1);
    let WorkerEvent::Outline { entries, .. } =
        next(&w, |e| matches!(e, WorkerEvent::Outline { id: 1, .. }))?
    else {
        unreachable!()
    };
    assert_eq!(
        entries.iter().filter_map(|b| b.page).collect::<Vec<_>>(),
        [0, 2]
    );
    let s = snapshot(&w, Some(EditAction::Undo))?;
    assert!(!s.dirty && s.can_redo);
    assert_eq!(s.page_ids, ids);
    assert_eq!(page(&w, 1, 1)?.0, "RECEIVER-2");
    assert_eq!(page(&w, 1, 2)?.1, vec![0]);
    assert!(snapshot(&w, Some(EditAction::Redo))?.dirty);
    snapshot(
        &w,
        Some(EditAction::Add {
            page: 0,
            kind: AnnotationKind::Note,
            boxes: vec![[0.4, 0.4, 0.5, 0.5]],
            color: [240, 190, 60],
            comment: "UNSAVED-SPLIT-NOTE".into(),
        }),
    )?;
    for (folder, plan, expected) in [
        (
            "ranges",
            SplitPlan::Ranges("1,2-4".into()),
            vec![vec!["RECEIVER-1"], vec!["DONOR-2", "DONOR-3", "RECEIVER-4"]],
        ),
        (
            "chapters",
            SplitPlan::Bookmarks { max_depth: 0 },
            vec![vec!["RECEIVER-1", "DONOR-2"], vec!["DONOR-3", "RECEIVER-4"]],
        ),
    ] {
        let dir = root.join(folder);
        let result = split(&w, plan.clone(), &dir)?;
        assert_eq!(result.files, 2);
        assert!(result.removed_links > 0);
        assert!(result.removed_bookmarks > 0);
        let mut files: Vec<_> = fs::read_dir(&dir)?
            .map(|e| e.map(|x| x.path()))
            .collect::<std::io::Result<_>>()?;
        files.sort();
        assert_eq!(files.len(), 2);
        for (j, (f, contents)) in files.iter().zip(expected).enumerate() {
            let id = 2 + j as u64;
            open(&w, id, f)?;
            let doc = Document::load(f)?;
            assert_eq!(doc.get_pages().len(), contents.len());
            w.requests().page_labels(id);
            let WorkerEvent::PageLabels { result, .. } = next(
                &w,
                |e| matches!(e,WorkerEvent::PageLabels{id:i,..} if *i==id),
            )?
            else {
                unreachable!()
            };
            let start = if j == 0 {
                1
            } else if folder == "ranges" {
                2
            } else {
                3
            };
            assert_eq!(
                result?,
                (start..start + contents.len())
                    .map(|k| format!("RECEIVER-{k}"))
                    .collect::<Vec<_>>()
            );
            for (i, text) in contents.iter().enumerate() {
                let (actual, links) = page(&w, id, i)?;
                assert_eq!(&actual, text);
                assert!(links.iter().all(|p| *p < contents.len()));
            }
            if j == 0 {
                w.requests().prepare_edit(id);
                let WorkerEvent::EditReady { result, .. } = next(
                    &w,
                    |e| matches!(e,WorkerEvent::EditReady{id:i,..} if *i==id),
                )?
                else {
                    unreachable!()
                };
                assert!(
                    result?
                        .annotations
                        .iter()
                        .any(|a| a.comment == "UNSAVED-SPLIT-NOTE")
                );
            }
            w.requests().close(id);
        }
        assert!(
            split(&w, plan, &dir)
                .unwrap_err()
                .to_string()
                .contains("已存在")
        );
    }
    let dest = root.join("replacement.pdf");
    w.requests().save(
        1,
        SaveTarget::As {
            path: dest.clone(),
            expected: None,
        },
    );
    let WorkerEvent::Saved { result, .. } =
        next(&w, |e| matches!(e, WorkerEvent::Saved { id: 1, .. }))?
    else {
        unreachable!()
    };
    assert_eq!(result?, dest);
    assert_eq!(fs::read(&a)?, initial);
    open(&w, 10, &dest)?;
    let many = root.join("many.pdf");
    fixture(&many, "MANY", 64)?;
    open(&w, 11, &many)?;
    let pieces = SplitPlan::Ranges(
        (1..=64)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(","),
    );
    let never = root.join("cancelled-set");
    let job = w.requests().split(11, pieces, never.clone());
    assert!(matches!(
        job.events.recv_timeout(WAIT)?,
        SplitEvent::Progress { done: 1, total: 64 }
    ));
    // First completed segment is staged, not visible. A different tab's render
    // must run before completion of the set, or the following cancellation fails.
    assert_eq!(page(&w, 10, 0)?.0, "RECEIVER-1");
    job.cancel();
    loop {
        if let SplitEvent::Finished(r) = job.events.recv_timeout(WAIT)? {
            assert_eq!(r.unwrap_err(), rustreader::pdf::editing::parts::CANCELLED);
            break;
        }
    }
    assert!(!never.exists());
    assert!(!fs::read_dir(&root)?.flatten().any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with(".rustreader-split-")
    }));
    assert_eq!(page(&w, 10, 1)?, ("DONOR-2".into(), vec![2]));
    println!(
        "Range and bookmark splits, replacement, undo/redo, annotations and links verified: {}",
        root.display()
    );
    Ok(())
}
