use super::{Result, cmap, core_widths};
use lopdf::{Dictionary, Document, Object};
use skrifa::{FontRef, raw::TableProvider};
use std::collections::{BTreeMap, HashMap};

pub(super) struct Font {
    pub bytes: usize,
    pub inverse: HashMap<char, Option<u16>>,
    pub glyphs: BTreeMap<u16, (char, f64)>,
    pub ascent: f64,
    pub descent: f64,
}
fn val<'a>(d: &'a Document, f: &'a Dictionary, key: &[u8]) -> Result<&'a Object> {
    Ok(d.dereference(f.get(key)?)?.1)
}
fn metric(d: &Document, descriptor: Option<&Dictionary>, name: &[u8], default: f64) -> Result<f64> {
    let Some(desc) = descriptor else {
        return Ok(default);
    };
    Ok(if desc.has(name) {
        val(d, desc, name)?.as_float()? as f64
    } else {
        default
    })
}
fn cid_widths(d: &Document, f: &Dictionary) -> Result<BTreeMap<u16, f64>> {
    let mut widths = BTreeMap::new();
    let Some(a) = f.get(b"W").ok() else {
        return Ok(widths);
    };
    let a = d.dereference(a)?.1.as_array()?;
    let mut i = 0;
    while i < a.len() {
        let first = u16::try_from(a[i].as_i64()?)?;
        i += 1;
        let v = d.dereference(a.get(i).ok_or("CID 字宽不完整。")?)?.1;
        i += 1;
        match v {
            Object::Array(nums) => {
                for (j, v) in nums.iter().enumerate() {
                    let n = first
                        .checked_add(u16::try_from(j)?)
                        .ok_or("CID 字宽越界。")?;
                    if widths.insert(n, f64::from(v.as_float()?)).is_some() {
                        return Err("CID 字宽重复。".into());
                    }
                }
            }
            Object::Integer(end) => {
                let end = u16::try_from(*end)?;
                let width = f64::from(a.get(i).ok_or("CID 字宽不完整。")?.as_float()?);
                i += 1;
                if end < first {
                    return Err("CID 字宽倒置。".into());
                }
                for n in first..=end {
                    if widths.insert(n, width).is_some() {
                        return Err("CID 字宽重复。".into());
                    }
                }
            }
            _ => return Err("未知 CID 字宽。".into()),
        }
    }
    Ok(widths)
}
impl Font {
    pub fn read(doc: &Document, f: &Dictionary) -> Result<Self> {
        let subtype = val(doc, f, b"Subtype")?.as_name()?;
        let base = val(doc, f, b"BaseFont")?.as_name()?;
        let composite = subtype == b"Type0";
        let bytes = if composite { 2 } else { 1 };
        if !matches!(subtype, b"Type0" | b"Type1" | b"TrueType") {
            return Err("该字体字形结构暂只读。".into());
        }
        let face = if composite {
            if val(doc, f, b"Encoding")?.as_name().ok() != Some(b"Identity-H") {
                return Err("仅支持水平 Identity-H 的复合字体。".into());
            }
            let ds = val(doc, f, b"DescendantFonts")?.as_array()?;
            if ds.len() != 1 {
                return Err("复合字体后代数量异常。".into());
            }
            let m = doc.dereference(&ds[0])?.1.as_dict()?;
            if val(doc, m, b"Subtype")?.as_name()? != b"CIDFontType2" {
                return Err("此 CID 字体不是可核对字形索引的 TrueType 字体。".into());
            }
            m
        } else {
            f
        };
        let descriptor = if face.has(b"FontDescriptor") {
            Some(val(doc, face, b"FontDescriptor")?.as_dict()?)
        } else {
            None
        };
        let core = core_widths::width(base, 'A').is_some();
        let mapping = if f.has(b"ToUnicode") {
            let s = val(doc, f, b"ToUnicode")?.as_stream()?;
            if s.dict.has(b"UseCMap") {
                return Err("继承的字体字符映射暂只读。".into());
            }
            cmap::parse(&s.get_plain_content_with_limit(4 * 1024 * 1024)?, bytes)?
        } else if !composite && (core || f.has(b"Encoding")) {
            let enc = f
                .get(b"Encoding")
                .ok()
                .map(|v| {
                    doc.dereference(v)?
                        .1
                        .as_name()
                        .map_err(Box::<dyn std::error::Error>::from)
                })
                .transpose()?;
            if !matches!(
                enc,
                None | Some(b"WinAnsiEncoding" | b"MacRomanEncoding" | b"StandardEncoding")
            ) {
                return Err("缺少可靠的 Unicode 字符映射。".into());
            }
            let encoding = f.get_font_encoding_with_limit(doc, 4 * 1024 * 1024)?;
            if !matches!(encoding, lopdf::Encoding::OneByteEncoding(_)) {
                return Err("缺少可靠的单字节编码。".into());
            }
            (0u16..=255)
                .map(|i| {
                    let s = encoding.bytes_to_string(&[i as u8])?;
                    let mut it = s.chars();
                    let v = it.next().filter(|_| it.next().is_none());
                    Ok((i, v))
                })
                .collect::<Result<_>>()?
        } else {
            return Err("原字体缺少可靠的 Unicode 映射，不能反向编码。".into());
        };
        let widths = if composite {
            cid_widths(doc, face)?
        } else if f.has(b"Widths") {
            let first = u16::try_from(val(doc, f, b"FirstChar")?.as_i64()?)?;
            let last = u16::try_from(val(doc, f, b"LastChar")?.as_i64()?)?;
            let a = val(doc, f, b"Widths")?.as_array()?;
            if last < first || last > 255 || a.len() != usize::from(last - first) + 1 {
                return Err("原字体字宽表范围不一致。".into());
            }
            (first..=last)
                .zip(a)
                .map(|(k, v)| Ok((k, f64::from(v.as_float()?))))
                .collect::<Result<_>>()?
        } else if core {
            BTreeMap::new()
        } else {
            return Err("原字体缺少可验证字宽。".into());
        };
        let dw = if composite && face.has(b"DW") {
            f64::from(val(doc, face, b"DW")?.as_float()?)
        } else {
            1000.
        };
        let data = descriptor
            .filter(|d| d.has(b"FontFile2"))
            .map(|fd| {
                Ok::<_, Box<dyn std::error::Error>>(
                    val(doc, fd, b"FontFile2")?
                        .as_stream()?
                        .get_plain_content_with_limit(64 * 1024 * 1024)?,
                )
            })
            .transpose()?;
        if !core && data.is_none() {
            return Err("原字体未嵌入可验证的 TrueType 字形。".into());
        }
        let program = data
            .as_deref()
            .map(|d| FontRef::from_index(d, 0))
            .transpose()?;
        let num = program
            .as_ref()
            .map(|p| p.maxp().map(|m| m.num_glyphs()))
            .transpose()?
            .unwrap_or(0);
        let cid_map = if composite && face.has(b"CIDToGIDMap") {
            match val(doc, face, b"CIDToGIDMap")? {
                Object::Name(n) if n == b"Identity" => None,
                Object::Stream(s) => Some(s.get_plain_content_with_limit(131072)?),
                _ => return Err("CID 到字形的映射无法核对。".into()),
            }
        } else {
            None
        };
        let mut glyphs = BTreeMap::new();
        let mut inverse = HashMap::new();
        for (code, ch) in mapping {
            let Some(ch) = ch else { continue };
            let width = if composite {
                Some(widths.get(&code).copied().unwrap_or(dw))
            } else if !widths.is_empty() {
                widths.get(&code).copied()
            } else {
                core_widths::width(base, ch)
            };
            let Some(width) = width.filter(|w| w.is_finite() && *w > 0. && *w < 10000.) else {
                continue;
            };
            if let Some(ttf) = &program {
                let rendered = if composite {
                    let gid = if let Some(m) = &cid_map {
                        let p = 2 * usize::from(code);
                        m.get(p..p + 2)
                            .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
                    } else {
                        code
                    };
                    gid > 0 && gid < num
                } else {
                    let cmap = ttf.cmap()?;
                    let mut any = false;
                    for e in cmap.encoding_records() {
                        let sub = e.subtable(cmap.offset_data())?;
                        // Symbolic PDF fonts may index either byte or F000+byte;
                        // MacRoman custom subsets (including ReportLab) use the raw byte.
                        let ids = match e.platform_id() as u16 {
                            0 => [ch as u32, ch as u32],
                            1 => [u32::from(code), u32::from(code)],
                            3 if e.encoding_id() == 0 => {
                                [u32::from(code), 0xf000 + u32::from(code)]
                            }
                            3 => [ch as u32, ch as u32],
                            _ => continue,
                        };
                        if ids.iter().any(|&c| {
                            sub.map_codepoint(c).is_some_and(|gid| {
                                gid.to_u32() > 0 && gid.to_u32() < u32::from(num)
                            })
                        }) {
                            any = true;
                            break;
                        }
                    }
                    any
                };
                if !rendered {
                    continue;
                }
            }
            glyphs.insert(code, (ch, width));
            inverse
                .entry(ch)
                .and_modify(|v| *v = None)
                .or_insert(Some(code));
        }
        let ascent = metric(doc, descriptor, b"Ascent", 800.)?;
        let descent = metric(doc, descriptor, b"Descent", -220.)?;
        if glyphs.is_empty() || !ascent.is_finite() || !descent.is_finite() || ascent <= descent {
            return Err("原字体没有可用字形或度量。".into());
        }
        Ok(Self {
            bytes,
            inverse,
            glyphs,
            ascent,
            descent,
        })
    }
    pub fn codes<'a>(&'a self, b: &'a [u8]) -> Result<impl Iterator<Item = u16> + 'a> {
        if !b.len().is_multiple_of(self.bytes) {
            return Err("原字符代码不完整。".into());
        }
        Ok(b.chunks_exact(self.bytes).map(|v| {
            if v.len() == 1 {
                u16::from(v[0])
            } else {
                u16::from_be_bytes([v[0], v[1]])
            }
        }))
    }
}
