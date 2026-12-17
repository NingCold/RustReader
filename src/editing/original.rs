//! One draw occurrence in one revision of a page, not a reusable font/image resource.
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OriginalId {
    pub page: usize,
    pub(crate) session: u64,
    pub(crate) revision: u64,
    pub(crate) op: usize,
}
#[derive(Clone, Debug)]
pub enum OriginalKind {
    Text(String),
    Image { width: u32, height: u32 },
}
#[derive(Clone, Debug)]
pub struct OriginalObject {
    pub id: OriginalId,
    pub kind: OriginalKind,
    pub bounds: Option<[f32; 4]>,
    pub restriction: Option<String>,
}
#[derive(Clone, Debug)]
pub struct OriginalPage {
    pub page: usize,
    pub objects: Vec<OriginalObject>,
    pub restriction: Option<String>,
    pub notices: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}
#[derive(Clone, Debug)]
pub enum OriginalEdit {
    ReplaceText { id: OriginalId, text: String },
    ReplaceImage { id: OriginalId, image: ImageData },
    Delete { id: OriginalId },
}
impl OriginalEdit {
    pub(crate) fn id(&self) -> OriginalId {
        match self {
            Self::ReplaceText { id, .. } | Self::ReplaceImage { id, .. } | Self::Delete { id } => {
                *id
            }
        }
    }
}
