//! Decode visible EPUB illustrations off the UI thread. Each tab has at most
//! one decode in flight; changing pages never queues an entire book.
use super::*;
use egui::{ColorImage, Painter, TextureHandle};
use std::{collections::HashMap, sync::mpsc};

#[derive(Default)]
pub(super) struct Pictures {
    textures: HashMap<usize, Option<TextureHandle>>,
    pending: Option<(usize, mpsc::Receiver<Option<ColorImage>>)>,
}

impl Pictures {
    pub fn prepare(&mut self, context: &egui::Context, page: &layout::Page) {
        let first = page.items[0].index;
        let last = page.items.back().unwrap().index;
        self.textures
            .retain(|index, _| (first..=last).contains(index));
        if let Some((index, receiver)) = &self.pending {
            let image = match receiver.try_recv() {
                Ok(image) => image,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            if (first..=last).contains(index) {
                let texture = image
                    .map(|i| context.load_texture("book-image", i, egui::TextureOptions::LINEAR));
                self.textures.insert(*index, texture);
            }
            self.pending = None;
        }
    }

    pub fn paint(
        &mut self,
        painter: &Painter,
        index: usize,
        bytes: &Arc<[u8]>,
        rect: Rect,
        ink: Color32,
    ) {
        match self.textures.get(&index) {
            Some(Some(texture)) => {
                painter.image(
                    texture.id(),
                    rect,
                    Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
            Some(None) => {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "无法显示插图",
                    egui::FontId::proportional(15.),
                    ink,
                );
            }
            None if self.pending.is_none() => {
                let bytes = bytes.clone();
                let ctx = painter.ctx().clone();
                let (sender, receiver) = mpsc::channel();
                self.pending = Some((index, receiver));
                std::thread::spawn(move || {
                    let result = image::load_from_memory(&bytes).ok().map(|img| {
                        let pixels = if img.width().max(img.height()) > 1800 {
                            img.thumbnail(1800, 1800).into_rgba8()
                        } else {
                            img.into_rgba8()
                        };
                        ColorImage::from_rgba_unmultiplied(
                            [pixels.width() as usize, pixels.height() as usize],
                            &pixels,
                        )
                    });
                    if sender.send(result).is_ok() {
                        ctx.request_repaint();
                    }
                });
            }
            None => {}
        }
    }
}
