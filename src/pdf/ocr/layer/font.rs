//! A metrics-only font, original to this project. Rendering mode 3 suppresses
//! its ink; actual Unicode comes from ToUnicode, independently of host fonts.
use super::{LayerPage, Result, tail_advance};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use std::{collections::BTreeMap, fmt::Write};

const METRICS: &[u8] = include_bytes!("metrics.ttf");
pub(super) struct Font {
    pub id: ObjectId,
    pub codes: BTreeMap<(char, u16), u16>,
}
pub(super) fn build(doc: &mut Document, pages: &[LayerPage]) -> Result<Font> {
    // Reserve the conventional space code for consumers recognising literal
    // spaces. An ideograph can have multiple CIDs with identical glyph and
    // Unicode but a distinct logical advance when it ends an OCR word.
    let mut codes = BTreeMap::from([((' ', 1000), 32)]);
    let mut next = (1..=u16::MAX).filter(|v| *v != 32);
    for (words, i) in pages
        .iter()
        .flat_map(|p| (0..p.words.len()).map(|i| (&p.words, i)))
    {
        let word = &words[i];
        let last = tail_advance(words, i);
        let n = word.text.chars().count();
        for (j, c) in word.text.chars().enumerate() {
            if c.is_control() {
                return Err("识别词含不可映射的控制字符。".into());
            }
            let advance = if j + 1 == n { last } else { 1000 };
            if let std::collections::btree_map::Entry::Vacant(e) = codes.entry((c, advance)) {
                e.insert(
                    next.next()
                        .ok_or("此文档的字符及字宽组合超过单个 OCR 字体容量。")?,
                );
            }
        }
    }
    let program = doc.add_object(Stream::new(
        dictionary! {"Length1"=>METRICS.len() as i64},
        METRICS.to_vec(),
    ));
    let descriptor = doc.add_object(
        dictionary! {"Type"=>"FontDescriptor","FontName"=>"RustReaderOCRMetrics",
        "Flags"=>5,"FontBBox"=>vec![0.into(),(-100).into(),1000.into(),900.into()],"ItalicAngle"=>0,
        "Ascent"=>900,"Descent"=>-100,"CapHeight"=>900,"StemV"=>80,"FontFile2"=>program},
    );
    let cid_info = dictionary! {"Registry"=>Object::string_literal("Adobe"),"Ordering"=>Object::string_literal("Identity"),"Supplement"=>0};
    let mut gid = vec![0; 2 * (1 + usize::from(*codes.values().max().unwrap()))];
    // Another range may be OCR'd later in the same PDF, with different CID assignments.
    let mut cmap = format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /RustReaderOCRUnicode{} def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        program.0
    );
    let mut entries = codes.iter().collect::<Vec<_>>();
    entries.sort_unstable_by_key(|(_, cid)| **cid);
    let mut widths = Vec::<Object>::new();
    for chunk in entries.chunks(100) {
        writeln!(cmap, "{} beginbfchar", chunk.len())?;
        for &(&(ch, advance), &cid) in chunk {
            gid[usize::from(cid) * 2 + 1] = if ch == ' ' { 2 } else { 1 };
            if advance != 1000 {
                widths.extend([
                    Object::Integer(cid.into()),
                    Object::Integer(cid.into()),
                    Object::Integer(advance.into()),
                ]);
            }
            write!(cmap, "<{cid:04X}> <")?;
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(cmap, "{unit:04X}")?;
            }
            cmap.push_str(">\n");
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let stream = |doc: &mut Document, bytes: Vec<u8>| -> Result<ObjectId> {
        let mut s = Stream::new(dictionary! {}, bytes);
        s.compress()?;
        Ok(doc.add_object(s))
    };
    let map = stream(doc, gid)?;
    let unicode = stream(doc, cmap.into_bytes())?;
    let descendant = doc.add_object(dictionary! {"Type"=>"Font","Subtype"=>"CIDFontType2",
    "BaseFont"=>"RustReaderOCRMetrics","CIDSystemInfo"=>cid_info,"FontDescriptor"=>descriptor,
        "CIDToGIDMap"=>map,"DW"=>1000,"W"=>widths});
    let id = doc.add_object(
        dictionary! {"Type"=>"Font","Subtype"=>"Type0","BaseFont"=>"RustReaderOCRMetrics",
        "Encoding"=>"Identity-H","DescendantFonts"=>vec![descendant.into()],"ToUnicode"=>unicode},
    );
    Ok(Font { id, codes })
}
