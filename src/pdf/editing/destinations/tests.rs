use super::*;
use lopdf::StringFormat;

fn name(s: &[u8]) -> Object {
    Object::Name(s.to_vec())
}
fn string(s: &[u8]) -> Object {
    Object::String(s.to_vec(), StringFormat::Hexadecimal)
}
fn dest(page: ObjectId, mode: &[u8], coord: i64) -> Object {
    Object::Array(vec![page.into(), name(mode), coord.into()])
}
// One witness page contains both /shared and (shared). Their targets and views
// differ, and an untouched leaf and an unrelated names dictionary share the catalog.
fn source(open_legacy: bool) -> PdfEdit {
    let mut edit = super::super::tests::fixture();
    let pages = edit.pages();
    let d = &mut edit.document;
    let legacy = d.add_object(dictionary! {
    "shared"=>dest(pages[1], b"FitH", 180), "only-name"=>dest(pages[0], b"FitV", 35)});
    let i = string(b"intact");
    let s = string(b"shared");
    let z = string(b"z");
    let leaf1 = d.add_object(dictionary! {"Limits"=>vec![i.clone(),i.clone()],
    "Names"=>vec![i,dest(pages[0],b"FitH",45)]});
    let leaf2 = d.add_object(dictionary! {"Limits"=>vec![s.clone(),z.clone()],
    "Names"=>vec![s.clone(),dictionary!{"D"=>dest(pages[2],b"FitV",90)}.into(),
        z,dest(pages[0],b"FitH",48)],"PrivateKey"=>42i64});
    let tree = d.add_object(dictionary! {"Kids"=>vec![leaf1.into(),leaf2.into()]});
    let other = d.add_object(dictionary! {"Names"=>Vec::<Object>::new(),"Unrelated"=>12i64});
    let names = d.add_object(dictionary! {"Dests"=>tree,"EmbeddedFiles"=>other});
    let cat = d.catalog_mut().unwrap();
    cat.set("Dests", legacy);
    cat.set("Names", names);
    cat.set(
        "OpenAction",
        dictionary! {"S"=>"GoTo","D"=>if open_legacy{name(b"shared")}else{s.clone()}},
    );
    let n=d.add_object(dictionary!{"Subtype"=>"Link","Rect"=>vec![0.into(),0.into(),12.into(),12.into()],"Dest"=>name(b"shared")});
    let t=d.add_object(dictionary!{"Subtype"=>"Link","Rect"=>vec![20.into(),0.into(),32.into(),12.into()],"A"=>dictionary!{"S"=>"GoTo","D"=>s.clone()}});
    let external=d.add_object(dictionary!{"Subtype"=>"Link","Rect"=>vec![40.into(),0.into(),52.into(),12.into()],"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal("https://example.org/")}});
    d.get_dictionary_mut(pages[0])
        .unwrap()
        .set("Annots", vec![n.into(), t.into(), external.into()]);
    let root = d.add_object(dictionary! {"Type"=>"Outlines"});
    let a = d.add_object(
        dictionary! {"Title"=>Object::string_literal("legacy"),"Dest"=>name(b"shared")},
    );
    let b=d.add_object(dictionary!{"Title"=>Object::string_literal("modern"),"A"=>dictionary!{"S"=>"GoTo","D"=>s}});
    connect_outline(d, root, &[a, b]).unwrap();
    d.catalog_mut().unwrap().set("Outlines", root);
    edit
}
fn dict<'a>(d: &'a Document, o: &'a Object) -> &'a Dictionary {
    d.dereference(o).unwrap().1.as_dict().unwrap()
}
fn cat_dict<'a>(d: &'a Document, k: &[u8]) -> &'a Dictionary {
    dict(d, d.catalog().unwrap().get(k).unwrap())
}
fn verify_kept(d: &Document, legacy: bool, opened: bool) {
    let pages: Vec<_> = d.get_pages().into_values().collect();
    assert_eq!(pages.len(), 2);
    let cat = d.catalog().unwrap();
    let l = cat_dict(d, b"Dests");
    assert_eq!(l.has(b"shared"), legacy);
    assert_eq!(l.get(b"only-name").unwrap(), &dest(pages[1], b"FitV", 35));
    if legacy {
        assert_eq!(l.get(b"shared").unwrap(), &dest(pages[0], b"FitH", 180));
    }
    let names = cat_dict(d, b"Names");
    assert_eq!(
        dict(d, names.get(b"EmbeddedFiles").unwrap())
            .get(b"Unrelated")
            .unwrap()
            .as_i64()
            .unwrap(),
        12
    );
    let kids = dict(d, names.get(b"Dests").unwrap())
        .get(b"Kids")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(kids.len(), 2);
    let leaf = dict(d, &kids[1]);
    let pairs = leaf.get(b"Names").unwrap().as_array().unwrap();
    assert_eq!(leaf.get(b"PrivateKey").unwrap().as_i64().unwrap(), 42);
    assert_eq!(pairs.last().unwrap(), &dest(pages[1], b"FitH", 48));
    let shared = string(b"shared");
    assert_eq!(pairs.len(), if legacy { 2 } else { 4 });
    assert_eq!(
        leaf.get(b"Limits").unwrap().as_array().unwrap(),
        &vec![
            if legacy { string(b"z") } else { shared.clone() },
            string(b"z")
        ]
    );
    if !legacy {
        assert_eq!(pairs[0], shared);
        assert_eq!(
            pairs[1].as_dict().unwrap().get(b"D").unwrap(),
            &dest(pages[0], b"FitV", 90)
        );
    }
    // Inspect actual PDF objects independently of destination_array()/target().
    let annots = d
        .get_dictionary(pages[1])
        .unwrap()
        .get(b"Annots")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(annots.len(), 2);
    let first = dict(d, &annots[0]);
    let bm = dict(d, cat_dict(d, b"Outlines").get(b"First").unwrap());
    assert!(!bm.has(b"Next"));
    assert!(!bm.has(b"Prev"));
    if legacy {
        assert_eq!(first.get(b"Dest").unwrap(), &name(b"shared"));
        assert_eq!(bm.get(b"Dest").unwrap(), &name(b"shared"));
    } else {
        for o in [first, bm] {
            assert_eq!(dict(d, o.get(b"A").unwrap()).get(b"D").unwrap(), &shared);
        }
    }
    assert_eq!(
        dict(d, dict(d, &annots[1]).get(b"A").unwrap())
            .get(b"S")
            .unwrap(),
        &name(b"URI")
    );
    assert_eq!(cat.has(b"OpenAction"), opened);
    if opened {
        assert_eq!(
            cat_dict(d, b"OpenAction").get(b"D").unwrap(),
            &if legacy { name(b"shared") } else { shared }
        );
    }
}
#[test]
fn same_bytes_different_targets_can_be_removed_in_either_direction() {
    for legacy in [true, false] {
        for open_legacy in [true, false] {
            let mut edit = source(open_legacy);
            let r = edit.arrange(&[if legacy { 1 } else { 2 }, 0]).unwrap();
            let opened = legacy == open_legacy;
            assert_eq!(
                (
                    r.removed_links,
                    r.removed_bookmarks,
                    r.removed_named_destinations,
                    r.removed_open_action
                ),
                (1, 1, 1, !opened)
            );
            verify_kept(&edit.document, legacy, opened);
        }
    }
}
#[test]
fn imported_links_use_the_donors_namespace_and_full_view() {
    let donor = source(true);
    for (indices, expected) in [
        (
            vec![0, 1, 2],
            vec![(1, b"FitH".as_slice(), 180), (2, b"FitV".as_slice(), 90)],
        ),
        (vec![0, 2], vec![(1, b"FitV".as_slice(), 90)]),
    ] {
        let mut recipient = source(false);
        let n = recipient.pages().len();
        let r = recipient.insert_pages(&donor, &indices, n).unwrap();
        let pages = recipient.pages();
        assert_eq!(
            r.removed_named_destinations,
            usize::from(indices.len() == 2)
        );
        let d = &recipient.document;
        assert_eq!(
            cat_dict(d, b"Dests").get(b"shared").unwrap(),
            &dest(pages[1], b"FitH", 180)
        );
        let annots = d
            .get_dictionary(pages[n])
            .unwrap()
            .get(b"Annots")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(annots.len(), expected.len() + 1);
        for (a, (i, mode, value)) in annots.iter().zip(expected) {
            assert_eq!(
                dict(d, a).get(b"Dest").unwrap(),
                &dest(pages[n + i], mode, value)
            );
        }
    }
}
#[test]
fn missing_typed_target_does_not_fall_through_to_other_namespace() {
    let mut edit = source(true);
    let first = edit.pages()[0];
    let d = &mut edit.document;
    let a = d
        .get_dictionary(first)
        .unwrap()
        .get(b"Annots")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_reference()
        .unwrap();
    d.get_dictionary_mut(a)
        .unwrap()
        .set("Dest", string(b"only-name"));
    assert!(edit.arrange(&[0, 2]).is_err());
    assert_eq!(edit.pages().len(), 3);
}
#[test]
#[ignore = "run alone with the controlled native PDFium runtime"]
fn session_undo_redo_save_and_reopen_keep_typed_targets() -> Result<()> {
    use crate::editing::{EditAction, SaveTarget};
    use pdfium_render::prelude::*;
    let pdfium = Pdfium::new(Pdfium::bind_to_library(crate::pdf::runtime_path()?)?);
    let tmp = tempfile::tempdir()?;
    let input = tmp.path().join("original.pdf");
    source(false).save_copy(&input)?;
    let mut session = session::EditSession::load(&input)?;
    let orig = pdfium.load_pdf_from_file(&input, None)?;
    let bookmark_pages = |s: &session::EditSession, p: &PdfDocument<'_>| -> Result<Vec<usize>> {
        Ok(s.snapshot(p, None)?
            .catalog
            .bookmarks
            .iter()
            .map(|b| b.page.unwrap())
            .collect())
    };
    assert_eq!(bookmark_pages(&session, &orig)?, vec![1, 2]);
    let (changed, impact) = session.apply(&pdfium, &orig, EditAction::Arrange(vec![1, 0]))?;
    assert!(
        impact
            .unwrap()
            .contains("1 个书签、1 个链接、1 个命名目的地及打开动作")
    );
    verify_kept(&Document::load_mem(&session.bytes()?)?, true, false);
    let (undo, _) = session.apply(&pdfium, &changed, EditAction::Undo)?;
    assert_eq!(bookmark_pages(&session, &undo)?, vec![1, 2]);
    let restored = Document::load_mem(&session.bytes()?)?;
    assert_eq!(
        cat_dict(&restored, b"OpenAction").get(b"D")?,
        &string(b"shared")
    );
    let (redo, _) = session.apply(&pdfium, &undo, EditAction::Redo)?;
    assert_eq!(bookmark_pages(&session, &redo)?, vec![0]);
    let copy = tmp.path().join("copy.pdf");
    session.save(
        &pdfium,
        SaveTarget::As {
            path: copy.clone(),
            expected: None,
        },
    )?;
    let reopened = pdfium.load_pdf_from_file(&copy, None)?;
    assert_eq!(
        bookmark_pages(&session::EditSession::load(&copy)?, &reopened)?,
        vec![0]
    );
    let nav = crate::pdf::navigation::outline(&reopened);
    assert_eq!(nav.iter().map(|b| b.page).collect::<Vec<_>>(), [Some(0)]);
    let witness = reopened.pages().get(1)?;
    let links = crate::pdf::navigation::links(&reopened, &witness);
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].target.page(), Some(0));
    assert!(
        matches!(&links[1].target, crate::reading::LinkTarget::Uri(uri) if uri=="https://example.org/")
    );
    verify_kept(&Document::load(copy)?, true, false);
    Ok(())
}
