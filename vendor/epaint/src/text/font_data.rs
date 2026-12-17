use alloc::sync::Arc;

use emath::Rangef;

use crate::text::{FontTweak, GlyphBitmap, Tag};

/// A face-local rasterizer for glyphs already selected and positioned by the shaper.
/// Only replaces the bitmap, never the glyph's advance or cluster.
#[derive(Clone)]
pub struct ShapedGlyphRasterizer(Arc<dyn Fn(u32, f32, f32) -> Option<GlyphBitmap> + Send + Sync>);

impl ShapedGlyphRasterizer {
    /// Arguments are the font's glyph ID, physical pixels per em and horizontal
    /// subpixel offset in pixels. Return `None` to use the built-in rasterizer.
    pub fn new(f: impl Fn(u32, f32, f32) -> Option<GlyphBitmap> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub(super) fn rasterize(&self, id: u32, size: f32, x_offset: f32) -> Option<GlyphBitmap> {
        (self.0)(id, size, x_offset)
    }
}

impl PartialEq for ShapedGlyphRasterizer {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl core::fmt::Debug for ShapedGlyphRasterizer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("ShapedGlyphRasterizer")
    }
}

/// Shared, immutable bytes of a font file.
///
/// Cheap to clone. Can wrap static bytes, a `Vec<u8>`, or a memory-mapped file.
pub type Blob = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A `.ttf` or `.otf` file and a font face index.
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
pub struct FontData {
    /// The content of a `.ttf` or `.otf` file.
    ///
    /// Shared, so that cloning a [`FontData`] does not copy the file.
    #[cfg_attr(feature = "serde", serde(with = "blob_serde"))]
    pub font: Blob,

    /// Which font face in the file to use.
    /// When in doubt, use `0`.
    pub index: u32,

    /// Extra scale and vertical tweak to apply to all text of this font.
    pub tweak: FontTweak,

    /// Rasterize already-shaped monochrome glyphs of this face at default variation coordinates.
    /// Color glyphs and non-default variation instances retain their built-in renderer.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub shaped_rasterizer: Option<ShapedGlyphRasterizer>,

    /// Place this face's glyphs on the family's primary baseline instead of
    /// vertically centering the face's metrics in the line box.
    #[cfg_attr(feature = "serde", serde(default))]
    pub use_family_baseline: bool,
}

impl FontData {
    pub fn from_static(font: &'static [u8]) -> Self {
        Self::from_blob(Arc::new(font), 0)
    }

    pub fn from_owned(font: Vec<u8>) -> Self {
        Self::from_blob(Arc::new(font), 0)
    }

    /// Use already shared bytes, e.g. a memory-mapped system font file, without copying them.
    pub fn from_blob(font: Blob, index: u32) -> Self {
        Self {
            font,
            index,
            tweak: Default::default(),
            shaped_rasterizer: None,
            use_family_baseline: false,
        }
    }

    /// The content of the font file.
    #[inline]
    pub fn bytes(&self) -> &[u8] {
        (*self.font).as_ref()
    }

    pub fn tweak(self, tweak: FontTweak) -> Self {
        Self { tweak, ..self }
    }

    /// The variation axes of this font, e.g. `wght` (weight) and `wdth` (width).
    ///
    /// Use this to discover which axes a variable font supports, and their valid
    /// ranges, so a UI can offer the right knobs instead of making the user guess
    /// tags and values for [`FontTweak::coords`].
    ///
    /// Returns an empty list for non-variable (static) fonts, or if the font data
    /// fails to parse.
    pub fn variation_axes(&self) -> Vec<FontVariationAxis> {
        use skrifa::MetadataProvider as _;

        let Ok(font) = skrifa::FontRef::from_index(self.bytes(), self.index) else {
            return Vec::new();
        };

        font.axes()
            .iter()
            .map(|axis| FontVariationAxis {
                tag: axis.tag(),
                name: font
                    .localized_strings(axis.name_id())
                    .english_or_first()
                    .map(|name| name.chars().collect()),
                range: Rangef::new(axis.min_value(), axis.max_value()),
                default: axis.default_value(),
                hidden: axis.is_hidden(),
            })
            .collect()
    }
}

/// A single variation axis of a variable font, e.g. weight (`wght`) or width (`wdth`).
///
/// Obtained via [`FontData::variation_axes`].
#[derive(Clone, Debug, PartialEq)]
pub struct FontVariationAxis {
    /// The axis tag, e.g. `wght` or `wdth`.
    pub tag: Tag,

    /// Human-readable axis name, if the font provides one (e.g. "Weight").
    pub name: Option<String>,

    /// Valid range of values for this axis, `min..=max`.
    pub range: Rangef,

    /// The value used when the axis is not overridden.
    pub default: f32,

    /// Whether the font recommends hiding this axis from user interfaces.
    pub hidden: bool,
}

impl AsRef<[u8]> for FontData {
    fn as_ref(&self) -> &[u8] {
        self.bytes()
    }
}

impl PartialEq for FontData {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            font,
            index,
            tweak,
            shaped_rasterizer,
            use_family_baseline,
        } = self;
        *index == other.index
            && *tweak == other.tweak
            && *shaped_rasterizer == other.shaped_rasterizer
            && *use_family_baseline == other.use_family_baseline
            && (Arc::ptr_eq(font, &other.font) || self.bytes() == other.bytes())
    }
}

impl core::fmt::Debug for FontData {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self {
            font,
            index,
            tweak,
            shaped_rasterizer,
            use_family_baseline,
        } = self;
        f.debug_struct("FontData")
            .field("font", &format_args!("{} bytes", (**font).as_ref().len()))
            .field("index", index)
            .field("tweak", tweak)
            .field("shaped_rasterizer", shaped_rasterizer)
            .field("use_family_baseline", use_family_baseline)
            .finish()
    }
}

#[cfg(feature = "serde")]
mod blob_serde {
    use super::{Arc, Blob};

    pub fn serialize<S: serde::Serializer>(blob: &Blob, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize((**blob).as_ref(), serializer)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Blob, D::Error> {
        let bytes: Vec<u8> = serde::Deserialize::deserialize(deserializer)?;
        Ok(Arc::new(bytes))
    }
}
