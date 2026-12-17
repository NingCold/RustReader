use super::*;
use lopdf::content::Content;

fn input() -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let tree = d.new_object_id();
    let fon = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let f = d.add_object(dictionary! {"RROcr1"=>fon});
    let res = d.add_object(
        dictionary! {"Font"=>f,"ProcSet"=>vec![Object::Name(b"PDF".to_vec())],"Unknown"=>"Retain"},
    );
    let stream = d.add_object(Stream::new(
        dictionary! {},
        b"BT /RROcr1 12 Tf 12 23 Td (prior text) Tj ET\n0.5 0 0 1 17 0 cm\n".to_vec(),
    ));
    let contents = d.add_object(vec![Object::Reference(stream)]);
    let note=d.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Text","Contents"=>Object::string_literal("retain")});
    let page = dictionary! {"Type"=>"Page","Parent"=>tree,"Rotate"=>90,"CropBox"=>vec![10.into(),20.into(),190.into(),280.into()],
    "Contents"=>contents,"Annots"=>vec![note.into()]};
    let a = d.add_object(page.clone());
    let b = d.add_object(page);
    d.set_object(
        tree,
        dictionary! {"Type"=>"Pages","Kids"=>vec![a.into(),b.into()],"Count"=>2,
        "Resources"=>res,"MediaBox"=>vec![0.into(),0.into(),200.into(),300.into()]},
    );
    let cat=d.add_object(dictionary!{"Type"=>"Catalog","Pages"=>tree,"Retained"=>Object::string_literal("metadata")});
    d.trailer.set("Root", cat);
    let mut out = vec![];
    d.save_to(&mut out).unwrap();
    out
}
fn page(s: &str) -> LayerPage {
    LayerPage {
        page: 0,
        words: vec![LayerWord {
            text: s.into(),
            line: 0,
            quad: [[12., 31.], [12., 61.], [22., 61.], [22., 31.]],
        }],
    }
}
#[test]
fn isolates_inherited_and_shared_objects_and_emits_the_original_oriented_box() {
    let bytes = input();
    let prev = Document::load_mem(&bytes).unwrap();
    let after = write(&bytes, &[page("中A𠀀")]).unwrap();
    assert!(after.starts_with(&bytes));
    let doc = Document::load_mem(&after).unwrap();
    let ids = doc.get_pages();
    let edited = doc.get_dictionary(ids[&1]).unwrap();
    let original = prev.get_dictionary(ids[&1]).unwrap();
    for key in [b"Annots".as_slice(), b"CropBox", b"Rotate", b"Parent"] {
        assert_eq!(edited.get(key).unwrap(), original.get(key).unwrap());
    }
    assert_eq!(
        doc.get_object(ids[&2]).unwrap(),
        prev.get_object(ids[&2]).unwrap()
    );
    assert_eq!(
        effective_resources(&doc, ids[&2]).unwrap(),
        effective_resources(&prev, ids[&1]).unwrap()
    );
    assert_eq!(doc.catalog().unwrap(), prev.catalog().unwrap());
    let old = original_contents(&prev, original).unwrap();
    let list = original_contents(&doc, edited).unwrap();
    assert_eq!(&list[1..], &old);
    let layer = doc
        .dereference(&list[0])
        .unwrap()
        .1
        .as_stream()
        .unwrap()
        .get_plain_content()
        .unwrap();
    let ops = Content::decode(&layer).unwrap().operations;
    assert_eq!(
        ops.iter().map(|o| o.operator.as_str()).collect::<Vec<_>>(),
        ["q", "BT", "Tf", "Tr", "Tm", "Tj", "ET", "Q"]
    );
    assert_eq!(ops[2].operands[0].as_name().unwrap(), b"RROcr2");
    assert_eq!(ops[3].operands[0].as_i64().unwrap(), 3);
    let matrix = ops[4]
        .operands
        .iter()
        .map(|o| o.as_float().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(matrix, [0., 10., -10., 0., 21., 31.]);
    let fonts = edited
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Font")
        .unwrap()
        .as_dict()
        .unwrap();
    let font = doc
        .dereference(fonts.get(b"RROcr2").unwrap())
        .unwrap()
        .1
        .as_dict()
        .unwrap();
    let cmap = doc
        .dereference(font.get(b"ToUnicode").unwrap())
        .unwrap()
        .1
        .as_stream()
        .unwrap()
        .get_plain_content()
        .unwrap();
    let text = std::str::from_utf8(&cmap).unwrap();
    assert!(
        text.contains("<0001> <4E2D>")
            && text.contains("<0002> <0041>")
            && text.contains("<0003> <D840DC00>")
    );
}
#[test]
fn rejection_does_not_return_partial_document_and_empty_input_is_a_noop() {
    let bytes = input();
    assert_eq!(write(&bytes, &[]).unwrap(), bytes);
    assert!(write(&bytes, &[page("")]).is_err());
    assert!(write(&bytes, &[page("bad\nword")]).is_err());
    assert!(write(&bytes, &[page("a"), page("b")]).is_err());
    let mut p = page("位置");
    p.words[0].quad[0][0] = f32::NAN;
    assert!(write(&bytes, &[p]).is_err());
    let mut p = page("歪");
    p.words[0].quad[0][0] += 5.;
    assert!(write(&bytes, &[p]).is_err());
}

#[test]
fn only_tightly_adjacent_cjk_words_get_contextual_advance_not_wider_glyphs() {
    let word = |text: &str, x: f32, w: f32, y: f32, line| LayerWord {
        text: text.into(),
        line,
        quad: [[x, y + 25.], [x + w, y + 25.], [x + w, y], [x, y]],
    };
    let title = || word("档案", 25.92, 51.36, 371.83, 0);
    let works = vec![
        title(),
        word("交接", 84.48, 54.24, 371.83, 0),
        word("案", 139.2, 21.12, 372.31, 0),
    ];
    let advance = tail_advance(&works, 0);
    assert_eq!(advance, 1275);
    for b in [
        word("交接", 84.48, 54.24, 371.83, 1),
        word("交接", 145., 54., 371.83, 0),
        word("交接", 84.48, 54., 335., 0),
        word("Note", 84.48, 54., 371.83, 0),
    ] {
        assert_eq!(tail_advance(&[title(), b], 0), 1000);
    }
    let p = LayerPage {
        page: 0,
        words: works,
    };
    let mut d = Document::with_version("1.7");
    let f = font::build(&mut d, std::slice::from_ref(&p)).unwrap();
    let unadjusted = f.codes[&('案', 1000)];
    let adjusted = f.codes[&('案', advance)];
    assert_ne!(unadjusted, adjusted);
    let font = d.get_dictionary(f.id).unwrap();
    let child = d
        .get_dictionary(
            font.get(b"DescendantFonts").unwrap().as_array().unwrap()[0]
                .as_reference()
                .unwrap(),
        )
        .unwrap();
    let map = d
        .dereference(child.get(b"CIDToGIDMap").unwrap())
        .unwrap()
        .1
        .as_stream()
        .unwrap()
        .get_plain_content()
        .unwrap();
    let gid = |cid: u16| &map[2 * usize::from(cid)..2 * usize::from(cid) + 2];
    assert_eq!(gid(adjusted), gid(unadjusted));
    let widths = child.get(b"W").unwrap().as_array().unwrap();
    let adjusted = i64::from(adjusted);
    assert!(widths.as_chunks::<3>().0.contains(&[
        adjusted.into(),
        adjusted.into(),
        i64::from(advance).into()
    ]));
}
