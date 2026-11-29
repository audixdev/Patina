//! Quick Open (Ctrl+P) and Go to Line (Ctrl+G), in the palette.
//!
//! Every Ctrl+P walks the folder again on a worker thread (honouring
//! `.gitignore`, `files.exclude`, `search.exclude`); until the walk is
//! done, the previous index (or the recently opened files) is searched.
//! The watcher only covers shown folders, so walking on open is what keeps
//! the list current. `name.rs:12:3` opens a file at a line and column;
//! `:12` goes to a line in the active editor.

use super::*;
use patina_workspace::files::{WalkOptions, list_files};
use patina_workspace::quick_open::{PathIndex, PathSearch};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Rows shown.
const LIMIT: usize = 200;
const MAX_RECENT: usize = 50;

#[derive(Default)]
pub(super) struct QuickState {
    pub index: Option<Arc<PathIndex>>,
    search: PathSearch,
    /// Cancels the walk in progress.
    pub(super) walking: Option<Arc<AtomicBool>>,
    /// Recently opened files, most recent first.
    pub recent: Vec<PathBuf>,
}

/// `path:line:col` → (path, line, col), 1-based numbers.
pub(super) fn split_position(q: &str) -> (&str, Option<usize>, Option<usize>) {
    let mut parts = q.rsplitn(3, ':');
    let a = parts.next().unwrap_or("");
    let b = parts.next();
    let c = parts.next();
    let num = |s: &str| s.trim().parse::<usize>().ok();
    match (num(a), b, c) {
        (Some(col), Some(b), Some(rest)) if num(b).is_some() => (rest, num(b), Some(col)),
        (Some(line), Some(_), _) => {
            let k = q.rfind(':').unwrap_or(q.len());
            (&q[..k], Some(line), None)
        }
        _ => (q, None, None),
    }
}

impl QuickState {
    pub fn note_recent(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(MAX_RECENT);
    }

    /// Palette rows for `query` (ids are absolute paths).
    fn rows(&mut self, root: Option<&Path>, active: Option<&Path>, query: &str) -> Vec<Row> {
        let (q, _, _) = split_position(query.trim());
        let rel_of = |p: &Path| -> (String, String) {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let dir = p
                .parent()
                .map(|d| match root.and_then(|r| d.strip_prefix(r).ok()) {
                    Some(rel) => patina_workspace::files::rel_string(rel),
                    None => d.display().to_string(),
                })
                .unwrap_or_default();
            (name, dir)
        };
        if q.is_empty() {
            return self
                .recent
                .iter()
                .filter(|p| Some(p.as_path()) != active)
                .take(LIMIT)
                .map(|p| {
                    let (label, dir) = rel_of(p);
                    Row {
                        id: p.display().to_string(),
                        label,
                        detail: if dir.is_empty() {
                            "recently opened".into()
                        } else {
                            dir
                        },
                        positions: Vec::new(),
                    }
                })
                .collect();
        }
        let (Some(index), Some(root)) = (self.index.clone(), root) else {
            // No index yet: match the recent files.
            return self
                .recent
                .iter()
                .filter_map(|p| {
                    let (label, dir) = rel_of(p);
                    let m = crate::fuzzy::fuzzy_match(q, &label)?;
                    Some(Row {
                        id: p.display().to_string(),
                        label,
                        detail: dir,
                        positions: m.positions,
                    })
                })
                .collect();
        };
        let (found, _) = self.search.search(&index, q, LIMIT);
        found
            .into_iter()
            .map(|m| {
                let rel = index.path(m.index);
                let at = rel.rfind('/').map_or(0, |i| i + 1);
                let name_chars = rel[..at].chars().count();
                let positions = m
                    .positions
                    .iter()
                    .filter(|&&p| p >= name_chars)
                    .map(|p| p - name_chars)
                    .collect();
                let dir = if at > 0 { &rel[..at - 1] } else { "" };
                Row {
                    id: patina_workspace::files::join(root, rel)
                        .display()
                        .to_string(),
                    label: rel[at..].to_owned(),
                    detail: dir.to_owned(),
                    positions,
                }
            })
            .collect()
    }
}

impl Shell {
    /// Ctrl+P (`prefix` empty) and Ctrl+G (`prefix` ":").
    pub(super) fn open_quick(&mut self, ui: &mut Ui, prefix: &str) {
        self.open_palette(ui, PaletteMode::Files);
        if !prefix.is_empty()
            && let Some(input) = self.ids.palette_input
        {
            ui.update::<TextInput, _>(input, |t| {
                t.set_text(prefix);
            });
            self.filter_palette(ui);
        }
        if prefix.is_empty() {
            self.start_walk();
        }
    }

    fn walk_options(&self) -> WalkOptions {
        let mut exclude = self.settings.globs("files.exclude");
        exclude.extend(self.settings.globs("search.exclude"));
        WalkOptions {
            use_ignore_files: self.settings.bool("search.useIgnoreFiles"),
            exclude,
            ..Default::default()
        }
    }

    pub(super) fn search_walk_options(&self) -> WalkOptions {
        self.walk_options()
    }

    /// Lists the folder's files on a worker thread (`ShellMsg::Files`).
    fn start_walk(&mut self) {
        let (Some(root), Some(proxy)) = (self.config.folder.clone(), self.proxy.clone()) else {
            return;
        };
        if self.quick.walking.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.quick.walking = Some(cancel.clone());
        let opts = self.walk_options();
        std::thread::Builder::new()
            .name("patina-walk".into())
            .spawn(move || {
                let t = Instant::now();
                let files = list_files(&root, &opts, &cancel);
                let index = files.map(|f| Arc::new(PathIndex::new(f)));
                proxy(ShellMsg::Files {
                    index,
                    took: t.elapsed(),
                });
            })
            .ok();
    }

    pub(super) fn files_listed(
        &mut self,
        ui: &mut Ui,
        index: Option<Arc<PathIndex>>,
        took: Duration,
    ) {
        self.quick.walking = None;
        let Some(index) = index else {
            return;
        };
        tracing::info!(
            files = index.len(),
            ms = took.as_secs_f64() * 1e3,
            "workspace files listed"
        );
        self.quick.index = Some(index);
        self.quick.search.reset();
        if matches!(self.palette, Some((PaletteMode::Files, _, _))) {
            self.filter_palette(ui);
        }
    }

    /// Rows for the Files palette.
    pub(super) fn quick_rows(&mut self, ui: &Ui, query: &str) -> Vec<Row> {
        let q = query.trim();
        if let Some(rest) = q.strip_prefix(':') {
            let total = self
                .active_doc()
                .and_then(|d| ui.widget::<EditorView>(d.view))
                .map(|v| v.editor().buffer().len_lines());
            let (_, line, col) = split_position(&format!("x:{rest}"));
            let label = match (line, col) {
                (Some(l), Some(c)) => format!("Go to line {l}, character {c}"),
                (Some(l), None) => format!("Go to line {l}"),
                _ => match total {
                    Some(n) => format!("Type a line number between 1 and {n}"),
                    None => "Open a file to go to a line".into(),
                },
            };
            return vec![Row {
                id: format!(":{rest}"),
                label,
                detail: String::new(),
                positions: Vec::new(),
            }];
        }
        let root = self.config.folder.clone();
        let active = self.active_doc().and_then(|d| d.path.clone());
        self.quick.rows(root.as_deref(), active.as_deref(), q)
    }

    /// Opens the chosen file (at the typed line), or goes to the line.
    pub(super) fn quick_accept(&mut self, ui: &mut Ui, row: &Row, query: &str) {
        let (_, line, col) = split_position(query.trim());
        if row.id.starts_with(':') {
            let Some(line) = line else {
                return;
            };
            let g = self.active_group;
            if let Some(i) = self.groups.get(g).and_then(|grp| grp.active) {
                self.select_in_doc(
                    ui,
                    g,
                    i,
                    line.saturating_sub(1),
                    col.unwrap_or(1).saturating_sub(1)..col.unwrap_or(1).saturating_sub(1),
                );
            }
            return;
        }
        let path = PathBuf::from(&row.id);
        let g = self.active_group;
        self.open_path(ui, g, path.clone(), true);
        if let Some(line) = line
            && let Some(i) = self.find_path(g, &path)
        {
            let c = col.unwrap_or(1).saturating_sub(1);
            self.select_in_doc(ui, g, i, line.saturating_sub(1), c..c);
        }
    }

    /// Selects `cols` (chars) on `line` (0-based) of a document, now or
    /// when it has loaded, revealing it and focusing the editor.
    pub(super) fn select_in_doc(
        &mut self,
        ui: &mut Ui,
        g: usize,
        i: usize,
        line: usize,
        cols: std::ops::Range<usize>,
    ) {
        let d = &mut self.groups[g].docs[i];
        if d.loading {
            d.select_on_load = Some((line, cols));
            d.focus_on_load = true;
            return;
        }
        let view = d.view;
        ui.update::<EditorView, _>(view, |v| {
            let b = v.editor().buffer();
            let a = b.line_col_to_char(line, cols.start);
            let z = b.line_col_to_char(line, cols.end);
            v.editor_mut()
                .set_selections(patina_text::Selections::single(
                    patina_text::Selection::new(a, z),
                ));
            v.request_reveal();
        });
        ui.request_paint(view);
        ui.focus_later(Some(view));
        self.update_status(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::split_position;

    #[test]
    fn positions_in_queries() {
        assert_eq!(split_position("main.rs"), ("main.rs", None, None));
        assert_eq!(split_position("main.rs:12"), ("main.rs", Some(12), None));
        assert_eq!(
            split_position("main.rs:12:3"),
            ("main.rs", Some(12), Some(3))
        );
        assert_eq!(split_position("a:b"), ("a:b", None, None));
        assert_eq!(split_position("x:5"), ("x", Some(5), None));
    }
}
