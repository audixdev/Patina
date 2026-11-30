//! Integrated terminal (M9): a shell on a PTY, emulated by
//! `alacritty_terminal` (VT parser, grid, scrollback, selection), painted
//! through `patina-ui`.
//!
//! - [`Session`]: the PTY, the shell and alacritty's I/O thread.
//! - [`TerminalView`]: the widget (painting, keys, mouse, clipboard).
//! - [`input`]: key encodings; [`links`]: file and URL detection.

pub mod input;
pub mod links;
mod session;
mod view;

/// The emulator, for benchmarks and tests.
pub use alacritty_terminal;
pub use session::{GridSize, Notify, Session, SpawnOptions, TermEvent};
pub use view::{TerminalView, bench_build_rows};
