//! Workspace services (milestone M6): the folder's files and the work on
//! them that is not editing.
//!
//! - [`ignores`]: VS Code's default excludes and `.gitignore` rules for
//!   directory listings (the explorer).
//! - [`files`]: walking every file with ignore files and globs.
//! - [`fuzzy`]: the fuzzy matcher (palette, Quick Open);
//!   [`quick_open`]: matching over many paths.
//! - [`search`]: workspace search (ripgrep's libraries) and replace in
//!   files.
//! - [`watch`]: file watching with debouncing.
//! - [`fileops`]: create, rename, move to trash, delete.

pub mod fileops;
pub mod files;
pub mod fuzzy;
pub mod ignores;
pub mod quick_open;
pub mod search;
pub mod watch;
