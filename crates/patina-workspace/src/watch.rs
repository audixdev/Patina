//! File watching (`notify`: inotify on Linux, FSEvents on macOS).
//!
//! Only the directories the UI shows are watched, non-recursively: the
//! workspace root, expanded explorer folders and the folders of open files.
//! A recursive watch would put an inotify watch on every folder of the
//! tree (`target/`, `node_modules/`), which is slow to set up and can run
//! into `max_user_watches`. Quick Open and search walk the tree when they
//! run instead.
//!
//! Events are debounced: changed paths are collected until no event came
//! for [`DEBOUNCE`], then reported together.

use notify::{EventKind, RecursiveMode, Watcher as _};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const DEBOUNCE: Duration = Duration::from_millis(75);
/// Report at least this often during a steady stream of events.
const MAX_DELAY: Duration = Duration::from_millis(500);

/// What changed: the paths named by the events (files or folders).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub paths: BTreeSet<PathBuf>,
    /// The watcher lost events (queue overflow): rescan everything shown.
    pub rescan: bool,
}

impl Changes {
    /// The folders whose listings may have changed (each path's parent).
    pub fn dirs(&self) -> BTreeSet<PathBuf> {
        self.paths
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect()
    }
}

pub struct Watcher {
    inner: notify::RecommendedWatcher,
    watched: HashSet<PathBuf>,
}

impl Watcher {
    /// Starts the watcher; `on_change` runs on the debounce thread.
    pub fn new(on_change: impl Fn(Changes) + Send + 'static) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
        let inner = notify::recommended_watcher(tx).map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("patina-watch".into())
            .spawn(move || debounce(rx, on_change))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            inner,
            watched: HashSet::new(),
        })
    }

    /// Watches `dir`'s entries (not its subfolders). Idempotent.
    pub fn watch(&mut self, dir: &Path) {
        if self.watched.contains(dir) {
            return;
        }
        match self.inner.watch(dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                self.watched.insert(dir.to_path_buf());
            }
            Err(e) => tracing::debug!(dir = %dir.display(), "watch: {e}"),
        }
    }

    pub fn unwatch(&mut self, dir: &Path) {
        if self.watched.remove(dir) {
            let _ = self.inner.unwatch(dir);
        }
    }

    /// Makes the watched set exactly `dirs`.
    pub fn set_watched(&mut self, dirs: &HashSet<PathBuf>) {
        let stale: Vec<PathBuf> = self.watched.difference(dirs).cloned().collect();
        for d in stale {
            self.unwatch(&d);
        }
        for d in dirs {
            self.watch(d);
        }
    }

    pub fn is_watched(&self, dir: &Path) -> bool {
        self.watched.contains(dir)
    }
}

fn debounce(rx: mpsc::Receiver<notify::Result<notify::Event>>, on_change: impl Fn(Changes)) {
    let mut pending = Changes::default();
    let mut first: Option<Instant> = None;
    loop {
        let timeout = match first {
            Some(f) => DEBOUNCE.min(MAX_DELAY.saturating_sub(f.elapsed())),
            None => Duration::from_secs(3600),
        };
        match rx.recv_timeout(timeout) {
            Ok(Ok(ev)) => {
                if matches!(ev.kind, EventKind::Access(_)) {
                    continue;
                }
                if ev.need_rescan() {
                    pending.rescan = true;
                }
                pending.paths.extend(ev.paths);
                first.get_or_insert_with(Instant::now);
            }
            Ok(Err(e)) => {
                tracing::debug!("watch error: {e}");
                pending.rescan = true;
                first.get_or_insert_with(Instant::now);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if first.take().is_some() {
                    on_change(std::mem::take(&mut pending));
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if first.is_some_and(|f| f.elapsed() >= MAX_DELAY) {
            first = None;
            on_change(std::mem::take(&mut pending));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ignores::tests::scratch;

    #[test]
    fn reports_changes_in_watched_dirs_only() {
        let d = scratch("watch");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut w = Watcher::new(move |c| {
            let _ = tx.send(c);
        })
        .unwrap();
        w.watch(&d);
        assert!(w.is_watched(&d));
        // Not watched: no event for sub/'s contents.
        std::fs::write(d.join("sub/inner.txt"), "x").unwrap();
        std::fs::write(d.join("new.txt"), "x").unwrap();
        let mut seen = BTreeSet::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen.contains(&d.join("new.txt")) && Instant::now() < deadline {
            if let Ok(c) = rx.recv_timeout(Duration::from_millis(200)) {
                seen.extend(c.paths);
            }
        }
        assert!(seen.contains(&d.join("new.txt")), "{seen:?}");
        assert!(!seen.contains(&d.join("sub/inner.txt")));
        let c = Changes {
            paths: seen,
            rescan: false,
        };
        assert!(c.dirs().contains(&d));
        w.set_watched(&HashSet::new());
        assert!(!w.is_watched(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
