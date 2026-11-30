//! The explorer's file tree model: the visible rows of the opened folder.
//! Directories are read lazily, off the UI thread, when first expanded;
//! their entries are cached so collapsing and expanding again is instant.
//! Entries matched by `.gitignore` are flagged (shown dimmed, or hidden with
//! `explorer.excludeGitIgnore`); `files.exclude` names are never listed.
//! When the watcher reports a change, the folder is read again and the rows
//! are rebuilt from the cache and the set of expanded folders.

use patina_ui::Icon;
use patina_ui::widgets::TreeModel;
pub use patina_workspace::ignores::Entry;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// One visible row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub expanded: bool,
    pub ignored: bool,
}

/// Reads and sorts a directory (see [`patina_workspace::ignores::read_dir`]).
pub fn read_dir(
    root: Option<&Path>,
    dir: &Path,
    parent_ignored: bool,
) -> std::io::Result<Vec<Entry>> {
    patina_workspace::ignores::read_dir(root, dir, parent_ignored)
}

#[derive(Clone, Debug, Default)]
pub struct Explorer {
    pub root: Option<PathBuf>,
    rows: Vec<Row>,
    cache: HashMap<PathBuf, Vec<Entry>>,
    expanded: HashSet<PathBuf>,
    /// Folders expanded but not read yet.
    loading: Vec<PathBuf>,
    /// Leave out git-ignored entries (`explorer.excludeGitIgnore`).
    pub hide_ignored: bool,
}

impl Explorer {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            ..Default::default()
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn row(&self, i: usize) -> Option<&Row> {
        self.rows.get(i)
    }

    /// The row showing `path`.
    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.rows.iter().position(|r| r.path == path)
    }

    /// Whether `dir`'s entries are needed (and not cached yet).
    pub fn needs(&self, dir: &Path) -> bool {
        !self.cache.contains_key(dir)
    }

    pub fn is_cached(&self, dir: &Path) -> bool {
        self.cache.contains_key(dir)
    }

    pub fn is_loading(&self, dir: &Path) -> bool {
        self.loading.iter().any(|d| d == dir)
    }

    /// Some folder is still being read.
    pub fn any_loading(&self) -> bool {
        !self.loading.is_empty()
    }

    pub fn mark_loading(&mut self, dir: &Path) {
        if !self.is_loading(dir) {
            self.loading.push(dir.to_path_buf());
        }
    }

    /// Whether `path` is flagged ignored in its parent's listing.
    pub fn is_ignored(&self, path: &Path) -> bool {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        let name = name.to_string_lossy();
        self.cache
            .get(parent)
            .and_then(|es| es.iter().find(|e| e.name == name))
            .is_some_and(|e| e.ignored)
    }

    /// The folders whose listings are cached (to watch, or to re-read).
    pub fn cached_dirs(&self) -> Vec<PathBuf> {
        self.cache.keys().cloned().collect()
    }

    /// The folders shown open: the root and every expanded folder whose
    /// ancestors are expanded (the ones to watch).
    pub fn shown_dirs(&self) -> HashSet<PathBuf> {
        let mut v: HashSet<PathBuf> = self
            .rows
            .iter()
            .filter(|r| r.expanded)
            .map(|r| r.path.clone())
            .collect();
        if let Some(r) = &self.root {
            v.insert(r.clone());
        }
        v
    }

    fn push_children(&self, dir: &Path, depth: usize, out: &mut Vec<Row>) {
        let Some(es) = self.cache.get(dir) else {
            return;
        };
        for e in es {
            if self.hide_ignored && e.ignored {
                continue;
            }
            let path = dir.join(&e.name);
            let expanded = e.is_dir && self.expanded.contains(&path);
            out.push(Row {
                path: path.clone(),
                name: e.name.clone(),
                depth,
                is_dir: e.is_dir,
                expanded,
                ignored: e.ignored,
            });
            if expanded {
                self.push_children(&path, depth + 1, out);
            }
        }
    }

    /// Rebuilds the visible rows from the cache and the expanded set.
    pub fn rebuild(&mut self) {
        let mut rows = Vec::new();
        if let Some(root) = self.root.clone() {
            self.push_children(&root, 0, &mut rows);
        }
        self.rows = rows;
    }

    /// Entries of `dir` arrived (from a background read).
    pub fn loaded(&mut self, dir: PathBuf, entries: Vec<Entry>) {
        self.loading.retain(|d| *d != dir);
        self.cache.insert(dir, entries);
        self.rebuild();
    }

    /// `dir` is gone: drop it (and everything below) from the cache.
    pub fn forget(&mut self, dir: &Path) {
        self.cache.retain(|d, _| !d.starts_with(dir));
        self.expanded.retain(|d| !d.starts_with(dir));
        self.rebuild();
    }

    /// Expands or collapses row `i`. Returns the folder to read if its
    /// entries are not cached yet (rows appear once they are `loaded`).
    pub fn set_expanded(&mut self, i: usize, open: bool) -> Option<PathBuf> {
        let row = self.rows.get(i)?.clone();
        if !row.is_dir || row.expanded == open {
            return None;
        }
        if open {
            self.expanded.insert(row.path.clone());
        } else {
            self.expanded.remove(&row.path);
        }
        self.rebuild();
        if open && !self.cache.contains_key(&row.path) {
            self.mark_loading(&row.path);
            Some(row.path)
        } else {
            None
        }
    }

    /// Expands every folder from the root down to `path`'s parent (reveal).
    /// Returns the folders that must be read first.
    pub fn expand_to(&mut self, path: &Path) -> Vec<PathBuf> {
        let Some(root) = self.root.clone() else {
            return Vec::new();
        };
        let mut need = Vec::new();
        let mut cur = path.parent();
        let mut chain = Vec::new();
        while let Some(d) = cur {
            if d == root || !d.starts_with(&root) {
                break;
            }
            chain.push(d.to_path_buf());
            cur = d.parent();
        }
        for d in chain.into_iter().rev() {
            if !self.cache.contains_key(&d) && !self.is_loading(&d) {
                self.mark_loading(&d);
                need.push(d.clone());
            }
            self.expanded.insert(d);
        }
        self.rebuild();
        need
    }

    /// Paths of the expanded folders (for restoring the tree later).
    pub fn expanded_paths(&self) -> Vec<PathBuf> {
        self.rows
            .iter()
            .filter(|r| r.expanded)
            .map(|r| r.path.clone())
            .collect()
    }

    /// A snapshot of the rows for the tree widget.
    pub fn model(&self) -> Rows {
        Rows(self.rows.clone())
    }
}

/// The tree widget's model (a copy of the visible rows).
pub struct Rows(pub Vec<Row>);

impl TreeModel for Rows {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn label(&self, i: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.0[i].name)
    }

    fn depth(&self, i: usize) -> usize {
        self.0[i].depth
    }

    fn expandable(&self, i: usize) -> bool {
        self.0[i].is_dir
    }

    fn expanded(&self, i: usize) -> bool {
        self.0[i].expanded
    }

    fn muted(&self, i: usize) -> bool {
        self.0[i].ignored
    }

    fn icon(&self, i: usize) -> Option<Icon> {
        Some(if self.0[i].is_dir {
            Icon::Folder
        } else {
            Icon::File
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            is_dir,
            ignored: false,
        }
    }

    #[test]
    fn expand_collapse_with_cache() {
        let root = PathBuf::from("/p");
        let mut x = Explorer::new(Some(root.clone()));
        x.loaded(root.clone(), vec![e("src", true), e("Cargo.toml", false)]);
        assert_eq!(x.rows().len(), 2);
        // Expanding an unread folder asks for it.
        assert_eq!(x.set_expanded(0, true), Some(root.join("src")));
        assert!(x.is_loading(&root.join("src")));
        x.loaded(root.join("src"), vec![e("ui", true), e("main.rs", false)]);
        let names: Vec<&str> = x.rows().iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["src", "ui", "main.rs", "Cargo.toml"]);
        assert_eq!(x.rows()[1].depth, 1);
        assert_eq!(x.set_expanded(1, true), Some(root.join("src/ui")));
        x.loaded(root.join("src/ui"), vec![e("mod.rs", false)]);
        assert_eq!(x.rows().len(), 5);
        // Collapsing hides the subtree; expanding again is cached and keeps
        // the inner folder's state.
        assert_eq!(x.set_expanded(0, false), None);
        assert_eq!(x.rows().len(), 2);
        assert_eq!(x.set_expanded(0, true), None);
        assert_eq!(x.rows().len(), 5);
        assert_eq!(
            x.expanded_paths(),
            vec![root.join("src"), root.join("src/ui")]
        );
        // A refreshed listing keeps expanded folders open.
        x.loaded(
            root.join("src"),
            vec![e("ui", true), e("lib.rs", false), e("main.rs", false)],
        );
        let names: Vec<&str> = x.rows().iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            ["src", "ui", "mod.rs", "lib.rs", "main.rs", "Cargo.toml"]
        );
        assert!(x.shown_dirs().contains(&root.join("src/ui")));
        x.forget(&root.join("src/ui"));
        assert!(x.needs(&root.join("src/ui")));
    }

    #[test]
    fn ignored_entries_dim_or_hide_and_reveal_expands() {
        let root = PathBuf::from("/p");
        let mut x = Explorer::new(Some(root.clone()));
        let mut t = e("target", true);
        t.ignored = true;
        x.loaded(root.clone(), vec![e("src", true), t]);
        assert!(x.rows()[1].ignored);
        assert!(x.is_ignored(&root.join("target")));
        x.hide_ignored = true;
        x.rebuild();
        assert_eq!(x.rows().len(), 1);
        let need = x.expand_to(&root.join("src/a/b.rs"));
        assert_eq!(need, vec![root.join("src"), root.join("src/a")]);
        x.loaded(root.join("src"), vec![e("a", true)]);
        x.loaded(root.join("src/a"), vec![e("b.rs", false)]);
        assert_eq!(x.index_of(&root.join("src/a/b.rs")), Some(2));
    }
}
