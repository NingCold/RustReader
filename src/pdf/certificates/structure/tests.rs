use super::*;
use lopdf::{Stream, xref::XrefType};
// Structurally valid DER, intentionally *not* a cryptographic test signature.
const OPAQUE: &[u8] = &[0x30, 0x03, 0x02, 0x01, 42];
fn base(typ: XrefType) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    d.reference_table.cross_reference_type = typ;
    let tree = d.new_object_id();
    let field=d.add_object(dictionary!{"FT"=>"Tx","T"=>Object::string_literal("Existing"),"V"=>Object::string_literal("unchanged")});
    let fs = d.add_object(vec![Object::Reference(field)]);
    let form = d.add_object(dictionary! {"Fields"=>fs,"CustomForm"=>"Retain"});
    let ann =
        d.add_object(dictionary! {"Subtype"=>"Text","Contents"=>Object::string_literal("keep")});
    let list = d.add_object(vec![Object::Reference(ann)]);
    let content = d.add_object(Stream::new(dictionary! {}, b"q Q".to_vec()));
    let p=d.add_object(dictionary!{"Type"=>"Page","Parent"=>tree,"MediaBox"=>vec![0.into(),0.into(),200.into(),300.into()],"Annots"=>list,"Contents"=>content});
    d.set_object(
        tree,
        dictionary! {"Type"=>"Pages","Kids"=>vec![p.into()],"Count"=>1},
    );
    let cat = d.add_object(
        dictionary! {"Type"=>"Catalog","Pages"=>tree,"AcroForm"=>form,"CustomCatalog"=>"Retain"},
    );
    d.trailer.set("Root", cat);
    let mut bytes = vec![];
    d.save_to(&mut bytes).unwrap();
    bytes
}
fn sign(typ: XrefType) -> Vec<u8> {
    prepare(&base(typ)).unwrap().finish(OPAQUE).unwrap()
}
fn appended(bytes: &[u8], rename: bool) -> Vec<u8> {
    let doc = load(bytes).unwrap();
    let item = Fields::read(&doc).unwrap().items.remove(0);
    let field = item.link.field;
    let page = doc.get_pages()[&1];
    let mut inc = IncrementalDocument::create_from(bytes.to_vec(), doc);
    let id = if rename { field } else { page };
    inc.opt_clone_object_to_new_document(id).unwrap();
    let d = inc.new_document.get_dictionary_mut(id).unwrap();
    if rename {
        d.set("T", Object::string_literal("Changed display label"))
    } else {
        d.set("CustomLater", 42)
    }
    let mut b = vec![];
    inc.save_to(&mut b).unwrap();
    b
}
#[test]
fn linked_signature_covers_exact_serialized_revision_and_retains_existing_structure() {
    for ty in [
        XrefType::CrossReferenceTable,
        XrefType::CrossReferenceStream,
    ] {
        let input = base(ty);
        assert!(inspect(&input).unwrap().is_empty());
        let p = prepare(&input).unwrap();
        let want = p.covered();
        let b = p.finish(OPAQUE).unwrap();
        assert!(b.starts_with(&input));
        let e = inspect(&b).unwrap();
        assert_eq!(e.len(), 1);
        let v = e[0].data.as_ref().unwrap();
        assert_eq!(v.cms, OPAQUE);
        assert_eq!(v.covered, want);
        assert!(v.whole_file);
        let d = load(&b).unwrap();
        let ca = d.catalog().unwrap();
        assert_eq!(
            ca.get(b"CustomCatalog").unwrap().as_name().unwrap(),
            b"Retain"
        );
        let fo = d
            .dereference(ca.get(b"AcroForm").unwrap())
            .unwrap()
            .1
            .as_dict()
            .unwrap();
        assert_eq!(fo.get(b"SigFlags").unwrap().as_i64().unwrap(), 3);
        assert!(fo.has(b"CustomForm"));
        let fields = read_array(&d, fo, b"Fields").unwrap();
        assert_eq!(fields.len(), 2);
        assert_eq!(
            d.get_dictionary(fields[0].as_reference().unwrap())
                .unwrap()
                .get(b"V")
                .unwrap()
                .as_str()
                .unwrap(),
            b"unchanged"
        );
        let page = d.get_dictionary(d.get_pages()[&1]).unwrap();
        let annots = read_array(&d, page, b"Annots").unwrap();
        assert_eq!(annots.len(), 2);
        assert_eq!(annots[1], fields[1]);
        assert!(prepare(&b).is_err());
    }
}
#[test]
fn history_is_verified_only_against_its_original_field_and_xref() {
    let first = sign(XrefType::CrossReferenceTable);
    let original = inspect(&first).unwrap().remove(0).data.unwrap();
    let later = appended(&first, false);
    let report = inspect(&later).unwrap();
    assert_eq!(report.len(), 1);
    let signed = report[0].data.as_ref().unwrap();
    assert!(!signed.whole_file);
    assert_eq!(signed.covered, original.covered);
    let renamed = appended(&first, true);
    let info = inspect(&renamed).unwrap();
    assert!(
        info.iter()
            .any(|e| e.name.contains("Changed display label") && e.data.is_err())
    );
    assert!(
        info.iter()
            .any(|e| e.name.contains("历史") && e.data.as_ref().is_ok_and(|p| !p.whole_file))
    );
    assert!(prepare(&renamed).is_err());
}
#[test]
fn input_preflight_checks_historical_signatures_even_after_current_field_is_reset() {
    let b = sign(XrefType::CrossReferenceTable);
    let doc = load(&b).unwrap();
    let link = Fields::read(&doc).unwrap().items.remove(0).link;
    let mut inc = IncrementalDocument::create_from(b, doc);
    inc.opt_clone_object_to_new_document(link.field).unwrap();
    inc.new_document
        .get_dictionary_mut(link.field)
        .unwrap()
        .remove(b"V");
    inc.new_document.set_object(link.sig, Object::Null);
    let mut out = vec![];
    inc.save_to(&mut out).unwrap();
    writable(&load(&out).unwrap()).unwrap();
    assert!(check_source(&out).is_err());
    assert!(prepare(&out).is_err());
    check_source(&base(XrefType::CrossReferenceStream)).unwrap();
}
#[test]
fn an_out_of_bounds_gap_and_nonzero_padding_are_never_accepted() {
    let b = sign(XrefType::CrossReferenceStream);
    let d = load(&b).unwrap();
    let l = Fields::read(&d).unwrap().items.remove(0).link;
    let s = raw::signature(&b, l.pos.unwrap(), l.sig).unwrap();
    let mut bad = b.clone();
    let last = s.nums[2].end - 1;
    bad[last] = if bad[last] == b'0' { b'1' } else { b'0' };
    assert!(inspect(&bad).unwrap()[0].data.is_err());
    bad = b.clone();
    bad[s.gap.end - 2] = b'1';
    assert!(inspect(&bad).unwrap()[0].data.is_err());
    bad = b;
    let end = s.nums[3].end;
    bad[s.nums[3].start..end].fill(b'0');
    assert!(inspect(&bad).unwrap()[0].data.is_err());
}
#[test]
fn reject_opaque_extras_and_do_not_call_unsigned_comments_signatures() {
    assert!(der_len(&[0x30, 0x80, 0, 0]).is_err());
    assert!(der_len(&[0x30, 0x82, 0, 3, 0, 0, 0]).is_err());
    let mut bad = OPAQUE.to_vec();
    bad.push(2);
    assert!(
        prepare(&base(XrefType::CrossReferenceTable))
            .unwrap()
            .finish(&bad)
            .is_err()
    );
    let mut b = sign(XrefType::CrossReferenceTable);
    b.extend_from_slice(b"\n% uncommitted trailing note\n");
    let e = inspect(&b).unwrap();
    assert!(!e[0].data.as_ref().unwrap().whole_file);
}
