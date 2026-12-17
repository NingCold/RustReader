//! Append a printable page-content XObject. Existing page streams, resources, widget
//! annotations and any sibling pages inheriting those resources remain unchanged.
use super::*;
use crate::editing::overlay::{OverlayContent, Placement};
use std::fmt::Write as _;

impl PdfEdit {
    pub(super) fn place_overlay(
        &mut self,
        placement: Placement,
        corners: [[f32; 2]; 3],
    ) -> Result<()> {
        placement.validate()?;
        if let Some(reason) = super::forms::snapshot(&self.document).restriction {
            return Err(format!("此文档不能安全放置页面内容：{reason}").into());
        }
        let p = *self.pages().get(placement.page).ok_or("文件页不存在。")?;
        let doc = &mut self.document;
        materialize_inheritance(doc, &[p])?;
        let page = doc.get_dictionary(p)?;
        let mut resources = page
            .get(b"Resources")
            .ok()
            .map(|r| -> Result<_> { Ok(resolved(doc, r)?.as_dict()?.clone()) })
            .transpose()?
            .unwrap_or_default();
        let mut xobjects = resources
            .get(b"XObject")
            .ok()
            .map(|v| -> Result<_> { Ok(resolved(doc, v)?.as_dict()?.clone()) })
            .transpose()?
            .unwrap_or_default();
        let original = match page.get(b"Contents") {
            Ok(o) => match resolved(doc, o)? {
                Object::Array(a) => {
                    for v in a {
                        if v.as_reference().is_err() || resolved(doc, v)?.as_stream().is_err() {
                            return Err("页面内容流数组异常，未修改。".into());
                        }
                    }
                    a.clone()
                }
                Object::Stream(_) if o.as_reference().is_ok() => vec![o.clone()],
                Object::Null => Vec::new(),
                _ => return Err("页面内容结构不支持，未修改。".into()),
            },
            Err(_) => Vec::new(),
        };
        let visual = match placement.content {
            OverlayContent::Text(s) => {
                let (id, w, h) = super::forms::text_form(doc, &s)?;
                Visual {
                    id,
                    box_size: [w, h],
                    aspect: w / h,
                }
            }
            OverlayContent::Check => form(
                doc,
                [100., 100.],
                "0.08 0.12 0.17 RG 10 w 1 J 1 j 9 47 m 37 16 l 91 85 l S".into(),
            ),
            OverlayContent::Ink { aspect, strokes } => {
                let size = [100. * aspect, 100.];
                let mut path = "0.08 0.12 0.17 RG 3.5 w 1 J 1 j\n".to_owned();
                for line in &strokes {
                    for (i, [x, y]) in line.iter().enumerate() {
                        writeln!(
                            path,
                            "{:.4} {:.4} {}",
                            x * size[0],
                            (1. - y) * size[1],
                            if i == 0 { "m" } else { "l" }
                        )?;
                    }
                    path.push_str("S\n");
                }
                form(doc, size, path)
            }
            OverlayContent::Image {
                width,
                height,
                rgba,
                ..
            } => image(doc, width, height, &rgba)?,
        };
        let name = (1..)
            .map(|n| format!("RRFill{n}"))
            .find(|n| !xobjects.has(n.as_bytes()))
            .unwrap();
        let matrix = fit_matrix(corners, &visual)?;
        xobjects.set(name.clone(), visual.id);
        resources.set("XObject", xobjects);
        let mut parts = Vec::with_capacity(original.len() + 2);
        let mut content = String::new();
        if !original.is_empty() {
            // Contain the old streams' final CTM, clip, paint and transparency state.
            parts.push(
                doc.add_object(Stream::new(dictionary! {}, b"q\n".to_vec()))
                    .into(),
            );
            parts.extend(original);
            content.push_str("\nQ\n");
        }
        let [a, b, c, d, e, f] = matrix;
        writeln!(
            content,
            "q {a:.8} {b:.8} {c:.8} {d:.8} {e:.8} {f:.8} cm /{name} Do Q"
        )?;
        parts.push(
            doc.add_object(Stream::new(dictionary! {}, content.into_bytes()))
                .into(),
        );
        let page = doc.get_dictionary_mut(p)?;
        page.set("Resources", resources);
        page.set("Contents", parts);
        Ok(())
    }
}
struct Visual {
    id: ObjectId,
    box_size: [f32; 2],
    aspect: f32,
}
fn form(doc: &mut Document, size: [f32; 2], path: String) -> Visual {
    let [w, h] = size;
    let id = doc.add_object(Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Form",
        "BBox"=>vec![0.into(),0.into(),w.into(),h.into()],"Resources"=>Dictionary::new()},
        path.into_bytes(),
    ));
    Visual {
        id,
        box_size: size,
        aspect: w / h,
    }
}
fn image(doc: &mut Document, w: u32, h: u32, rgba: &[u8]) -> Result<Visual> {
    Ok(Visual {
        id: image_xobject(doc, w, h, rgba)?,
        box_size: [1., 1.],
        aspect: w as f32 / h as f32,
    })
}
pub(super) fn image_xobject(doc: &mut Document, w: u32, h: u32, rgba: &[u8]) -> Result<ObjectId> {
    let mut dict = dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>i64::from(w),"Height"=>i64::from(h),
    "ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8};
    let (pixels, _) = rgba.as_chunks::<4>();
    if pixels.iter().any(|p| p[3] != 255) {
        let mut mask = dict.clone();
        mask.set("ColorSpace", "DeviceGray");
        let mut stream = Stream::new(mask, pixels.iter().map(|p| p[3]).collect());
        stream.compress()?;
        dict.set("SMask", doc.add_object(stream));
        if doc.version.as_str() < "1.4" {
            let catalog = doc.catalog_mut()?;
            if !catalog.has(b"Version") || catalog.get(b"Version")?.as_name()? < b"1.4".as_slice() {
                catalog.set("Version", "1.4");
            }
        }
    }
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for pixel in pixels {
        rgb.extend_from_slice(&pixel[..3]);
    }
    let mut stream = Stream::new(dict, rgb);
    stream.compress()?;
    Ok(doc.add_object(stream))
}
// Corners are bottom-left, bottom-right, top-left in real PDF coordinates. Images
// paint into the unit square; Form XObjects paint in their intrinsic font/ink space.
fn fit_matrix(corners: [[f32; 2]; 3], visual: &Visual) -> Result<[f32; 6]> {
    let [o, right, top] = corners;
    let x = [right[0] - o[0], right[1] - o[1]];
    let y = [top[0] - o[0], top[1] - o[1]];
    let w = x[0].hypot(x[1]);
    let h = y[0].hypot(y[1]);
    if !w.is_finite()
        || !h.is_finite()
        || w <= 0.
        || h <= 0.
        || !visual.aspect.is_finite()
        || visual.aspect <= 0.
    {
        return Err("页面或放置区域的尺寸无效。".into());
    }
    let sx = (h * visual.aspect / w).min(1.);
    let sy = (w / (visual.aspect * h)).min(1.);
    Ok([
        x[0] * sx / visual.box_size[0],
        x[1] * sx / visual.box_size[0],
        y[0] * sy / visual.box_size[1],
        y[1] * sy / visual.box_size[1],
        o[0] + y[0] * (1. - sy),
        o[1] + y[1] * (1. - sy),
    ])
}
