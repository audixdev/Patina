//! Patina's text model.
//!
//! * [`Buffer`]: rope storage with line, grapheme and visual-column helpers.
//! * [`ChangeSet`]: the representation of every edit (apply, invert, map
//!   positions).
//! * [`Selections`]: a normalised multi-selection with a primary.
//! * [`History`]: the undo tree.
//! * [`Editor`]: buffer + selections + history with the editing commands.
//! * [`find`]: find and replace (literal or regex).
//! * [`io`]: loading and saving files (encodings, line endings, atomic save).
//!
//! Positions are char indices throughout.

mod buffer;
mod change;
mod editor;
pub mod find;
mod history;
pub mod io;
mod line_ending;
pub mod motion;
mod selection;

pub use buffer::{Buffer, BytePoint, LineEdit, LineEdits, TextEdit, TextEdits};
pub use change::{Assoc, Change, ChangeSet};
pub use editor::{Editor, IndentStyle, Motion};
pub use history::{EditKind, History};
pub use line_ending::{LineEnding, LineEndingCounts};
pub use selection::{Selection, Selections};

#[cfg(test)]
mod tests;
