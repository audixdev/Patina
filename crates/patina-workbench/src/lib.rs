//! The workbench shell: activity bar, side bar, editor groups and tabs, panel,
//! status bar, command registry and palette, keybindings and settings.
//! Milestone M5 in `docs/roadmap.md`.
//!
//! Until M5 this is a small preview shell: a side bar with a virtualised
//! file list (loaded off the UI thread), the M4 editor (files load on a
//! background thread; activate a list row to open it) and a status bar
//! with the caret position and a theme toggle.

mod shell;

pub use patina_theme as theme;
pub use patina_ui as ui;
pub use shell::{EditorBench, Shell, ShellConfig};
