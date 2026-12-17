//! M5b real PDF worker proof. All files are generated test material; no printer is used.
use rustreader::{
    editing::{AnnotationKind, EditAction},
    pdf::{
        output::{
            CANCELLED, ImageFormat as F, OutputEvent as E, OutputHandle, OutputKind as K,
            OutputRequest, OutputResult as R,
        },
        worker::{OpenRequest, PdfRequests, PdfWorker, WorkerEvent},
    },
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
fn open(w: &PdfWorker, id: u64, path: PathBuf, password: Option<&str>) -> Result<bool> {
    w.open(OpenRequest {
        id,
        path,
        password: password.map(String::from),
    });
    loop {
        match w.events.recv_timeout(Duration::from_secs(30))? {
            WorkerEvent::Opened {
                id: n,
                copy_allowed,
                ..
            } if n == id => return Ok(copy_allowed),
            WorkerEvent::OpenFailed { message, .. } | WorkerEvent::Unavailable(message) => {
                return Err(message.into());
            }
            _ => {}
        }
    }
}
fn result(h: &OutputHandle) -> Result<R> {
    loop {
        match h.events.recv_timeout(Duration::from_secs(60))? {
            E::Finished(r) => return r.map_err(Into::into),
            E::Progress { done, total } => assert!((1..=total).contains(&done)),
        }
    }
}
fn run(r: &PdfRequests, id: u64, pages: &[usize], kind: K) -> Result<R> {
    result(&r.output(
        id,
        OutputRequest {
            pages: pages.to_vec(),
            kind,
        },
    ))
}
fn images(p: PathBuf, format: F, annot: bool, dpi: u16) -> K {
    K::Images {
        directory: p,
        format,
        annotations: annot,
        dpi,
    }
}
fn print(dpi: u16, annotations: bool) -> K {
    K::Print { dpi, annotations }
}
fn colored(path: &Path, predicate: impl Fn([u8; 3]) -> bool) -> Result<usize> {
    Ok(image::open(path)?
        .into_rgb8()
        .pixels()
        .filter(|p| predicate(p.0))
        .count())
}
fn widget_fixture(path: &Path) -> Result<()> {
    use lopdf::{Document, Object, Stream, dictionary};
    let mut d = Document::with_version("1.7");
    let root = d.new_object_id();
    let page = d.new_object_id();
    let font =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let mut annots = Vec::<Object>::new();
    let make_ap = |d: &mut Document, content: &[u8], w: i64, h: i64| {
        d.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),w.into(),h.into()],"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}}, content.to_vec()))
    };
    let widget_ap = make_ap(
        &mut d,
        b"0 1 1 rg 0 0 100 30 re f BT /F1 12 Tf 0 g 5 9 Td (FieldValue) Tj ET",
        100,
        30,
    );
    let widget=d.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Widget","P"=>page,"FT"=>"Tx","T"=>Object::string_literal("Field"),"V"=>Object::string_literal("FieldValue"),"DA"=>Object::string_literal("/F1 12 Tf 0 g"),"Rect"=>vec![20.into(),20.into(),120.into(),50.into()],"F"=>4,"AP"=>dictionary!{"N"=>widget_ap}});
    annots.push(widget.into());
    for (flags, y, stream) in [
        (0, 70, b"1 0 1 rg 0 0 30 20 re f".as_slice()),
        (36, 100, b"0 1 0 rg 0 0 30 20 re f".as_slice()),
    ] {
        let ap = make_ap(&mut d, stream, 30, 20);
        let id=d.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Square","P"=>page,"Rect"=>vec![20.into(),y.into(),50.into(),(y+20).into()],"F"=>flags,"AP"=>dictionary!{"N"=>ap}});
        annots.push(id.into());
    }
    let contents = d.add_object(Stream::new(
        dictionary! {},
        b"1 g 0 0 144 144 re f".to_vec(),
    ));
    d.objects.insert(page,dictionary!{"Type"=>"Page","Parent"=>root,"MediaBox"=>vec![0.into(),0.into(),144.into(),144.into()],"Resources"=>dictionary!{},"Annots"=>annots,"Contents"=>contents}.into());
    d.objects.insert(
        root,
        dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![page.into()]}.into(),
    );
    let catalog=d.add_object(dictionary!{"Type"=>"Catalog","Pages"=>root,"AcroForm"=>dictionary!{"Fields"=>vec![widget.into()],"DR"=>dictionary!{"Font"=>dictionary!{"F1"=>font}},"DA"=>Object::string_literal("/F1 12 Tf 0 g")}});
    d.trailer.set("Root", catalog);
    d.save_to(&mut fs::File::create_new(path)?)?;
    Ok(())
}
fn permissions(w: &PdfWorker, r: &PdfRequests, input: &Path, out: &Path) -> Result<()> {
    for (id, name, can_print, can_extract) in [
        (2, "print-only", true, false),
        (3, "extract-only", false, true),
        (4, "no-output", false, false),
        (7, "accessibility-only", false, false),
    ] {
        assert_eq!(
            open(w, id, input.join(format!("{name}.pdf")), Some("reader"))?,
            can_extract
        );
        r.copy_all(id);
        loop {
            if let WorkerEvent::Copied { id: n, result, .. } =
                w.events.recv_timeout(Duration::from_secs(30))?
                && n == id
            {
                assert_eq!(result.is_ok(), can_extract, "{name} copy {result:?}");
                break;
            }
        }
        let raster = run(r, id, &[0], print(300, true));
        assert_eq!(raster.is_ok(), can_print, "{name} print {raster:?}");
        if let Ok(R::Print(p)) = raster {
            assert_eq!(p.dpi, 150);
            assert_eq!(
                image::image_dimensions(&p.pages[0].file)?.0,
                (p.pages[0].width_pt * 150. / 72.).round() as u32
            );
        }
        for k in [
            images(out.join(format!("{name}-images")), F::Png, true, 72),
            K::Text {
                path: out.join(format!("{name}.txt")),
            },
        ] {
            let res = run(r, id, &[0], k);
            assert_eq!(res.is_ok(), can_extract, "{name} extraction {res:?}");
            if !can_extract {
                assert!(res.unwrap_err().to_string().contains("权限"));
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let input = args
        .next()
        .unwrap_or_else(|| ".cache/m5b/permissions".into());
    let out = args.next().ok_or("Pass a new output directory")?;
    fs::create_dir(&out)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    let r = w.requests();
    permissions(&w, &r, &input, &out)?;
    if args.next().as_deref() == Some(Path::new("--permissions-only")) {
        println!("PASS: real copy, print, PNG and TXT respect all four permission combinations.");
        return Ok(());
    }
    open(&w, 1, input.join("press-proof.pdf"), None)?;
    let selected = [0, 2];
    run(&r, 1, &selected, images(out.join("png"), F::Png, true, 144))?;
    run(
        &r,
        1,
        &selected,
        images(out.join("jpeg"), F::Jpeg, false, 150),
    )?;
    let R::Print(prepared) = run(&r, 1, &selected, print(144, true))? else {
        panic!()
    };
    assert_eq!(
        prepared.pages.iter().map(|p| p.page).collect::<Vec<_>>(),
        selected
    );
    for p in &prepared.pages {
        assert_eq!(
            image::image_dimensions(&p.file)?,
            (
                (p.width_pt * 2.).round() as u32,
                (p.height_pt * 2.).round() as u32
            )
        );
        fs::copy(&p.file, out.join(format!("prepared-{}.png", p.page + 1)))?;
    }
    let temp = prepared.pages[0].file.parent().unwrap().to_owned();
    drop(prepared);
    assert!(!temp.exists());
    assert_eq!(fs::read_dir(out.join("png"))?.count(), 2);
    open(
        &w,
        5,
        PathBuf::from(".cache/m1-fixed/input/中文兼容样本.pdf"),
        None,
    )?;
    let text = out.join("正文.txt");
    let R::Files { without_text, .. } = run(&r, 5, &[0, 4, 5], K::Text { path: text.clone() })?
    else {
        panic!()
    };
    assert_eq!(without_text, 1);
    let read = fs::read_to_string(&text)?;
    let sections = read.split('\x0c').collect::<Vec<_>>();
    assert_eq!(sections.len(), 3);
    assert!(sections[0].contains("English selection: RustReader"));
    assert!(sections[1].trim().is_empty());
    assert!(sections[2].contains("English mixed text"));
    let empty = out.join("scan.txt");
    assert!(
        run(
            &r,
            5,
            &[4],
            K::Text {
                path: empty.clone()
            }
        )
        .is_err()
    );
    assert!(!empty.exists());
    assert!(run(&r, 5, &[0], K::Text { path: text.clone() }).is_err());
    assert_eq!(fs::read_to_string(text)?, read);
    r.edit(
        5,
        EditAction::Add {
            page: 0,
            kind: AnnotationKind::Note,
            boxes: vec![[0.74, 0.4, 0.85, 0.48]],
            color: [10, 240, 40],
            comment: "尚未保存的工作副本".into(),
        },
    );
    loop {
        if let WorkerEvent::EditReady {
            result, changed, ..
        } = w.events.recv_timeout(Duration::from_secs(30))?
        {
            assert!(result?.dirty && changed);
            break;
        }
    }
    for (name, enabled) in [("unsaved-on", true), ("unsaved-off", false)] {
        run(&r, 5, &[0], images(out.join(name), F::Png, enabled, 72))?;
    }
    let green = |[r, g, b]: [u8; 3]| r < 35 && g > 220 && (25..=55).contains(&b);
    assert!(colored(&out.join("unsaved-on/page-0001.png"), green)? > 80);
    assert_eq!(colored(&out.join("unsaved-off/page-0001.png"), green)?, 0);
    let form = out.join("form-and-intent.pdf");
    widget_fixture(&form)?;
    open(&w, 6, form, None)?;
    for (name, printing, annotations) in [
        ("screen-all", false, true),
        ("print-all", true, true),
        ("print-no-annotations", true, false),
    ] {
        let file = if printing {
            let R::Print(p) = run(&r, 6, &[0], print(72, annotations))? else {
                panic!()
            };
            let f = out.join(format!("{name}.png"));
            fs::copy(&p.pages[0].file, &f)?;
            f
        } else {
            run(&r, 6, &[0], images(out.join(name), F::Png, annotations, 72))?;
            out.join(name).join("page-0001.png")
        };
        let magenta = colored(&file, |[r, g, b]| r > 240 && b > 240 && g < 15)?;
        let lime = colored(&file, |[r, g, b]| g > 240 && r < 15 && b < 15)?;
        let cyan = colored(&file, |[r, g, b]| g > 240 && b > 240 && r < 15)?;
        println!("{name}: screen-only={magenta}, print-only={lime}, widget={cyan}");
        assert_eq!(magenta > 200, !printing && annotations);
        assert_eq!(lime > 200, printing && annotations);
        assert!(cyan > 500, "filled form field must stay visible");
    }
    let cancel = out.join("cancelled");
    let h = r.output(
        5,
        OutputRequest {
            pages: (0..6).collect(),
            kind: images(cancel.clone(), F::Png, true, 144),
        },
    );
    assert!(matches!(
        h.events.recv_timeout(Duration::from_secs(30))?,
        E::Progress { done: 1, .. }
    ));
    h.cancel();
    assert_eq!(result(&h).unwrap_err().to_string(), CANCELLED);
    assert!(!cancel.exists());
    let race = out.join("appeared");
    let h = r.output(
        5,
        OutputRequest {
            pages: vec![0, 1, 2],
            kind: images(race.clone(), F::Png, true, 150),
        },
    );
    assert!(matches!(
        h.events.recv_timeout(Duration::from_secs(30))?,
        E::Progress { done: 1, .. }
    ));
    fs::create_dir(&race)?;
    fs::write(race.join("keep.txt"), "keep")?;
    assert!(result(&h).is_err());
    assert_eq!(fs::read_dir(race)?.count(), 1);
    let changed = out.join("stale");
    let h = r.output(
        5,
        OutputRequest {
            pages: vec![0, 1, 2],
            kind: images(changed.clone(), F::Png, true, 150),
        },
    );
    assert!(matches!(
        h.events.recv_timeout(Duration::from_secs(30))?,
        E::Progress { done: 1, .. }
    ));
    r.edit(5, EditAction::Undo);
    assert!(result(&h).unwrap_err().to_string().contains("变更"));
    assert!(!changed.exists());
    assert!(!fs::read_dir(&out)?.any(|e| e.is_ok_and(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with(".rustreader-output-")
    })));
    println!(
        "PASS: range and density; source dimensions; low/no print & extraction; live edits; form & annotation print intent; scan/text; cancellation; no clobber; revision conflict."
    );
    Ok(())
}
