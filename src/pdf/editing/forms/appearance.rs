use super::{Result, prop, resolved};
use lopdf::{
    Dictionary, Document, Object, ObjectId, Stream,
    content::{Content, Operation},
    dictionary,
};
use std::fmt::Write;

fn vector(doc: &Document, o: &Object, n: usize) -> Result<Vec<f32>> {
    let a = resolved(doc, o)?.as_array()?;
    if a.len() != n {
        return Err("控件坐标无效。".into());
    }
    let a = a
        .iter()
        .map(Object::as_float)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if a.iter().any(|v| !v.is_finite()) {
        return Err("控件几何无效。".into());
    }
    Ok(a)
}
fn default_style(doc: &Document, field: ObjectId) -> Result<(f32, String)> {
    let acro = resolved(doc, doc.catalog()?.get(b"AcroForm")?)?.as_dict()?;
    let da = prop(doc, field, b"DA")?.or_else(|| acro.get(b"DA").ok());
    let mut size = 0.;
    let mut color = String::from("0 g");
    if let Some(da) = da {
        for op in Content::decode(resolved(doc, da)?.as_str()?)?.operations {
            match op.operator.as_str() {
                "Tf" => size = op.operands.last().ok_or("字体参数无效。")?.as_float()?,
                "g" | "rg" | "k" => {
                    let vals = op
                        .operands
                        .iter()
                        .map(Object::as_float)
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    if vals.iter().any(|n| !n.is_finite())
                        || vals.len()
                            != match op.operator.as_str() {
                                "g" => 1,
                                "rg" => 3,
                                _ => 4,
                            }
                    {
                        return Err("字段颜色无效。".into());
                    }
                    color = format!(
                        "{} {}",
                        vals.iter()
                            .map(|v| format!("{v:.4}"))
                            .collect::<Vec<_>>()
                            .join(" "),
                        op.operator
                    );
                }
                "cs" | "sc" | "scn" => return Err("字段使用自定义色彩空间，暂不能重绘。".into()),
                _ => {}
            }
        }
    }
    if !size.is_finite() || size < 0. {
        return Err("字段字号无效。".into());
    }
    Ok((size, color))
}
fn blank_stream(doc: &Document, widget: &Dictionary) -> Result<Stream> {
    let r = vector(doc, widget.get(b"Rect")?, 4)?;
    let (w, h) = ((r[2] - r[0]).abs(), (r[3] - r[1]).abs());
    let mut content = String::new();
    let mk = widget
        .get(b"MK")
        .ok()
        .map(|o| {
            resolved(doc, o)?
                .as_dict()
                .map_err(Box::<dyn std::error::Error>::from)
        })
        .transpose()?;
    if let Some(m) = mk {
        if m.get(b"R")
            .ok()
            .map(Object::as_i64)
            .transpose()?
            .unwrap_or(0)
            != 0
            || m.has(b"I")
        {
            return Err("旋转或自定义图标控件没有原外观，暂不能重绘。".into());
        }
        let mut bw = 1.;
        if let Ok(bs) = widget.get(b"BS") {
            let bs = resolved(doc, bs)?.as_dict()?;
            if bs
                .get(b"S")
                .and_then(Object::as_name)
                .is_ok_and(|s| s != b"S")
            {
                return Err("特殊边框缺少原外观。".into());
            }
            bw = bs
                .get(b"W")
                .ok()
                .map(Object::as_float)
                .transpose()?
                .unwrap_or(1.);
        }
        for (key, stroke) in [(b"BG".as_slice(), false), (b"BC".as_slice(), true)] {
            if let Ok(c) = m.get(key) {
                let a = resolved(doc, c)?.as_array()?;
                let op = match (a.len(), stroke) {
                    (0, _) => continue,
                    (1, false) => "g",
                    (3, false) => "rg",
                    (4, false) => "k",
                    (1, true) => "G",
                    (3, true) => "RG",
                    (4, true) => "K",
                    _ => return Err("控件颜色无效。".into()),
                };
                for v in a {
                    write!(content, "{} ", v.as_float()?)?
                }
                if stroke {
                    if bw > 0. {
                        writeln!(
                            content,
                            "{op} {bw} w {} {} {} {} re S",
                            bw / 2.,
                            bw / 2.,
                            w - bw,
                            h - bw
                        )?
                    }
                } else {
                    writeln!(content, "{op} 0 0 {w} {h} re f")?
                }
            }
        }
    } else if widget.has(b"Border") {
        return Err("非标准边框缺少原外观，暂不能重绘。".into());
    }
    Ok(Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),w.into(),h.into()]},
        content.into_bytes(),
    ))
}
fn window(ops: &[Operation]) -> Result<Option<(usize, usize)>> {
    let mut depth = 0i32;
    let mut start = None;
    let mut found = None;
    for (i, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "BMC" | "BDC" => {
                if op.operands.first().and_then(|o| o.as_name().ok()) == Some(b"Tx") {
                    if start.is_some() || found.is_some() {
                        return Err("控件包含多个文字外观区。".into());
                    }
                    start = Some((i, depth));
                }
                depth += 1
            }
            "EMC" => {
                depth -= 1;
                if depth < 0 {
                    return Err("外观标记不匹配。".into());
                }
                if start.is_some_and(|(_, d)| d == depth) {
                    found = Some((start.take().unwrap().0, i));
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err("外观标记不匹配。".into());
    }
    Ok(found)
}
pub(super) fn value(
    doc: &mut Document,
    field: ObjectId,
    widget: ObjectId,
    value: &str,
    multiline: bool,
) -> Result<()> {
    let d = doc.get_dictionary(widget)?.clone();
    let mut ap = d
        .get(b"AP")
        .ok()
        .map(|o| {
            resolved(doc, o)?
                .as_dict()
                .cloned()
                .map_err(Box::<dyn std::error::Error>::from)
        })
        .transpose()?
        .unwrap_or_default();
    if ap.has(b"R") || ap.has(b"D") {
        return Err("文字控件含不同交互外观，暂不能一致重绘。".into());
    }
    let mut stream = if let Ok(n) = ap.get(b"N") {
        resolved(doc, n)?.as_stream()?.clone()
    } else {
        blank_stream(doc, &d)?
    };
    if stream.dict.has(b"F") {
        return Err("外部文件外观暂不支持。".into());
    }
    let bbox = vector(doc, stream.dict.get(b"BBox")?, 4)?;
    let (left, bottom, w, h) = (bbox[0], bbox[1], bbox[2] - bbox[0], bbox[3] - bbox[1]);
    if w <= 4. || h <= 4. {
        return Err("字段的显示区域太小。".into());
    }
    let ops = Content::decode(&stream.get_plain_content_with_limit(8 * 1024 * 1024)?)?.operations;
    let marker = window(&ops)?;
    if marker.is_none()
        && ops
            .iter()
            .any(|o| matches!(o.operator.as_str(), "BT" | "Do" | "BI"))
    {
        return Err("非标准文字外观没有可替换标记，保留原样。".into());
    }
    let (size, color) = default_style(doc, field)?;
    let q = match prop(doc, field, b"Q")? {
        Some(o) => o.as_i64()?,
        None => {
            let ac = resolved(doc, doc.catalog()?.get(b"AcroForm")?)?.as_dict()?;
            ac.get(b"Q")
                .ok()
                .map(Object::as_i64)
                .transpose()?
                .unwrap_or(0)
        }
    };
    if !(0..=2).contains(&q) {
        return Err("未知的文字对齐方式。".into());
    }
    let mut resources = stream
        .dict
        .get(b"Resources")
        .ok()
        .map(|v| {
            resolved(doc, v)?
                .as_dict()
                .cloned()
                .map_err(Box::<dyn std::error::Error>::from)
        })
        .transpose()?
        .unwrap_or_default();
    let mut fonts = resources
        .get(b"Font")
        .ok()
        .map(|v| {
            resolved(doc, v)?
                .as_dict()
                .cloned()
                .map_err(Box::<dyn std::error::Error>::from)
        })
        .transpose()?
        .unwrap_or_default();
    // Remove only resources for previously generated text replaced in this AP.
    if let Some((start, end)) = marker {
        for op in &ops[start..=end] {
            if op.operator == "Tf"
                && let Some(n) = op.operands.first().and_then(|v| v.as_name().ok())
                && n.starts_with(b"RRFieldFont")
                && !ops[..start]
                    .iter()
                    .chain(&ops[end + 1..])
                    .any(|o| o.operands.iter().any(|v| v.as_name().ok() == Some(n)))
            {
                fonts.remove(n);
            }
        }
    }
    let prefix = (0usize..)
        .map(|k| format!("RRFieldFont{k}_"))
        .find(|p| !fonts.iter().any(|(n, _)| n.starts_with(p.as_bytes())))
        .unwrap();
    if value.chars().count() > 16384 {
        return Err("字段文字超过 16384 字。".into());
    }
    let aw = w - 4.;
    let ah = h - 4.;
    let requested = if size == 0. { 12. } else { size };
    let lines = if multiline {
        super::text::wrap(value, aw, requested)?
    } else {
        vec![value.to_owned()]
    };
    if lines.len() as f32 * 2. > ah {
        return Err("行数过多，字段无法清晰显示。".into());
    }
    let mut line_forms = Vec::new();
    let mut longest = 0f32;
    let mut height = 0f32;
    for (number, line) in lines.into_iter().enumerate() {
        let form = if line.is_empty() {
            None
        } else {
            let row = super::text::text_line(doc, &line, &format!("{prefix}{number}_"))?;
            longest = longest.max(row.width);
            height = height.max(row.height);
            for (k, v) in &row.fonts {
                fonts.set(k.clone(), v.clone());
            }
            Some((row.content, row.width))
        };
        line_forms.push(form);
    }
    let mut paint = format!(
        "/Tx BMC\nq\n{:.3} {:.3} {aw:.3} {ah:.3} re W n\n{color}\n",
        left + 2.,
        bottom + 2.
    );
    if height > 0. {
        let n = line_forms.len() as f32;
        let scale = (requested / 12.).min(aw / longest).min(ah / (n * height));
        if scale * 12. < 2. {
            return Err("文字过长，字段无法清晰显示。".into());
        }
        for (i, f) in line_forms.into_iter().enumerate() {
            if let Some((text, lw)) = f {
                let x = left
                    + 2.
                    + match q {
                        1 => (aw - lw * scale) / 2.,
                        2 => aw - lw * scale,
                        _ => 0.,
                    };
                let y = if multiline {
                    bottom + h - 2. - (i + 1) as f32 * height * scale
                } else {
                    bottom + (h - height * scale) / 2.
                };
                // Adobe treats the widget's /Tx as variable text: its BT/Tj must
                // be directly inside the marked content, not inside a nested Do.
                writeln!(
                    paint,
                    "q {scale:.5} 0 0 {scale:.5} {x:.4} {y:.4} cm\n{text}Q"
                )?;
            }
        }
    }
    paint.push_str("Q\nEMC\n");
    let (start, end) = marker.map_or((ops.len(), ops.len()), |(s, e)| (s, e + 1));
    let mut content = Content {
        operations: ops[..start].to_vec(),
    }
    .encode()?;
    content.push(b'\n');
    content.extend(paint.bytes());
    content.extend(
        Content {
            operations: ops[end..].to_vec(),
        }
        .encode()?,
    );
    resources.set("Font", fonts);
    stream.dict.set("Resources", resources);
    stream.set_plain_content(content);
    stream.compress()?;
    let id = doc.add_object(stream);
    ap.set("N", id);
    doc.get_dictionary_mut(widget)?.set("AP", ap);
    Ok(())
}
