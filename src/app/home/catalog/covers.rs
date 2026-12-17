use super::*;
use crate::pdf::worker::PdfWorker;
use lopdf::{
    Document, EncryptionState, EncryptionVersion, Object, Permissions, Stream, dictionary,
};

#[test]
fn txt_skips_cover_io_and_the_pdf_backlog_is_bounded() {
    let ctx = egui::Context::default();
    let pdf = PdfRequests::detached();
    let mut covers = Covers::default();
    covers.poll(&ctx, pdf.clone());
    assert!(covers.get(Path::new("手记.txt"), &ctx).is_none());
    assert!(covers.pending.is_empty());
    let first = pdf.cover("old.pdf".into());
    let _second = pdf.cover("next.pdf".into());
    let _third = pdf.cover("last.pdf".into());
    assert!(matches!(
        first.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
}

fn sample(path: &Path, first: &[u8], protected: bool) {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let mut kids = Vec::new();
    for paint in [first, b"0 1 0 rg 0 0 600 800 re f"] {
        let contents = doc.add_object(Stream::new(dictionary! {}, paint.to_vec()));
        let id = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages,
            "MediaBox" => vec![0.into(),0.into(),600.into(),800.into()],
            "Resources" => dictionary! {}, "Contents" => contents
        });
        kids.push(Object::Reference(id));
    }
    doc.objects.insert(
        pages,
        dictionary! {"Type" => "Pages", "Count" => 2, "Kids" => kids}.into(),
    );
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
    doc.trailer.set("Root", catalog);
    if protected {
        // A PDF can open without a password and still have restrictions.
        doc.trailer
            .set("ID", vec![Object::string_literal("0123456789abcdef"); 2]);
        let state = EncryptionState::try_from(EncryptionVersion::V2 {
            document: &doc,
            owner_password: "owner",
            user_password: "",
            key_length: 128,
            permissions: Permissions::empty(),
        })
        .unwrap();
        doc.encrypt(&state).unwrap();
    }
    doc.save(path).unwrap();
}

#[test]
#[ignore = "requires PDFium 8125; runs a dedicated worker in an isolated process"]
fn pdf_covers_use_only_page_one_and_follow_replaced_files() {
    if std::env::var_os("RR_COVER_TEST_CHILD").is_none() {
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "app::home::catalog::covers::pdf_covers_use_only_page_one_and_follow_replaced_files"])
            .env("RR_COVER_TEST_CHILD","1")
            .status().unwrap().success());
        return;
    }
    let ctx = egui::Context::default();
    let worker = PdfWorker::start(ctx.clone());
    let pdf = worker.requests();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("岸边.PDF");
    let corners = b"1 0 0 rg 0 700 100 100 re f
                    0 0 1 rg 500 700 100 100 re f
                    0 1 0 rg 0 0 100 100 re f
                    0 0 0 rg 500 0 100 100 re f";
    let fetch = || {
        pdf.cover(path.clone())
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
    };
    assert!(fetch().is_none());
    sample(&path, b"", false);
    assert!(fetch().is_none());
    sample(&path, corners, true);
    assert!(fetch().is_none());
    sample(&path, corners, false);
    let cover = fetch().unwrap();
    let [w, h] = cover.size;
    assert!(
        w <= 260 && h <= 360 && w >= 255 && (w * 4).abs_diff(h * 3) <= 4,
        "{w} x {h}"
    );
    assert_eq!(cover[(8, 8)], egui::Color32::RED);
    assert_eq!(cover[(w - 9, 8)], egui::Color32::BLUE);
    assert_eq!(cover[(8, h - 9)], egui::Color32::GREEN);
    assert_eq!(cover[(w - 9, h - 9)], egui::Color32::BLACK);
    assert_eq!(cover[(w / 2, h / 2)], egui::Color32::WHITE);
    let read = |covers: &mut Covers| {
        covers.poll(&ctx, pdf.clone());
        covers.get(&path, &ctx);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !covers.pending.is_empty() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
            covers.poll(&ctx, pdf.clone());
        }
        covers.get(&path, &ctx).map(egui::TextureHandle::id)
    };
    let mut covers = Covers::default();
    let id = read(&mut covers).unwrap();
    let leave_shelf = || {
        for _ in 0..2 {
            let mut frame = ctx.run_ui(egui::RawInput::default(), |_| {});
            frame.textures_delta.clear();
        }
    };
    leave_shelf();
    assert_eq!(read(&mut covers), Some(id));
    fs::write(&path, b"unreadable").unwrap();
    leave_shelf();
    assert!(read(&mut covers).is_none());
    assert_eq!(covers.queue.len(), 1);
    assert!(matches!(
        worker.events.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
}
