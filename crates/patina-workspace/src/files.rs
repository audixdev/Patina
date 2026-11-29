//! Walking the workspace: every file under the folder, honouring
//! `.gitignore` / `.ignore` and the exclude globs (VS Code's
//! `files.exclude` and `search.exclude`). Used by Quick Open and search.
//! The walk is parallel (`ignore`'s walker, ripgrep's) and can be
//! cancelled.

use crate::ignores::{FILES_EXCLUDE, SEARCH_EXCLUDE};
use ignore::overrides::OverrideBuilder;
use ignore::{WalkBuilder, WalkState};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// What to walk.
#[derive(Clone, Debug)]
pub struct WalkOptions {
    /// Honour `.gitignore`, `.ignore`, `.git/info/exclude` and the global
    /// git excludes (`search.useIgnoreFiles`, on by default).
    pub use_ignore_files: bool,
    /// Glob patterns to leave out (VS Code syntax, relative to the root).
    pub exclude: Vec<String>,
    /// If not empty, only files matching one of these globs.
    pub include: Vec<String>,
    /// Stop after this many files.
    pub max_files: usize,
    /// Walker threads (0: `ignore` picks).
    pub threads: usize,
}

impl Default for WalkOptions {
    fn default() -> Self {
        Self {
            use_ignore_files: true,
            exclude: FILES_EXCLUDE
                .iter()
                .chain(SEARCH_EXCLUDE)
                .map(|s| s.to_string())
                .collect(),
            include: Vec::new(),
            max_files: 1_000_000,
            threads: 0,
        }
    }
}

/// Turns a VS Code glob into a gitignore-style one for `ignore`'s
/// overrides: `foo` and `*.rs` without a slash match at any depth.
fn normalize_glob(g: &str) -> String {
    let g = g.trim().trim_start_matches("./");
    if g.contains('/') {
        g.to_owned()
    } else {
        format!("**/{g}")
    }
}

/// Builds the walker for `root` with `opts`.
pub fn walker(root: &Path, opts: &WalkOptions) -> Result<WalkBuilder, String> {
    let mut b = WalkBuilder::new(root);
    b.hidden(false)
        .parents(true)
        .ignore(opts.use_ignore_files)
        .git_ignore(opts.use_ignore_files)
        .git_global(opts.use_ignore_files)
        .git_exclude(opts.use_ignore_files)
        .require_git(false)
        .follow_links(false)
        .threads(opts.threads);
    let mut ov = OverrideBuilder::new(root);
    for g in &opts.include {
        if !g.trim().is_empty() {
            ov.add(&normalize_glob(g)).map_err(|e| e.to_string())?;
        }
    }
    for g in &opts.exclude {
        if !g.trim().is_empty() {
            ov.add(&format!("!{}", normalize_glob(g)))
                .map_err(|e| e.to_string())?;
        }
    }
    b.overrides(ov.build().map_err(|e| e.to_string())?);
    Ok(b)
}

/// Lists every file under `root`, relative to it with `/` separators,
/// sorted. Returns `None` if cancelled.
pub fn list_files(root: &Path, opts: &WalkOptions, cancel: &AtomicBool) -> Option<Vec<String>> {
    let w = match walker(root, opts) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("bad exclude pattern: {e}");
            let mut o = opts.clone();
            o.exclude = WalkOptions::default().exclude;
            o.include.clear();
            walker(root, &o).ok()?
        }
    };
    let out = Mutex::new(Vec::new());
    let count = AtomicUsize::new(0);
    let max = opts.max_files;
    w.build_parallel().run(|| {
        let mut local = Local {
            out: &out,
            files: Vec::new(),
        };
        let count = &count;
        Box::new(move |r| {
            if cancel.load(Ordering::Relaxed) || count.load(Ordering::Relaxed) >= max {
                return WalkState::Quit;
            }
            let Ok(e) = r else {
                return WalkState::Continue;
            };
            if e.file_type().is_some_and(|t| t.is_file() || t.is_symlink())
                && let Ok(rel) = e.path().strip_prefix(root)
            {
                local.files.push(rel_string(rel));
                count.fetch_add(1, Ordering::Relaxed);
                if local.files.len() >= 4096 {
                    local.flush();
                }
            }
            WalkState::Continue
        })
    });
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut v = out.into_inner().unwrap_or_default();
    v.truncate(max);
    v.sort_unstable();
    Some(v)
}

/// One walker thread's files, pushed into the shared list in batches and
/// when the thread's visitor is dropped at the end of the walk.
struct Local<'a> {
    out: &'a Mutex<Vec<String>>,
    files: Vec<String>,
}

impl Local<'_> {
    fn flush(&mut self) {
        if self.files.is_empty() {
            return;
        }
        if let Ok(mut o) = self.out.lock() {
            o.append(&mut self.files);
        }
    }
}

impl Drop for Local<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

/// A relative path with `/` separators.
pub fn rel_string(rel: &Path) -> String {
    let s = rel.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '/' {
        s.into_owned()
    } else {
        s.replace(std::path::MAIN_SEPARATOR, "/")
    }
}

/// `root` joined with a `/`-separated relative path.
pub fn join(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    p.extend(rel.split('/'));
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ignores::tests::scratch;

    #[test]
    fn lists_files_honouring_ignores_and_globs() {
        let d = scratch("files");
        for f in [
            "src/main.rs",
            "src/ui/mod.rs",
            "target/debug/out.o",
            "node_modules/x/index.js",
            ".git/HEAD",
            "README.md",
            "notes.log",
        ] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        std::fs::write(d.join(".gitignore"), "target/\n*.log\n").unwrap();
        let cancel = AtomicBool::new(false);
        let v = list_files(&d, &WalkOptions::default(), &cancel).unwrap();
        assert_eq!(
            v,
            [".gitignore", "README.md", "src/main.rs", "src/ui/mod.rs"]
        );

        let mut o = WalkOptions {
            use_ignore_files: false,
            ..Default::default()
        };
        let v = list_files(&d, &o, &cancel).unwrap();
        assert!(v.contains(&"target/debug/out.o".to_owned()));
        assert!(
            !v.iter()
                .any(|p| p.starts_with(".git/") || p.starts_with("node_modules/"))
        );

        o.include = vec!["*.rs".into()];
        o.exclude.push("src/ui".into());
        let v = list_files(&d, &o, &cancel).unwrap();
        assert_eq!(v, ["src/main.rs"]);

        cancel.store(true, Ordering::Relaxed);
        assert!(list_files(&d, &WalkOptions::default(), &cancel).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
