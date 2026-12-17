//! Ordinary page additions. Distances are independent of zoom and UI rotation.
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum OverlayContent {
    Text(String),
    Check,
    /// Source bytes live in the document transaction, not an external file reference.
    Image {
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
        signature: bool,
    },
    /// Individual pen-down strokes, in unit coordinates from the top-left of the ink box.
    Ink {
        aspect: f32,
        strokes: Vec<Vec<[f32; 2]>>,
    },
}
#[derive(Clone, Debug)]
pub struct Placement {
    pub page: usize,
    /// Displayed PDF page, before temporary reader rotation: left, top, right, bottom.
    pub bounds: [f32; 4],
    pub content: OverlayContent,
}
impl OverlayContent {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Text(_) => "文字",
            Self::Check => "勾选",
            Self::Image {
                signature: false, ..
            } => "图片",
            Self::Image {
                signature: true, ..
            } => "图片签名",
            Self::Ink { .. } => "手写签名",
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Text(s) if s.trim().is_empty() || s.chars().any(char::is_control) => {
                Err("请输入单行非空文字。".into())
            }
            Self::Image {
                width,
                height,
                rgba,
                ..
            } => {
                let n = u64::from(*width) * u64::from(*height);
                if n == 0 || n > 40_000_000 || n * 4 != rgba.len() as u64 {
                    return Err("图像尺寸与像素数据不符或超过 4000 万像素。".into());
                }
                if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
                    return Err("图像完全透明，没有可放置的内容。".into());
                }
                Ok(())
            }
            Self::Ink { aspect, strokes }
                if !aspect.is_finite()
                    || *aspect <= 0.
                    || strokes.is_empty()
                    || strokes.iter().any(|s| {
                        s.len() < 2
                            || s.iter()
                                .flatten()
                                .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
                    }) =>
            {
                Err("没有有效的签名笔画。".into())
            }
            _ => Ok(()),
        }
    }
}
impl Placement {
    pub fn validate(&self) -> Result<(), String> {
        let [l, t, r, b] = self.bounds;
        if self
            .bounds
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
            || r <= l
            || b <= t
        {
            return Err("放置区域必须位于页内且有宽高。".into());
        }
        self.content.validate()
    }
}
