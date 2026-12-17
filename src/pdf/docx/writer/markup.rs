use super::{Align, Paragraph, Picture, Result, Run};
use std::{fmt::Write as _, io::Write};

pub(super) fn twips(points: f32) -> Result<i32> {
    if !points.is_finite() || !(0.0..=1584.0).contains(&points) {
        return Err("超出 Word 支持的页面距离（0–1584 磅）。".into());
    }
    Ok((points * 20.0).round() as i32)
}
fn emu(points: f32) -> Result<i64> {
    if !points.is_finite() || points <= 0. || points > 1584. {
        return Err("Word 图片尺寸无效。".into());
    }
    Ok((f64::from(points) * 12700.).round() as i64)
}
pub(super) fn section(width: f32, height: f32, margins: [f32; 4]) -> Result<String> {
    let (w, h) = (twips(width)?, twips(height)?);
    let [l, t, r, b] = margins.map(twips);
    let (l, t, r, b) = (l?, t?, r?, b?);
    if w <= l + r || h <= t + b {
        return Err("Word 页面没有可用的正文区域。".into());
    }
    let orient = if w > h { "landscape" } else { "portrait" };
    Ok(format!(
        r#"<w:sectPr><w:type w:val="nextPage"/><w:pgSz w:w="{w}" w:h="{h}" w:orient="{orient}"/><w:pgMar w:top="{t}" w:right="{r}" w:bottom="{b}" w:left="{l}" w:header="0" w:footer="0" w:gutter="0"/></w:sectPr>"#
    ))
}

pub(super) struct Para {
    props: String,
    runs: String,
}
impl Para {
    pub(super) fn write(self, out: &mut impl Write, sect: &str) -> Result<()> {
        write!(
            out,
            "<w:p><w:pPr>{}{sect}</w:pPr>{}</w:p>",
            self.props, self.runs
        )?;
        Ok(())
    }
    pub(super) fn empty() -> Self {
        Self{props:r#"<w:spacing w:before="0" w:after="0" w:line="1" w:lineRule="exact"/><w:rPr><w:sz w:val="2"/></w:rPr>"#.into(),runs:String::new()}
    }
}
fn text(out: &mut String, s: &str) -> Result<()> {
    out.push_str(r#"<w:t xml:space="preserve">"#);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\n' | '\r' | '\t' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str(if c == '\t' {
                    r#"</w:t><w:tab/><w:t xml:space="preserve">"#
                } else {
                    r#"</w:t><w:br/><w:t xml:space="preserve">"#
                });
            }
            '\0'..='\u{001f}' | '\u{fffe}' | '\u{ffff}' => {
                return Err("正文含 XML 不支持的控制字符，未生成 Word 文件。".into());
            }
            _ => out.push(c),
        }
    }
    out.push_str("</w:t>");
    Ok(())
}
pub(super) fn paragraph(p: Paragraph, extra: f32) -> Result<Para> {
    let left = twips(p.left)?;
    let first = twips(p.first_line.abs())?;
    let inset = if first == 0 {
        String::new()
    } else if p.first_line < 0. {
        format!(r#" w:hanging="{first}""#)
    } else {
        format!(r#" w:firstLine="{first}""#)
    };
    let before = twips(p.before + extra)?;
    let align = match p.align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
    };
    let mut runs = String::new();
    let mut mark = 2;
    for Run {
        text: value,
        size,
        bold,
        italic,
    } in p.runs
    {
        if !size.is_finite() || size <= 0. || size > 1638. {
            return Err("Word 字号无效。".into());
        }
        let sz = ((size * 2.).round() as i32).max(1);
        mark = mark.max(sz);
        runs.push_str("<w:r><w:rPr>");
        if bold {
            runs.push_str("<w:b/><w:bCs/>")
        }
        if italic {
            runs.push_str("<w:i/><w:iCs/>")
        }
        write!(
            runs,
            r#"<w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/></w:rPr>"#
        )?;
        text(&mut runs, &value)?;
        runs.push_str("</w:r>");
    }
    let props = format!(
        r#"<w:widowControl w:val="0"/><w:snapToGrid w:val="0"/><w:spacing w:before="{before}" w:after="0" w:line="240" w:lineRule="auto"/><w:ind w:left="{left}"{inset}/><w:jc w:val="{align}"/><w:rPr><w:sz w:val="{mark}"/></w:rPr>"#
    );
    Ok(Para { props, runs })
}
pub(super) fn image(p: &Picture, extra: f32, id: u32) -> Result<Para> {
    let left = twips(p.left)?;
    let before = twips(p.before + extra)?;
    let (cx, cy) = (emu(p.width)?, emu(p.height)?);
    let line = twips(p.height)?.max(1);
    let props = format!(
        r#"<w:snapToGrid w:val="0"/><w:spacing w:before="{before}" w:after="0" w:line="{line}" w:lineRule="exact"/><w:ind w:left="{left}"/><w:rPr><w:sz w:val="2"/></w:rPr>"#
    );
    let runs = format!(
        r#"<w:r><w:rPr><w:sz w:val="2"/></w:rPr><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="Image {id}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Image {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="img{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    );
    Ok(Para { props, runs })
}
