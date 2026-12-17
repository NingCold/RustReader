use super::*;

#[derive(Default)]
pub(super) struct Numbering {
    names: Vec<String>,
    pub(super) indexed: bool,
    failed: bool,
    loading: bool,
    explicit_lookup: bool,
    pub(super) file_mode: bool,
}

impl ReaderTab {
    pub(super) fn has_book_pages(&self) -> bool {
        !self.numbering.names.is_empty() || self.view.book_start.is_some()
    }

    pub(super) fn book_name(&self, page: usize) -> Option<String> {
        if !self.numbering.names.is_empty() {
            return self
                .numbering
                .names
                .get(page)
                .filter(|s| !s.is_empty())
                .cloned();
        }
        page.checked_sub(self.view.book_start?)
            .map(|n| (n + 1).to_string())
    }

    pub(super) fn refresh_page_input(&mut self) {
        self.page_input = if self.has_book_pages() && !self.numbering.file_mode {
            self.book_name(self.current_page).unwrap_or_default()
        } else {
            (self.current_page + 1).to_string()
        };
    }

    pub(super) fn reading_page_caption(&self, page: usize) -> String {
        self.book_name(page).map_or_else(
            || format!("第 {} 页", page + 1),
            |name| format!("书页 {name} · 文件页 {}", page + 1),
        )
    }

    pub(super) fn book_index(&self, value: &str) -> Result<usize, String> {
        let value = value.trim();
        if !value.is_empty() && !self.numbering.names.is_empty() {
            let mut hits = self
                .numbering
                .names
                .iter()
                .enumerate()
                .filter(|(_, s)| s.as_str() == value);
            if let Some((first, _)) = hits.next() {
                return if hits.next().is_none() {
                    Ok(first)
                } else {
                    Err(format!("书页“{value}”不唯一，请切换到文件页。"))
                };
            }
        } else if let Some(start) = self.view.book_start
            && let Some(page) = value
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| start.checked_add(n))
                .filter(|&p| p < self.pages.len())
        {
            return Ok(page);
        }
        Err(format!("找不到书页“{value}”。"))
    }

    pub(super) fn request_book_pages(&mut self, explicit: bool) {
        self.numbering.explicit_lookup |= explicit;
        if !self.numbering.loading {
            self.numbering.loading = true;
            self.worker.page_labels(self.id);
        }
    }

    pub(super) fn receive_book_pages(
        &mut self,
        result: Result<Vec<String>, String>,
        ctx: &egui::Context,
    ) {
        let explicit = std::mem::take(&mut self.numbering.explicit_lookup);
        self.numbering.loading = false;
        self.numbering.indexed = true;
        self.numbering.failed = result.is_err();
        let names = match result {
            Ok(names) if names.len() == self.pages.len() => names,
            Ok(_) => return,
            Err(e) => {
                self.page_error = Some(format!("无法读取书页标签：{e}"));
                return;
            }
        };
        if names.iter().any(|s| !s.is_empty()) {
            let typing = ctx.memory(|m| m.has_focus(egui::Id::unique(("page-number", self.id))));
            if typing && !self.has_book_pages() {
                // Don't reinterpret a physical page number already being typed.
                self.numbering.file_mode = true;
            }
            self.numbering.names = names;
            if !typing || explicit {
                self.numbering.file_mode = false;
                self.refresh_page_input();
            }
            if explicit {
                self.focus_page = true;
            }
        } else if explicit {
            self.page_error = Some("文档没有书页标签，可在阅读设置中指定书页 1。".into());
        }
    }

    pub(super) fn numbering_settings(&mut self, ui: &mut egui::Ui) {
        if !self.numbering.names.is_empty() {
            return;
        }
        ui.separator();
        if ui.button("将当前页设为书页 1").clicked() {
            self.view.book_start = Some(self.current_page);
            self.numbering.file_mode = false;
            self.page_error = None;
            self.refresh_page_input();
            ui.close();
        }
        if self.view.book_start.is_some() && ui.button("清除自定义书页").clicked() {
            self.view.book_start = None;
            self.page_error = None;
            self.refresh_page_input();
            ui.close();
        }
        if (!self.numbering.indexed || self.numbering.failed)
            && ui
                .add_enabled(
                    !self.numbering.loading,
                    egui::Button::new("查找文档书页标签"),
                )
                .clicked()
        {
            self.request_book_pages(true);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_labels_resolve_without_confusing_book_and_file_pages() {
        let mut tab = super::super::tests::tab();
        tab.receive_book_pages(
            Ok(["i", "ii", "1", "2", "A-1"].map(str::to_owned).into()),
            &egui::Context::default(),
        );
        assert_eq!(tab.page_input, "i");
        assert_eq!(tab.book_index("1"), Ok(2));
        assert_eq!(tab.book_index(" A-1 "), Ok(4));
        tab.numbering.names[4] = "1".into();
        assert!(tab.book_index("1").is_err());
        tab.numbering.file_mode = true;
        tab.refresh_page_input();
        assert_eq!(tab.page_input, "1");
    }

    #[test]
    fn manual_numbering_is_personal_and_front_matter_stays_unnumbered() {
        let mut tab = super::super::tests::tab();
        tab.view.book_start = Some(2);
        assert_eq!(tab.book_name(0), None);
        assert_eq!(tab.book_name(2).as_deref(), Some("1"));
        assert_eq!(tab.book_index("3"), Ok(4));
        assert!(tab.book_index("4").is_err());
        let json = serde_json::to_vec(&tab.snapshot()).unwrap();
        let saved: ViewPreferences = serde_json::from_slice(&json).unwrap();
        assert_eq!(saved.book_start, Some(2));
    }
}
