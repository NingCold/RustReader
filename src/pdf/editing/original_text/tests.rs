use super::*;
use lopdf::{ObjectId, Stream, dictionary};
fn pdf(data: &str) -> (Document, ObjectId) {
    let mut d = super::super::tests::fixture().document;
    let id = d.get_pages()[&1];
    let font=d.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Courier","Encoding"=>"WinAnsiEncoding"});
    let contents = d.add_object(Stream::new(dictionary! {}, data.as_bytes().to_vec()));
    let page = d.get_dictionary_mut(id).unwrap();
    page.set("Resources", dictionary! {"Font"=>dictionary!{"F"=>font}});
    page.set("Contents", contents);
    (d, id)
}
#[test]
fn date_correction_keeps_original_space_kerning_and_following_text_origin() {
    let (mut d, page) =
        pdf("BT /F 15 Tf 2 Tw 1 0 0 1 40 120 Tm [(Batch LT-) 40 (041)] TJ (TAIL) Tj ET");
    let p = Program::load(&d, page).unwrap();
    let before = inspect(&d, &p).unwrap();
    let tail = before[1].pdf_bounds;
    apply(&mut d, &p, before[0].op, Some("Batch LT-014")).unwrap();
    let p = Program::load(&d, page).unwrap();
    let after = inspect(&d, &p).unwrap();
    assert_eq!(after[1].pdf_bounds, tail);
    let a = p.ops[after[0].op].operands[0].as_array().unwrap();
    assert_eq!(a[0].as_str().unwrap(), b"Batch LT-");
    assert_eq!(a[1].as_i64().unwrap(), 40);
    assert_eq!(a[2].as_str().unwrap(), b"014");
}
#[test]
fn fixed_cmap_refuses_ambiguous_codes_and_keeps_surrogate_pairs() {
    let prefix = b"1 begincodespacerange <0000> <ffff> endcodespacerange ";
    let data = [
        prefix.as_slice(),
        b"1 beginbfrange <0000> <0001> [<6797> <d840dc00>] endbfrange",
    ]
    .concat();
    let map = cmap::parse(&data, 2).unwrap();
    assert_eq!(map[&0], Some('林'));
    assert_eq!(map[&1], Some('\u{20000}'));
    assert!(
        cmap::parse(
            &[data.as_slice(), b" 1 beginbfchar <0000> <6798> endbfchar"].concat(),
            2
        )
        .is_err()
    );
    assert!(cmap::parse(&data, 1).is_err());
}
