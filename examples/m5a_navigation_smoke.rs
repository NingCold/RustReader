//! Validate author destinations through the real worker on the shared M5a fixture.
use rustreader::{
    model::RenderKey,
    pdf::worker::{OpenRequest, PdfWorker, WorkerEvent},
    reading::{DestinationView as V, FitAxis as A, LinkTarget},
};
use std::{error::Error, path::PathBuf, time::Duration};
fn next(
    w: &PdfWorker,
    accept: impl Fn(&WorkerEvent) -> bool,
) -> Result<WorkerEvent, Box<dyn Error>> {
    loop {
        let e = w.events.recv_timeout(Duration::from_secs(12))?;
        if let WorkerEvent::Unavailable(s)
        | WorkerEvent::OpenFailed { message: s, .. }
        | WorkerEvent::RenderFailed { message: s, .. } = &e
        {
            return Err(s.clone().into());
        }
        if accept(&e) {
            return Ok(e);
        }
    }
}
fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.002, "{a} != {b}");
}
fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".cache/m5a/input/navigation.pdf"));
    let worker = PdfWorker::start(eframe::egui::Context::default());
    worker.open(OpenRequest {
        id: 1,
        path: path.clone(),
        password: None,
    });
    next(&worker, |e| matches!(e, WorkerEvent::Opened { .. }))?;
    worker.requests().page_labels(1);
    let WorkerEvent::PageLabels { result, .. } = next(&worker, |e| {
        matches!(e, WorkerEvent::PageLabels { id: 1, .. })
    })?
    else {
        unreachable!()
    };
    assert_eq!(result?, ["i", "ii", "1", "2", "A-1"]);
    worker.requests().outline(1);
    let WorkerEvent::Outline { entries, .. } =
        next(&worker, |e| matches!(e, WorkerEvent::Outline { .. }))?
    else {
        unreachable!()
    };
    let xyz = entries
        .iter()
        .find(|e| e.page == Some(2))
        .and_then(|e| e.view)
        .ok_or("missing XYZ bookmark")?;
    let named = entries
        .iter()
        .find(|e| e.page == Some(3))
        .and_then(|e| e.view)
        .ok_or("missing named bookmark")?;
    let rect = entries
        .iter()
        .find(|e| e.page == Some(4))
        .and_then(|e| e.view)
        .ok_or("missing rotated crop bookmark")?;
    let V::Xyz {
        point: [Some(x), Some(y)],
        zoom: Some(z),
    } = xyz
    else {
        panic!("{xyz:?}")
    };
    near(x, 72. / 612.);
    near(y, (842. - 250.) / 842.);
    near(z, 1.5);
    let V::Fit {
        point: [None, Some(y)],
        axis: A::Width,
        ..
    } = named
    else {
        panic!("{named:?}")
    };
    near(y, (842. - 270.) / 842.);
    let V::Fit {
        bounds,
        axis: A::Both,
        ..
    } = rect
    else {
        panic!("{rect:?}")
    };
    for (v, expected) in bounds.into_iter().zip([
        (232. - 18.) / 806.,
        (144. - 24.) / 564.,
        (460. - 18.) / 806.,
        (380. - 24.) / 564.,
    ]) {
        near(v, expected);
    }
    worker.render(
        1,
        &[RenderKey {
            page: 0,
            width: 600,
        }],
    );
    let WorkerEvent::Rendered { links, .. } =
        next(&worker, |e| matches!(e, WorkerEvent::Rendered { .. }))?
    else {
        unreachable!()
    };
    assert!(
        links
            .iter()
            .any(|l| matches!(l.target,LinkTarget::Destination(2,v) if v==xyz))
    );
    assert!(
        links
            .iter()
            .any(|l| matches!(l.target,LinkTarget::Destination(3,v) if v==named))
    );
    println!(
        "Page labels [i, ii, 1, 2, A-1], direct XYZ, named FitH GoTo and cropped /Rotate 90 FitR resolved via PDFium: {xyz:?}; {named:?}; {rect:?}."
    );
    check_view_modes(&worker, &path)?;
    Ok(())
}

fn check_view_modes(w: &PdfWorker, source: &std::path::Path) -> Result<(), Box<dyn Error>> {
    use lopdf::{Document, Object, dictionary};
    let temp = tempfile::tempdir_in(".cache")?;
    let path = temp.path().join("destination-modes.pdf");
    let mut doc = Document::load(source)?;
    let pages = doc.get_pages();
    let (origin, target) = (pages[&1], pages[&3]);
    let modes = [
        ("XYZ", vec![Object::Null, 250.into(), Object::Null]),
        ("Fit", vec![]),
        ("FitH", vec![0.into()]),
        ("FitH", vec![Object::Null]),
        ("FitV", vec![65.into()]),
        ("FitB", vec![]),
        ("FitBH", vec![350.into()]),
        ("FitBV", vec![110.into()]),
        ("NoSuchView", vec![]),
        ("XYZ", vec![0.into(), 0.into(), 0.into()]),
    ];
    let mut links = vec![];
    for (i, (name, params)) in modes.into_iter().enumerate() {
        let mut dest = vec![target.into(), Object::Name(name.as_bytes().into())];
        dest.extend(params);
        let bottom = 50 + i as i64 * 30;
        let id = doc.add_object(dictionary! {"Subtype"=>"Link","Type"=>"Annot","Rect"=>vec![10.into(),bottom.into(),300.into(),(bottom+20).into()],"Dest"=>dest});
        links.push(Object::Reference(id));
    }
    doc.get_dictionary_mut(origin)?.set("Annots", links);
    doc.save(&path)?;
    w.open(OpenRequest {
        id: 2,
        path,
        password: None,
    });
    next(w, |e| matches!(e, WorkerEvent::Opened { id: 2, .. }))?;
    w.render(
        2,
        &[RenderKey {
            page: 0,
            width: 500,
        }],
    );
    let WorkerEvent::Rendered { links, .. } =
        next(w, |e| matches!(e, WorkerEvent::Rendered { id: 2, .. }))?
    else {
        unreachable!()
    };
    assert!(matches!(
        links[0].target,
        LinkTarget::Destination(
            2,
            V::Xyz {
                point: [None, Some(_)],
                zoom: None
            }
        )
    ));
    assert!(matches!(
        links[1].target,
        LinkTarget::Destination(
            2,
            V::Fit {
                axis: A::Both,
                bounds: [0., 0., 1., 1.],
                ..
            }
        )
    ));
    assert!(matches!(
        links[4].target,
        LinkTarget::Destination(
            2,
            V::Fit {
                axis: A::Height,
                point: [Some(_), None],
                ..
            }
        )
    ));
    assert!(
        matches!(links[5].target,LinkTarget::Destination(2,V::Fit{axis:A::Both,bounds,..}) if bounds[2]-bounds[0] < 0.95)
    );
    assert!(matches!(
        links[6].target,
        LinkTarget::Destination(2, V::Fit { axis: A::Width, .. })
    ));
    assert!(matches!(
        links[7].target,
        LinkTarget::Destination(
            2,
            V::Fit {
                axis: A::Height,
                ..
            }
        )
    ));
    assert!(matches!(links[8].target, LinkTarget::Page(2)));
    for link in &links[2..=3] {
        assert!(matches!(
            link.target,
            LinkTarget::Destination(
                2,
                V::Fit {
                    axis: A::Width,
                    point: [None, None],
                    ..
                }
            )
        ));
    }
    let LinkTarget::Destination(
        2,
        V::Xyz {
            point: [Some(x), Some(y)],
            zoom: None,
        },
    ) = links[9].target
    else {
        panic!("XYZ with explicit zero coordinates must not retain the old location")
    };
    near(x, 0.);
    near(y, 1.);
    println!(
        "Fit/FitV/FitB/FitBH/FitBV, unknown view page fallback, XYZ explicit zero vs null and conservative single-axis Fit null/zero all passed."
    );
    Ok(())
}
