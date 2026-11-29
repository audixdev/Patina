//! Language Server Protocol client on top of `patina-rpc` (M8).
//!
//! - [`config`]: the servers Patina knows, settings overrides, `PATH`
//!   lookup. Servers are found on `PATH` or configured; Patina never
//!   downloads them (decision D4).
//! - [`client`]: one server process and its protocol thread. The UI only
//!   queues commands and receives [`ServerEvent`]s; it never waits.
//! - [`sync`]: buffer edits → incremental `didChange` events.
//! - [`position`]: LSP positions (UTF-8/16/32) ↔ byte offsets.
//! - [`snippet`]: LSP snippet syntax → text and tab stops.

pub mod client;
pub mod config;
pub mod convert;
pub mod position;
pub mod snippet;
pub mod sync;
pub mod types;
pub mod uri;

#[cfg(test)]
mod tests;

pub use client::{Client, Sink};
pub use config::ServerConfig;
pub use lsp_types;
pub use position::{Encoding, Lines};
pub use types::*;
