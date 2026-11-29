//! The editor view widget: renders a `patina-text` buffer with carets,
//! selections, gutter and soft wrap, and handles editing input, mouse
//! gestures, IME, clipboard and accessibility. Milestone M4 in
//! `docs/roadmap.md`.
//!
//! - [`EditorView`]: the widget.
//! - [`command`]: editor commands (with VS Code command IDs) and the
//!   default Linux keymap until the M5 keybinding engine.
//! - [`layout`]: tab expansion, long-line cut-off and soft wrap.
//! - `a11y`: full-document accessibility through a moving window (design
//!   in the module docs).

mod a11y;
pub mod command;
pub mod layout;
mod view;

pub use a11y::{MAX_RUN_CHARS, WINDOW_LINES};
pub use command::{Command, Move, default_binding};
pub use view::{EditorView, Marker, Severity};

#[cfg(test)]
mod tests;
