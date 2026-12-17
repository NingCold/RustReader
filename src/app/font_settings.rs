use super::appearance::{ActiveFonts, FontChoice, UiFonts};
use crate::storage::{Changes, ReadingLibrary};
use eframe::egui;

pub(super) struct FontSettings {
    fonts: UiFonts,
    active: ActiveFonts,
    pub open: bool,
}

impl FontSettings {
    pub fn new(ctx: &egui::Context, prefs: &ReadingLibrary) -> Self {
        let fonts = UiFonts::discover();
        let active = fonts.apply(ctx, &prefs.latin_font, &prefs.chinese_font);
        Self {
            fonts,
            active,
            open: false,
        }
    }

    pub fn apply(&mut self, ctx: &egui::Context, prefs: &ReadingLibrary) {
        self.active = self
            .fonts
            .apply(ctx, &prefs.latin_font, &prefs.chinese_font);
    }

    pub fn reading_font(&self, ctx: &egui::Context, id: &str) {
        let family = egui::FontFamily::Name(format!("reader-{id}").into());
        if !ctx.fonts(|f| f.definitions().families.contains_key(&family)) {
            self.fonts.install_reader(ctx, id);
            ctx.request_repaint();
        }
    }
    pub fn reading_choices(&self) -> impl Iterator<Item = FontChoice> + '_ {
        self.fonts.chinese_choices()
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        prefs: &mut ReadingLibrary,
        changes: &mut Changes,
    ) -> bool {
        let mut chinese = None;
        let mut latin = None;
        let mut reset = false;
        let defaults = ReadingLibrary::default();
        let modal = egui::Modal::new(egui::Id::unique("interface-fonts")).show(ctx, |ui| {
            ui.set_width(352.0);
            ui.heading("界面字体");
            ui.separator();
            ui.columns(2, |cols| {
                chinese = font_group(
                    &mut cols[0],
                    "中文",
                    self.active.chinese,
                    self.fonts.chinese_choices(),
                );
                latin = font_group(
                    &mut cols[1],
                    "英文和数字",
                    self.active.latin,
                    self.fonts.latin_choices(),
                );
            });
            ui.separator();
            ui.label("阅读笔记 · PDF 0123456789");
            ui.separator();
            ui.horizontal(|ui| {
                reset = ui
                    .add_enabled(
                        prefs.latin_font != defaults.latin_font
                            || prefs.chinese_font != defaults.chinese_font,
                        egui::Button::new("恢复默认"),
                    )
                    .clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("完成").clicked() {
                        ui.close();
                    }
                });
            });
        });
        if modal.should_close() {
            self.open = false;
        }
        let (chinese, latin) = if reset {
            (
                Some(defaults.chinese_font.as_str()),
                Some(defaults.latin_font.as_str()),
            )
        } else {
            (chinese, latin)
        };
        let mut changed = false;
        if let Some(id) = chinese.filter(|id| *id != prefs.chinese_font) {
            changes.set_chinese_font(id);
            prefs.chinese_font = id.into();
            changed = true;
        }
        if let Some(id) = latin.filter(|id| *id != prefs.latin_font) {
            changes.set_latin_font(id);
            prefs.latin_font = id.into();
            changed = true;
        }
        if changed {
            self.apply(ctx, prefs);
        }
        changed
    }
}

fn font_group(
    ui: &mut egui::Ui,
    label: &str,
    active: Option<FontChoice>,
    choices: impl Iterator<Item = FontChoice>,
) -> Option<&'static str> {
    ui.strong(label);
    let mut selected = None;
    if active.is_none() {
        ui.label("自动回退");
    }
    for face in choices {
        if ui
            .radio(active.is_some_and(|a| a.id == face.id), face.label)
            .clicked()
        {
            selected = Some(face.id);
        }
    }
    selected
}
