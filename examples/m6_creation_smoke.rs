//! Real creation worker regression. Uses generated M1 fixtures only, writes a new directory.
use image::{ExtendedColorType, ImageEncoder};
use rustreader::pdf::{
    creation::{CreationSource as S, Reply},
    worker::PdfWorker,
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
fn wait<T>(r: Reply<T>) -> Result<T> {
    Ok(r.recv_timeout(Duration::from_secs(60))??)
}
fn pdf(path: &Path, pages: &str) -> S {
    S::Pdf {
        path: path.to_owned(),
        range: pages.into(),
    }
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let source = args
        .next()
        .ok_or("Pass generated M1 fixture directory, then a new output directory")?;
    let out = args.next().ok_or("Pass new output directory")?;
    let labeled_source = args.next();
    fs::create_dir(&out)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    let r = w.requests();
    let png = out.join("alpha.png");
    image::RgbaImage::from_fn(100, 60, |x, _| {
        if x < 50 {
            image::Rgba([180, 20, 40, 255])
        } else {
            image::Rgba([40, 70, 10, 0])
        }
    })
    .save(&png)?;
    let jpeg = out.join("orientation6.jpg");
    let mut enc =
        image::codecs::jpeg::JpegEncoder::new_with_quality(fs::File::create_new(&jpeg)?, 95);
    enc.set_exif_metadata(vec![
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
    ])?;
    let jpg = image::RgbImage::from_fn(80, 40, |x, _| {
        if x < 40 {
            image::Rgb([20, 175, 40])
        } else {
            image::Rgb([25, 30, 180])
        }
    });
    enc.write_image(jpg.as_raw(), 80, 40, ExtendedColorType::Rgb8)?;
    let clip = S::Clipboard {
        width: 48,
        height: 32,
        rgba: Arc::from([30u8, 120, 220, 255].repeat(48 * 32)),
    };
    let donor = source.join("中文兼容样本.pdf");
    let original = source.join("structures.pdf");
    let p = wait(r.prepare_creation(vec![
        S::Blank {
            width_pt: 144.,
            height_pt: 180.,
        },
        pdf(&original, "1,3"),
        S::Image { path: png.clone() },
        pdf(&donor, "1-2"),
        clip.clone(),
        S::Image { path: jpeg },
    ]))?;
    assert_eq!(p.source_counts, [1, 6, 1, 6, 1, 1]);
    assert_eq!(
        p.pages
            .iter()
            .map(|s| (s.source, s.source_page))
            .collect::<Vec<_>>(),
        [
            (0, 0),
            (1, 0),
            (1, 2),
            (2, 0),
            (3, 0),
            (3, 1),
            (4, 0),
            (5, 0)
        ]
    );
    assert!(p.notices.iter().any(|s| s.contains("未选页")));
    assert!(p.notices.iter().any(|s| s.contains("不合并来源目录")));
    assert_eq!((p.pages[7].width_pt, p.pages[7].height_pt), (30., 60.));
    for i in 0..p.pages.len() {
        let t = wait(r.creation_thumbnail(&p, i))?;
        assert_eq!(*t.size.iter().max().unwrap(), 540);
        let rgb = t
            .pixels
            .iter()
            .flat_map(|c| [c.r(), c.g(), c.b()])
            .collect::<Vec<_>>();
        image::save_buffer(
            out.join(format!("thumbnail-{}.png", i + 1)),
            &rgb,
            t.size[0] as u32,
            t.size[1] as u32,
            ExtendedColorType::Rgb8,
        )?;
        if i == 0 {
            assert!(rgb.iter().all(|b| *b == 255))
        }
        if i == 6 {
            assert_eq!(
                t.pixels[t.size[0] * (t.size[1] / 2) + t.size[0] / 2].to_array(),
                [30, 120, 220, 255]
            );
        }
    }
    let altered = out.join("mutable-source.png");
    fs::copy(&png, &altered)?;
    let immutable = wait(r.prepare_creation(vec![S::Image {
        path: altered.clone(),
    }]))?;
    fs::write(&altered, b"new contents after preview")?;
    wait(r.publish_creation(&immutable, out.join("snapshot.pdf")))?;
    let output = out.join("assembled.pdf");
    assert_eq!(wait(r.publish_creation(&p, output.clone()))?, output);
    assert!(wait(r.publish_creation(&p, output.clone())).is_err());
    let keep = out.join("existing.pdf");
    fs::write(&keep, b"sentinel")?;
    assert!(wait(r.publish_creation(&p, keep.clone())).is_err());
    assert_eq!(fs::read(keep)?, b"sentinel");
    if let Some(labeled) = labeled_source {
        let mixed = wait(r.prepare_creation(vec![
            S::Blank {
                width_pt: 72.,
                height_pt: 72.,
            },
            pdf(&donor, "5"),
            pdf(&labeled, "2,5"),
        ]))?;
        assert_eq!(mixed.pages.len(), 4);
        wait(r.publish_creation(&mixed, out.join("mixed-labels.pdf")))?;
    }
    // A donor with no explicit /Rotate or /CropBox must not inherit the
    // recipient's settings when its page is attached to the recipient tree.
    let mut rotated = lopdf::Document::load(&original)?;
    let root = rotated.catalog()?.get(b"Pages")?.as_reference()?;
    let tree = rotated.get_dictionary_mut(root)?;
    tree.set("Rotate", 90);
    tree.set("CropBox", vec![0.into(), 0.into(), 100.into(), 120.into()]);
    tree.set("Resources", lopdf::dictionary! {"OwnerKey" => "BaseOnly"});
    let inherited_source = out.join("base-inherited.pdf");
    rotated.save(&inherited_source)?;
    let mixed = wait(r.prepare_creation(vec![
        pdf(&inherited_source, "1"),
        S::Blank {
            width_pt: 144.,
            height_pt: 180.,
        },
    ]))?;
    assert_eq!(
        (mixed.pages[1].width_pt, mixed.pages[1].height_pt),
        (144., 180.)
    );
    wait(r.publish_creation(&mixed, out.join("inherited-geometry.pdf")))?;
    let one = wait(r.prepare_creation(vec![clip]))?;
    wait(r.publish_creation(&one, out.join("clipboard.pdf")))?;
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let cancelled =
        wait(r.prepare_creation_cancellable(vec![pdf(&original, "")], stopped)).unwrap_err();
    assert!(cancelled.to_string().contains("已取消"));
    assert!(wait(r.prepare_creation(vec![])).is_err());
    assert!(wait(r.prepare_creation(vec![pdf(&donor, "999")])).is_err());
    for name in ["encrypted.pdf", "empty-password.pdf", "signed.pdf"] {
        assert!(
            wait(r.prepare_creation(vec![pdf(&source.join(name), "")])).is_err(),
            "{name}"
        );
    }
    for name in ["tagged.pdf", "form.pdf"] {
        assert!(
            wait(r.prepare_creation(vec![pdf(&donor, "1"), pdf(&source.join(name), "1")])).is_err(),
            "{name}"
        );
    }
    assert!(
        wait(r.prepare_creation(vec![S::Clipboard {
            width: 4,
            height: 4,
            rgba: Arc::from([1u8; 3])
        }]))
        .is_err()
    );
    println!(
        "PASS: {} final pages; real thumbnails, immutable preview, first PDF catalog, source ranges, rotated EXIF JPEG, alpha/clipboard, no overwrite, signed/protected and unsafe donors refused.",
        p.pages.len()
    );
    println!("Notices: {:?}", p.notices);
    Ok(())
}
