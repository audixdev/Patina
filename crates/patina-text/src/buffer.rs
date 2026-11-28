//! Rope-backed text buffer with line, grapheme and visual-column helpers.
//!
//! Positions are **char indices** (Unicode scalar values), ropey's native
//! unit. Conversions to bytes (tree-sitter) and UTF-16 (LSP) happen at the
//! edges.

use ropey::{Rope, RopeBuilder};
use std::io;
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

#[derive(Clone, Debug, Default)]
pub struct Buffer {
    rope: Rope,
}

impl Buffer {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
        }
    }

    /// Streams UTF-8 text from a reader. For other encodings use
    /// [`crate::io::load`].
    pub fn from_reader(reader: impl io::Read) -> io::Result<Self> {
        Ok(Self {
            rope: Rope::from_reader(reader)?,
        })
    }

    pub(crate) fn from_builder(b: RopeBuilder) -> Self {
        Self { rope: b.finish() }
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
        self.rope.insert(char_idx, text);
    }

    pub fn remove(&mut self, range: Range<usize>) {
        self.rope.remove(range);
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
