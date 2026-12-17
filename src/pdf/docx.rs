//! Page-local layout in PDF points, decoupled from PDFium handles and Word XML.
mod layout;
mod writer;
use pdfium_render::prelude::{PdfDocument, PdfPage};
pub(super) use writer::Writer;

pub(super) fn extract(document: &PdfDocument<'_>, page: &PdfPage<'_>) -> Result<Page, String> {
    layout::extract(document, page)
}

#[derive(Debug)]
pub(super) struct Page {
    width: f32,
    height: f32,
    /// Left, top, right, bottom, relative to the displayed crop.
    margins: [f32; 4],
    blocks: Vec<Block>,
}

#[derive(Debug)]
enum Block {
    Paragraph(Paragraph),
    Image(Picture),
    Columns {
        left: Vec<Block>,
        right: Vec<Block>,
        widths: [f32; 2],
        gutter: f32,
        before: f32,
    },
}

#[derive(Debug)]
struct Paragraph {
    runs: Vec<Run>,
    left: f32,
    first_line: f32,
    before: f32,
    align: Align,
}
#[derive(Debug)]
struct Run {
    text: String,
    size: f32,
    bold: bool,
    italic: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}
#[derive(Debug)]
struct Picture {
    png: Vec<u8>,
    width: f32,
    height: f32,
    left: f32,
    before: f32,
}
impl Page {
    pub(super) fn is_blank(&self) -> bool {
        self.blocks.is_empty()
    }
}
