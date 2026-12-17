use super::*;
fn fixture(ops: &[u8]) -> (Document, ObjectId, ObjectId) {
    let edit = super::super::tests::fixture();
    let page = edit.pages()[0];
    let mut doc = edit.document;
    let im = super::super::overlay::image_xobject(&mut doc, 1, 1, &[34, 78, 111, 255]).unwrap();
    let stream = doc.add_object(Stream::new(Dictionary::new(), ops.to_vec()));
    let d = doc.get_dictionary_mut(page).unwrap();
    d.set(
        "Resources",
        dictionary! {"XObject"=>dictionary!{"Photo"=>im}},
    );
    d.set("Contents", stream);
    (doc, page, im)
}
#[test]
fn composed_matrices_rect_clip_and_text_clip_limit_the_correct_occurrence() {
    let (doc,page,_)=fixture(b"q 2 0 0 3 11 7 cm q 10 0 0 5 4 8 cm 0.25 0 0.5 1 re W n /Photo Do Q Q q 0 10 -20 0 30 40 cm /Photo Do Q q BT 7 Tr (mask) Tj ET /Photo Do Q /Photo Do");
    let p = Program::load(&doc, page).unwrap();
    let r = inspect(&doc, &p).unwrap();
    assert_eq!(r.len(), 4);
    assert_eq!(r[0].pdf_bounds, Some([24., 31., 34., 46.]));
    assert!(r[0].restriction.is_none());
    assert_eq!(r[1].pdf_bounds, Some([10., 40., 30., 50.]));
    assert!(
        r[2].restriction
            .as_deref()
            .is_some_and(|s| s.contains("裁剪"))
    );
    assert!(r[2].pdf_bounds.is_none());
    assert_eq!(r[3].pdf_bounds, Some([0., 0., 1., 1.]));
    assert!(r[3].restriction.is_none());
}
#[test]
fn indirect_use_in_a_resource_less_form_keeps_the_original_image_binding() {
    let (mut doc, page, im) = fixture(b"/Photo Do /Grouped Do");
    let form=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),1.into(),1.into()]},b"/Photo Do".to_vec()));
    doc.get_dictionary_mut(page).unwrap().set(
        "Resources",
        dictionary! {"XObject"=>dictionary!{"Photo"=>im,"Grouped"=>form}},
    );
    let p = Program::load(&doc, page).unwrap();
    apply(&mut doc, &p, 0, None).unwrap();
    let after = Program::load(&doc, page).unwrap();
    assert_eq!(after.ops.len(), 1);
    assert_eq!(name(&after.ops[0]).unwrap(), b"Grouped");
    assert_eq!(
        xobjects(&doc, &after)
            .unwrap()
            .unwrap()
            .get(b"Photo")
            .unwrap()
            .as_reference()
            .unwrap(),
        im
    );
}
#[test]
fn matte_spot_colors_and_object_metadata_are_refused_while_ordinary_gray_alpha_is_editable() {
    let (mut doc, page, id) = fixture(b"/Photo Do");
    let p = Program::load(&doc, page).unwrap();
    let mask=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Image","Width"=>1,"Height"=>1,"ColorSpace"=>"DeviceGray","BitsPerComponent"=>8},vec![128]));
    doc.get_object_mut(id)
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .dict
        .set("SMask", mask);
    assert!(inspect(&doc, &p).unwrap()[0].restriction.is_none());
    doc.get_object_mut(mask)
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .dict
        .set("Matte", vec![0.into(), 0.into(), 0.into()]);
    assert!(
        inspect(&doc, &p).unwrap()[0]
            .restriction
            .as_ref()
            .unwrap()
            .contains("蒙版")
    );
    let source = &mut doc
        .get_object_mut(id)
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .dict;
    source.remove(b"SMask");
    source.set(
        "ColorSpace",
        Object::Array(vec![Object::Name(b"Separation".to_vec())]),
    );
    assert!(
        inspect(&doc, &p).unwrap()[0]
            .restriction
            .as_ref()
            .unwrap()
            .contains("色彩")
    );
    let source = &mut doc
        .get_object_mut(id)
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .dict;
    source.set("ColorSpace", "DeviceRGB");
    source.set("StructParent", 7);
    assert!(inspect(&doc, &p).unwrap()[0].restriction.is_some());
    let before = doc.objects.clone();
    assert!(apply(&mut doc, &p, 0, None).is_err());
    assert_eq!(doc.objects, before);
}
