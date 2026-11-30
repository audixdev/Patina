//! The workbench shell: activity bar, side bar, editor groups and tabs, panel,
//! status bar, command registry and palette, keybindings and settings.
//! Milestones M5 and M6 in `docs/roadmap.md` (M6: find bar, Quick Open,
//! Search view, explorer file operations and watching, in `shell/`).
//!
//! - [`Shell`]: the application (layout, groups, palette, dispatch).
//! - [`keys`], [`when`], [`keybindings`]: VS Code-style keybindings with
//!   `when` clauses and the default Linux keymap.
//! - [`commands`]: the command registry; [`fuzzy`]: the palette matcher
//!   (from `patina-workspace`).
//! - [`settings`], [`import`]: JSONC settings and VS Code import.
//! - [`state`]: the layout per workspace and other state.
//! - [`explorer`]: the file tree model.

mod activity;
pub mod commands;
pub mod explorer;
pub use patina_workspace::fuzzy;
pub mod import;
pub mod keybindings;
pub mod keys;
pub mod settings;
mod shell;
pub mod state;
pub mod themes;
pub mod update;
pub mod when;

pub use patina_theme as theme;
pub use patina_ui as ui;
pub use shell::{EditorBench, Shell, ShellConfig, theme_for};
