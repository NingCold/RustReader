//! Document tabs are the only draggable items here. Home, + and the window
//! controls are siblings of the strip, not destinations in the drop order.
use super::*;
use egui::{PointerButton, Rect, Ui};

const MIN_TITLE: f32 = 92.;
const MAX_TITLE: f32 = 226.;
const CLOSE: f32 = 26.;

fn labels(tabs: &[Tab]) -> Vec<String> {
    let paths: Vec<_> = tabs.iter().map(Tab::path).collect();
    let mut counts = std::collections::HashMap::new();
    for path in &paths {
        *counts.entry(path.file_name()).or_insert(0usize) += 1;
    }
    tabs.iter()
        .map(|tab| {
            let name = tab.label();
            let path = tab.path();
            if counts[&path.file_name()] > 1
                && let Some(folder) = home::tab_folder(path, &paths)
                && !folder.as_os_str().is_empty()
            {
                format!("{} · {name}", folder.display())
            } else {
                name
            }
        })
        .collect()
}

/// Redistribute unused room from short filenames before shrinking longer ones.
fn title_cap(widths: &[f32], mut budget: f32) -> f32 {
    let mut sorted = widths.to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    for (i, width) in sorted.into_iter().enumerate() {
        let share = budget / (widths.len() - i) as f32;
        if width > share {
            return share.max(MIN_TITLE);
        }
        budget -= width;
    }
    MAX_TITLE
}

pub(super) fn show(
    ui: &mut Ui,
    tabs: &[Tab],
    active: Option<usize>,
    reveal: bool,
    can_reopen: bool,
) -> Option<DocumentAction> {
    let labels = labels(tabs);
    // Reserve the add button and an empty caption area for moving the window.
    let available = (ui.available_width() - 80.).max(1.);
    // Re-center on resize, but let the reader scroll away to find another tab.
    let width_id = ui.make_persistent_id("tab-strip-width");
    let resized = ui.data_mut(|data| {
        let changed = data.get_temp::<f32>(width_id) != Some(available);
        if changed {
            data.insert_temp(width_id, available);
        }
        changed
    });
    let title_budget = available - (CLOSE + ui.spacing().item_spacing.x) * tabs.len() as f32;
    let widths: Vec<_> = labels
        .iter()
        .zip(tabs)
        .map(|(label, tab)| {
            let width = ui
                .painter()
                .layout_no_wrap(
                    label.clone(),
                    egui::FontId::proportional(14.),
                    appearance::ink(ui),
                )
                .size()
                .x;
            (width
                + if tab.dirty() || tab.loading() {
                    40.
                } else {
                    24.
                })
            .clamp(MIN_TITLE, MAX_TITLE)
        })
        .collect();
    let overflow = title_budget < MIN_TITLE * tabs.len() as f32;
    let cap = title_cap(&widths, title_budget);
    let mut action = None;
    let normal_scroll = ui.spacing().scroll;
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_width = 2.;
    scroll.bar_width = 5.;
    scroll.floating_allocated_width = 7.;
    egui::ScrollArea::horizontal()
        .id_salt("document-tabs")
        .animated(false)
        .auto_shrink([true, true])
        .max_width(available)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let colors = BarColors::for_ui(ui);
                ui.visuals_mut().widgets.hovered.weak_bg_fill = colors.hover;
                ui.visuals_mut().widgets.active.weak_bg_fill = colors.tab;
                let mut slots = Vec::with_capacity(tabs.len());
                let mut drag = None;
                for (index, tab) in tabs.iter().enumerate() {
                    let selected = active == Some(index);
                    let label = &labels[index];
                    let (slot, title, close) =
                        tab_widget(ui, tab, label, selected, &colors, widths[index].min(cap));
                    if close {
                        action = Some(DocumentAction::Close(index));
                    } else if title.clicked() {
                        action = Some(DocumentAction::Activate(index));
                    }
                    if title.dragged_by(PointerButton::Primary)
                        || title.drag_stopped_by(PointerButton::Primary)
                    {
                        drag = Some((index, title.drag_stopped()));
                    }
                    title.context_menu(|ui| {
                        if let Some(choice) = tab_menu(ui, index, tabs.len(), can_reopen) {
                            action = Some(choice);
                        }
                    });
                    slots.push(slot.rect);
                    if selected && (reveal || resized) {
                        slot.scroll_to_me(Some(egui::Align::Center));
                    }
                }
                if let Some((index, released)) = drag
                    && let Some(to) = drop_target(ui, &slots, index, released)
                {
                    action = Some(DocumentAction::Move(index, to));
                }
            });
        });
    ui.spacing_mut().scroll = normal_scroll;
    if overflow {
        icon_menu(ui, Glyph::TabList, "所有标签", |ui| {
            ui.set_width(328.);
            let height = (ui.ctx().content_rect().height() - 92.).max(100.);
            egui::ScrollArea::vertical()
                .max_height(height)
                .show(ui, |ui| {
                    for (i, label) in labels.iter().enumerate() {
                        let text = if tabs[i].dirty() {
                            format!("● {label}")
                        } else {
                            label.clone()
                        };
                        let row = ui
                            .add_sized(
                                [ui.available_width(), 32.],
                                egui::Button::selectable(
                                    active == Some(i),
                                    (text, egui::Atom::grow()),
                                )
                                .wrap(),
                            )
                            .on_hover_text(tabs[i].path().display().to_string());
                        if row.clicked() {
                            action = Some(DocumentAction::Activate(i));
                            ui.close();
                        }
                    }
                });
        });
    }
    action
}

fn tab_widget(
    ui: &mut Ui,
    tab: &Tab,
    label: &str,
    selected: bool,
    colors: &BarColors,
    width: f32,
) -> (egui::Response, egui::Response, bool) {
    let group = ui
        .push_id(tab.id(), |ui| {
            egui::Frame::new()
                .fill(if selected {
                    colors.tab
                } else {
                    egui::Color32::TRANSPARENT
                })
                .corner_radius(10.)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    ui.spacing_mut().button_padding.x = 6.;
                    ui.horizontal(|ui| {
                        let title = tab_button(ui, tab, label, selected, colors, width);
                        let close = icon_button(
                            ui,
                            Glyph::TabClose,
                            &format!("关闭 {label}"),
                            Vec2::new(CLOSE, 32.),
                        )
                        .clicked();
                        (title, close)
                    })
                    .inner
                })
        })
        .inner;
    (group.response, group.inner.0, group.inner.1)
}

fn tab_button(
    ui: &mut Ui,
    tab: &Tab,
    label: &str,
    selected: bool,
    colors: &BarColors,
    width: f32,
) -> egui::Response {
    // Let egui ellipsize only the first atom. The extension and edit marker
    // remain readable even when most of a long title has to be hidden.
    let ext = tab
        .path()
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| s.len() <= 5);
    let (begin, ext) = label.split_at(ext.map_or(label.len(), |s| label.len() - s.len() - 1));
    let end = format!(
        "{ext}{}",
        if tab.dirty() {
            " ●"
        } else if tab.loading() {
            "…"
        } else {
            ""
        }
    );
    let styled = |s: &str| {
        if selected {
            appearance::emphasis(ui, s, 14.).color(colors.ink)
        } else {
            egui::RichText::new(s).color(colors.secondary)
        }
    };
    let button = egui::Button::new((styled(begin), styled(&end)))
        .gap(0.)
        .truncate()
        .frame_when_inactive(false)
        .sense(egui::Sense::click_and_drag());
    let response = ui.add_sized([width, 34.], button);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), selected, label)
    });
    response.on_hover_ui(|ui| {
        if tab.loading() {
            ui.label("正在打开…");
        }
        ui.label(
            std::path::absolute(tab.path())
                .as_deref()
                .unwrap_or_else(|_| tab.path())
                .display()
                .to_string(),
        );
    })
}

fn drop_target(ui: &mut Ui, slots: &[Rect], from: usize, released: bool) -> Option<usize> {
    let p = ui.input(|i| i.pointer.interact_pos())?;
    let clip = ui.clip_rect();
    if !clip.contains(p) || !slots[from].expand(6.).y_range().contains(p.y) {
        return None;
    }
    if !released {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        // Only auto-scroll while approaching an actually hidden tab.
        if p.x < clip.left() + 18. && slots[0].left() < clip.left() {
            ui.scroll_with_delta(egui::vec2(12., 0.));
            ui.ctx().request_repaint();
        } else if p.x > clip.right() - 18. && slots.last()?.right() > clip.right() {
            ui.scroll_with_delta(egui::vec2(-12., 0.));
            ui.ctx().request_repaint();
        }
    }
    // Aiming at a neighbour's title (not its close icon) should swap sides.
    let threshold = if p.x > slots[from].center().x {
        0.35
    } else {
        0.65
    };
    let gap = slots.partition_point(|r| r.left() + (r.width() - CLOSE) * threshold < p.x);
    let to = gap - usize::from(gap > from);
    if to == from {
        return None;
    }
    let x = if to < from {
        slots[to].left()
    } else {
        slots[to].right()
    };
    ui.painter().vline(
        x,
        slots[to].y_range(),
        egui::Stroke::new(2., appearance::accent(ui)),
    );
    released.then_some(to)
}

fn tab_menu(ui: &mut Ui, i: usize, count: usize, can_reopen: bool) -> Option<DocumentAction> {
    use DocumentAction::*;
    ui.set_width(244.);
    let mut result = None;
    for (label, enabled, action) in [
        ("关闭标签", true, Close(i)),
        ("关闭其他标签", count > 1, CloseOthers(i)),
        ("关闭右侧标签", i + 1 < count, CloseRight(i)),
    ] {
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            result = Some(action);
        }
    }
    ui.separator();
    if ui
        .add_enabled(
            can_reopen,
            shortcut(ui, "重新打开关闭的标签", "Ctrl+Shift+T"),
        )
        .clicked()
    {
        result = Some(Reopen);
    }
    ui.separator();
    if ui.button("在文件夹中显示").clicked() {
        result = Some(Reveal(i));
    }
    if ui.button("复制文件路径").clicked() {
        result = Some(CopyPath(i));
    }
    if result.is_some() {
        ui.close();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn documents(paths: &[&str]) -> Vec<Tab> {
        paths
            .iter()
            .enumerate()
            .map(|(i, path)| {
                Tab::Text(Box::new(text::TextTab::new(
                    i as u64 + 1,
                    PathBuf::from(path),
                )))
            })
            .collect()
    }

    #[test]
    fn same_name_uses_enough_of_the_parent_path_and_long_titles_share_the_space() {
        let tabs = documents(&["北岸/同名/渡口.txt", "南岸/同名/渡口.txt", "行程.txt"]);
        let names = labels(&tabs);
        assert!(names[0].starts_with("北岸") && names[1].starts_with("南岸"));
        assert!(names[0].ends_with("渡口.txt"));
        assert_eq!(names[2], "行程.txt");
        let widths = [MIN_TITLE, 200., MAX_TITLE];
        assert_eq!(title_cap(&widths, 392.), 150.);
        assert_eq!(title_cap(&widths, 120.), MIN_TITLE);
    }

    #[test]
    fn dragging_a_background_title_moves_the_tab_not_the_window() {
        let tabs = documents(&["A.txt", "B.txt", "C.txt"]);
        let ctx = egui::Context::default();
        appearance::install(&ctx);
        let draw = |events| {
            let mut action = None;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640., 480.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::Panel::top("bar")
                        .exact_size(BAR_HEIGHT)
                        .resizable(false)
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            window::caption_drag(ui, ui.max_rect());
                            ui.horizontal_centered(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.;
                                action = show(ui, &tabs, Some(2), false, false);
                            });
                        });
                },
            );
            out.textures_delta.clear();
            assert!(
                !out.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::StartDrag)
            );
            action
        };
        let from = egui::pos2(36., 22.);
        let to = egui::pos2(196., 22.);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(draw(vec![]).is_none());
        assert!(draw(vec![egui::Event::PointerMoved(from), button(from, true)]).is_none());
        assert!(draw(vec![egui::Event::PointerMoved(to)]).is_none());
        assert!(matches!(
            draw(vec![button(to, false)]),
            Some(DocumentAction::Move(0, 1))
        ));
    }
}
