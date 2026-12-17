//! Page-level imports can carry only self-contained page semantics. Keep this check
//! shared by insertion, replacement and creation, before editing the recipient.
use super::Result;
use lopdf::{Dictionary, Document, ObjectId};

pub(super) fn check(doc: &Document, selected: &[usize]) -> Result<()> {
    let cat = doc.catalog()?;
    for k in [
        b"OCProperties".as_slice(),
        b"OutputIntents",
        b"Collection",
        b"Requirements",
        b"NeedsRendering",
        b"DPartRoot",
        b"Perms",
        b"URI",
    ] {
        if cat.has(k) {
            return Err(format!(
                "来源依赖文档级 /{}，无法只导入页面；请保留为独立文件。",
                String::from_utf8_lossy(k)
            )
            .into());
        }
    }
    if let Ok(n) = cat.get(b"Names") {
        for (key, _) in doc.dereference(n)?.1.as_dict()? {
            if key != b"Dests" && key != b"EmbeddedFiles" {
                return Err(format!(
                    "暂不能安全转移来源名称树 /{}。",
                    String::from_utf8_lossy(key)
                )
                .into());
            }
        }
    }
    // The adapter substitutes plain GoTo links with a concrete destination.
    // A chained action or a page/annotation event may refer to a donor-only name.
    let page_ids = doc.get_pages().into_values().collect::<Vec<_>>();
    for &i in selected {
        let page = doc.get_dictionary(*page_ids.get(i).ok_or("来源页码越界。")?)?;
        if page.has(b"AA") {
            return Err("含页面附加动作，无法安全导入。".into());
        }
        if let Ok(a) = page.get(b"Annots") {
            for entry in doc.dereference(a)?.1.as_array()? {
                let a = doc.dereference(entry)?.1.as_dict()?;
                if a.has(b"AA") {
                    return Err("含批注附加动作，无法安全导入。".into());
                }
                if let Ok(action) = a.get(b"A") {
                    let action = doc.dereference(action)?.1.as_dict()?;
                    let kind = action.get(b"S")?.as_name()?;
                    if a.has(b"Dest")
                        || action.has(b"Next")
                        || !matches!(kind, b"GoTo" | b"URI" | b"GoToR")
                    {
                        return Err("含未适配的批注动作，无法安全导入。".into());
                    }
                    if kind == b"GoTo"
                        && (a.get(b"Subtype")?.as_name()? != b"Link"
                            || action
                                .iter()
                                .any(|(k, _)| !matches!(k.as_slice(), b"Type" | b"S" | b"D")))
                    {
                        return Err("批注的内部动作含额外数据，无法安全导入。".into());
                    }
                }
            }
        }
    }
    Ok(())
}

// Absent inheritable entries mean “zero rotation / the page's own MediaBox /
// no resources” in the donor. Reparenting must not replace these defaults with
// the receiving page tree's values. Explicit/inherited donor values stay intact.
pub(super) fn isolate_page_defaults(
    receiver: &Document,
    donor: &mut Document,
    pages: &[ObjectId],
) -> Result<()> {
    let root = receiver.get_dictionary(receiver.catalog()?.get(b"Pages")?.as_reference()?)?;
    for id in pages {
        let page = donor.get_dictionary_mut(*id)?;
        if root.has(b"Rotate") && !page.has(b"Rotate") {
            page.set("Rotate", 0);
        }
        if root.has(b"CropBox") && !page.has(b"CropBox") {
            let own_box = page.get(b"MediaBox")?.clone();
            page.set("CropBox", own_box);
        }
        if root.has(b"Resources") && !page.has(b"Resources") {
            page.set("Resources", Dictionary::new());
        }
        if root.has(b"MediaBox") && !page.has(b"MediaBox") {
            return Err("来源页面缺少纸张尺寸，无法安全导入。".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{PdfEdit, tests::fixture};
    use lopdf::{Dictionary, Object, dictionary};

    fn with_action(action: Dictionary) -> PdfEdit {
        let mut donor = fixture();
        let page = donor.pages()[0];
        let action = donor.document.add_object(action);
        let annotation = donor.document.add_object(dictionary! {
            "Subtype" => "Link", "A" => action,
        });
        donor
            .document
            .get_dictionary_mut(page)
            .unwrap()
            .set("Annots", vec![annotation.into()]);
        donor
    }

    #[test]
    fn donor_defaults_are_isolated_from_recipient_tree() {
        let mut target = fixture();
        let mut donor = fixture();
        let root = |doc: &PdfEdit| {
            doc.document
                .catalog()
                .unwrap()
                .get(b"Pages")
                .unwrap()
                .as_reference()
                .unwrap()
        };
        let base_root = root(&target);
        let tree = target.document.get_dictionary_mut(base_root).unwrap();
        tree.set("Resources", dictionary! {"BaseCustom"=>true});
        tree.set("CropBox", vec![0.into(), 0.into(), 127.into(), 100.into()]);
        let source_root = root(&donor);
        let tree = donor.document.get_dictionary_mut(source_root).unwrap();
        tree.remove(b"Rotate");
        tree.set("MediaBox", vec![0.into(), 0.into(), 240.into(), 360.into()]);
        target.insert_pages(&donor, &[0], 1).unwrap();
        let inserted = target.document.get_dictionary(target.pages()[1]).unwrap();
        assert_eq!(inserted.get(b"Rotate").unwrap().as_i64().unwrap(), 0);
        assert_eq!(
            inserted.get(b"CropBox").unwrap(),
            inserted.get(b"MediaBox").unwrap()
        );
        assert!(
            inserted
                .get(b"Resources")
                .unwrap()
                .as_dict()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            target
                .document
                .get_dictionary(base_root)
                .unwrap()
                .get(b"Rotate")
                .unwrap()
                .as_i64()
                .unwrap(),
            90
        );
    }

    #[test]
    fn page_import_blocks_catalog_dependencies_without_changing_recipient() {
        let mut target = fixture();
        let before = target.document.objects.clone();
        for key in ["OCProperties", "URI", "OutputIntents"] {
            let mut donor = fixture();
            donor
                .document
                .catalog_mut()
                .unwrap()
                .set(key, dictionary! {});
            let message = target
                .insert_pages(&donor, &[0], 1)
                .unwrap_err()
                .to_string();
            assert!(message.contains(key), "{message}");
            assert_eq!(target.document.objects, before);
        }
        let mut donor = fixture();
        donor
            .document
            .catalog_mut()
            .unwrap()
            .set("Names", dictionary! {"JavaScript" => dictionary!{}});
        assert!(
            target
                .insert_pages(&donor, &[0], 1)
                .unwrap_err()
                .to_string()
                .contains("JavaScript")
        );
        assert_eq!(target.document.objects, before);
    }

    #[test]
    fn page_import_checks_actual_selected_actions_and_keeps_regular_uri() {
        let mut target = fixture();
        let before = target.document.objects.clone();
        let uri = dictionary! {"Type"=>"Action","S"=>"URI","URI"=>Object::string_literal("https://example.com/reader")};
        let mut chained = uri.clone();
        chained.set("Next", uri.clone());
        let donor = with_action(chained);
        assert!(target.insert_pages(&donor, &[0], 1).is_err());
        assert_eq!(target.document.objects, before);
        target.insert_pages(&donor, &[1], 1).unwrap();
        let extended = with_action(
            dictionary! {"S"=>"GoTo", "D"=>Object::string_literal("chapter"), "DonorData"=>123},
        );
        assert!(
            target
                .insert_pages(&extended, &[0], 1)
                .unwrap_err()
                .to_string()
                .contains("额外数据")
        );
        target
            .insert_pages(&with_action(uri.clone()), &[0], 1)
            .unwrap();
        let imported = target.document.get_dictionary(target.pages()[1]).unwrap();
        let annotation = imported.get(b"Annots").unwrap().as_array().unwrap()[0]
            .as_reference()
            .unwrap();
        let a = target
            .document
            .get_dictionary(annotation)
            .unwrap()
            .get(b"A")
            .unwrap();
        assert_eq!(
            target.document.dereference(a).unwrap().1.as_dict().unwrap(),
            &uri
        );
    }
}
