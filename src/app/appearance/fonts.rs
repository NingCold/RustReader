//! The proportional UI family only. PDF rendering and PDF-writing fonts are independent.
use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};
use skrifa::{
    FontRef, MetadataProvider, Tag,
    raw::{FileRef, TableProvider},
    string::StringId,
};
use std::{cell::Cell, fs, path::PathBuf, sync::Arc};

#[cfg(windows)]
mod native;

#[cfg(windows)]
#[derive(Clone)]
struct FaceSource {
    bytes: Arc<Vec<u8>>,
    index: u32,
}

#[derive(Clone)]
struct LoadedFont {
    data: FontData,
    #[cfg(windows)]
    source: FaceSource,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) struct FontChoice {
    pub id: &'static str,
    pub label: &'static str,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::app) struct ActiveFonts {
    pub latin: Option<FontChoice>,
    pub chinese: Option<FontChoice>,
}

struct Candidate {
    choice: FontChoice,
    file: &'static str,
    family: &'static str,
    chinese: bool,
    available: Cell<Option<bool>>,
}

impl Candidate {
    fn new(
        id: &'static str,
        label: &'static str,
        file: &'static str,
        family: &'static str,
        chinese: bool,
    ) -> Self {
        Self {
            choice: FontChoice { id, label },
            file,
            family,
            chinese,
            available: Cell::new(None),
        }
    }

    fn matches(&self, face: &FontRef<'_>) -> bool {
        self.matches_face(face, self.family, "Regular", 400)
    }

    fn matches_face(&self, face: &FontRef<'_>, family: &str, style: &str, weight: u16) -> bool {
        let named = |id, name: &str| {
            face.localized_strings(id)
                .any(|s| s.chars().eq(name.chars()))
        };
        if !named(StringId::FAMILY_NAME, family)
            || !named(StringId::SUBFAMILY_NAME, style)
            || !face.os2().is_ok_and(|os| os.us_weight_class() == weight)
            || !face.head().is_ok_and(|h| h.units_per_em() != 0)
            || face.hmtx().is_err()
            || (self.choice.id != "simsun" && face.data_for_tag(Tag::new(b"EBDT")).is_some())
        {
            return false;
        }
        let cmap = face.charmap();
        let outlines = face.outline_glyphs();
        let sample = if self.chinese {
            "打开文件目录"
        } else {
            "PDF123"
        };
        sample.chars().all(|c| cmap.map(c).and_then(|g| outlines.get(g)).is_some())
            // A CJK version installed under a Latin filename must not silently preempt
            // the Chinese choice. Normal Segoe UI, Arial and Tahoma have no Han glyphs.
            && (self.chinese || !cmap.mappings().any(|(c, _)| matches!(c,
                0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af)))
    }

    fn load(&self, dirs: &[PathBuf]) -> Option<LoadedFont> {
        if self.available.get() == Some(false) {
            return None;
        }
        let data = self.load_face(dirs, self.file, |face| self.matches(face));
        self.available.set(Some(data.is_some()));
        data
    }

    fn load_face(
        &self,
        dirs: &[PathBuf],
        file: &str,
        matches: impl Fn(&FontRef<'_>) -> bool,
    ) -> Option<LoadedFont> {
        dirs.iter().find_map(|dir| {
            let bytes = Arc::new(fs::read(dir.join(file)).ok()?);
            // A TTC may contain multiple Regular faces; index zero is NOT YaHei UI.
            let (index, face) =
                FileRef::new(&bytes)
                    .ok()?
                    .fonts()
                    .enumerate()
                    .find_map(|(i, f)| {
                        let face = f.ok()?;
                        matches(&face).then_some((i, face))
                    })?;
            #[cfg(windows)]
            let source = FaceSource {
                bytes: Arc::clone(&bytes),
                index: index as u32,
            };
            let data =
                if self.choice.id == "simsun" && face.data_for_tag(Tag::new(b"EBDT")).is_some() {
                    simsun_ui_outline(&face)?
                } else {
                    FontData::from_blob(bytes, index as u32)
                };
            Some(LoadedFont {
                data,
                #[cfg(windows)]
                source,
            })
        })
    }

    #[cfg(windows)]
    fn emphasis_face(&self, dirs: &[PathBuf]) -> Option<LoadedFont> {
        let (file, family, style, weight) = match self.choice.id {
            // Segoe UI Semibold has its own legacy family name and a Regular subfamily.
            "segoe-ui" => ("seguisb.ttf", "Segoe UI Semibold", "Regular", 600),
            "arial" => ("arialbd.ttf", self.family, "Bold", 700),
            "tahoma" => ("tahomabd.ttf", self.family, "Bold", 700),
            "yahei-ui" => ("msyhbd.ttc", self.family, "Bold", 700),
            "dengxian" => ("Dengb.ttf", self.family, "Bold", 700),
            _ => return None,
        };
        self.load_face(dirs, file, |face| {
            self.matches_face(face, family, style, weight)
        })
    }

    fn is_available(&self, dirs: &[PathBuf]) -> bool {
        self.available
            .get()
            .unwrap_or_else(|| self.load(dirs).is_some())
    }
}

/// epaint 0.37 tints outline masks but paints EBDT monochrome strikes like color
/// emoji. Give the UI a memory-only, single-face view of the real installed
/// SimSun outlines. Copy tables without re-encoding glyphs or changing metrics;
/// FontBuilder rebuilds the sfnt offsets and checksums. Never persist this view.
fn simsun_ui_outline(face: &FontRef<'_>) -> Option<FontData> {
    let mut sfnt = write_fonts::FontBuilder::new();
    for record in face.table_directory().table_records() {
        let tag = record.tag();
        // Bitmap data, location/scaling tables, and the original file's signature.
        if !matches!(&tag.to_be_bytes(), b"EBDT" | b"EBLC" | b"EBSC" | b"DSIG") {
            sfnt.add_raw(tag, face.data_for_tag(tag)?.as_bytes());
        }
    }
    Some(FontData::from_owned(sfnt.build()))
}

pub(in crate::app) struct UiFonts {
    dirs: Vec<PathBuf>,
    latin: [Candidate; 3],
    chinese: [Candidate; 4],
}

impl UiFonts {
    #[cfg(windows)]
    pub fn install_system_fallback(context: &Context) {
        native::install_system_fallback(context);
    }

    #[cfg(windows)]
    pub fn discover() -> Self {
        let mut dirs = vec![
            PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:/Windows".into()))
                .join("Fonts"),
        ];
        if let Some(user) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(user).join("Microsoft/Windows/Fonts"));
        }
        Self::in_dirs(dirs)
    }

    #[cfg(not(windows))]
    pub fn discover() -> Self {
        // These presets name Windows font files. Other platforms keep egui's
        // default faces and eframe's system font provider for missing glyphs.
        Self::in_dirs(Vec::new())
    }

    fn in_dirs(dirs: Vec<PathBuf>) -> Self {
        Self {
            dirs,
            latin: [
                Candidate::new("segoe-ui", "Segoe UI", "segoeui.ttf", "Segoe UI", false),
                Candidate::new("arial", "Arial", "arial.ttf", "Arial", false),
                Candidate::new("tahoma", "Tahoma", "tahoma.ttf", "Tahoma", false),
            ],
            chinese: [
                Candidate::new("simsun", "宋体", "simsun.ttc", "SimSun", true),
                Candidate::new(
                    "yahei-ui",
                    "微软雅黑 UI",
                    "msyh.ttc",
                    "Microsoft YaHei UI",
                    true,
                ),
                Candidate::new("dengxian", "等线", "Deng.ttf", "DengXian", true),
                Candidate::new("simhei", "黑体", "simhei.ttf", "SimHei", true),
            ],
        }
    }

    // The first menu visit probes the alternatives. Retain availability, not megabytes of
    // unselected outlines. Only a font change needs to read the selected files again.
    pub fn latin_choices(&self) -> impl Iterator<Item = FontChoice> + '_ {
        self.latin
            .iter()
            .filter(|c| c.is_available(&self.dirs))
            .map(|c| c.choice)
    }
    pub fn chinese_choices(&self) -> impl Iterator<Item = FontChoice> + '_ {
        self.chinese
            .iter()
            .filter(|c| c.is_available(&self.dirs))
            .map(|c| c.choice)
    }

    fn select<'a>(
        &self,
        candidates: &'a [Candidate],
        id: &str,
    ) -> Option<(&'a Candidate, LoadedFont)> {
        candidates
            .iter()
            .filter(|c| c.choice.id == id)
            .chain(candidates.iter().filter(|c| c.choice.id != id))
            .find_map(|c| Some((c, c.load(&self.dirs)?)))
    }

    fn definitions(&self, latin: &str, chinese: &str) -> (FontDefinitions, ActiveFonts) {
        let mut defs = FontDefinitions::default();
        #[cfg(windows)]
        native::attach_builtin_text_faces(&mut defs);
        let family = defs.families.get_mut(&FontFamily::Proportional).unwrap();
        let latin = self.select(&self.latin, latin);
        let chinese = self.select(&self.chinese, chinese);
        let active = ActiveFonts {
            latin: latin.as_ref().map(|(c, _)| c.choice),
            chinese: chinese.as_ref().map(|(c, _)| c.choice),
        };
        // With no system Latin choice the existing first Latin face still owns ASCII.
        let first = usize::from(latin.is_none()).min(family.len());
        #[cfg(windows)]
        let mut emphasis = family.clone();
        for (i, (candidate, font)) in latin.into_iter().chain(chinese).enumerate() {
            let choice = candidate.choice;
            #[cfg(windows)]
            {
                // Reuse the exact regular face for native bold simulation if this
                // family has no heavier face (SimSun, SimHei) or it isn't installed.
                let heavier = candidate.emphasis_face(&self.dirs);
                let simulate = heavier.is_none();
                let heavy = heavier.unwrap_or_else(|| font.clone());
                let data =
                    native::attach(heavy.data, Some(heavy.source), candidate.chinese, simulate);
                let key = format!("{}-emphasis", choice.id);
                defs.font_data.insert(key.clone(), Arc::new(data));
                emphasis.insert(first + i, key);
            }
            let data = font.data;
            #[cfg(windows)]
            let data = native::attach(data, Some(font.source), candidate.chinese, false);
            defs.font_data.insert(choice.id.to_owned(), Arc::new(data));
            family.insert(first + i, choice.id.to_owned());
        }
        #[cfg(windows)]
        if active != ActiveFonts::default() {
            defs.families.insert(emphasis_family(), emphasis);
        }
        (defs, active)
    }

    // Reuse the UI face loader and native shaping, but give reading fonts
    // their own families so switching them never changes menus or PDF text.
    pub fn install_reader(&self, ctx: &Context, id: &str) {
        let (body, _) = self.definitions("segoe-ui", id);
        let mut defs = ctx.fonts(|f| f.definitions().clone());
        let mut families = vec![("", FontFamily::Proportional)];
        #[cfg(windows)]
        families.push(("-bold", emphasis_family()));
        for (suffix, source) in families {
            if let Some(names) = body.families.get(&source) {
                for name in names {
                    if let Some(font) = body.font_data.get(name) {
                        defs.font_data
                            .entry(name.clone())
                            .or_insert_with(|| font.clone());
                    }
                }
                defs.families.insert(
                    FontFamily::Name(format!("reader-{id}{suffix}").into()),
                    names.clone(),
                );
            }
        }
        ctx.set_fonts(defs);
    }

    pub fn apply(&self, context: &Context, latin: &str, chinese: &str) -> ActiveFonts {
        let (defs, active) = self.definitions(latin, chinese);
        #[cfg(windows)]
        {
            let emphasis = if defs.families.contains_key(&emphasis_family()) {
                emphasis_family()
            } else {
                FontFamily::Proportional
            };
            context.all_styles_mut(|s| {
                if let Some(heading) = s.text_styles.get_mut(&eframe::egui::TextStyle::Heading) {
                    heading.family = emphasis.clone();
                }
            });
        }
        context.set_fonts(defs);
        active
    }
}

#[cfg(windows)]
fn emphasis_family() -> FontFamily {
    FontFamily::Name("rustreader-emphasis".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Color32, FontId};

    #[path = "raster.rs"]
    mod raster;

    #[cfg(not(windows))]
    #[test]
    fn other_platforms_do_not_probe_windows_font_presets() {
        let fonts = UiFonts::discover();
        assert!(fonts.dirs.is_empty());
        let (defs, active) = fonts.definitions("segoe-ui", "simsun");
        assert_eq!(active, ActiveFonts::default());
        assert_eq!(defs.families, FontDefinitions::default().families);
    }

    #[test]
    fn missing_or_damaged_files_leave_the_default_family_and_icons_available() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("msyh.ttc"), b"ttcf-incomplete").unwrap();
        fs::write(dir.path().join("segoeui.ttf"), b"not a font").unwrap();
        let fonts = UiFonts::in_dirs(vec![dir.path().to_owned()]);
        let (defs, active) = fonts.definitions("segoe-ui", "simsun");
        assert_eq!(active, ActiveFonts::default());
        assert_eq!(defs.families, FontDefinitions::default().families);
        assert_eq!(
            fonts.latin_choices().count() + fonts.chinese_choices().count(),
            0
        );
        assert!(defs.font_data.contains_key("egui-icons"));
    }

    // Each visible glyph must point at the very same raster as the named face by
    // itself in the same atlas, not just be present somewhere in the family.
    fn check_raster_sources(mut defs: FontDefinitions, latin: &str, chinese: &str) {
        for scale in [1., 1.25, 1.5, 2.] {
            for points in [13., 14., 22.] {
                let coverage = raster::dark_pixels(&defs, points, scale);
                for (ch, pixels) in coverage {
                    assert!(
                        pixels >= 3,
                        "{latin} + {chinese}, {points}pt × {scale}, '{ch}': {pixels} dark pixels on white"
                    );
                }
            }
        }
        let context = Context::default();
        context.all_styles_mut(|style| style.visuals.text_options.subpixel_binning = false);
        for id in [latin, chinese] {
            defs.families
                .insert(FontFamily::Name(id.into()), vec![id.to_owned()]);
        }
        context.set_fonts(defs);
        let mut output = context.run_ui(Default::default(), |ui| {
            ui.fonts_mut(|fonts| {
                let face = FontId::proportional(14.);
                let mixed = fonts.layout_no_wrap("目录 打开 PDF 123".into(), face, Color32::WHITE);
                let ink: Vec<_> = mixed.rows[0]
                    .glyphs
                    .iter()
                    .filter(|g| g.chr != ' ')
                    .collect();
                assert_eq!(
                    ink.iter().map(|g| g.chr).collect::<String>(),
                    "目录打开PDF123"
                );
                for g in ink {
                    let id = if g.chr.is_ascii() { latin } else { chinese };
                    let single = fonts.layout_no_wrap(
                        g.chr.to_string(),
                        FontId::new(14., FontFamily::Name(id.into())),
                        Color32::WHITE,
                    );
                    assert!(!g.uv_rect.is_nothing());
                    assert_eq!(
                        g.uv_rect, single.rows[0].glyphs[0].uv_rect,
                        "{id}: {}",
                        g.chr
                    );
                }
            });
        });
        output.textures_delta.clear();
    }

    #[test]
    #[ignore = "requires the Windows UI font presets including Simplified Chinese supplemental fonts"]
    fn windows_real_faces_mixed_toolbar_and_fallback() {
        let fonts = UiFonts::discover();
        let (default, active) = fonts.definitions("segoe-ui", "simsun");
        assert_eq!(active.latin.unwrap().id, "segoe-ui");
        assert_eq!(active.chinese.unwrap().id, "simsun");
        assert!(
            fonts.latin[1].available.get().is_none() && fonts.chinese[1].available.get().is_none()
        );
        let installed = fs::read(fonts.dirs[0].join("simsun.ttc")).unwrap();
        let original = FileRef::new(&installed)
            .unwrap()
            .fonts()
            .flatten()
            .find(|face| fonts.chinese[0].matches(face))
            .unwrap();
        let song = &default.font_data["simsun"];
        let actual = FontRef::from_index(song.bytes(), song.index).unwrap();
        assert!(fonts.chinese[0].matches(&actual)); // SimSun Regular, not NSimSun
        assert!(actual.ebdt().is_err() && actual.eblc().is_err());
        for tag in [b"glyf", b"cmap", b"hmtx", b"name"] {
            let tag = Tag::new(tag);
            assert!(
                actual.data_for_tag(tag).unwrap().as_bytes()
                    == original.data_for_tag(tag).unwrap().as_bytes(),
                "{tag}"
            );
        }
        // Reproduce the white monochrome strike using the unadapted file.
        if original.ebdt().is_ok() {
            let mut raw = default.clone();
            let index = FileRef::new(&installed)
                .unwrap()
                .fonts()
                .position(|f| f.is_ok_and(|f| fonts.chinese[0].matches(&f)))
                .unwrap();
            raw.font_data.insert(
                "simsun".into(),
                Arc::new(FontData::from_blob(Arc::new(installed), index as u32)),
            );
            let coverage = raster::dark_pixels(&raw, 14., 1.);
            assert!(
                coverage
                    .iter()
                    .any(|(ch, n)| "目录".contains(*ch) && *n == 0)
            );
        }
        assert_eq!(
            default.families[&FontFamily::Monospace],
            FontDefinitions::default().families[&FontFamily::Monospace]
        );
        check_raster_sources(default, "segoe-ui", "simsun");
        assert_eq!(fonts.latin_choices().count(), 3);
        assert_eq!(fonts.chinese_choices().count(), 4);
        for (latin, chinese) in [
            ("segoe-ui", "yahei-ui"),
            ("arial", "dengxian"),
            ("tahoma", "simhei"),
        ] {
            let (defs, active) = fonts.definitions(latin, chinese);
            assert_eq!(active.latin.unwrap().id, latin);
            assert_eq!(active.chinese.unwrap().id, chinese);
            check_raster_sources(defs, latin, chinese);
        }
        let (yahei, _) = fonts.definitions("segoe-ui", "yahei-ui");
        let ui = &yahei.font_data["yahei-ui"];
        assert!(fonts.chinese[1].matches(&FontRef::from_index(ui.bytes(), ui.index).unwrap()));
        assert!(
            !fonts.chinese[1].matches(
                &FileRef::new(ui.bytes())
                    .unwrap()
                    .fonts()
                    .next()
                    .unwrap()
                    .unwrap()
            )
        ); // plain YaHei
        let mut no_song = UiFonts::discover();
        no_song.chinese[0].file = "missing-test-font.ttc";
        let (_, fallback) = no_song.definitions("tahoma", "simsun");
        assert_eq!(fallback.chinese.unwrap().id, "yahei-ui");
        assert_eq!(fallback.latin.unwrap().id, "tahoma");

        // Only an alternate Latin face is installed, then its file becomes unreadable
        // as a font after enumeration. Neither case may claim the requested font.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("arial.ttf");
        fs::copy(fonts.dirs[0].join("arial.ttf"), &path).unwrap();
        let sparse = UiFonts::in_dirs(vec![dir.path().to_owned()]);
        let (defs, active) = sparse.definitions("segoe-ui", "yahei-ui");
        assert_eq!(active.latin.unwrap().id, "arial");
        assert!(active.chinese.is_none());
        assert_eq!(defs.families[&FontFamily::Proportional][0], "arial");
        fs::write(path, b"damaged").unwrap();
        assert_eq!(
            sparse.apply(&Context::default(), "arial", "yahei-ui"),
            ActiveFonts::default()
        );
        assert_eq!(sparse.latin_choices().count(), 0);
    }
}
