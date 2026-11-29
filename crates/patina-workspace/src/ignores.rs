//! Exclude rules: VS Code's default `files.exclude` / `search.exclude`, and
//! `.gitignore` / `.ignore` files for the explorer (which shows ignored
//! entries dimmed, like VS Code, unless `explorer.excludeGitIgnore`).
//!
//! The walker in [`crate::files`] uses `ignore`'s own machinery; this
//! module answers "is this one entry ignored?" for a directory listing,
//! which `WalkBuilder` cannot do without walking.

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::path::{Path, PathBuf};

/// VS Code's default `files.exclude` (hidden everywhere).
pub const FILES_EXCLUDE: &[&str] = &[
    "**/.git",
    "**/.svn",
    "**/.hg",
    "**/CVS",
    "**/.DS_Store",
    "**/Thumbs.db",
];

/// VS Code's default `search.exclude` (also used by Quick Open).
pub const SEARCH_EXCLUDE: &[&str] = &["**/node_modules", "**/bower_components", "**/*.code-search"];

/// Names hidden by the default `files.exclude` (a fast path for listings).
const EXCLUDED_NAMES: &[&str] = &[".git", ".svn", ".hg", "CVS", ".DS_Store", "Thumbs.db"];

/// One directory entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    /// Matched by an ignore file (or inside an ignored folder).
    pub ignored: bool,
}

/// Ignore files that apply to one directory: the global git excludes,
/// `.git/info/exclude` at the root, and every `.gitignore` / `.ignore`
/// from the root down to the directory.
pub struct DirIgnores {
    /// Shallowest first.
    chain: Vec<Gitignore>,
}

impl DirIgnores {
    /// Collects the rules for `dir` inside `root` (`dir` outside `root`
    /// gets only the global rules).
    pub fn new(root: &Path, dir: &Path) -> Self {
        let mut chain = Vec::new();
        let (global, _) = Gitignore::global();
        if !global.is_empty() {
            chain.push(global);
        }
        let exclude = root.join(".git/info/exclude");
        if exclude.is_file() {
            let mut b = GitignoreBuilder::new(root);
            b.add(&exclude);
            if let Ok(g) = b.build() {
                chain.push(g);
            }
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Ok(rel) = dir.strip_prefix(root) {
            let mut cur = root.to_path_buf();
            dirs.push(cur.clone());
            for c in rel.components() {
                cur.push(c);
                dirs.push(cur.clone());
            }
        }
        for d in dirs {
            let mut b = GitignoreBuilder::new(&d);
            let mut any = false;
            for name in [".gitignore", ".ignore"] {
                let f = d.join(name);
                if f.is_file() {
                    b.add(&f);
                    any = true;
                }
            }
            if any && let Ok(g) = b.build() {
                chain.push(g);
            }
        }
        Self { chain }
    }

    /// Whether `path` (a direct child of the directory) is ignored. The
    /// deepest file with an opinion wins, as in git.
    pub fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        for g in self.chain.iter().rev() {
            match g.matched(path, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        false
    }
}

/// Reads and sorts a directory: folders first, then case-insensitively.
/// Entries hidden by the default `files.exclude` are left out; entries
/// matched by ignore files are flagged (`parent_ignored` flags them all).
/// `root` is the workspace folder (for `.gitignore` lookup).
pub fn read_dir(
    root: Option<&Path>,
    dir: &Path,
    parent_ignored: bool,
) -> std::io::Result<Vec<Entry>> {
    let ignores = match root {
        Some(r) if !parent_ignored => Some(DirIgnores::new(r, dir)),
        _ => None,
    };
    let mut v: Vec<Entry> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if EXCLUDED_NAMES.contains(&name.as_str()) {
                return None;
            }
            let path = e.path();
            // Follow symlinks for the folder check.
            let is_dir = std::fs::metadata(&path)
                .map(|m| m.is_dir())
                .unwrap_or(false);
            let ignored = parent_ignored
                || ignores
                    .as_ref()
                    .is_some_and(|ig| ig.is_ignored(&path, is_dir));
            Some(Entry {
                name,
                is_dir,
                ignored,
            })
        })
        .collect();
    sort_entries(&mut v);
    Ok(v)
}

/// Folders first, then case-insensitively by name.
pub fn sort_entries(v: &mut [Entry]) {
    v.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("patina-ws-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_sorts_and_flags_ignored() {
        let d = scratch("ignores");
        std::fs::create_dir_all(d.join("b_dir")).unwrap();
        std::fs::create_dir_all(d.join("target/debug")).unwrap();
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("A.txt"), "").unwrap();
        std::fs::write(d.join("c.log"), "").unwrap();
        std::fs::write(d.join("keep.log"), "").unwrap();
        std::fs::write(d.join(".gitignore"), "/target\n*.log\n!keep.log\n").unwrap();
        std::fs::write(d.join("sub/.gitignore"), "local.txt\n").unwrap();
        std::fs::write(d.join("sub/local.txt"), "").unwrap();
        std::fs::write(d.join("sub/x.log"), "").unwrap();
        std::fs::write(d.join("sub/y.txt"), "").unwrap();

        let es = read_dir(Some(&d), &d, false).unwrap();
        let names: Vec<(&str, bool)> = es.iter().map(|e| (e.name.as_str(), e.ignored)).collect();
        assert_eq!(
            names,
            [
                ("b_dir", false),
                ("sub", false),
                ("target", true),
                (".gitignore", false),
                ("A.txt", false),
                ("c.log", true),
                ("keep.log", false),
            ]
        );
        let sub = read_dir(Some(&d), &d.join("sub"), false).unwrap();
        let names: Vec<(&str, bool)> = sub.iter().map(|e| (e.name.as_str(), e.ignored)).collect();
        assert_eq!(
            names,
            [
                (".gitignore", false),
                ("local.txt", true),
                ("x.log", true),
                ("y.txt", false)
            ]
        );
        // Children of an ignored folder are ignored.
        let t = read_dir(Some(&d), &d.join("target"), true).unwrap();
        assert!(t.iter().all(|e| e.ignored));
        let _ = std::fs::remove_dir_all(&d);
    }
}
