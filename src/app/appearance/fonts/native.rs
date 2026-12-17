//! Draw already-shaped UI glyphs with Windows DirectWrite. This layer owns
//! ink only: glyph selection, advances, kerning, wrapping and carets stay in egui.
use super::FaceSource;
use eframe::egui::{
    Color32, ColorImage, Context, FontData, FontDefinitions, FontFamily,
    epaint::text::{
        FallbackRequest, FontProvider, GlyphBitmap, MAX_GLYPH_SIZE, ShapedGlyphRasterizer,
    },
    vec2,
};
use std::sync::{Arc, Mutex, OnceLock};
use webrender_api::{
    FontInstanceFlags, FontInstanceKey, FontInstanceOptions, FontInstancePlatformOptions, FontKey,
    FontRenderMode, IdNamespace, units::DevicePoint,
};
use wr_glyph_rasterizer::{
    BaseFontInstance, FontInstance, GlyphKey, SubpixelDirection, platform::font::FontContext,
};

// Each selected face owns a private context, so a glyph ID cannot collide
// with the same ID from a different TTC face or a previous font selection.
const FACE: FontKey = FontKey(IdNamespace(0), 0);

struct DirectWriteFace {
    fonts: FontContext,
    instance: FontInstance,
}

impl DirectWriteFace {
    fn open(source: FaceSource, simulate_bold: bool) -> Option<Self> {
        // WebRender substitutes Arial if it cannot open a face. A glyph ID is
        // meaningful only in its original face: decline instead of substituting.
        let file = dwrote::FontFile::new_from_buffer(source.bytes.clone())?;
        file.create_face(source.index, dwrote::DWRITE_FONT_SIMULATIONS_NONE)
            .ok()?;

        let mut fonts = FontContext::new();
        fonts.add_raw_font(&FACE, source.bytes, source.index);

        // No background-specific preblending. The atlas tints our neutral masks
        // for the current theme; x positions use the same quarter-pixel bins as egui.
        let base = BaseFontInstance::new(
            FontInstanceKey(IdNamespace(0), 0),
            FACE,
            1.,
            Some(FontInstanceOptions {
                render_mode: FontRenderMode::Subpixel,
                flags: FontInstanceFlags::SUBPIXEL_POSITION
                    | if simulate_bold {
                        FontInstanceFlags::SYNTHETIC_BOLD
                    } else {
                        FontInstanceFlags::empty()
                    },
                ..Default::default()
            }),
            Some(FontInstancePlatformOptions {
                gamma: 100,
                contrast: 0,
                cleartype_level: 100,
            }),
            Vec::new(),
        );
        Some(Self {
            fonts,
            instance: FontInstance::from_base(Arc::new(base)),
        })
    }

    fn mask(&mut self, glyph_id: u32, size_px: f32, x_px: f32) -> Option<GlyphBitmap> {
        self.instance.size = size_px.into();
        let key = GlyphKey::new(
            glyph_id,
            DevicePoint::new(x_px, 0.),
            SubpixelDirection::Horizontal,
        );
        if size_px > MAX_GLYPH_SIZE as f32 {
            return None;
        }
        let mask = self.fonts.rasterize_glyph(&self.instance, &key).ok()?;
        let pixels = mask
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bgra| {
                let coverage =
                    (u16::from(bgra[0]) + u16::from(bgra[1]) + u16::from(bgra[2]) + 1) / 3;
                Color32::from_white_alpha(coverage as u8)
            })
            .collect();
        Some(GlyphBitmap {
            image: ColorImage::new([mask.width as usize, mask.height as usize], pixels),
            offset_px: vec2(mask.left, -mask.top),
            is_color: false,
        })
    }
}

pub(super) fn attach(
    mut data: FontData,
    source: Option<FaceSource>,
    use_family_baseline: bool,
    simulate_bold: bool,
) -> FontData {
    // Font menus may list several faces. Do not open native resources until a
    // particular face actually needs ink. Cached glyphs never reach this callback.
    let blob = data.font.clone();
    let index = data.index;
    let renderer = OnceLock::new();
    data.shaped_rasterizer = Some(ShapedGlyphRasterizer::new(move |id, size, x| {
        let renderer = renderer.get_or_init(|| {
            // Only materialize a mapped/system fallback blob if it actually needs
            // a monochrome mask. Color emoji never reach this callback.
            let source = source.clone().unwrap_or_else(|| FaceSource {
                bytes: Arc::new(blob.as_ref().as_ref().to_vec()),
                index,
            });
            DirectWriteFace::open(source, simulate_bold).map(Mutex::new)
        });
        renderer.as_ref()?.lock().ok()?.mask(id, size, x)
    }));
    data.use_family_baseline = use_family_baseline;
    data
}

pub(super) fn attach_builtin_text_faces(defs: &mut FontDefinitions) {
    // This also covers keyboard shortcuts in the monospace family and text
    // shown when no system preset is installed. Keep icon/emoji faces intact.
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let Some(name) = defs.families.get(&family).and_then(|names| names.first()) else {
            continue;
        };
        if let Some(data) = defs.font_data.get_mut(name) {
            *data = Arc::new(attach((**data).clone(), None, false, false));
        }
    }
}

pub(super) fn install_system_fallback(ctx: &Context) {
    let system = egui_system_font_provider::SystemFontProvider::new();
    ctx.add_font_provider(Arc::new(move |request: &FallbackRequest<'_>| {
        let mut found = system.font_for(request)?;
        found.data = attach(found.data, None, false, false);
        Some(found)
    }));
}
