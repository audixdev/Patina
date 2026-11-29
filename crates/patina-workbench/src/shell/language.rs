//! Languages of open documents (detection, `files.associations`, Change
//! Language Mode), syntax-thread wake-ups, and importing color themes.

use super::{PaletteMode, Row, Shell, ShellMsg};
use patina_editor::EditorView;
use patina_syntax::languages;
use patina_ui::{Ui, WidgetId};
use std::sync::Arc;

impl Shell {
    /// Called from the syntax thread: asks the UI thread to adopt the parse.
    fn syntax_notify(&self, view: WidgetId) -> patina_syntax::Notify {
        match self.proxy.clone() {
            Some(p) => Arc::new(move || {
                p(ShellMsg::Syntax(view));
            }),
            None => Arc::new(|| {}),
        }
    }

    /// Detects (or applies the chosen) language of document `i` in group
    /// `g`, which also starts or restarts highlighting.
    pub(super) fn apply_language(&mut self, ui: &mut Ui, g: usize, i: usize) {
        let d = &self.groups[g].docs[i];
        let view = d.view;
        let forced = d.language_override.and_then(languages::by_id);
        let path = d.path.clone();
        let assoc = self.settings.str_map("files.associations");
        let notify = self.syntax_notify(view);
        if ui.widget::<EditorView>(view).is_none() {
            return;
        }
        ui.update::<EditorView, _>(view, |v| {
            let lang = forced.unwrap_or_else(|| {
                let b = v.editor().buffer();
                let first = if b.len_lines() > 0 {
                    b.line_text(0)
                } else {
                    String::new()
                };
                languages::detect(path.as_deref(), &first, &assoc)
            });
            v.set_language(lang, notify);
        });
    }

    pub(super) fn language_rows(&self, ui: &Ui, query: &str) -> Vec<Row> {
        let current = self
            .active_view()
            .and_then(|v| ui.widget::<EditorView>(v))
            .map_or("", |v| v.language().id);
        let mut rows: Vec<Row> = languages::all()
            .filter_map(|l| {
                let label = format!("{} ({})", l.name, l.id);
                let m = crate::fuzzy::fuzzy_match(query, &label)?;
                Some(Row {
                    id: l.id.to_owned(),
                    label,
                    detail: if l.id == current {
                        "current".into()
                    } else if l.grammar.is_some() {
                        "highlighted".into()
                    } else {
                        String::new()
                    },
                    positions: m.positions,
                })
            })
            .collect();
        if query.is_empty() {
            rows.sort_by_key(|a| a.label.to_lowercase());
            let auto = Row {
                id: String::new(),
                label: "Auto Detect".into(),
                detail: String::new(),
                positions: Vec::new(),
            };
            rows.insert(0, auto);
        }
        rows
    }

    /// Change Language Mode: `id` empty means detect again.
    pub(super) fn set_language_mode(&mut self, ui: &mut Ui, id: &str) {
        let g = self.active_group;
        let Some(i) = self.groups.get(g).and_then(|grp| grp.active) else {
            return;
        };
        self.groups[g].docs[i].language_override = languages::by_id(id).map(|l| l.id);
        self.apply_language(ui, g, i);
        self.update_status(ui);
    }

    pub(super) fn import_color_themes(&mut self, ui: &mut Ui) {
        let Some(dir) = self.config.config_dir.clone() else {
            return;
        };
        let roots = crate::themes::vscode_extension_dirs();
        if roots.is_empty() {
            self.set_message(ui, "No VS Code or VSCodium extensions folder found");
            return;
        }
        let report = crate::themes::import_themes(&roots, &crate::themes::themes_dir(&dir));
        self.set_message(ui, report.summary());
        if !report.imported.is_empty() {
            self.open_palette(ui, PaletteMode::Themes);
        }
    }
}
