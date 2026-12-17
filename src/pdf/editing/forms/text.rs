//! A portable, selectable visual appearance: only the used glyph outlines are embedded,
//! using editable-embedding-permitted system fonts and a Unicode map for each character.
use super::super::Result;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
    raw::TableProvider,
};
use std::{collections::BTreeMap, fmt::Write, fs, path::PathBuf, sync::OnceLock};

fn font() -> Result<FontRef<'static>> {
    static FONT: OnceLock<std::result::Result<Vec<u8>, String>> = OnceLock::new();
    let bytes = FONT
        .get_or_init(|| {
            let dir =
                PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:/Windows".into()))
                    .join("Fonts");
            let fonts = ["msyh.ttc", "simsun.ttc", "segoeui.ttf"].map(|name| dir.join(name));
            // Windows Server may not have the optional Chinese fonts installed.
            #[cfg(test)]
            let fonts = std::env::var_os("RUSTREADER_TEST_FORM_FONT")
                .map(PathBuf::from)
                .into_iter()
                .chain(fonts);
            for path in fonts {
                if let Ok(b) = fs::read(path)
                    && let Ok(face) = FontRef::from_index(&b, 0)
                    && let Ok(os) = face.os2()
                    && matches!(os.fs_type(), 0 | 8)
                {
                    return Ok(b);
                }
            }
            Err("未找到允许按字嵌入的系统字体。".into())
        })
        .as_ref()
        .map_err(String::as_str)?;
    Ok(FontRef::from_index(bytes, 0)?)
}
#[derive(Default)]
struct Pen {
    data: String,
    at: (f32, f32),
}
impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let _ = writeln!(self.data, "{x:.2} {y:.2} m");
        self.at = (x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let _ = writeln!(self.data, "{x:.2} {y:.2} l");
        self.at = (x, y);
    }
    fn quad_to(&mut self, x: f32, y: f32, x1: f32, y1: f32) {
        let (x0, y0) = self.at;
        self.curve_to(
            (x0 + 2. * x) / 3.,
            (y0 + 2. * y) / 3.,
            (x1 + 2. * x) / 3.,
            (y1 + 2. * y) / 3.,
            x1,
            y1,
        )
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let _ = writeln!(self.data, "{x1:.2} {y1:.2} {x2:.2} {y2:.2} {x:.2} {y:.2} c");
        self.at = (x, y);
    }
    fn close(&mut self) {
        self.data.push_str("h\n")
    }
}
fn stream(doc: &mut Document, dict: Dictionary, bytes: Vec<u8>) -> Result<ObjectId> {
    let mut s = Stream::new(dict, bytes);
    s.compress()?;
    Ok(doc.add_object(s))
}
pub(super) struct TextLine {
    pub fonts: Dictionary,
    pub content: String,
    pub width: f32,
    pub height: f32,
}
pub(super) fn text_line(doc: &mut Document, text: &str, prefix: &str) -> Result<TextLine> {
    if text.is_empty() || text.chars().count() > 16384 {
        return Err("单行文字应在 1–16384 字之间。".into());
    }
    let face = font()?;
    let size = Size::new(1000.);
    let loc = LocationRef::default();
    let gm = face.glyph_metrics(size, loc);
    let metrics = face.metrics(size, loc);
    let mut map = BTreeMap::new();
    let mut chars = Vec::new();
    for ch in text.chars() {
        if !matches!(ch as u32,0x20..=0x7e|0xa0..=0x2ff|0x2000..=0x206f|0x2100..=0x27ff|0x2e80..=0x9fff|0xac00..=0xd7af|0xf900..=0xfaff|0xff01..=0xffef|0x20000..=0x323af)
            || (0x200b..=0x200f).contains(&(ch as u32))
            || (0x2028..=0x202e).contains(&(ch as u32))
        {
            return Err(format!("暂不能可靠排印字符 U+{:04X}。", ch as u32).into());
        }
        if let std::collections::btree_map::Entry::Vacant(e) = map.entry(ch) {
            let id = face
                .charmap()
                .map(ch)
                .ok_or_else(|| format!("系统字体不含「{ch}」字形。"))?;
            let width = gm.advance_width(id).ok_or("无法取得字形宽度。")?;
            e.insert((chars.len(), width));
            chars.push((ch, id, width));
        }
    }
    let mut fonts = dictionary! {};
    let outlines = face.outline_glyphs();
    for (group, chunk) in chars.chunks(255).enumerate() {
        let mut procs = dictionary! {};
        let mut diffs = vec![1.into()];
        let mut widths = Vec::new();
        let mut cmap = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin begincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /RRUnicode def /CMapType 2 def\n1 begincodespacerange <00> <FF> endcodespacerange\n",
        );
        for (sub, entries) in chunk.chunks(100).enumerate() {
            writeln!(cmap, "{} beginbfchar", entries.len())?;
            for (k, (ch, id, width)) in entries.iter().enumerate() {
                let n = sub * 100 + k + 1;
                let name = format!("g{n}");
                let mut pen = Pen::default();
                if let Some(g) = outlines.get(*id) {
                    g.draw(DrawSettings::unhinted(size, loc), &mut pen)?;
                }
                if pen.data.is_empty() && !ch.is_whitespace() {
                    return Err(format!("「{ch}」没有可用的矢量轮廓。").into());
                }
                let p = stream(
                    doc,
                    dictionary! {},
                    format!("{width:.2} 0 -1500 -1500 3500 3500 d1\n{}f\n", pen.data).into_bytes(),
                )?;
                procs.set(name.as_bytes(), p);
                diffs.push(Object::Name(name.into_bytes()));
                widths.push(Object::Real(*width));
                let mut utf = [0u16; 2];
                let target = ch
                    .encode_utf16(&mut utf)
                    .iter()
                    .map(|x| format!("{x:04X}"))
                    .collect::<String>();
                writeln!(cmap, "<{n:02X}> <{target}>")?;
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str("endcmap CMapName currentdict /CMap defineresource pop end end");
        let uni = stream(doc, dictionary! {}, cmap.into_bytes())?;
        let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type3","FontBBox"=>vec![(-1500).into(),(-1500).into(),3500.into(),3500.into()],"FontMatrix"=>vec![0.001.into(),0.into(),0.into(),0.001.into(),0.into(),0.into()],"CharProcs"=>procs,"Encoding"=>dictionary!{"Type"=>"Encoding","Differences"=>diffs},"FirstChar"=>1,"LastChar"=>chunk.len() as i64,"Widths"=>widths,"Resources"=>dictionary!{},"ToUnicode"=>uni});
        fonts.set(format!("{prefix}{group}"), font);
    }
    let mut content = format!("BT\n1 0 0 1 0 {:.4} Tm\n", -metrics.descent * 0.012);
    let mut group = None;
    let mut width = 0.;
    for ch in text.chars() {
        let (n, w) = map[&ch];
        let g = n / 255;
        if group != Some(g) {
            if group.is_some() {
                content.push_str("> Tj\n");
            }
            write!(content, "/{prefix}{g} 12 Tf\n<")?;
            group = Some(g)
        }
        write!(content, "{:02X}", n % 255 + 1)?;
        width += w * 0.012;
    }
    content.push_str("> Tj\nET\n");
    let height = (metrics.ascent - metrics.descent) * 0.012;
    Ok(TextLine {
        fonts,
        content,
        width,
        height,
    })
}
pub(in crate::pdf) fn text_form(doc: &mut Document, text: &str) -> Result<(ObjectId, f32, f32)> {
    let TextLine {
        fonts,
        content,
        width,
        height,
    } = text_line(doc, text, "F")?;
    let id = stream(
        doc,
        dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),width.into(),height.into()],"Resources"=>dictionary!{"Font"=>fonts}},
        content.into_bytes(),
    )?;
    Ok((id, width, height))
}
pub(super) fn wrap(value: &str, width: f32, size: f32) -> Result<Vec<String>> {
    let font = font()?;
    let gm = font.glyph_metrics(Size::new(size), LocationRef::default());
    let cmap = font.charmap();
    let mut out = Vec::new();
    for para in value.split('\n') {
        let mut line = String::new();
        let mut used = 0.;
        for c in para.chars() {
            let id = cmap
                .map(c)
                .ok_or_else(|| format!("系统字体不含「{c}」。"))?;
            let w = gm.advance_width(id).ok_or("字形缺少尺寸。")?;
            if used + w > width && !line.is_empty() {
                out.push(std::mem::take(&mut line));
                used = 0.;
            }
            line.push(c);
            used += w;
        }
        out.push(line);
    }
    Ok(out)
}
