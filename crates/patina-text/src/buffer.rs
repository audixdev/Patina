//! Rope-backed text buffer with line, grapheme and visual-column helpers.
//!
//! Positions are **char indices** (Unicode scalar values), ropey's native
//! unit. Conversions to bytes (tree-sitter) and UTF-16 (LSP) happen at the
//! edges.

use ropey::{Rope, RopeBuilder};
use std::io;
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

/// Lines `start..start + old_len` were replaced by `start..start + new_len`
/// (line indices before and after one primitive edit). Views use these to
/// update per-line caches (soft wrap) without rescanning the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineEdit {
    pub start: usize,
    pub old_len: usize,
    pub new_len: usize,
}

/// Edits recorded since the last [`Buffer::take_line_edits`]. Past this
/// many the log only says "everything changed".
const MAX_LINE_EDITS: usize = 4096;

/// What changed since the last [`Buffer::take_line_edits`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LineEdits {
    #[default]
    None,
    /// In order; each one's line indices refer to the buffer after the
    /// previous ones.
    Some(Vec<LineEdit>),
    /// Too many to list: treat every line as changed.
    All,
}

#[derive(Clone, Debug, Default)]
pub struct Buffer {
    rope: Rope,
    edits: LineEdits,
}

impl Buffer {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            edits: LineEdits::None,
        }
    }

    /// Streams UTF-8 text from a reader. For other encodings use
    /// [`crate::io::load`].
    pub fn from_reader(reader: impl io::Read) -> io::Result<Self> {
        Ok(Self {
            rope: Rope::from_reader(reader)?,
            edits: LineEdits::None,
        })
    }

    pub(crate) fn from_builder(b: RopeBuilder) -> Self {
        Self {
            rope: b.finish(),
            edits: LineEdits::None,
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn char(&self, idx: usize) -> char {
        self.rope.char(idx)
    }

    pub fn insert(&mut self, char_idx: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        let before = self.edit_span(char_idx..char_idx);
        self.rope.insert(char_idx, text);
        self.log_edit(before);
    }

    pub fn remove(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let before = self.edit_span(range.clone());
        self.rope.remove(range);
        self.log_edit(before);
    }

    /// The lines an edit of `range` affects, before it happens: `(first,
    /// count, total lines)`. Starts one line early, so a `\r` + `\n`
    /// joining or splitting at a line start is covered.
    fn edit_span(&self, range: Range<usize>) -> (usize, usize, usize) {
        let first = self.rope.char_to_line(range.start).saturating_sub(1);
        let last = self.rope.char_to_line(range.end);
        (first, last - first + 1, self.rope.len_lines())
    }

    fn log_edit(&mut self, (start, old_len, lines_before): (usize, usize, usize)) {
        let delta = self.rope.len_lines() as isize - lines_before as isize;
        let e = LineEdit {
            start,
            old_len,
            new_len: (old_len as isize + delta) as usize,
        };
        match &mut self.edits {
            LineEdits::All => {}
            LineEdits::None => self.edits = LineEdits::Some(vec![e]),
            LineEdits::Some(v) if v.len() >= MAX_LINE_EDITS => self.edits = LineEdits::All,
            LineEdits::Some(v) => v.push(e),
        }
    }

    /// Returns and clears the edits recorded since the last call.
    pub fn take_line_edits(&mut self) -> LineEdits {
        std::mem::take(&mut self.edits)
    }

    pub fn char_to_line(&self, char_idx: usize) -> usize {
        self.rope.char_to_line(char_idx)
    }

    pub fn line_to_char(&self, line: usize) -> usize {
        self.rope.line_to_char(line)
    }

    pub fn char_to_byte(&self, char_idx: usize) -> usize {
        self.rope.char_to_byte(char_idx)
    }

    pub fn byte_to_char(&self, byte_idx: usize) -> usize {
        self.rope.byte_to_char(byte_idx)
    }

    /// Length of `line` in chars, excluding its line terminator.
    pub fn line_len(&self, line: usize) -> usize {
        let slice = self.rope.line(line);
        let mut len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' {
            len -= 1;
        }
        if len > 0 && slice.char(len - 1) == '\r' {
            len -= 1;
        }
        len
    }

    /// Chars in `line`'s terminator: 0 (last line), 1 (`\n`/`\r`) or 2.
    pub fn line_terminator_len(&self, line: usize) -> usize {
        self.rope.line(line).len_chars() - self.line_len(line)
    }

    /// First char after `line`'s text (where its terminator starts).
    pub fn line_end(&self, line: usize) -> usize {
        self.line_to_char(line) + self.line_len(line)
    }

    /// Text of `line` without its terminator.
    pub fn line_text(&self, line: usize) -> String {
        let len = self.line_len(line);
        self.rope.line(line).slice(..len).to_string()
    }

    /// `(line, column)` of a char index, column counted in chars.
    pub fn char_to_line_col(&self, char_idx: usize) -> (usize, usize) {
        let line = self.char_to_line(char_idx);
        (line, char_idx - self.line_to_char(line))
    }

    /// Char index of `(line, col)`, clamping both to valid positions.
    pub fn line_col_to_char(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.len_lines().saturating_sub(1));
        self.line_to_char(line) + col.min(self.line_len(line))
    }

    pub fn slice_to_string(&self, range: Range<usize>) -> String {
        self.rope.slice(range).to_string()
    }

    /// Chars of leading whitespace (spaces/tabs) on `line`.
    pub fn indent_len(&self, line: usize) -> usize {
        self.rope
            .line(line)
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .count()
    }

    /// Visual column of char column `col` on `line`, expanding tabs to the
    /// next multiple of `tab_size`. (Wide CJK characters count as one column
    /// for now.)
    pub fn visual_col(&self, line: usize, col: usize, tab_size: usize) -> usize {
        let tab = tab_size.max(1);
        let mut v = 0;
        for c in self
            .rope
            .line(line)
            .chars()
            .take(col.min(self.line_len(line)))
        {
            v = if c == '\t' {
                (v / tab + 1) * tab
            } else {
                v + 1
            };
        }
        v
    }

    /// Char column on `line` closest to visual column `vcol` (never past the
    /// line end; a tab is entered when `vcol` passes its middle).
    pub fn col_for_visual(&self, line: usize, vcol: usize, tab_size: usize) -> usize {
        let tab = tab_size.max(1);
        let mut v = 0;
        for (i, c) in self
            .rope
            .line(line)
            .chars()
            .take(self.line_len(line))
            .enumerate()
        {
            let next = if c == '\t' {
                (v / tab + 1) * tab
            } else {
                v + 1
            };
            if vcol < next {
                return if vcol - v > (next - v) / 2 { i + 1 } else { i };
            }
            v = next;
        }
        self.line_len(line)
    }

    /// Whether `pos` is between two grapheme clusters.
    pub fn is_grapheme_boundary(&self, pos: usize) -> bool {
        let rope = &self.rope;
        if pos == 0 || pos >= rope.len_chars() {
            return true;
        }
        // Fast path: between two ASCII chars only CR LF is one cluster.
        let (prev, next) = (rope.char(pos - 1), rope.char(pos));
        if prev.is_ascii() && next.is_ascii() {
            return !(prev == '\r' && next == '\n');
        }
        let byte = rope.char_to_byte(pos);
        let (mut chunk, mut chunk_byte, _, _) = rope.chunk_at_byte(byte);
        let mut gc = GraphemeCursor::new(byte, rope.len_bytes(), true);
        loop {
            match gc.is_boundary(chunk, chunk_byte) {
                Ok(b) => return b,
                Err(GraphemeIncomplete::PreContext(n)) => {
                    let (ctx, ctx_byte, _, _) = rope.chunk_at_byte(n - 1);
                    gc.provide_context(ctx, ctx_byte);
                }
                Err(GraphemeIncomplete::PrevChunk) => {
                    let (c, b, _, _) = rope.chunk_at_byte(chunk_byte - 1);
                    chunk = c;
                    chunk_byte = b;
                }
                Err(_) => return true,
            }
        }
    }

    /// Start of the grapheme cluster before `pos` (0 at the start).
    pub fn prev_grapheme_boundary(&self, pos: usize) -> usize {
        let rope = &self.rope;
        if pos == 0 {
            return 0;
        }
        let pos = pos.min(rope.len_chars());
        // Fast path: an ASCII char (not the LF of a CRLF) preceded by ASCII
        // (or nothing) is a cluster of its own. Only non-ASCII "Prepend"
        // characters can join onto a following ASCII char.
        let c = rope.char(pos - 1);
        if c.is_ascii() && c != '\n' && (pos == 1 || rope.char(pos - 2).is_ascii()) {
            return pos - 1;
        }
        let byte = rope.char_to_byte(pos);
        let (mut chunk, mut chunk_byte, mut chunk_char, _) = rope.chunk_at_byte(byte);
        let mut gc = GraphemeCursor::new(byte, rope.len_bytes(), true);
        loop {
            // At a chunk start the cursor needs the previous chunk.
            match gc.prev_boundary(chunk, chunk_byte) {
                Ok(None) => return 0,
                Ok(Some(n)) => return chunk_char + chunk[..n - chunk_byte].chars().count(),
                Err(GraphemeIncomplete::PrevChunk) => {
                    let (c, b, ch, _) = rope.chunk_at_byte(chunk_byte - 1);
                    chunk = c;
                    chunk_byte = b;
                    chunk_char = ch;
                }
                Err(GraphemeIncomplete::PreContext(n)) => {
                    let (ctx, ctx_byte, _, _) = rope.chunk_at_byte(n - 1);
                    gc.provide_context(ctx, ctx_byte);
                }
                Err(_) => return pos - 1,
            }
        }
    }

    /// End of the grapheme cluster after `pos` (the length at the end).
    pub fn next_grapheme_boundary(&self, pos: usize) -> usize {
        let rope = &self.rope;
        let len = rope.len_chars();
        if pos >= len {
            return len;
        }
        // Fast path: ASCII (not CR) followed by ASCII or the end.
        let c = rope.char(pos);
        if c.is_ascii() && c != '\r' && (pos + 1 == len || rope.char(pos + 1).is_ascii()) {
            return pos + 1;
        }
        let byte = rope.char_to_byte(pos);
        let (mut chunk, mut chunk_byte, mut chunk_char, _) = rope.chunk_at_byte(byte);
        let mut gc = GraphemeCursor::new(byte, rope.len_bytes(), true);
        loop {
            match gc.next_boundary(chunk, chunk_byte) {
                Ok(None) => return len,
                Ok(Some(n)) => return chunk_char + chunk[..n - chunk_byte].chars().count(),
                Err(GraphemeIncomplete::NextChunk) => {
                    chunk_char += chunk.chars().count();
                    chunk_byte += chunk.len();
                    let (c, _, _, _) = rope.chunk_at_byte(chunk_byte);
                    chunk = c;
                }
                Err(GraphemeIncomplete::PreContext(n)) => {
                    let (ctx, ctx_byte, _, _) = rope.chunk_at_byte(n - 1);
                    gc.provide_context(ctx, ctx_byte);
                }
                Err(_) => return pos + 1,
            }
        }
    }

    /// Moves `pos` forward to the nearest grapheme boundary (clamped).
    pub fn snap_to_grapheme(&self, pos: usize) -> usize {
        let pos = pos.min(self.len_chars());
        if self.is_grapheme_boundary(pos) {
            pos
        } else {
            self.next_grapheme_boundary(pos)
        }
    }
}

impl std::fmt::Display for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for chunk in self.rope.chunks() {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applying the logged edits to a per-line copy of the old text gives
    /// the new lines.
    #[test]
    fn line_edit_log_tracks_lines() {
        type Edit = (usize, usize, &'static str);
        let cases: &[(&str, &[Edit])] = &[
            ("a\nb\nc", &[(2, 2, "X\nY\n")]),
            ("a\nb\nc", &[(0, 4, "")]),
            ("a\r\nb", &[(1, 2, "")]),
            ("a\rb", &[(2, 2, "\n")]),
            ("", &[(0, 0, "x\n\ny"), (1, 3, "")]),
            ("ab\ncd\nef", &[(4, 4, "\n\n"), (0, 1, "Z"), (8, 10, "q")]),
        ];
        for (text, edits) in cases {
            let mut b = Buffer::from_str(text);
            let mut lines: Vec<String> = (0..b.len_lines()).map(|l| b.line_text(l)).collect();
            for &(s, e, ins) in edits.iter() {
                b.remove(s..e);
                b.insert(s, ins);
            }
            let LineEdits::Some(log) = b.take_line_edits() else {
                panic!("edits logged")
            };
            // Replay with the *final* text for touched lines: every line the
            // log does not cover must be unchanged.
            for e in &log {
                let repl: Vec<String> = vec![String::from("?"); e.new_len];
                lines.splice(e.start..e.start + e.old_len, repl);
            }
            assert_eq!(lines.len(), b.len_lines(), "{text:?}");
            for (i, l) in lines.iter().enumerate() {
                if l != "?" {
                    assert_eq!(*l, b.line_text(i), "{text:?} line {i}");
                }
            }
            assert_eq!(b.take_line_edits(), LineEdits::None);
        }
    }

    #[test]
    fn line_helpers() {
        let b = Buffer::from_str("a\r\nbb\ncc\r");
        assert_eq!(b.line_len(0), 1);
        assert_eq!(b.line_terminator_len(0), 2);
        assert_eq!(b.line_len(2), 2);
        assert_eq!(b.line_text(1), "bb");
        assert_eq!(b.line_end(1), 5);
        assert_eq!(b.line_terminator_len(3), 0);
    }

    #[test]
    fn graphemes() {
        // e + combining acute, family emoji (ZWJ sequence), CRLF.
        let s = "e\u{301}x👨\u{200d}👩\u{200d}👧\r\ny";
        let b = Buffer::from_str(s);
        assert_eq!(b.next_grapheme_boundary(0), 2);
        assert_eq!(b.next_grapheme_boundary(2), 3);
        assert_eq!(b.next_grapheme_boundary(3), 8);
        assert_eq!(b.next_grapheme_boundary(8), 10, "CRLF is one cluster");
        assert_eq!(b.prev_grapheme_boundary(10), 8);
        assert_eq!(b.prev_grapheme_boundary(8), 3);
        assert_eq!(b.prev_grapheme_boundary(2), 0);
        assert!(!b.is_grapheme_boundary(1));
        assert!(!b.is_grapheme_boundary(9));
        assert_eq!(b.snap_to_grapheme(5), 8);
    }

    #[test]
    fn graphemes_across_rope_chunks() {
        // Long enough for ropey to split into many chunks.
        let s = "e\u{301}".repeat(5000);
        let b = Buffer::from_str(&s);
        let mut pos = 0;
        let mut n = 0;
        while pos < b.len_chars() {
            pos = b.next_grapheme_boundary(pos);
            n += 1;
        }
        assert_eq!(n, 5000);
        while pos > 0 {
            pos = b.prev_grapheme_boundary(pos);
            n -= 1;
        }
        assert_eq!(n, 0);
    }

    #[test]
    fn visual_columns() {
        let b = Buffer::from_str("\tab\tc");
        assert_eq!(b.visual_col(0, 0, 4), 0);
        assert_eq!(b.visual_col(0, 1, 4), 4);
        assert_eq!(b.visual_col(0, 3, 4), 6);
        assert_eq!(b.visual_col(0, 4, 4), 8);
        assert_eq!(b.col_for_visual(0, 4, 4), 1);
        assert_eq!(b.col_for_visual(0, 1, 4), 0);
        assert_eq!(b.col_for_visual(0, 3, 4), 1);
        assert_eq!(b.col_for_visual(0, 99, 4), 5);
    }
}
