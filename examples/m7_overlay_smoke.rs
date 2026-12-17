//! Four rotated/cropped pages, shared resources and an old clipping path. No private inputs.
use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use rustreader::{
    editing::{
        EditAction, SaveTarget,
        overlay::{OverlayContent as C, Placement},
    },
    pdf::{self, editing::session::EditSession},
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn input(path: &Path) -> Result<()> {
    let mut d = Document::with_version("1.3");
    let root = d.new_object_id();
    let dummy = d.add_object(Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Form",
        "BBox"=>vec![0.into(),0.into(),5.into(),5.into()],"Resources"=>dictionary!{}},
        Vec::new(),
    ));
    let resources = d.add_object(dictionary! {"XObject"=>dictionary!{"RRFill1"=>dummy}});
    let mut kids = Vec::new();
    // The final clip is deliberate: unisolated additions would disappear entirely.
    let body = d.add_object(Stream::new(
        dictionary! {},
        b"0.8 0.9 0.84 rg 0 0 440 560 re f  0 0 2 2 re W n".to_vec(),
    ));
    let original = d.add_object(vec![Object::Reference(body)]);
    for rot in [0, 90, 180, 270] {
        let id = d.add_object(
            dictionary! {"Type"=>"Page","Parent"=>root,"Rotate"=>rot,"Contents"=>original,
            "CropBox"=>vec![31.into(),47.into(),371.into(),451.into()]},
        );
        kids.push(Object::Reference(id));
    }
    d.objects.insert(
        root,
        dictionary! {"Type"=>"Pages","Kids"=>kids,"Count"=>4,"Resources"=>resources,
        "MediaBox"=>vec![0.into(),0.into(),440.into(),560.into()]}
        .into(),
    );
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    d.trailer.set("Root", cat);
    d.save(path)?;
    Ok(())
}
fn transparent_image(dir: &Path) -> Result<C> {
    // An ephemeral original: later save, reopen and print raster cannot look it up.
    let temp = tempfile::tempdir_in(dir)?;
    let mut im = image::RgbaImage::new(90, 30);
    for (x, _, p) in im.enumerate_pixels_mut() {
        *p = image::Rgba([
            220,
            30,
            110,
            if x < 30 {
                0
            } else if x < 60 {
                128
            } else {
                255
            },
        ]);
    }
    let path = temp.path().join("signature.png");
    im.save(&path)?;
    let img = image::open(&path)?.into_rgba8();
    Ok(C::Image {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw().into(),
        signature: true,
    })
}
fn main() -> Result<()> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("new output directory required")?,
    );
    fs::create_dir(&dir)?;
    if let Some(fixtures) = std::env::args_os().nth(2) {
        return check_interactive_forms(&dir, Path::new(&fixtures));
    }
    let path = dir.join("input.pdf");
    input(&path)?;
    let original = fs::read(&path)?;
    let pdfium = Pdfium::new(Pdfium::bind_to_library(pdf::runtime_path()?)?);
    let mut doc = pdfium.load_pdf_from_file(&path, None)?;
    let mut s = EditSession::load(&path)?;
    let image = transparent_image(&dir)?;
    for i in 0..4 {
        let actions = [
            (
                [0.10, 0.08, 0.82, 0.19],
                C::Text(format!("签收人：张三 · {}", i + 1)),
            ),
            ([0.10, 0.32, 0.70, 0.59], image.clone()),
            ([0.12, 0.70, 0.24, 0.84], C::Check),
            (
                [0.38, 0.72, 0.88, 0.89],
                C::Ink {
                    aspect: 3.2,
                    strokes: vec![
                        vec![
                            [0.03, 0.8],
                            [0.2, 0.14],
                            [0.32, 0.7],
                            [0.52, 0.32],
                            [0.75, 0.52],
                            [0.95, 0.4],
                        ],
                        vec![[0.22, 0.85], [0.86, 0.75]],
                    ],
                },
            ),
        ];
        for (bounds, content) in actions {
            doc = s
                .apply(
                    &pdfium,
                    &doc,
                    EditAction::PlaceOverlay(Placement {
                        page: i,
                        bounds,
                        content,
                    }),
                )?
                .0;
        }
    }
    // An ordinary opaque image (not a signature), then undo and redo.
    let photo = C::Image {
        width: 2,
        height: 1,
        rgba: vec![20, 120, 230, 255, 20, 120, 230, 255].into(),
        signature: false,
    };
    doc = s
        .apply(
            &pdfium,
            &doc,
            EditAction::PlaceOverlay(Placement {
                page: 0,
                bounds: [0.75, 0.32, 0.95, 0.52],
                content: photo,
            }),
        )?
        .0;
    let count = |s: &EditSession| -> Result<usize> {
        let d = Document::load_mem(&s.bytes()?)?;
        let p = d.get_pages()[&1];
        let r = d.get_dictionary(p)?.get(b"Resources")?.as_dict()?;
        Ok(r.get(b"XObject")?.as_dict()?.len())
    };
    let n = count(&s)?;
    doc = s.apply(&pdfium, &doc, EditAction::Undo)?.0;
    assert_eq!(count(&s)?, n - 1);
    doc = s.apply(&pdfium, &doc, EditAction::Redo)?.0;
    assert_eq!(count(&s)?, n);
    assert!(
        s.apply(
            &pdfium,
            &doc,
            EditAction::PlaceOverlay(Placement {
                page: 2,
                bounds: [0.5, 0.8, 0.4, 0.9],
                content: C::Check
            })
        )
        .is_err()
    );
    let out = dir.join("filled.pdf");
    s.save(
        &pdfium,
        SaveTarget::As {
            path: out.clone(),
            expected: None,
        },
    )?;
    drop(doc);
    let reopened = pdfium.load_pdf_from_file(&out, None)?;
    for (i, page) in reopened.pages().iter().enumerate() {
        assert!(
            page.text()?.all().contains("张三"),
            "Chinese text is not extractable on {i}"
        );
        let bmp = page.render_with_config(
            &PdfRenderConfig::new()
                .set_target_width(700)
                .render_annotations(false),
        )?;
        let (w, h) = (bmp.width() as u32, bmp.height() as u32);
        let pixels = bmp.as_rgba_bytes();
        let img = image::RgbaImage::from_raw(w, h, pixels).unwrap();
        let file = dir.join(format!("paper-{i}.png"));
        img.save(&file)?;
        let bg = img
            .get_pixel((w as f32 * 0.08) as u32, (h as f32 * 0.28) as u32)
            .0;
        let ink_width = (w as f32 * 0.60).min(h as f32 * 0.27 * 3.);
        let color = |f: f32| {
            img.get_pixel(
                (w as f32 * 0.10 + ink_width * f) as u32,
                (h as f32 * 0.32 + ink_width / 6.) as u32,
            )
            .0
        };
        for (f, a) in [(0.16, 0.), (0.5, 128. / 255.), (0.84, 1.)] {
            let pix = color(f);
            for k in 0..3 {
                let expected = f32::from(bg[k]) * (1. - a) + [220., 30., 110.][k] * a;
                assert!(
                    (f32::from(pix[k]) - expected).abs() < 4.,
                    "page {i}, alpha {a}, {pix:?} / {expected}, bg {bg:?}"
                );
            }
        }
        for bounds in [
            [0.1, 0.08, 0.84, 0.22],
            [0.11, 0.69, 0.25, 0.86],
            [0.37, 0.71, 0.90, 0.91],
        ] {
            let mut dark = 0;
            for y in (h as f32 * bounds[1]) as u32..(h as f32 * bounds[3]) as u32 {
                for x in (w as f32 * bounds[0]) as u32..(w as f32 * bounds[2]) as u32 {
                    if img.get_pixel(x, y)[0] < 90 {
                        dark += 1;
                    }
                }
            }
            assert!(
                dark > 14,
                "page {i}, expected ink at {bounds:?}, got {dark}"
            );
        }
        if i == 0 {
            let q = img.get_pixel((w as f32 * 0.8) as u32, (h as f32 * 0.34) as u32);
            assert!(q[2] > 200 && q[0] < 40);
        }
    }
    let graph = Document::load(out)?;
    let pages = graph.get_pages();
    for p in pages.values() {
        let page = graph.get_dictionary(*p)?;
        assert!(!page.has(b"Annots"));
        let r = page.get(b"Resources")?.as_dict()?;
        assert!(r.get(b"XObject")?.as_dict()?.has(b"RRFill1"));
    }
    let shared = graph
        .get_dictionary(
            graph
                .get_dictionary(pages[&1])?
                .get(b"Parent")?
                .as_reference()?,
        )?
        .get(b"Resources")?
        .as_reference()?;
    assert_eq!(
        graph
            .get_dictionary(shared)?
            .get(b"XObject")?
            .as_dict()?
            .len(),
        1
    );
    assert!(!graph.catalog()?.has(b"AcroForm"));
    assert_eq!(fs::read(path)?, original);
    println!(
        "PASS: printable content across 0/90/180/270° crops, Chinese text, image transparency, strokes, undo/redo, inherited resources and original protected."
    );
    Ok(())
}

fn check_interactive_forms(out: &Path, fixtures: &Path) -> Result<()> {
    let pdfium = Pdfium::new(Pdfium::bind_to_library(pdf::runtime_path()?)?);
    let signature = || {
        EditAction::PlaceOverlay(Placement {
            page: 0,
            bounds: [0.15, 0.84, 0.57, 0.97],
            content: C::Ink {
                aspect: 3.,
                strokes: vec![vec![
                    [0.04, 0.8],
                    [0.14, 0.2],
                    [0.34, 0.7],
                    [0.6, 0.35],
                    [0.97, 0.6],
                ]],
            },
        })
    };
    let path = fixtures.join("interactive.pdf");
    let original = Document::load(&path)?;
    let mut s = EditSession::load(&path)?;
    let native = pdfium.load_pdf_from_file(&path, None)?;
    let fields = |s: &EditSession, n: &PdfDocument<'_>| -> Result<Vec<_>> {
        let f = s.snapshot(n, None)?.forms;
        assert_eq!(f.restriction, None);
        Ok(f.fields
            .into_iter()
            .map(|v| (v.id, v.name, v.value, v.pages))
            .collect())
    };
    let before = fields(&s, &native)?;
    assert!(!before.is_empty());
    let (placed, _) = s.apply(&pdfium, &native, signature())?;
    assert_eq!(before, fields(&s, &placed)?);
    let target = out.join("visually-signed-form.pdf");
    s.save(
        &pdfium,
        SaveTarget::As {
            path: target.clone(),
            expected: None,
        },
    )?;
    let saved = Document::load(&target)?;
    let acro = original.catalog()?.get(b"AcroForm")?;
    assert_eq!(acro, saved.catalog()?.get(b"AcroForm")?);
    assert_eq!(original.dereference(acro)?.1, saved.dereference(acro)?.1);
    for (id, _, _, _) in &before {
        assert_eq!(original.get_dictionary(*id)?, saved.get_dictionary(*id)?);
    }
    for (n, p) in original.get_pages() {
        let a = original.get_dictionary(p)?.get(b"Annots").ok();
        let after = saved
            .get_dictionary(saved.get_pages()[&n])?
            .get(b"Annots")
            .ok();
        assert_eq!(a, after);
        if let Some(v) = a {
            for o in original.dereference(v)?.1.as_array()? {
                assert_eq!(original.dereference(o)?.1, saved.dereference(o)?.1);
            }
        }
    }
    let reopened = pdfium.load_pdf_from_file(&target, None)?;
    assert_eq!(before, fields(&EditSession::load(&target)?, &reopened)?);
    let raster = |d: &PdfDocument<'_>| -> Result<Vec<u8>> {
        Ok(d.pages()
            .get(0)?
            .render_with_config(
                &PdfRenderConfig::new()
                    .set_target_width(720)
                    .render_annotations(true),
            )?
            .as_rgba_bytes())
    };
    let diff = raster(&native)?
        .as_chunks::<4>()
        .0
        .iter()
        .zip(raster(&reopened)?.as_chunks::<4>().0)
        .filter(|(a, b)| a != b)
        .count();
    assert!(diff > 100, "visual signature is absent after reopening");
    for name in ["xfa.pdf", "dynamic.pdf", "script.pdf"] {
        let p = fixtures.join(name);
        let n = pdfium.load_pdf_from_file(&p, None)?;
        let mut protected = EditSession::load(&p)?;
        assert!(
            protected.apply(&pdfium, &n, signature()).is_err(),
            "{name} accepted"
        );
        assert!(
            !protected.snapshot(&n, None)?.dirty,
            "{name} dirty after refusal"
        );
    }
    println!(
        "PASS: visually signed ordinary AcroForm retains {} field values and widget dictionaries; XFA/dynamic/script refused; {diff} raster pixels changed.",
        before.len()
    );
    Ok(())
}
