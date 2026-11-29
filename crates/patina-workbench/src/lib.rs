//! The workbench shell: activity bar, side bar, editor groups and tabs, panel,
//! status bar, command registry and palette, keybindings and settings.
//! Milestone M5 in `docs/roadmap.md`.
//!
//! - [`Shell`]: the application (layout, groups, palette, dispatch).
//! - [`keys`], [`when`], [`keybindings`]: VS Code-style keybindings with
//!   `when` clauses and the default Linux keymap.
//! - [`commands`]: the command registry; [`fuzzy`]: the palette matcher.
//! - [`settings`], [`import`]: JSONC settings and VS Code import.
//! - [`state`]: the layout per workspace and other state.
//! - [`explorer`]: the file tree model.

mod activity;
pub mod commands;
pub mod explorer;
pub mod fuzzy;
pub mod import;
pub mod keybindings;
pub mod keys;
pub mod settings;
mod shell;
pub mod state;
pub mod when;

pub use patina_theme as theme;
pub use patina_ui as ui;
pub use shell::{EditorBench, Shell, ShellConfig, theme_for};
