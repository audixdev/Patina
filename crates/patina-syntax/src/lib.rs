//! Syntax highlighting: tree-sitter parsing with incremental reparse on a
//! worker thread, injections, and the mapping from captures to TextMate
//! scopes that themes color. Milestone M7; see ADR 0004.
//!
//! The flow for one open document ([`Syntax`]):
//!
//! 1. On every edit the view hands over the buffer's byte edits
//!    ([`patina_text::TextEdits`]). They are applied to the trees at once
//!    (`Tree::edit`, cheap), so highlights move with the text in the same
//!    frame, and sent with a rope snapshot to the worker.
//! 2. The worker reparses incrementally (abandoning the parse if a newer
//!    edit arrives), parses injections, and wakes the UI thread through
//!    the `Notify` callback.
//! 3. [`Syntax::poll`] adopts the new trees, re-applying edits made since.
//! 4. [`Syntax::highlight_lines`] runs the highlight queries over the
//!    visible lines only.

mod grammar;
pub mod highlights;
pub mod languages;
mod text;
mod worker;

pub use highlights::HighlightId;
pub use languages::{GrammarId, Language};
pub use worker::Notify;

use patina_text::{TextEdit, TextEdits};
use ropey::Rope;
use std::cmp::Reverse;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use text::node_text;
use tree_sitter::{InputEdit, Point, QueryCursor, StreamingIterator};
use worker::{Job, Layer, Parsed};

/// Files above this many bytes are not parsed (VS Code turns tokenization
/// off at 20 MB; tree-sitter trees cost several times the text).
pub const MAX_SYNTAX_BYTES: usize = 10 << 20;

/// Past this many edits in one batch (thousands of carets typing), trees
/// are not edited one edit at a time: the UI shows plain text until the
/// reparse arrives, and the worker scans all injections again.
pub(crate) const MANY_EDITS: usize = 64;

/// Highlighting is skipped when the visible lines span more than this
/// (one huge minified line).
const MAX_HIGHLIGHT_BYTES: usize = 1 << 20;

/// One colored run of a line, in char columns of that line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub highlight: HighlightId,
    /// TextMate root scope of the language the token belongs to (an
    /// injected language's inside a code fence).
    pub root: &'static str,
}

fn input_edit(e: &TextEdit) -> InputEdit {
    let p = |p: patina_text::BytePoint| Point {
        row: p.row,
        column: p.column,
    };
    InputEdit {
        start_byte: e.start_byte,
        old_end_byte: e.old_end_byte,
        new_end_byte: e.new_end_byte,
        start_position: p(e.start),
        old_end_position: p(e.old_end),
        new_end_position: p(e.new_end),
    }
}

/// Moves a byte range through an edit (injection ranges on the UI side):
/// a start inside the replaced bytes moves to the edit's start, an end
/// inside them to the end of the new text.
pub(crate) fn edit_range(r: &mut Range<usize>, e: &InputEdit) {
    let shift = |x: usize| x - e.old_end_byte + e.new_end_byte;
    let a = if r.start <= e.start_byte {
        r.start
    } else if r.start >= e.old_end_byte {
        shift(r.start)
    } else {
        e.start_byte
    };
    let z = if r.end < e.start_byte {
        r.end
    } else if r.end >= e.old_end_byte {
        shift(r.end)
    } else {
        e.new_end_byte
    };
    *r = a..z.max(a);
}

static NEXT_DOC: AtomicU64 = AtomicU64::new(1);

/// The syntax state of one open document.
pub struct Syntax {
    doc: u64,
    language: &'static Language,
    grammar: GrammarId,
    rx: Receiver<Parsed>,
    reply: std::sync::mpsc::Sender<Parsed>,
    notify: Notify,
    /// Incremented per batch of edits.
    version: u64,
    latest: Arc<AtomicU64>,
    /// Edits after the version `layers` were parsed at; `None` for a batch
    /// too large to replay (parses older than it are dropped).
    pending: Vec<(u64, Option<Vec<InputEdit>>)>,
    layers: Vec<Layer>,
    /// Changes whenever highlights may have changed (cache key for views).
    generation: u64,
    last_parse: Option<Duration>,
}

impl std::fmt::Debug for Syntax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Syntax")
            .field("language", &self.language.id)
            .field("version", &self.version)
            .field("layers", &self.layers.len())
            .finish_non_exhaustive()
    }
}

impl Syntax {
    /// Starts parsing `rope` as `language`. `None` when the language has
    /// no bundled grammar or the text is too large.
    pub fn new(language: &'static Language, rope: &Rope, notify: Notify) -> Option<Self> {
        let grammar = language.grammar?;
        if rope.len_bytes() > MAX_SYNTAX_BYTES {
            return None;
        }
        let (reply, rx) = channel();
        let s = Self {
            doc: NEXT_DOC.fetch_add(1, Ordering::Relaxed),
            language,
            grammar,
            rx,
            reply,
            notify,
            version: 0,
            latest: Arc::new(AtomicU64::new(0)),
            pending: Vec::new(),
            layers: Vec::new(),
            generation: 0,
            last_parse: None,
        };
        s.send(rope.clone(), None);
        Some(s)
    }

    pub fn language(&self) -> &'static Language {
        self.language
    }

    /// Changes whenever the highlights may have changed.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether a parse has arrived (before that, nothing is colored).
    pub fn is_ready(&self) -> bool {
        !self.layers.is_empty()
    }

    /// Whether the worker has parsed the newest text.
    pub fn is_current(&self) -> bool {
        self.is_ready() && self.pending.is_empty()
    }

    /// Duration of the last parse that arrived (logs, benches).
    pub fn last_parse(&self) -> Option<Duration> {
        self.last_parse
    }

    /// Number of trees (the document's plus injections).
    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    fn send(&self, rope: Rope, edits: Option<Vec<InputEdit>>) {
        let _ = worker::sender().send(Job::Parse {
            doc: self.doc,
            version: self.version,
            grammar: self.grammar,
            rope,
            edits,
            latest: self.latest.clone(),
            reply: self.reply.clone(),
            notify: self.notify.clone(),
        });
    }

    /// Follows the buffer's edits; `rope` is the text after them.
    pub fn edit(&mut self, edits: TextEdits, rope: &Rope) {
        let edits = match edits {
            TextEdits::None => return,
            TextEdits::All => None,
            TextEdits::Some(v) => Some(v.iter().map(input_edit).collect::<Vec<_>>()),
        };
        if rope.len_bytes() > MAX_SYNTAX_BYTES {
            // Grew too large: stop highlighting.
            self.layers.clear();
            self.pending.clear();
            self.generation += 1;
            return;
        }
        self.version += 1;
        self.latest.store(self.version, Ordering::Relaxed);
        self.generation += 1;
        match &edits {
            Some(v) if v.len() <= MANY_EDITS => {
                for layer in &mut self.layers {
                    for e in v {
                        layer.tree.edit(e);
                        for r in &mut layer.ranges {
                            edit_range(r, e);
                        }
                    }
                }
                self.pending.push((self.version, Some(v.clone())));
            }
            _ => {
                // Everything (or too much) changed: old colors would be
                // wrong; wait for the parse of this text.
                self.layers.clear();
                self.pending.clear();
                self.pending.push((self.version, None));
            }
        }
        self.send(rope.clone(), edits);
    }

    /// Adopts finished parses. True when highlights changed.
    pub fn poll(&mut self) -> bool {
        let Some(p) = self.rx.try_iter().last() else {
            return false;
        };
        self.adopt(p);
        true
    }

    fn adopt(&mut self, p: Parsed) {
        let mut layers = p.layers;
        self.pending.retain(|(v, _)| *v > p.version);
        if self.pending.iter().any(|(_, e)| e.is_none()) {
            // Older than a batch we cannot replay: a newer parse follows.
            return;
        }
        for (_, edits) in &self.pending {
            let edits = edits.as_deref().unwrap_or_default();
            for layer in &mut layers {
                for e in edits {
                    layer.tree.edit(e);
                    for r in &mut layer.ranges {
                        edit_range(r, e);
                    }
                }
            }
        }
        layers.sort_by_key(|l| l.depth);
        self.layers = layers;
        self.last_parse = Some(p.took);
        self.generation += 1;
    }

    /// Blocks until the newest text is parsed (tests and benches).
    pub fn wait(&mut self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while !self.is_current() {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(p) => self.adopt(p),
                Err(_) => return false,
            }
        }
        true
    }

    /// Colored runs of `lines` (one `Vec` per line, in order), from the
    /// current trees. Bytes no capture covers are left out.
    pub fn highlight_lines(&self, rope: &Rope, lines: Range<usize>) -> Vec<Vec<Span>> {
        let n_lines = rope.len_lines();
        let lines = lines.start.min(n_lines)..lines.end.min(n_lines);
        let mut out = vec![Vec::new(); lines.len()];
        if self.layers.is_empty() || lines.is_empty() {
            return out;
        }
        let start = rope.line_to_byte(lines.start);
        let end = if lines.end >= n_lines {
            rope.len_bytes()
        } else {
            rope.line_to_byte(lines.end)
        };
        if end <= start || end - start > MAX_HIGHLIGHT_BYTES {
            return out;
        }
        // Per byte: (layer index + 1) << 16 | highlight, 0 = none.
        let mut paint = vec![0u32; end - start];
        let mut caps: Vec<(usize, usize, u16)> = Vec::new();
        for (li, layer) in self.layers.iter().enumerate() {
            if layer.depth > 0 && !layer.ranges.iter().any(|r| r.start < end && r.end > start) {
                continue;
            }
            let g = layer.grammar;
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(start..end);
            let mut it = cursor.captures(
                &g.highlights,
                layer.tree.root_node(),
                |n: tree_sitter::Node| node_text(rope, n.byte_range()),
            );
            caps.clear();
            while let Some((m, i)) = it.next() {
                let c = m.captures()[*i];
                if let Some(Some(h)) = g.capture_highlights.get(c.index as usize) {
                    let r = c.node.byte_range();
                    caps.push((r.start, r.end, h.0));
                }
            }
            // Outer nodes first, so inner ones paint over them; for the
            // same node the later pattern (already later) wins.
            caps.sort_by_key(|&(s, e, _)| (s, Reverse(e)));
            let tag = (li as u32 + 1) << 16;
            for &(s, e, h) in &caps {
                let (s, e) = (s.clamp(start, end) - start, e.clamp(start, end) - start);
                for p in &mut paint[s..e] {
                    *p = tag | h as u32;
                }
            }
        }
        // Run-length encode per line, in char columns.
        let mut byte = start;
        for (k, line) in lines.clone().enumerate() {
            let spans = &mut out[k];
            let mut col = 0u32;
            let mut cur: Option<(u32, u32)> = None; // (start col, value)
            for ch in rope.line(line).chars() {
                if matches!(
                    ch,
                    '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'
                ) {
                    break;
                }
                let v = paint.get(byte - start).copied().unwrap_or(0);
                match cur {
                    Some((_, cv)) if cv == v => {}
                    _ => {
                        if let Some((s, cv)) = cur.take()
                            && cv != 0
                        {
                            spans.push(self.span(s, col, cv));
                        }
                        cur = Some((col, v));
                    }
                }
                byte += ch.len_utf8();
                col += 1;
            }
            if let Some((s, cv)) = cur
                && cv != 0
            {
                spans.push(self.span(s, col, cv));
            }
            byte = if line + 1 >= n_lines {
                end
            } else {
                rope.line_to_byte(line + 1)
            };
        }
        out
    }

    fn span(&self, start: u32, end: u32, v: u32) -> Span {
        let layer = &self.layers[(v >> 16) as usize - 1];
        Span {
            start,
            end,
            highlight: HighlightId((v & 0xffff) as u16),
            root: layer.scope,
        }
    }
}

impl Drop for Syntax {
    fn drop(&mut self) {
        let _ = worker::sender().send(Job::Close(self.doc));
    }
}

/// Compiles a grammar's queries now (e.g. on a thread at startup), so the
/// first file of that language highlights sooner.
pub fn warm(id: GrammarId) -> bool {
    grammar::get(id).is_some()
}

/// Whether `id`'s queries are compiled already.
pub fn is_warm(id: GrammarId) -> bool {
    grammar::get_ready(id).is_some()
}

#[cfg(test)]
mod tests;
