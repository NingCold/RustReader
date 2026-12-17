//! Run against the generated M5a navigation.pdf, writing a fresh output directory.
use pdfium_render::prelude::*;
use rustreader::{
    editing::{
        EditAction, SaveTarget,
        catalog::{BookmarkMove, CatalogEdit as C, LabelRange, LabelStyle},
    },
    pdf::{self, editing::session::EditSession},
};
use std::{error::Error, fs, path::PathBuf};

fn labels(doc: &PdfDocument<'_>) -> Vec<String> {
    doc.pages()
        .iter()
        .map(|p| p.label().unwrap_or("").to_owned())
        .collect()
}
fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("input navigation.pdf required")?);
    let out = PathBuf::from(args.next().ok_or("new output directory required")?);
    fs::create_dir(&out)?;
    let original = fs::read(&input)?;
    let pdfium = Pdfium::new(Pdfium::bind_to_library(pdf::runtime_path()?)?);
    let mut doc = pdfium.load_pdf_from_file(&input, None)?;
    let mut session = EditSession::load(&input)?;
    let initial = session.snapshot(&doc, None)?.catalog;
    assert_eq!(initial.labels_error, None);
    assert_eq!(initial.outline_error, None);
    assert_eq!(initial.bookmarks.len(), 3);
    assert_eq!(labels(&doc), ["i", "ii", "1", "2", "A-1"]);
    let (harbor, beacon, reef) = (
        initial.bookmarks[0].id,
        initial.bookmarks[1].id,
        initial.bookmarks[2].id,
    );
    macro_rules! edit {
        ($e:expr) => {{
            doc = session.apply(&pdfium, &doc, EditAction::Catalog($e))?.0;
        }};
    }
    macro_rules! step {
        ($e:expr) => {{
            doc = session.apply(&pdfium, &doc, $e)?.0;
        }};
    }
    edit!(C::Update {
        id: harbor,
        title: "南码头 · 潮汐".into(),
        new_page: None
    });
    edit!(C::Update {
        id: beacon,
        title: "灯塔".into(),
        new_page: Some(2)
    });
    edit!(C::Move {
        id: beacon,
        direction: BookmarkMove::Indent
    });
    edit!(C::Add {
        parent: Some(beacon),
        title: "航线".into(),
        page: 4
    });
    let added = session
        .snapshot(&doc, None)?
        .catalog
        .bookmarks
        .iter()
        .find(|r| r.title == "航线")
        .unwrap()
        .id;
    edit!(C::Move {
        id: added,
        direction: BookmarkMove::Outdent
    });
    edit!(C::Move {
        id: added,
        direction: BookmarkMove::Up
    });
    edit!(C::Move {
        id: added,
        direction: BookmarkMove::Down
    });
    edit!(C::Delete(harbor));
    assert_eq!(
        session.snapshot(&doc, None)?.catalog.bookmarks[0].parent,
        None
    );
    step!(EditAction::Undo);
    let nested = session.snapshot(&doc, None)?.catalog.bookmarks;
    assert_eq!(
        nested.iter().map(|b| b.id).collect::<Vec<_>>(),
        [harbor, beacon, added, reef]
    );
    assert_eq!(
        nested.iter().map(|b| b.depth).collect::<Vec<_>>(),
        [0, 1, 1, 0]
    );
    edit!(C::SetLabel {
        previous: Some(2),
        range: LabelRange {
            page: 2,
            style: LabelStyle::RomanUpper,
            prefix: "卷-".into(),
            start: 4
        }
    });
    edit!(C::SetLabel {
        previous: None,
        range: LabelRange {
            page: 1,
            style: LabelStyle::Prefix,
            prefix: "序".into(),
            start: 1
        }
    });
    edit!(C::DeleteLabel(4));
    step!(EditAction::Undo);
    step!(EditAction::Redo);
    step!(EditAction::Undo);
    assert_eq!(labels(&doc), ["i", "序", "卷-IV", "卷-V", "A-1"]);
    let saved = out.join("catalog.pdf");
    session.save(
        &pdfium,
        SaveTarget::As {
            path: saved.clone(),
            expected: None,
        },
    )?;
    let reopen = pdfium.load_pdf_from_file(&saved, None)?;
    assert_eq!(labels(&reopen), ["i", "序", "卷-IV", "卷-V", "A-1"]);
    let titles = reopen
        .bookmarks()
        .iter()
        .map(|b| b.title().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(titles, ["南码头 · 潮汐", "灯塔", "航线", "附图 · 礁石窗口"]);
    let mut dests = Vec::new();
    for b in reopen.bookmarks().iter() {
        let page = b
            .destination()
            .and_then(|d| d.page_index().ok())
            .or_else(|| {
                b.action()?
                    .as_local_destination_action()?
                    .destination()
                    .ok()?
                    .page_index()
                    .ok()
            });
        dests.push(page.ok_or("unresolved destination")?);
    }
    assert_eq!(dests, [2, 2, 4, 4]);
    session.extract(&pdfium, &[4, 0, 3], &out.join("extracted.pdf"))?;
    let slice = pdfium.load_pdf_from_file(&out.join("extracted.pdf"), None)?;
    assert_eq!(labels(&slice), ["A-1", "i", "卷-V"]);
    assert_eq!(fs::read(input)?, original);
    println!(
        "PDFium reopens edited hierarchy, destination pages, Roman/prefix and extracted labels: {}",
        saved.display()
    );
    Ok(())
}
