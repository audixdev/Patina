//! The workbench shell: activity bar, side bar, editor groups and tabs, panel,
//! status bar, command registry and palette, keybindings and settings.
//! Milestone M5 in `docs/roadmap.md`.
//!
//! Until M5 this is a small preview shell that exercises the M3 toolkit:
//! a side bar with a virtualised file list (loaded off the UI thread), a
//! welcome area with a text input, buttons and a scroll view, and a status
//! bar with a theme toggle.

mod shell;

pub use patina_theme as theme;
pub use patina_ui as ui;
pub use shell::{Shell, ShellConfig};
