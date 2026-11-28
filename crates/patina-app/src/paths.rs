//! Where Patina keeps its files.
//!
//! Default (Linux, XDG): `~/.config/patina`, `~/.local/share/patina`,
//! `~/.cache/patina`, `~/.local/state/patina` (logs). macOS and Windows use
//! their native locations via `etcetera`.
//!
//! `PATINA_HOME=<dir>` puts everything under one directory
//! (`<dir>/{config,data,cache,state}`), for portable installs and tests.

use etcetera::{AppStrategy, AppStrategyArgs, choose_app_strategy};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub state: PathBuf,
}

impl Paths {
    /// Resolves directories without touching the filesystem.
    pub fn resolve() -> io::Result<Self> {
        if let Some(home) = std::env::var_os("PATINA_HOME").filter(|h| !h.is_empty()) {
            return Ok(Self::under(Path::new(&home)));
        }
        let s = choose_app_strategy(AppStrategyArgs {
            top_level_domain: "dev".into(),
            author: "Patina".into(),
            app_name: "Patina".into(),
        })
        .map_err(|e| io::Error::new(io::ErrorKind::NotFound, e.to_string()))?;
        Ok(Self {
            config: s.config_dir(),
            data: s.data_dir(),
            cache: s.cache_dir(),
            // Platforms without a state dir (macOS, Windows) keep it in data.
            state: s.state_dir().unwrap_or_else(|| s.data_dir().join("state")),
        })
    }

    pub fn under(root: &Path) -> Self {
        Self {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
            state: root.join("state"),
        }
    }

    pub fn logs(&self) -> PathBuf {
        self.state.join("logs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn under_root_layout() {
        let p = Paths::under(Path::new("/x"));
        assert_eq!(p.config, Path::new("/x/config"));
        assert_eq!(p.logs(), Path::new("/x/state/logs"));
    }

    #[test]
    fn default_paths_are_app_specific() {
        // Only meaningful where a home directory exists.
        if std::env::var_os("PATINA_HOME").is_some() {
            return;
        }
        if let Ok(p) = Paths::resolve() {
            for d in [&p.config, &p.data, &p.cache, &p.state] {
                let s = d.to_string_lossy().to_lowercase();
                assert!(s.contains("patina"), "{s}");
            }
        }
    }
}
