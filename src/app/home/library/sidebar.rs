use super::*;
use crate::storage::ReadingStatus;
use std::collections::BTreeMap;

// The sidebar selects one branch. The search field and the independent
// format / author / category filters continue to narrow that branch.
#[derive(Default, PartialEq, Eq)]
pub(super) enum Scope {
    #[default]
    All,
    Status(ReadingStatus),
    Untagged,
    Category(String),
}

impl Scope {
    pub(super) fn matches(
        &self,
        library: &ReadingLibrary,
        path: &Path,
        book: &catalog::Publication,
        manual: Option<&String>,
    ) -> bool {
        match self {
            Self::All => true,
            Self::Status(status) => library.status(path) == *status,
            Self::Untagged => manual.is_none() && book.categories.is_empty(),
            Self::Category(name) => manual == Some(name) || book.categories.contains(name),
        }
    }

    fn label(&self) -> &str {
        match self {
            Self::All => "全部图书",
            Self::Status(ReadingStatus::Unread) => "未读",
            Self::Status(ReadingStatus::Reading) => "在读",
            Self::Status(ReadingStatus::Read) => "已读",
            Self::Untagged => "未分类",
            Self::Category(tag) => tag,
        }
    }
}

#[derive(Default)]
struct Counts<'a> {
    statuses: BTreeMap<ReadingStatus, usize>,
    tags: BTreeMap<&'a str, usize>,
    folders: BTreeMap<&'a Path, usize>,
    untagged: usize,
}

impl<'a> Counts<'a> {
    fn new(catalog: &'a Catalog, library: &'a ReadingLibrary) -> Self {
        let personal = library.personal();
        let mut counts = Self {
            folders: personal.folders.iter().map(|p| (p.as_path(), 0)).collect(),
            ..Default::default()
        };
        for (path, book) in &catalog.books {
            *counts.statuses.entry(library.status(path)).or_default() += 1;
            // Both a root and a nested root may cover the book. Each folder
            // count includes it once; "all" always comes from the unique index.
            for dir in path.ancestors().skip(1) {
                if let Some(count) = counts.folders.get_mut(dir) {
                    *count += 1;
                }
            }
            let manual = personal.categories.get(path);
            if book.categories.is_empty() && manual.is_none() {
                counts.untagged += 1;
            }
            for (i, tag) in book.categories.iter().enumerate() {
                if !book.categories[..i].contains(tag) {
                    *counts.tags.entry(tag).or_default() += 1;
                }
            }
            if let Some(tag) = manual
                && !book.categories.contains(tag)
            {
                *counts.tags.entry(tag).or_default() += 1;
            }
        }
        counts
    }
}

impl Navigation {
    pub(super) fn scope_name(&self, filters: &Filters, library: &ReadingLibrary) -> String {
        filters
            .folder
            .as_deref()
            .map(|root| {
                rows::short_root(root, &library.personal().folders)
                    .display()
                    .to_string()
            })
            .unwrap_or_else(|| self.scope.label().to_owned())
    }

    pub(super) fn popup(
        &mut self,
        ui: &mut egui::Ui,
        rows: &rows::Documents<'_>,
        filters: &mut Filters,
        width: f32,
    ) -> Option<Action> {
        let label = self.scope_name(filters, rows.library);
        let response = ui
            .add_sized([width, 32.], egui::Button::new(label.as_str()).truncate())
            .on_hover_text(format!("书库导航 · {label}"));
        let height =
            (ui.ctx().content_rect().bottom() - response.rect.bottom() - 24.).clamp(182., 480.);
        egui::Popup::from_toggle_button_response(&response)
            .align(egui::RectAlign::BOTTOM_END)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .width(244.)
            .show(|ui| {
                ui.set_width(244.);
                ui.set_height(height);
                self.sidebar(ui, rows, filters, true)
            })
            .and_then(|r| r.inner)
    }

    pub(super) fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        rows: &rows::Documents<'_>,
        filters: &mut Filters,
        popup: bool,
    ) -> Option<Action> {
        let counts = Counts::new(rows.catalog, rows.library);
        let roots = &rows.library.personal().folders;
        let mut chosen = None;
        let footer = 100.;
        egui::ScrollArea::vertical()
            .id_salt("navigation")
            .max_height((ui.available_height() - footer).max(40.))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                let in_scope = filters.folder.is_none();
                let all = in_scope && self.scope == Scope::All;
                if entry(ui, "全部图书", rows.catalog.books.len(), all).clicked() {
                    chosen = Some((Scope::All, None));
                }
                heading(ui, "阅读状态");
                for status in [
                    ReadingStatus::Unread,
                    ReadingStatus::Reading,
                    ReadingStatus::Read,
                ] {
                    let scope = Scope::Status(status);
                    let count = counts.statuses.get(&status).copied().unwrap_or_default();
                    let active = in_scope && self.scope == scope;
                    if entry(ui, scope.label(), count, active).clicked() {
                        chosen = Some((scope, None));
                    }
                }
                heading(ui, "分类");
                for (tag, count) in counts.tags {
                    let active = in_scope && matches!(&self.scope, Scope::Category(t) if t == tag);
                    if entry(ui, tag, count, active).on_hover_text(tag).clicked() {
                        chosen = Some((Scope::Category(tag.to_owned()), None));
                    }
                }
                if entry(
                    ui,
                    "未分类",
                    counts.untagged,
                    in_scope && self.scope == Scope::Untagged,
                )
                .clicked()
                {
                    chosen = Some((Scope::Untagged, None));
                }
                heading(ui, "文件夹");
                for (root, count) in counts.folders {
                    let name = rows::short_root(root, roots).display().to_string();
                    if entry(ui, &name, count, filters.folder.as_deref() == Some(root))
                        .on_hover_text(root.display().to_string())
                        .clicked()
                    {
                        chosen = Some((Scope::All, Some(root.to_owned())));
                    }
                }
            });
        if let Some((scope, folder)) = chosen {
            self.scope = scope;
            filters.folder = folder;
            if popup {
                ui.close();
            }
        }
        let mut action = None;
        ui.separator();
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 6.;
            let pending = !self.pending.is_empty();
            let label = if pending {
                self.pending.as_str()
            } else {
                "添加文件夹…"
            };
            if ui.add_enabled(!pending, egui::Button::new(label)).clicked() {
                action = Some(FolderAction::Add);
            }
            if ui.button("刷新").clicked() {
                action = Some(FolderAction::Refresh);
            }
        });
        let selected = filters
            .folder
            .as_ref()
            .or_else(|| roots.first().filter(|_| roots.len() == 1));
        let remove = ui.add_enabled(
            selected.is_some(),
            egui::Button::new("移出书库").frame_when_inactive(false),
        );
        if let Some(root) = selected
            && remove
                .on_hover_text(format!("停止收录 {}，保留原件和阅读记录", root.display()))
                .clicked()
        {
            action = Some(FolderAction::Remove(root.clone()));
        }
        if popup && action.is_some() {
            ui.close();
        }
        action.map(Action::Folder)
    }
}

fn heading(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.);
    ui.horizontal(|ui| {
        ui.add_space(8.);
        ui.label(appearance::emphasis(ui, title, 15.).color(appearance::muted(ui)));
    });
}

fn entry(ui: &mut egui::Ui, label: &str, count: usize, active: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), egui::Sense::click());
    r.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            active,
            format!("{label}，{count} 份文档"),
        )
    });
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
    if active || r.hovered() || r.has_focus() {
        ui.painter().rect_filled(
            rect,
            7.,
            if active {
                appearance::selected(ui)
            } else {
                appearance::chrome(ui)
            },
        );
    }
    if r.has_focus() {
        ui.painter().rect_stroke(
            rect,
            7.,
            Stroke::new(1., appearance::accent(ui)),
            egui::StrokeKind::Inside,
        );
    }
    let end = ui.painter().text(
        rect.right_center() - vec2(10., 0.),
        Align2::RIGHT_CENTER,
        count.to_string(),
        egui::FontId::proportional(14.),
        appearance::muted(ui),
    );
    let title = if active {
        appearance::emphasis(ui, label, 15.).color(appearance::accent(ui))
    } else {
        RichText::new(label).size(15.)
    };
    appearance::line(
        ui,
        rect.left_center() + vec2(10., 0.),
        end.left() - rect.left() - 24.,
        title,
    );
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Changes, PersonalEdit};

    #[test]
    fn count_overlapping_roots_and_repeated_categories_once_per_branch() {
        let mut library = ReadingLibrary::default();
        let mut changes = Changes::default();
        let parent = Path::new("书库");
        let child = Path::new("书库/个人");
        let path = child.join("潮汐.epub");
        for folder in [parent, child] {
            changes.edit_personal(&mut library, folder, PersonalEdit::Folder(true));
        }
        changes.edit_personal(&mut library, &path, PersonalEdit::Category("随笔".into()));
        let mut catalog = Catalog::default();
        catalog.books.insert(
            path,
            catalog::Publication {
                categories: vec!["随笔".into(), "随笔".into(), "海洋".into()],
                ..Default::default()
            },
        );
        catalog
            .books
            .insert(parent.join("待分类.txt"), catalog::Publication::default());
        let counts = Counts::new(&catalog, &library);
        assert_eq!(
            (counts.tags["随笔"], counts.tags["海洋"], counts.untagged),
            (1, 1, 1)
        );
        assert_eq!((counts.folders[parent], counts.folders[child]), (2, 1));
        assert_eq!(counts.statuses[&ReadingStatus::Unread], 2);
        let nav = Navigation {
            scope: Scope::Untagged,
            ..Default::default()
        };
        let mut filters = Filters::default();
        assert_eq!(
            nav.paths(&catalog, &library, &filters),
            [parent.join("待分类.txt").as_path()]
        );
        filters.kind = "EPUB".into();
        assert!(nav.paths(&catalog, &library, &filters).is_empty());
    }
}
