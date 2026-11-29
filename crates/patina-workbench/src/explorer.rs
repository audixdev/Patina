//! The explorer's file tree model: the visible rows of the opened folder.
//! Directories are read lazily, off the UI thread, when first expanded;
//! their entries are cached so collapsing and expanding again is instant.
//! `.gitignore` support and live updates come with M6 (`ignore`,
//! `notify`); until then VS Code's default `files.exclude` applies.

use patina_ui::Icon;
use patina_ui::widgets::TreeModel;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One directory entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

/// One visible row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub expanded: bool,
}

/// VS Code's default `files.exclude`.
const EXCLUDED: &[&str] = &[".git", ".svn", ".hg", "CVS", ".DS_Store", "Thumbs.db"];

/// Reads and sorts a directory: folders first, then case-insensitively.
pub fn read_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut v: Vec<Entry> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if EXCLUDED.contains(&name.as_str()) {
                return None;
            }
            // Follow symlinks for the folder check.
            let is_dir = std::fs::metadata(e.path())
                .map(|m| m.is_dir())
                .unwrap_or(false);
            Some(Entry { name, is_dir })
        })
        .collect();
    v.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(v)
}

#[derive(Clone, Debug, Default)]
pub struct Explorer {
    pub root: Option<PathBuf>,
    rows: Vec<Row>,
    cache: HashMap<PathBuf, Vec<Entry>>,
    /// Folders expanded but not read yet.
    loading: Vec<PathBuf>,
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

    /// Whether `dir`'s entries are needed (and not cached yet).
    pub fn needs(&self, dir: &Path) -> bool {
        !self.cache.contains_key(dir)
    }

    pub fn is_loading(&self, dir: &Path) -> bool {
        self.loading.iter().any(|d| d == dir)
    }

    pub fn mark_loading(&mut self, dir: &Path) {
        if !self.is_loading(dir) {
            self.loading.push(dir.to_path_buf());
        }
    }

    fn children_of(&self, dir: &Path, depth: usize) -> Vec<Row> {
        self.cache
            .get(dir)
            .map(|es| {
                es.iter()
                    .map(|e| Row {
                        path: dir.join(&e.name),
                        name: e.name.clone(),
                        depth,
                        is_dir: e.is_dir,
                        expanded: false,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Entries of `dir` arrived (from a background read).
    pub fn loaded(&mut self, dir: PathBuf, entries: Vec<Entry>) {
        self.loading.retain(|d| *d != dir);
        self.cache.insert(dir.clone(), entries);
        if Some(&dir) == self.root.as_ref() {
            self.rows = self.children_of(&dir, 0);
            return;
        }
        // Insert below the row if it is (still) expanded.
        if let Some(i) = self.rows.iter().position(|r| r.path == dir && r.expanded) {
            let depth = self.rows[i].depth + 1;
            let kids = self.children_of(&dir, depth);
            self.rows.splice(i + 1..i + 1, kids);
        }
    }

    /// Expands or collapses row `i`. Returns the folder to read if its
    /// entries are not cached yet (rows appear once they are `loaded`).
    pub fn set_expanded(&mut self, i: usize, open: bool) -> Option<PathBuf> {
        let row = self.rows.get(i)?.clone();
        if !row.is_dir || row.expanded == open {
            return None;
        }
        self.rows[i].expanded = open;
        if !open {
            let end = (i + 1..self.rows.len())
                .find(|&k| self.rows[k].depth <= row.depth)
                .unwrap_or(self.rows.len());
            self.rows.drain(i + 1..end);
            return None;
        }
        if self.cache.contains_key(&row.path) {
            let kids = self.children_of(&row.path, row.depth + 1);
            self.rows.splice(i + 1..i + 1, kids);
            None
        } else {
            self.mark_loading(&row.path);
            Some(row.path)
        }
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
        // Collapsing removes the whole subtree; expanding again is cached.
        assert_eq!(x.set_expanded(0, false), None);
        assert_eq!(x.rows().len(), 2);
        assert_eq!(x.set_expanded(0, true), None);
        assert_eq!(x.rows().len(), 4, "children of src, ui collapsed again");
        assert_eq!(x.expanded_paths(), vec![root.join("src")]);
        // Entries for a folder collapsed meanwhile are cached, not shown.
        x.set_expanded(0, false);
        x.loaded(root.join("src"), vec![e("lib.rs", false)]);
        assert_eq!(x.rows().len(), 2);
    }

    #[test]
    fn reads_and_sorts_a_real_directory() {
        let d = std::env::temp_dir().join(format!("patina-explorer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("b_dir")).unwrap();
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::write(d.join("A.txt"), "").unwrap();
        std::fs::write(d.join("c.txt"), "").unwrap();
        let es = read_dir(&d).unwrap();
        let names: Vec<&str> = es.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["b_dir", "A.txt", "c.txt"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
