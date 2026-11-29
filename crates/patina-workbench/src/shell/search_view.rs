//! The Search view (M6) in the side bar: workspace search with streaming
//! results grouped by file, and replace in files.
//!
//! A search runs on a worker thread (`patina_workspace::search`) and is
//! cancelled when the query changes; results arrive in batches about every
//! 50 ms and are kept sorted by path. Replace All asks first, then edits
//! files that are open in an editor in their buffers (unsaved, undoable)
//! and the others on disk (keeping their encoding).

use super::*;
use patina_text::find::{FindQuery, expand, find_all};
use patina_ui::widgets::{Button, TreeModel};
use patina_workspace::search::{
    FileMatches, LineMatch, SearchQuery, SearchStats, replace_in_file, search,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A match row shows at most this many chars of its line.
const SHOWN_CHARS: usize = 160;
/// Chars kept before the first match when the line is cut.
const LEAD: usize = 24;

pub(super) struct SearchIds {
    pub input: WidgetId,
    pub case: WidgetId,
    pub word: WidgetId,
    pub regex: WidgetId,
    pub replace: WidgetId,
    pub replace_all: WidgetId,
    pub include: WidgetId,
    pub exclude: WidgetId,
    pub summary: WidgetId,
    pub tree: WidgetId,
}

pub(super) struct ResultFile {
    pub(super) path: PathBuf,
    rel: String,
    matches: Vec<LineMatch>,
}

#[derive(Default)]
pub(super) struct SearchState {
    pub ids: Option<SearchIds>,
    query: FindQuery,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    pub(super) files: Vec<ResultFile>,
    collapsed: HashSet<PathBuf>,
    /// Row index → (file, match) of the shown rows.
    pub(super) rows: Vec<(usize, Option<usize>)>,
    pub(super) running: bool,
    started: Option<Instant>,
    error: Option<String>,
    stats: SearchStats,
}

#[derive(Clone, Debug)]
struct ResultRow {
    label: String,
    detail: Option<String>,
    highlights: Vec<usize>,
    depth: usize,
    file: bool,
    expanded: bool,
}

struct ResultRows(Vec<ResultRow>);

impl TreeModel for ResultRows {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn label(&self, i: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.0[i].label)
    }
    fn depth(&self, i: usize) -> usize {
        self.0[i].depth
    }
    fn expandable(&self, i: usize) -> bool {
        self.0[i].file
    }
    fn expanded(&self, i: usize) -> bool {
        self.0[i].expanded
    }
    fn icon(&self, i: usize) -> Option<Icon> {
        self.0[i].file.then_some(Icon::File)
    }
    fn highlights(&self, i: usize) -> &[usize] {
        &self.0[i].highlights
    }
    fn detail(&self, i: usize) -> Option<Cow<'_, str>> {
        self.0[i].detail.as_deref().map(Cow::Borrowed)
    }
}

/// The shown part of a matching line and the char indices to mark.
fn match_label(m: &LineMatch) -> (String, Vec<usize>) {
    let text = &m.text;
    let lead_ws = text.len() - text.trim_start().len();
    let first = m.ranges.first().map_or(0, |r| r.start);
    // Start: skip indentation, and cut long prefixes before the match.
    let mut start = lead_ws.min(first);
    let before = text[start..first].chars().count();
    let mut ellipsis = false;
    if before > LEAD {
        let skip = before - LEAD;
        start = text[start..]
            .char_indices()
            .nth(skip)
            .map_or(first, |(b, _)| start + b);
        ellipsis = true;
    }
    let mut label = String::new();
    if ellipsis {
        label.push('…');
    }
    let offset = label.chars().count();
    let shown: String = text[start..].chars().take(SHOWN_CHARS).collect();
    let end = start + shown.len();
    label.push_str(&shown);
    let mut marks = Vec::new();
    for r in &m.ranges {
        if r.start < start || r.end > end {
            continue;
        }
        let a = offset + text[start..r.start].chars().count();
        let n = text[r.start..r.end].chars().count();
        marks.extend(a..a + n);
    }
    (label, marks)
}

impl Shell {
    /// Builds the Search view's widgets into `v` (the side bar view).
    pub(super) fn build_search_view(&mut self, ui: &mut Ui, v: WidgetId) {
        let t = ui.theme().clone();
        let s = t.spacing;
        let col = ui.add_to(
            v,
            Container::column().with_style(|st| {
                st.padding = pad(s.lg, s.xs);
                st.gap = gap(s.xs);
                st.flex_shrink = 0.0;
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
        let input = ui.add_to(r1, TextInput::new().placeholder("Search").width(170.0));
        let toggle = |ui: &mut Ui, label: &str, short: &str| {
            ui.add_to(r1, Button::new(label).short(short).compact().toggle(false))
        };
        let case = toggle(ui, "Match Case", "Aa");
        let word = toggle(ui, "Match Whole Word", "ab");
        let regex = toggle(ui, "Use Regular Expression", ".*");
        let r2 = row(ui);
        let replace = ui.add_to(r2, TextInput::new().placeholder("Replace").width(170.0));
        let replace_all = ui.add_to(
            r2,
            Button::new("Replace All").short("Replace All").compact(),
        );
        let include = ui.add_to(
            col,
            TextInput::new()
                .placeholder("Files to include (e.g. *.rs, src/**)")
                .width(250.0),
        );
        let exclude = ui.add_to(
            col,
            TextInput::new()
                .placeholder("Files to exclude")
                .width(250.0),
        );
        let summary = ui.add_to(col, Label::new("").role(TextRole::Caption).muted().wrap());
        let tree = ui.add_to(v, Tree::new("Search results", ResultRows(Vec::new())));
        self.search.ids = Some(SearchIds {
            input,
            case,
            word,
            regex,
            replace,
            replace_all,
            include,
            exclude,
            summary,
            tree,
        });
    }

    /// Ctrl+Shift+F / Ctrl+Shift+H: shows the view, seeded from the editor
    /// selection, and focuses the search (or replace) field.
    pub(super) fn open_search(&mut self, ui: &mut Ui, replace: bool) {
        self.show_view_focus(ui, "workbench.view.search", false, false);
        let Some(ids) = &self.search.ids else {
            return;
        };
        let (input, rinput) = (ids.input, ids.replace);
        let seed = self
            .active_doc()
            .and_then(|d| ui.widget::<EditorView>(d.view))
            .and_then(|v| {
                let e = v.editor();
                let p = e.primary();
                let t = e.buffer().slice_to_string(p.range());
                (!t.is_empty() && !t.contains(['\n', '\r'])).then_some(t)
            });
        if let Some(t) = seed {
            let t = if self.search.query.regex {
                regex::escape(&t)
            } else {
                t
            };
            ui.update::<TextInput, _>(input, |i| i.set_text(t));
            self.run_search(ui);
        }
        ui.update::<TextInput, _>(input, |i| i.select_all());
        ui.focus_later(Some(if replace { rinput } else { input }));
    }

    /// `workbench.action.findInFiles` with VS Code's arguments (`query`,
    /// `replace`, `filesToInclude`, `filesToExclude`, `isRegex`,
    /// `isCaseSensitive`, `matchWholeWord`).
    pub(super) fn open_search_with(&mut self, ui: &mut Ui, replace: bool, args: Option<&Json>) {
        let Some(a) = args.and_then(Json::as_object) else {
            self.open_search(ui, replace);
            return;
        };
        self.show_view_focus(ui, "workbench.view.search", false, false);
        let Some(ids) = &self.search.ids else {
            return;
        };
        let (input, rinput, include, exclude) = (ids.input, ids.replace, ids.include, ids.exclude);
        let text = |k: &str| a.get(k).and_then(Json::as_str).map(str::to_owned);
        for (key, id) in [
            ("query", input),
            ("replace", rinput),
            ("filesToInclude", include),
            ("filesToExclude", exclude),
        ] {
            if let Some(t) = text(key) {
                ui.update::<TextInput, _>(id, |i| i.set_text(t));
            }
        }
        let flag = |k: &str| a.get(k).and_then(Json::as_bool);
        let q = &mut self.search.query;
        if let Some(b) = flag("isRegex") {
            q.regex = b;
        }
        if let Some(b) = flag("isCaseSensitive") {
            q.case_sensitive = b;
        }
        if let Some(b) = flag("matchWholeWord") {
            q.whole_word = b;
        }
        self.sync_search_toggles(ui);
        self.run_search(ui);
        ui.focus_later(Some(if replace { rinput } else { input }));
    }

    fn input_text(ui: &Ui, id: WidgetId) -> String {
        ui.widget::<TextInput>(id)
            .map(|t| t.text().to_owned())
            .unwrap_or_default()
    }

    fn globs(text: &str) -> Vec<String> {
        text.split(',')
            .map(|g| g.trim().to_owned())
            .filter(|g| !g.is_empty())
            .collect()
    }

    /// Starts a search for the view's inputs (cancelling a running one).
    pub(super) fn run_search(&mut self, ui: &mut Ui) {
        let Some(ids) = &self.search.ids else {
            return;
        };
        let (input, include, exclude) = (ids.input, ids.include, ids.exclude);
        if let Some(c) = self.search.cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.search.generation += 1;
        self.search.files.clear();
        self.search.error = None;
        self.search.stats = SearchStats::default();
        self.search.query.pattern = Self::input_text(ui, input);
        let (Some(root), Some(proxy)) = (self.config.folder.clone(), self.proxy.clone()) else {
            self.search.running = false;
            self.refresh_results(ui);
            return;
        };
        if self.search.query.pattern.is_empty() {
            self.search.running = false;
            self.refresh_results(ui);
            return;
        }
        if let Err(e) = self.search.query.build() {
            self.search.error = Some(e);
            self.search.running = false;
            self.refresh_results(ui);
            return;
        }
        let mut walk = self.search_walk_options();
        walk.include = Self::globs(&Self::input_text(ui, include));
        walk.exclude
            .extend(Self::globs(&Self::input_text(ui, exclude)));
        let q = SearchQuery {
            find: self.search.query.clone(),
            walk,
            max_results: 0,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.search.cancel = Some(cancel.clone());
        self.search.running = true;
        self.search.started = Some(Instant::now());
        let generation = self.search.generation;
        std::thread::Builder::new()
            .name("patina-search".into())
            .spawn(move || {
                let t = Instant::now();
                let pending: Mutex<(Vec<FileMatches>, Instant)> =
                    Mutex::new((Vec::new(), Instant::now()));
                let send = |files: Vec<FileMatches>| {
                    if !files.is_empty() {
                        proxy(ShellMsg::SearchBatch { generation, files });
                    }
                };
                let result = search(&root, &q, &cancel, &|f| {
                    let mut p = pending.lock().expect("search batch lock");
                    p.0.push(f);
                    if p.1.elapsed() >= Duration::from_millis(50) {
                        p.1 = Instant::now();
                        send(std::mem::take(&mut p.0));
                    }
                });
                let rest = std::mem::take(&mut pending.lock().expect("search batch lock").0);
                send(rest);
                proxy(ShellMsg::SearchDone {
                    generation,
                    result,
                    took: t.elapsed(),
                });
            })
            .ok();
        self.refresh_results(ui);
    }

    pub(super) fn search_batch(&mut self, ui: &mut Ui, generation: u64, files: Vec<FileMatches>) {
        if generation != self.search.generation {
            return;
        }
        let root = self.config.folder.clone().unwrap_or_default();
        for f in files {
            let rel = f
                .path
                .strip_prefix(&root)
                .map(patina_workspace::files::rel_string)
                .unwrap_or_else(|_| f.path.display().to_string());
            let at = self.search.files.partition_point(|x| x.rel < rel);
            self.search.files.insert(
                at,
                ResultFile {
                    path: f.path,
                    rel,
                    matches: f.matches,
                },
            );
        }
        self.refresh_results(ui);
    }

    pub(super) fn search_done(
        &mut self,
        ui: &mut Ui,
        generation: u64,
        result: Result<SearchStats, String>,
        took: Duration,
    ) {
        if generation != self.search.generation {
            return;
        }
        self.search.running = false;
        self.search.cancel = None;
        match result {
            Ok(s) => {
                tracing::info!(
                    files = s.files,
                    matches = s.matches,
                    ms = took.as_secs_f64() * 1e3,
                    "search done"
                );
                self.search.stats = s;
            }
            Err(e) => self.search.error = Some(e),
        }
        self.refresh_results(ui);
    }

    /// Rebuilds the result rows and the summary.
    fn refresh_results(&mut self, ui: &mut Ui) {
        let Some(ids) = &self.search.ids else {
            return;
        };
        let (tree, summary) = (ids.tree, ids.summary);
        let st = &mut self.search;
        let mut rows = Vec::new();
        st.rows.clear();
        let mut total = 0;
        for (fi, f) in st.files.iter().enumerate() {
            let n: usize = f.matches.iter().map(|m| m.ranges.len()).sum();
            total += n;
            let open = !st.collapsed.contains(&f.path);
            let (name, dir) = match f.rel.rfind('/') {
                Some(k) => (&f.rel[k + 1..], &f.rel[..k]),
                None => (f.rel.as_str(), ""),
            };
            rows.push(ResultRow {
                label: name.to_owned(),
                detail: Some(if dir.is_empty() {
                    format!("{n}")
                } else {
                    format!("{dir} · {n}")
                }),
                highlights: Vec::new(),
                depth: 0,
                file: true,
                expanded: open,
            });
            st.rows.push((fi, None));
            if open {
                for (mi, m) in f.matches.iter().enumerate() {
                    let (label, highlights) = match_label(m);
                    rows.push(ResultRow {
                        label,
                        detail: None,
                        highlights,
                        depth: 1,
                        file: false,
                        expanded: false,
                    });
                    st.rows.push((fi, Some(mi)));
                }
            }
        }
        let text = if let Some(e) = &st.error {
            e.clone()
        } else if st.query.pattern.is_empty() {
            String::new()
        } else if st.files.is_empty() && !st.running {
            "No results found. Check the exclude settings and ignore files.".into()
        } else {
            let files = st.files.len();
            let mut t = format!(
                "{total} result{} in {files} file{}",
                if total == 1 { "" } else { "s" },
                if files == 1 { "" } else { "s" }
            );
            if st.running {
                t.push_str(" (searching…)");
            } else if st.stats.limit_hit {
                t.push_str(" (stopped at the result limit; narrow the search)");
            }
            t
        };
        let sel = ui.widget::<Tree>(tree).and_then(|t| t.selected());
        ui.update::<Tree, _>(tree, |t| t.set_model(ResultRows(rows), sel));
        ui.request_paint(tree);
        ui.update::<Label, _>(summary, |l| l.set_text(text));
        ui.request_layout(summary);
    }

    fn sync_search_toggles(&self, ui: &mut Ui) {
        let Some(ids) = &self.search.ids else {
            return;
        };
        let q = &self.search.query;
        for (id, on) in [
            (ids.case, q.case_sensitive),
            (ids.word, q.whole_word),
            (ids.regex, q.regex),
        ] {
            ui.update::<Button, _>(id, |b| b.set_toggled(on));
            ui.request_paint(id);
        }
    }

    /// Handles the Search view's actions; true if `src` is one of its
    /// widgets.
    pub(super) fn search_action(&mut self, ui: &mut Ui, action: &Action) -> bool {
        let Some(ids) = &self.search.ids else {
            return false;
        };
        let src = action.source;
        let SearchIds {
            input,
            case,
            word,
            regex,
            replace,
            replace_all,
            include,
            exclude,
            tree,
            ..
        } = *ids;
        if ![
            input,
            case,
            word,
            regex,
            replace,
            replace_all,
            include,
            exclude,
            tree,
        ]
        .contains(&src)
        {
            return false;
        }
        match action.kind {
            // VS Code's `search.searchOnTypeDebouncePeriod` (300 ms).
            ActionKind::TextChanged if src == input => {
                ui.request_action_timer(input, Duration::from_millis(300));
            }
            ActionKind::Timer if src == input => self.run_search(ui),
            ActionKind::Submitted if [input, include, exclude].contains(&src) => {
                self.run_search(ui)
            }
            ActionKind::TextChanged if src == include || src == exclude => {}
            ActionKind::Submitted if src == replace => self.confirm_replace_in_files(ui),
            ActionKind::Clicked if src == replace_all => self.confirm_replace_in_files(ui),
            ActionKind::Clicked if src == case || src == word || src == regex => {
                let q = &mut self.search.query;
                if src == case {
                    q.case_sensitive = !q.case_sensitive;
                } else if src == word {
                    q.whole_word = !q.whole_word;
                } else {
                    q.regex = !q.regex;
                }
                self.sync_search_toggles(ui);
                self.run_search(ui);
            }
            ActionKind::Expanded(i, open) if src == tree => {
                if let Some(&(fi, None)) = self.search.rows.get(i) {
                    let p = self.search.files[fi].path.clone();
                    if open {
                        self.search.collapsed.remove(&p);
                    } else {
                        self.search.collapsed.insert(p);
                    }
                    self.refresh_results(ui);
                }
            }
            ActionKind::Activated(i) if src == tree => self.open_result(ui, i),
            _ => {}
        }
        true
    }

    /// Opens a match row's file with the match selected.
    fn open_result(&mut self, ui: &mut Ui, i: usize) {
        let Some(&(fi, Some(mi))) = self.search.rows.get(i) else {
            return;
        };
        let f = &self.search.files[fi];
        let m = &f.matches[mi];
        let path = f.path.clone();
        let line = m.line as usize;
        let cols = m.first_columns().unwrap_or(0..0);
        let g = self.active_group;
        self.open_path(ui, g, path.clone(), true);
        if let Some(k) = self.find_path(g, &path) {
            self.select_in_doc(ui, g, k, line, cols);
        }
    }

    pub(super) fn confirm_replace_in_files(&mut self, ui: &mut Ui) {
        let total: usize = self
            .search
            .files
            .iter()
            .flat_map(|f| &f.matches)
            .map(|m| m.ranges.len())
            .sum();
        if total == 0 || self.search.running {
            self.set_message(
                ui,
                if self.search.running {
                    "Wait for the search to finish before replacing"
                } else {
                    "Nothing to replace"
                },
            );
            return;
        }
        let with = self
            .search
            .ids
            .as_ref()
            .map(|ids| Self::input_text(ui, ids.replace))
            .unwrap_or_default();
        let files = self.search.files.len();
        let q = format!(
            "Replace {total} occurrence{} across {files} file{} with '{with}'?",
            if total == 1 { "" } else { "s" },
            if files == 1 { "" } else { "s" },
        );
        self.open_menu(
            ui,
            &q,
            vec![
                MenuItem::command("Replace", ""),
                MenuItem::Separator,
                MenuItem::command("Cancel", "Escape"),
            ],
            MenuKind::ReplaceInFiles,
            None,
        );
    }

    /// Replace All, after confirmation: open files in their editors, the
    /// rest on disk (worker thread, `ShellMsg::ReplacedInFiles`).
    pub(super) fn replace_in_files(&mut self, ui: &mut Ui) {
        let with = self
            .search
            .ids
            .as_ref()
            .map(|ids| Self::input_text(ui, ids.replace))
            .unwrap_or_default();
        let q = self.search.query.clone();
        let Ok(re) = q.build() else {
            return;
        };
        let mut on_disk = Vec::new();
        let mut in_editors = 0;
        let mut touched = Vec::new();
        let paths: Vec<PathBuf> = self.search.files.iter().map(|f| f.path.clone()).collect();
        for path in &paths {
            let views: Vec<WidgetId> = self
                .groups
                .iter()
                .flat_map(|g| &g.docs)
                .filter(|d| d.path.as_deref() == Some(path.as_path()) && !d.loading)
                .map(|d| d.view)
                .collect();
            if views.is_empty() {
                on_disk.push(path.clone());
                continue;
            }
            for view in views {
                ui.update::<EditorView, _>(view, |v| {
                    let b = v.editor().buffer();
                    let (all, _) = find_all(b, &q, &re, usize::MAX);
                    let changes: Vec<patina_text::Change> = all
                        .into_iter()
                        .map(|r| {
                            let m = b.slice_to_string(r.clone());
                            patina_text::Change::new(r, expand(&re, &m, &with, q.regex))
                        })
                        .collect();
                    in_editors += changes.len();
                    if !changes.is_empty() {
                        v.editor_mut().edit(changes);
                    }
                });
                ui.request_paint(view);
                touched.push(view);
            }
        }
        for view in touched {
            self.after_change(ui, view);
        }
        if on_disk.is_empty() {
            self.set_message(
                ui,
                format!("Replaced {in_editors} occurrences in open editors"),
            );
            self.run_search(ui);
            return;
        }
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        std::thread::Builder::new()
            .name("patina-replace".into())
            .spawn(move || {
                let results = on_disk
                    .into_iter()
                    .map(|p| {
                        let r = replace_in_file(&p, &q, &with);
                        (p, r)
                    })
                    .collect();
                proxy(ShellMsg::ReplacedInFiles {
                    results,
                    in_editors,
                });
            })
            .ok();
    }

    pub(super) fn replaced_in_files(
        &mut self,
        ui: &mut Ui,
        results: Vec<(PathBuf, Result<usize, String>)>,
        in_editors: usize,
    ) {
        let mut n = in_editors;
        let mut files = 0;
        let mut errors = Vec::new();
        for (p, r) in results {
            match r {
                Ok(k) => {
                    n += k;
                    files += 1;
                }
                Err(e) => errors.push(format!("{}: {e}", p.display())),
            }
        }
        let mut msg = format!("Replaced {n} occurrences ({files} files on disk)");
        if !errors.is_empty() {
            msg.push_str(&format!("; failed: {}", errors.join("; ")));
        }
        self.set_message(ui, msg);
        self.run_search(ui);
    }

    pub(super) fn clear_search(&mut self, ui: &mut Ui) {
        if let Some(ids) = &self.search.ids {
            let input = ids.input;
            ui.update::<TextInput, _>(input, |t| t.set_text(""));
        }
        self.run_search(ui);
    }

    pub(super) fn collapse_search(&mut self, ui: &mut Ui) {
        self.search.collapsed = self.search.files.iter().map(|f| f.path.clone()).collect();
        self.refresh_results(ui);
    }

    pub(super) fn search_context(&self, ui: &Ui, c: &mut Context) {
        if let (Some(f), Some(ids)) = (ui.focused(), &self.search.ids) {
            if f == ids.input {
                c.set("searchInputBoxFocus", true);
            }
            if [ids.input, ids.replace, ids.include, ids.exclude, ids.tree].contains(&f) {
                c.set("searchViewletFocus", true);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn match_labels_trim_and_mark() {
        let m = LineMatch {
            line: 0,
            text: "    let todo = 1;".into(),
            ranges: vec![8..12],
        };
        let (l, h) = match_label(&m);
        assert_eq!(l, "let todo = 1;");
        assert_eq!(h, [4, 5, 6, 7]);
        let long = format!("{}needle", "x".repeat(100));
        let m = LineMatch {
            line: 0,
            text: long,
            ranges: vec![100..106],
        };
        let (l, h) = match_label(&m);
        assert!(l.starts_with('…'));
        let chars: Vec<char> = l.chars().collect();
        let marked: String = h.iter().map(|&i| chars[i]).collect();
        assert_eq!(marked, "needle");
    }
}
