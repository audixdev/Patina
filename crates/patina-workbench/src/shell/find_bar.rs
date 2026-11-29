//! The find bar (M6): in-editor find and replace, docked at the top of an
//! editor group below its tabs (built the first time it opens). The query
//! and options are shared by all groups, as in VS Code; matches are
//! computed for the group's active editor and highlighted there.
//!
//! Matching is `patina_text::find` (literal or regex, case, whole word),
//! capped at 19,999 matches like VS Code. In files over 16 MB typing does
//! not search on every keystroke; Enter does.

use super::*;
use patina_text::find::{FindQuery, MATCH_LIMIT, expand, find_all, find_next};
use patina_text::{Change, Selection, Selections};
use patina_ui::widgets::Button;
use std::ops::Range;

/// Searching on every keystroke stops above this size (chars).
const INCREMENTAL_LIMIT: usize = 16 << 20;

pub(super) struct FindBar {
    pub root: WidgetId,
    pub input: WidgetId,
    pub case: WidgetId,
    pub word: WidgetId,
    pub regex: WidgetId,
    pub count: WidgetId,
    pub prev: WidgetId,
    pub next: WidgetId,
    pub all: WidgetId,
    pub close: WidgetId,
    pub expand: WidgetId,
    pub replace_row: WidgetId,
    pub replace_input: WidgetId,
    pub replace_one: WidgetId,
    pub replace_all: WidgetId,
    pub visible: bool,
    /// Matches of the shown document: (doc id, revision, query) they were
    /// computed for.
    key: Option<(u64, u64, FindQuery)>,
    matches: Vec<Range<usize>>,
    limit_hit: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct FindState {
    pub query: FindQuery,
    pub replace: String,
    pub replace_mode: bool,
    pub error: Option<String>,
}

/// How a refresh treats the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refresh {
    /// Text or caret changed: recount, keep the selection.
    Keep,
    /// The query changed while typing: select the nearest match.
    Typing,
    /// Like `Typing`, also in very large files (Enter, options).
    Force,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Toggle {
    Case,
    Word,
    Regex,
}

impl Shell {
    fn build_find_bar(&mut self, ui: &mut Ui, g: usize) {
        if self.groups[g].find.is_some() {
            return;
        }
        let t = ui.theme().clone();
        let s = t.spacing;
        let q = self.find.query.clone();
        let root = ui.add(
            Container::row()
                .background(|c| c.surface)
                .separators(Sides::BOTTOM)
                .semantics(patina_ui::accesskit::Role::Search, "Find")
                .with_style(|st| {
                    st.padding = pad(s.sm, s.xs);
                    st.gap = gap(s.xs);
                    st.flex_shrink = 0.0;
                    st.align_items = taffy::AlignItems::FLEX_START;
                }),
        );
        ui.insert_child(self.groups[g].root, 1, root);
        let expand = ui.add_to(
            root,
            Button::new("Toggle Replace")
                .icon(Icon::ChevronRight)
                .icon_only()
                .compact(),
        );
        let col = ui.add_to(
            root,
            Container::column().with_style(|st| {
                st.flex_grow = 1.0;
                st.gap = gap(s.xs);
                st.min_size = zero_min();
            }),
        );
        let row = |ui: &mut Ui| {
            ui.add_to(
                col,
                Container::row().with_style(|st| {
                    st.gap = gap(s.xs);
                    st.align_items = taffy::AlignItems::CENTER;
                }),
            )
        };
        let r1 = row(ui);
        let input = ui.add_to(r1, TextInput::new().placeholder("Find").width(240.0));
        let toggle = |ui: &mut Ui, label: &str, short: &str, on: bool| {
            ui.add_to(r1, Button::new(label).short(short).compact().toggle(on))
        };
        let case = toggle(ui, "Match Case (Alt+C)", "Aa", q.case_sensitive);
        let word = toggle(ui, "Match Whole Word (Alt+W)", "ab", q.whole_word);
        let regex = toggle(ui, "Use Regular Expression (Alt+R)", ".*", q.regex);
        let count = ui.add_to(
            r1,
            Label::new("No results")
                .role(TextRole::Caption)
                .muted()
                .with_style(|st| st.min_size.width = taffy::LengthPercentageAuto::length(84.0)),
        );
        let btn = |ui: &mut Ui, label: &str, short: &str| {
            ui.add_to(r1, Button::new(label).short(short).compact())
        };
        let prev = btn(ui, "Previous Match (Shift+Enter)", "↑");
        let next = btn(ui, "Next Match (Enter)", "↓");
        let all = btn(ui, "Select All Matches (Alt+Enter)", "All");
        let close = ui.add_to(
            r1,
            Button::new("Close (Escape)")
                .icon(Icon::X)
                .icon_only()
                .compact(),
        );
        let replace_row = row(ui);
        let replace_input = ui.add_to(
            replace_row,
            TextInput::new().placeholder("Replace").width(240.0),
        );
        let replace_one = ui.add_to(
            replace_row,
            Button::new("Replace (Enter)").short("Replace").compact(),
        );
        let replace_all = ui.add_to(
            replace_row,
            Button::new("Replace All (Ctrl+Alt+Enter)")
                .short("All")
                .compact(),
        );
        ui.set_hidden(replace_row, true);
        ui.set_hidden(root, true);
        self.groups[g].find = Some(FindBar {
            root,
            input,
            case,
            word,
            regex,
            count,
            prev,
            next,
            all,
            close,
            expand,
            replace_row,
            replace_input,
            replace_one,
            replace_all,
            visible: false,
            key: None,
            matches: Vec::new(),
            limit_hit: false,
        });
    }

    pub(super) fn find_visible(&self, g: usize) -> bool {
        self.groups
            .get(g)
            .and_then(|grp| grp.find.as_ref())
            .is_some_and(|f| f.visible)
    }

    /// The group whose find bar contains `id`.
    pub(super) fn find_bar_of(&self, ui: &Ui, id: WidgetId) -> Option<usize> {
        let anc: Vec<WidgetId> = ui.ancestors(id).collect();
        self.groups.iter().position(|grp| {
            grp.find
                .as_ref()
                .is_some_and(|f| f.root == id || anc.contains(&f.root))
        })
    }

    fn group_view(&self, g: usize) -> Option<(u64, WidgetId)> {
        let grp = self.groups.get(g)?;
        let d = &grp.docs[grp.active?];
        Some((d.id, d.view))
    }

    /// Ctrl+F / Ctrl+H: shows the bar in the active group, seeded from the
    /// selection, and focuses the find field.
    pub(super) fn open_find(&mut self, ui: &mut Ui, replace: bool) {
        let g = self.active_group;
        if self.group_view(g).is_none() {
            return;
        }
        // Seed from the selection (single line), or the word at the caret.
        let seed = self
            .settings
            .str("editor.find.seedSearchStringFromSelection")
            .to_owned();
        let mut select_word = None;
        if seed != "never"
            && let Some((_, view)) = self.group_view(g)
            && let Some(v) = ui.widget::<EditorView>(view)
        {
            let e = v.editor();
            let p = e.primary();
            let (text, word_range) = if !p.is_empty() {
                (e.buffer().slice_to_string(p.range()), None)
            } else if seed == "always" {
                let r = patina_text::motion::word_range_at(e.buffer(), p.head);
                (e.buffer().slice_to_string(r.clone()), Some(r))
            } else {
                (String::new(), None)
            };
            let word = text.chars().any(|c| c.is_alphanumeric() || c == '_');
            if !text.is_empty() && !text.contains(['\n', '\r']) && (word || !p.is_empty()) {
                self.find.query.pattern = if self.find.query.regex {
                    regex::escape(&text)
                } else {
                    text
                };
                // The word at the caret becomes the current match.
                select_word = word_range.map(|r| (view, r));
            }
        }
        if let Some((view, r)) = select_word {
            ui.update::<EditorView, _>(view, |v| {
                v.editor_mut()
                    .set_selections(Selections::single(Selection::new(r.start, r.end)))
            });
        }
        if replace {
            self.find.replace_mode = true;
        }
        self.build_find_bar(ui, g);
        let (pattern, rtext, rmode) = (
            self.find.query.pattern.clone(),
            self.find.replace.clone(),
            self.find.replace_mode,
        );
        let Some(bar) = self.groups[g].find.as_mut() else {
            return;
        };
        bar.visible = true;
        bar.key = None;
        let (root, input, rrow, rinput, expand) = (
            bar.root,
            bar.input,
            bar.replace_row,
            bar.replace_input,
            bar.expand,
        );
        ui.set_hidden(root, false);
        ui.set_hidden(rrow, !rmode);
        ui.update::<Button, _>(expand, |b| {
            b.set_icon(Some(if rmode {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            }))
        });
        ui.update::<TextInput, _>(input, |t| {
            t.set_text(pattern);
            t.select_all();
        });
        ui.update::<TextInput, _>(rinput, |t| t.set_text(rtext));
        self.sync_toggles(ui);
        let focus = if replace && !self.find.query.pattern.is_empty() {
            rinput
        } else {
            input
        };
        ui.focus_later(Some(focus));
        ui.request_layout(self.groups[g].root);
        self.refresh_find(ui, g, Refresh::Keep);
    }

    /// `editor.actions.findWithArgs` with VS Code's arguments
    /// (`searchString`, `replaceString`, `isRegex`, `isCaseSensitive`,
    /// `matchWholeWord`).
    pub(super) fn find_with_args(&mut self, ui: &mut Ui, args: Option<&Json>) {
        let a = args.and_then(Json::as_object);
        let text = |k: &str| {
            a.and_then(|a| a.get(k))
                .and_then(Json::as_str)
                .map(str::to_owned)
        };
        let flag = |k: &str| a.and_then(|a| a.get(k)).and_then(Json::as_bool);
        let replace = text("replaceString");
        let q = &mut self.find.query;
        if let Some(b) = flag("isRegex") {
            q.regex = b;
        }
        if let Some(b) = flag("isCaseSensitive") {
            q.case_sensitive = b;
        }
        if let Some(b) = flag("matchWholeWord") {
            q.whole_word = b;
        }
        if let Some(r) = &replace {
            self.find.replace = r.clone();
        }
        let search = text("searchString");
        self.open_find(ui, replace.is_some());
        if let Some(sstr) = search {
            self.find.query.pattern = sstr.clone();
            if let Some(b) = self
                .groups
                .get(self.active_group)
                .and_then(|g| g.find.as_ref())
            {
                let input = b.input;
                ui.update::<TextInput, _>(input, |t| t.set_text(sstr));
            }
            let g = self.active_group;
            self.refresh_find(ui, g, Refresh::Keep);
        }
    }

    /// Forgets cached matches of group `g` (its editor was replaced, e.g.
    /// by a load or reload, which resets the revision).
    pub(super) fn invalidate_find(&mut self, g: usize) {
        if let Some(b) = self.groups.get_mut(g).and_then(|grp| grp.find.as_mut()) {
            b.key = None;
        }
    }

    /// Escape: hides the active group's bar and its highlights.
    pub(super) fn close_find(&mut self, ui: &mut Ui) {
        let g = self.active_group;
        let Some(bar) = self.groups.get_mut(g).and_then(|grp| grp.find.as_mut()) else {
            return;
        };
        bar.visible = false;
        bar.matches.clear();
        bar.key = None;
        let root = bar.root;
        ui.set_hidden(root, true);
        for d in &self.groups[g].docs {
            ui.update_paint::<EditorView, _>(d.view, |v| v.set_find_matches(Vec::new(), None));
            ui.request_paint(d.view);
        }
        ui.request_layout(self.groups[g].root);
        self.focus_editor(ui);
    }

    fn sync_toggles(&self, ui: &mut Ui) {
        let q = &self.find.query;
        for grp in &self.groups {
            if let Some(b) = &grp.find {
                for (id, on) in [
                    (b.case, q.case_sensitive),
                    (b.word, q.whole_word),
                    (b.regex, q.regex),
                ] {
                    ui.update::<Button, _>(id, |bt| bt.set_toggled(on));
                    ui.request_paint(id);
                }
            }
        }
    }

    pub(super) fn toggle_find_option(&mut self, ui: &mut Ui, which: Toggle) {
        let q = &mut self.find.query;
        match which {
            Toggle::Case => q.case_sensitive = !q.case_sensitive,
            Toggle::Word => q.whole_word = !q.whole_word,
            Toggle::Regex => q.regex = !q.regex,
        }
        self.sync_toggles(ui);
        let g = self.active_group;
        if self.find_visible(g) {
            self.refresh_find(ui, g, Refresh::Force);
        }
    }

    fn set_count(&self, ui: &mut Ui, g: usize, text: String) {
        if let Some(b) = self.groups.get(g).and_then(|grp| grp.find.as_ref()) {
            let id = b.count;
            if ui.widget::<Label>(id).is_some_and(|l| l.text() == text) {
                return;
            }
            ui.update::<Label, _>(id, |l| l.set_text(text));
            ui.request_layout(id);
        }
    }

    /// Recomputes the matches in group `g`'s active editor (if its bar is
    /// visible), highlights them and updates the count.
    pub(super) fn refresh_find(&mut self, ui: &mut Ui, g: usize, mode: Refresh) {
        if !self.find_visible(g) {
            return;
        }
        let Some((doc, view)) = self.group_view(g) else {
            self.set_count(ui, g, "No results".into());
            return;
        };
        let q = self.find.query.clone();
        let re = match q.build() {
            Ok(re) => {
                self.find.error = None;
                re
            }
            Err(e) => {
                self.find.error = Some(e.clone());
                if let Some(b) = self.groups[g].find.as_mut() {
                    b.matches.clear();
                    b.key = None;
                }
                ui.update_paint::<EditorView, _>(view, |v| v.set_find_matches(Vec::new(), None));
                ui.request_paint(view);
                self.set_count(ui, g, e);
                return;
            }
        };
        let Some((buf, primary, rev)) = ui.widget::<EditorView>(view).map(|v| {
            let e = v.editor();
            (e.buffer().clone(), e.primary(), e.revision())
        }) else {
            return;
        };
        let big = buf.len_chars() > INCREMENTAL_LIMIT;
        let bar = self.groups[g].find.as_mut().expect("visible");
        let key = (doc, rev, q.clone());
        if bar.key.as_ref() != Some(&key) {
            if big && mode == Refresh::Typing {
                bar.matches.clear();
                bar.key = None;
                ui.update_paint::<EditorView, _>(view, |v| v.set_find_matches(Vec::new(), None));
                self.set_count(ui, g, "Press Enter to search".into());
                return;
            }
            let t = Instant::now();
            let (m, hit) = find_all(&buf, &q, &re, MATCH_LIMIT);
            tracing::debug!(
                matches = m.len(),
                ms = t.elapsed().as_secs_f64() * 1e3,
                "find"
            );
            bar.matches = m;
            bar.limit_hit = hit;
            bar.key = Some(key);
        }
        let matches = bar.matches.clone();
        let hit = bar.limit_hit;
        if matches!(mode, Refresh::Typing | Refresh::Force) && !matches.is_empty() {
            // The nearest match at or after the selection start.
            let from = primary.start();
            let k = matches.partition_point(|r| r.start < from) % matches.len();
            let r = matches[k].clone();
            ui.update::<EditorView, _>(view, |v| {
                v.editor_mut()
                    .set_selections(Selections::single(Selection::new(r.start, r.end)));
                v.request_reveal();
            });
        }
        self.show_matches(ui, g, view, matches, hit);
    }

    /// Highlights `matches` in `view` and updates the count label.
    fn show_matches(
        &mut self,
        ui: &mut Ui,
        g: usize,
        view: WidgetId,
        matches: Vec<Range<usize>>,
        hit: bool,
    ) {
        let sel = ui
            .widget::<EditorView>(view)
            .map(|v| v.editor().primary().range());
        let current = sel
            .as_ref()
            .and_then(|s| matches.binary_search_by(|r| r.start.cmp(&s.start)).ok())
            .filter(|&k| Some(&matches[k]) == sel.as_ref());
        let n = matches.len();
        let plus = if hit { "+" } else { "" };
        let text = match (n, current) {
            (0, _) if self.find.query.pattern.is_empty() => String::new(),
            (0, _) => "No results".to_owned(),
            (_, Some(k)) => format!("{} of {n}{plus}", k + 1),
            (1, None) => "1 result".to_owned(),
            (_, None) => format!("{n}{plus} results"),
        };
        ui.update_paint::<EditorView, _>(view, |v| v.set_find_matches(matches, current));
        ui.request_paint(view);
        self.set_count(ui, g, text);
    }

    /// Enter / F3 / Shift+F3: selects the next or previous match.
    pub(super) fn find_step(&mut self, ui: &mut Ui, forward: bool) {
        let g = self.active_group;
        if self.find.query.pattern.is_empty() || !self.find_visible(g) {
            if !self.find_visible(g) || self.find.query.pattern.is_empty() {
                self.open_find(ui, false);
            }
            if self.find.query.pattern.is_empty() {
                return;
            }
        }
        let Some((_, view)) = self.group_view(g) else {
            return;
        };
        let q = self.find.query.clone();
        let Ok(re) = q.build() else {
            return;
        };
        // Make sure matches are current (also in large files).
        let stale = self.groups[g]
            .find
            .as_ref()
            .is_some_and(|b| b.key.is_none());
        if stale {
            self.refresh_find(ui, g, Refresh::Force);
            return;
        }
        let mut found = false;
        ui.update::<EditorView, _>(view, |v| {
            let e = v.editor();
            let p = e.primary();
            let from = if forward { p.end() } else { p.start() };
            if let Some(r) = find_next(e.buffer(), &q, &re, from, forward) {
                v.editor_mut()
                    .set_selections(Selections::single(Selection::new(r.start, r.end)));
                v.request_reveal();
                found = true;
            }
        });
        if found {
            self.refresh_find(ui, g, Refresh::Keep);
        }
    }

    /// Alt+Enter: every match becomes a selection.
    pub(super) fn find_select_all(&mut self, ui: &mut Ui) {
        let g = self.active_group;
        if !self.find_visible(g) {
            return;
        }
        self.refresh_find(ui, g, Refresh::Keep);
        let Some((_, view)) = self.group_view(g) else {
            return;
        };
        let matches = self.groups[g]
            .find
            .as_ref()
            .map(|b| b.matches.clone())
            .unwrap_or_default();
        if matches.is_empty() {
            return;
        }
        ui.update::<EditorView, _>(view, |v| {
            v.editor_mut().select_ranges(&matches);
            v.request_reveal();
        });
        ui.focus_later(Some(view));
        self.refresh_find(ui, g, Refresh::Keep);
    }

    fn replace_text(&self, ui: &Ui, g: usize) -> String {
        self.groups[g]
            .find
            .as_ref()
            .and_then(|b| ui.widget::<TextInput>(b.replace_input))
            .map(|t| t.text().to_owned())
            .unwrap_or_else(|| self.find.replace.clone())
    }

    /// Replaces the selected match and selects the next one.
    pub(super) fn find_replace_one(&mut self, ui: &mut Ui) {
        let g = self.active_group;
        if !self.find_visible(g) {
            self.open_find(ui, true);
            return;
        }
        let Some((_, view)) = self.group_view(g) else {
            return;
        };
        let q = self.find.query.clone();
        let Ok(re) = q.build() else {
            return;
        };
        self.refresh_find(ui, g, Refresh::Keep);
        let replacement = self.replace_text(ui, g);
        let matches = self.groups[g]
            .find
            .as_ref()
            .map(|b| b.matches.clone())
            .unwrap_or_default();
        let mut replaced = false;
        ui.update::<EditorView, _>(view, |v| {
            let sel = v.editor().primary().range();
            if matches.contains(&sel) {
                let matched = v.editor().buffer().slice_to_string(sel.clone());
                let text = expand(&re, &matched, &replacement, q.regex);
                let end = sel.start + text.chars().count();
                v.editor_mut().edit(vec![Change::new(sel, text)]);
                v.editor_mut().set_caret(end);
                replaced = true;
            }
            let e = v.editor();
            let from = e.primary().end();
            if let Some(r) = find_next(e.buffer(), &q, &re, from, true) {
                v.editor_mut()
                    .set_selections(Selections::single(Selection::new(r.start, r.end)));
            }
            v.request_reveal();
        });
        if replaced {
            self.after_change(ui, view);
        }
        self.refresh_find(ui, g, Refresh::Keep);
    }

    /// Replaces every match in the active editor (one undo step).
    pub(super) fn find_replace_all(&mut self, ui: &mut Ui) {
        let g = self.active_group;
        if !self.find_visible(g) {
            self.open_find(ui, true);
            return;
        }
        let Some((_, view)) = self.group_view(g) else {
            return;
        };
        let q = self.find.query.clone();
        let Ok(re) = q.build() else {
            return;
        };
        let replacement = self.replace_text(ui, g);
        let mut n = 0;
        ui.update::<EditorView, _>(view, |v| {
            let (all, _) = find_all(v.editor().buffer(), &q, &re, usize::MAX);
            n = all.len();
            if n == 0 {
                return;
            }
            let b = v.editor().buffer();
            let changes: Vec<Change> = all
                .into_iter()
                .map(|r| {
                    let matched = b.slice_to_string(r.clone());
                    Change::new(r, expand(&re, &matched, &replacement, q.regex))
                })
                .collect();
            v.editor_mut().edit(changes);
            v.request_reveal();
        });
        if n > 0 {
            self.after_change(ui, view);
        }
        self.refresh_find(ui, g, Refresh::Keep);
        let msg = match n {
            0 => "No matches to replace".to_owned(),
            1 => "Replaced 1 occurrence".to_owned(),
            n => format!("Replaced {n} occurrences"),
        };
        self.set_message(ui, msg);
    }

    /// Handles actions of find bar widgets. Returns true if `src` belongs
    /// to one.
    pub(super) fn find_action(&mut self, ui: &mut Ui, action: &Action) -> bool {
        let src = action.source;
        let Some(g) = self.find_bar_of(ui, src) else {
            return false;
        };
        let Some(b) = self.groups[g].find.as_ref() else {
            return false;
        };
        let (input, rinput) = (b.input, b.replace_input);
        let ids = [
            b.case,
            b.word,
            b.regex,
            b.prev,
            b.next,
            b.all,
            b.close,
            b.expand,
            b.replace_one,
            b.replace_all,
        ];
        if g != self.active_group {
            self.active_group = g;
            self.refresh_tabs(ui);
        }
        match action.kind {
            ActionKind::TextChanged if src == input => {
                let text = ui
                    .widget::<TextInput>(input)
                    .map(|t| t.text().to_owned())
                    .unwrap_or_default();
                self.find.query.pattern = text;
                self.refresh_find(ui, g, Refresh::Typing);
            }
            ActionKind::TextChanged if src == rinput => {
                self.find.replace = ui
                    .widget::<TextInput>(rinput)
                    .map(|t| t.text().to_owned())
                    .unwrap_or_default();
            }
            ActionKind::Submitted if src == input => self.find_step(ui, true),
            ActionKind::Submitted if src == rinput => self.find_replace_one(ui),
            ActionKind::Clicked => {
                let [case, word, regex, prev, next, all, close, expand, one, rall] = ids;
                if src == case {
                    self.toggle_find_option(ui, Toggle::Case);
                } else if src == word {
                    self.toggle_find_option(ui, Toggle::Word);
                } else if src == regex {
                    self.toggle_find_option(ui, Toggle::Regex);
                } else if src == prev {
                    self.find_step(ui, false);
                } else if src == next {
                    self.find_step(ui, true);
                } else if src == all {
                    self.find_select_all(ui);
                } else if src == close {
                    self.close_find(ui);
                } else if src == expand {
                    self.find.replace_mode = !self.find.replace_mode;
                    self.open_find(ui, self.find.replace_mode);
                } else if src == one {
                    self.find_replace_one(ui);
                } else if src == rall {
                    self.find_replace_all(ui);
                }
            }
            _ => {}
        }
        true
    }

    /// Context keys for the find bar.
    pub(super) fn find_context(&self, ui: &Ui, c: &mut Context) {
        let g = self.active_group;
        c.set("findWidgetVisible", self.find_visible(g));
        if let Some(f) = ui.focused()
            && let Some(fg) = self.find_bar_of(ui, f)
            && let Some(b) = &self.groups[fg].find
        {
            c.set("editorFocus", true);
            c.set("findInputFocussed", f == b.input);
            c.set("replaceInputFocussed", f == b.replace_input);
        }
    }
}
