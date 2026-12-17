//! Shared home search, history dates and library filters.
use super::*;
use chrono::{DateTime, Local, NaiveDate};
use std::time::SystemTime;

impl Page {
    pub(super) fn search_id(self) -> egui::Id {
        egui::Id::unique(("shelf-search", self))
    }
}

pub(super) fn search(
    ui: &mut egui::Ui,
    id: egui::Id,
    query: &mut String,
    prompt: &'static str,
    width: f32,
) {
    ui.allocate_ui_with_layout(
        vec2(width, 32.),
        Layout::left_to_right(Align::Center),
        |ui| {
            let clear = !query.is_empty();
            let space = if clear {
                32. + ui.spacing().item_spacing.x
            } else {
                0.
            };
            let input = ui.add(
                egui::TextEdit::singleline(query)
                    .id(id)
                    .hint_text(prompt)
                    .desired_width((width - space).max(64.))
                    .margin(6.),
            );
            ui.spacing_mut().button_padding.x = 6.;
            if clear && appearance::named_button(ui, "×", "清除搜索", true).clicked() {
                query.clear();
                input.request_focus();
            }
        },
    );
}

pub(super) fn matches_search(path: &Path, title: &str, author: &str, query: &str) -> bool {
    query.is_empty()
        || title.to_lowercase().contains(query)
        || author.to_lowercase().contains(query)
        || path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase().contains(query))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Group {
    Today,
    Yesterday,
    Week,
    Older,
    Unknown,
}

pub(super) fn group(today: NaiveDate, at: Option<SystemTime>) -> Group {
    let Some(at) = at else { return Group::Unknown };
    // Use calendar boundaries, not elapsed hours (including DST changes).
    let read = DateTime::<Local>::from(at).date_naive();
    match today.signed_duration_since(read).num_days() {
        ..=0 => Group::Today,
        1 => Group::Yesterday,
        2..=6 => Group::Week,
        _ => Group::Older,
    }
}

impl Group {
    pub(super) fn heading(self, ui: &mut egui::Ui, folded: bool) -> bool {
        let name = match self {
            Self::Today => "今天",
            Self::Yesterday => "昨天",
            Self::Week => "最近七天",
            Self::Older => "更早",
            Self::Unknown => "时间未知",
        };
        let (rect, r) =
            ui.allocate_exact_size(vec2(ui.available_width(), 38.), egui::Sense::click());
        r.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                ui.is_enabled(),
                format!("{}{}", if folded { "展开" } else { "折叠" }, name),
            )
        });
        let color = if r.hovered() || r.has_focus() {
            appearance::accent(ui)
        } else {
            appearance::muted(ui)
        };
        let center = rect.left_center() + vec2(13., 0.);
        let points = if folded {
            [(-2., -4.), (2., 0.), (-2., 4.)]
        } else {
            [(-4., -2.), (0., 2.), (4., -2.)]
        };
        ui.painter().add(egui::Shape::line(
            points.map(|(x, y)| center + vec2(x, y)).into(),
            Stroke::new(1.6, color),
        ));
        let title = ui.painter().text(
            center + vec2(14., 0.),
            Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(15.),
            color,
        );
        ui.painter().hline(
            title.right() + 14. ..=rect.right(),
            center.y,
            Stroke::new(1., appearance::border(ui)),
        );
        if r.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.),
                5.,
                Stroke::new(1., color),
                egui::StrokeKind::Inside,
            );
        }
        r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    }
}

#[derive(Default, Clone, Copy, Eq, PartialEq, Debug)]
pub(super) enum Order {
    #[default]
    Path,
    Title,
    Author,
    Format,
    Progress,
}

impl Order {
    pub(super) fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Title,
            2 => Self::Author,
            3 => Self::Format,
            4 => Self::Progress,
            _ => Self::Path,
        }
    }
    pub(super) fn code(self) -> u8 {
        match self {
            Self::Path => 0,
            Self::Title => 1,
            Self::Author => 2,
            Self::Format => 3,
            Self::Progress => 4,
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Path => "按路径排序",
            Self::Title => "按书名排序",
            Self::Author => "按作者排序",
            Self::Format => "按格式排序",
            Self::Progress => "按进度排序",
        }
    }

    pub(super) fn key(self, path: &Path, book: &catalog::Publication) -> (bool, String, String) {
        let title = if book.title.is_empty() {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
        } else {
            book.title.to_lowercase()
        };
        let primary = match self {
            Self::Format => catalog::format(path).unwrap_or_default().to_owned(),
            Self::Author => book.author.to_lowercase(),
            Self::Title | Self::Path | Self::Progress => String::new(),
        };
        (self == Self::Author && primary.is_empty(), primary, title)
    }
}

#[derive(Default)]
pub(super) struct Filters {
    pub folder: Option<PathBuf>,
    pub query: String,
    pub kind: String,
    pub author: String,
    pub category: String,
    pub order: Order,
}

pub(super) enum FolderAction {
    Add,
    Refresh,
    Remove(PathBuf),
}

impl Filters {
    pub(super) fn filter_menu(
        &mut self,
        ui: &mut egui::Ui,
        catalog: &Catalog,
        library: &ReadingLibrary,
        width: f32,
    ) {
        let count = [&self.kind, &self.author, &self.category]
            .iter()
            .filter(|v| !v.is_empty())
            .count();
        let label = if count == 0 {
            "筛选".into()
        } else {
            format!("筛选 {count}")
        };
        let button = ui.add(
            egui::Button::new(label)
                .selected(count > 0)
                .min_size(vec2(width, 32.)),
        );
        egui::Popup::menu(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .align(egui::RectAlign::BOTTOM_END)
            .width(208.)
            .show(|ui| {
                ui.set_width(208.);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                let mut categories: BTreeSet<&str> =
                    catalog.categories.iter().map(String::as_str).collect();
                for (path, category) in &library.personal().categories {
                    if catalog.books.contains_key(path) {
                        categories.insert(category);
                    }
                }
                filter(ui, "格式", &mut self.kind, ["PDF", "TXT", "EPUB"]);
                filter(
                    ui,
                    "作者",
                    &mut self.author,
                    catalog.authors.iter().map(String::as_str),
                );
                filter(ui, "分类", &mut self.category, categories);
                ui.separator();
                if ui
                    .add_enabled(count > 0, egui::Button::new("清除筛选"))
                    .clicked()
                {
                    self.kind.clear();
                    self.author.clear();
                    self.category.clear();
                    ui.close();
                }
            });
    }

    pub(super) fn matches(
        &self,
        path: &Path,
        book: &catalog::Publication,
        category: Option<&String>,
        query: &str,
    ) -> bool {
        self.folder
            .as_ref()
            .is_none_or(|root| path.starts_with(root))
            && (self.kind.is_empty() || catalog::format(path) == Some(self.kind.as_str()))
            && (self.author.is_empty() || book.author == self.author)
            && (self.category.is_empty()
                || category == Some(&self.category)
                || book.categories.contains(&self.category))
            && matches_search(path, &book.title, &book.author, query)
    }
}

// ComboBox::width is a minimum, not a cap. Constrain the child UI too so
// long paths cannot push sibling actions offscreen.
pub(super) fn combo(
    ui: &mut egui::Ui,
    label: &str,
    shown: &str,
    width: f32,
    choices: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    ui.allocate_ui_with_layout(vec2(width, 32.), Layout::top_down(Align::Min), |ui| {
        egui::ComboBox::from_id_salt(label)
            .width(width)
            .truncate()
            .selected_text(shown)
            .show_ui(ui, choices)
            .response
    })
    .inner
}

fn filter<'a>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    items: impl IntoIterator<Item = &'a str>,
) {
    let shown = if value.is_empty() {
        label.to_owned()
    } else {
        format!("{label} · {value}")
    };
    let mut changed = false;
    ui.menu_button(shown, |ui| {
        ui.set_width(208.);
        egui::ScrollArea::vertical()
            .max_height(230.)
            .show(ui, |ui| {
                if ui
                    .selectable_value(value, String::new(), format!("全部{label}"))
                    .clicked()
                {
                    changed = true;
                }
                for item in items {
                    if ui
                        .add(
                            egui::Button::selectable(value == item, (item, egui::Atom::grow()))
                                .truncate(),
                        )
                        .on_hover_text(item)
                        .clicked()
                    {
                        *value = item.to_owned();
                        changed = true;
                    }
                }
            });
    });
    if changed {
        ui.close();
    }
}
