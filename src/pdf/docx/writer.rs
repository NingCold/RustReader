//! Write page content incrementally. Images enter the ZIP immediately; the
//! main XML is spooled beside the destination. Only the final paragraph of one
//! page waits for the next page, so its own pPr can carry the section break.
use super::{Align, Block, Page, Paragraph, Picture, Run};
use std::{
    fs::File,
    io::{self, BufWriter, Seek, Write},
};
use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
mod markup;
mod package;
use markup::Para;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Public<T> = std::result::Result<T, String>;

pub(in crate::pdf) struct Writer {
    zip: ZipWriter<NamedTempFile>,
    body: BufWriter<File>,
    pending: Option<(Para, String)>,
    images: u32,
    failed: bool,
}

#[cfg(test)]
mod tests;
fn options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(method)
}
impl Writer {
    pub(in crate::pdf) fn new(file: NamedTempFile) -> Public<Self> {
        let start = || -> Result<Self> {
            let mut body = BufWriter::new(tempfile::tempfile_in(
                file.path().parent().ok_or("Word 临时文件目录不存在。")?,
            )?);
            body.write_all(package::BODY.as_bytes())?;
            Ok(Self {
                zip: ZipWriter::new(file),
                body,
                pending: None,
                images: 0,
                failed: false,
            })
        };
        start().map_err(|e| format!("无法创建 Word 临时文件：{e}"))
    }
    pub(in crate::pdf) fn push(&mut self, page: Page) -> Public<()> {
        if self.failed {
            return Err("Word 写入已中止。".into());
        }
        self.page(page).map_err(|e| {
            self.failed = true;
            format!("无法写入 Word 页面：{e}")
        })
    }
    fn page(&mut self, page: Page) -> Result<()> {
        let sect = markup::section(page.width, page.height, page.margins)?;
        if let Some((p, s)) = self.pending.take() {
            p.write(&mut self.body, &s)?;
        }
        let width = page.width - page.margins[0] - page.margins[2];
        let mut blocks = page.blocks.into_iter().peekable();
        let mut last = None;
        while let Some(b) = blocks.next() {
            let para = self.block(b, width, 0.)?;
            if blocks.peek().is_none() {
                last = para;
            } else if let Some(p) = para {
                p.write(&mut self.body, "")?;
            }
        }
        // Blank pages and pages ending in a table still need a paragraph to
        // carry the section properties. This marker is only one twip tall.
        self.pending = Some((last.unwrap_or_else(Para::empty), sect));
        Ok(())
    }
    fn block(&mut self, block: Block, width: f32, extra: f32) -> Result<Option<Para>> {
        Ok(match block {
            Block::Paragraph(p) => Some(markup::paragraph(p, extra)?),
            Block::Image(p) => {
                let next = self
                    .images
                    .checked_add(1)
                    .ok_or("Word 图片数量超出范围。")?;
                let para = markup::image(&p, extra, next)?;
                if !p.png.starts_with(b"\x89PNG\r\n\x1a\n") {
                    return Err("Word 图片不是 PNG。".into());
                }
                self.zip.start_file(
                    format!("word/media/image{next}.png"),
                    options(CompressionMethod::Stored),
                )?;
                self.zip.write_all(&p.png)?;
                self.images = next;
                Some(para)
            }
            Block::Columns {
                left,
                right,
                widths: [l, r],
                gutter,
                before,
            } => {
                let (lt, rt, gt) = (markup::twips(l)?, markup::twips(r)?, markup::twips(gutter)?);
                let total = lt + rt + gt;
                if lt == 0 || rt == 0 || total > markup::twips(width)? + 2 {
                    return Err("双栏宽度超出 Word 正文范围。".into());
                }
                let b = &mut self.body;
                write!(
                    b,
                    r#"<w:tbl><w:tblPr><w:tblW w:w="{total}" w:type="dxa"/><w:tblBorders><w:top w:val="nil"/><w:left w:val="nil"/><w:bottom w:val="nil"/><w:right w:val="nil"/><w:insideH w:val="nil"/><w:insideV w:val="nil"/></w:tblBorders><w:tblLayout w:type="fixed"/><w:tblCellMar>"#
                )?;
                for side in ["top", "left", "bottom", "right"] {
                    write!(b, r#"<w:{side} w:w="0" w:type="dxa"/>"#)?;
                }
                write!(
                    b,
                    r#"</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{lt}"/>"#
                )?;
                if gt > 0 {
                    write!(b, r#"<w:gridCol w:w="{gt}"/>"#)?;
                }
                write!(b, r#"<w:gridCol w:w="{rt}"/></w:tblGrid><w:tr>"#)?;
                self.cell(left, l, lt, before + extra)?;
                if gt > 0 {
                    self.cell(vec![], gutter, gt, 0.)?;
                }
                self.cell(right, r, rt, before + extra)?;
                self.body.write_all(b"</w:tr></w:tbl>")?;
                None
            }
        })
    }
    fn cell(&mut self, blocks: Vec<Block>, width: f32, twips: i32, before: f32) -> Result<()> {
        write!(
            self.body,
            r#"<w:tc><w:tcPr><w:tcW w:type="dxa" w:w="{twips}"/><w:vAlign w:val="top"/></w:tcPr>"#
        )?;
        let mut ends_in_para = false;
        for (i, b) in blocks.into_iter().enumerate() {
            let para = self.block(b, width, if i == 0 { before } else { 0. })?;
            ends_in_para = para.is_some();
            if let Some(p) = para {
                p.write(&mut self.body, "")?;
            }
        }
        if !ends_in_para {
            Para::empty().write(&mut self.body, "")?;
        }
        self.body.write_all(b"</w:tc>")?;
        Ok(())
    }
    pub(in crate::pdf) fn finish(self) -> Public<NamedTempFile> {
        self.finish_inner()
            .map_err(|e| format!("Word 文件未完成：{e}"))
    }
    fn finish_inner(mut self) -> Result<NamedTempFile> {
        if self.failed {
            return Err("此前写入失败，不能生成不完整的文件。".into());
        }
        let (p, sect) = self.pending.take().ok_or("没有可导出的页面。")?;
        p.write(&mut self.body, "")?;
        write!(self.body, "{sect}</w:body></w:document>")?;
        self.body.flush()?;
        self.body.get_mut().rewind()?;
        let deflated = options(CompressionMethod::Deflated);
        self.zip.start_file("word/document.xml", deflated)?;
        io::copy(self.body.get_mut(), &mut self.zip)?;
        for (part, data) in [
            ("[Content_Types].xml", package::TYPES),
            ("_rels/.rels", package::ROOT_REL),
            ("word/styles.xml", package::STYLES),
        ] {
            self.zip.start_file(part, deflated)?;
            self.zip.write_all(data.as_bytes())?;
        }
        self.zip
            .start_file("word/_rels/document.xml.rels", deflated)?;
        self.zip.write_all(package::DOC_RELS.as_bytes())?;
        for i in 1..=self.images {
            write!(
                self.zip,
                r#"<Relationship Id="img{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image{i}.png"/>"#
            )?;
        }
        self.zip.write_all(b"</Relationships>")?;
        let mut file = self.zip.finish()?;
        file.flush()?;
        file.rewind()?;
        Ok(file)
    }
}
