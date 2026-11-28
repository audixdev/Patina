//! How buffer lines become display rows: tab expansion, the render limit
//! for very long lines, and soft wrap ([`WrapMap`]).
//!
//! Everything here works in *columns* (a tab advances to the next tab stop,
//! wide characters count two, as in a monospace grid). Wrapping is decided
//! on columns so it can be computed for the whole buffer without shaping;
//! rows are then shaped individually, so what is drawn is exact even where
//! a font's advances differ from the grid.

use patina_text::{Buffer, LineEdits};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Characters drawn per line before the rest is cut off (VS Code's
/// `editor.stopRenderingLineAfter`). Carets beyond it are drawn at the
/// limit.
pub const MAX_RENDER_CHARS: usize = 10_000;

/// Soft wrap is not offered above this many bytes: wrapping needs a pass
/// over every line.
pub const MAX_WRAP_BYTES: usize = 16 * 1024 * 1024;

fn grapheme_cols(g: &str, col: usize, tab: usize) -> usize {
    if g == "\t" {
        tab - col % tab
    } else {
        g.width().min(2)
    }
}

/// Char indices (into the line) where rows after the first start, for a
/// wrap width of `cols` columns. Breaks after whitespace when a row has
/// some, otherwise anywhere between graphemes. Empty when it fits.
pub fn wrap_points(text: &str, cols: usize, tab: usize) -> Vec<usize> {
    let mut out = Vec::new();
    if cols == 0 {
        return out;
    }
    let tab = tab.max(1);
    let mut col = 0; // column within the line (tab stops are line-based)
    let mut row_start_col = 0;
    let mut row_has_content = false;
    // (char index, line column) just after the last whitespace in this row.
    let mut soft: Option<(usize, usize)> = None;
    // Leading indentation is not a break opportunity.
    let mut seen_text = false;
    let mut ci = 0;
    for g in text.graphemes(true) {
        let w = grapheme_cols(g, col, tab);
        if row_has_content && col + w - row_start_col > cols {
            match soft.take() {
                Some((at, at_col)) if at_col > row_start_col => {
                    out.push(at);
                    row_start_col = at_col;
                }
                _ => {
                    out.push(ci);
                    row_start_col = col;
                }
            }
            // A long word after a soft break may still not fit.
            if col + w - row_start_col > cols && col > row_start_col {
                out.push(ci);
                row_start_col = col;
            }
        }
        col += w;
        ci += g.chars().count();
        row_has_content = true;
        if g.chars().all(char::is_whitespace) {
            if seen_text {
                soft = Some((ci, col));
            }
        } else {
            seen_text = true;
        }
    }
    out
}

/// One buffer line prepared for display.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineLayout {
    /// The line with tabs expanded to spaces (cut at [`MAX_RENDER_CHARS`]).
    pub display: String,
    /// Byte offset in `display` of each char boundary of the line, for the
    /// drawn chars (`len = drawn chars + 1`).
    char_to_byte: Vec<u32>,
    /// Chars of the line (without terminator).
    pub chars: usize,
    /// Char index where each row starts (first is 0).
    pub rows: Vec<usize>,
}

impl LineLayout {
    pub fn new(text: &str, wrap_cols: usize, tab: usize) -> Self {
        let tab = tab.max(1);
        let chars = text.chars().count();
        let drawn: &str = match text.char_indices().nth(MAX_RENDER_CHARS) {
            Some((b, _)) => &text[..b],
            None => text,
        };
        let mut display = String::with_capacity(drawn.len());
        let mut char_to_byte = Vec::with_capacity(drawn.len() + 1);
        let mut col = 0;
        for g in drawn.graphemes(true) {
            let w = grapheme_cols(g, col, tab);
            for _ in g.chars() {
                char_to_byte.push(display.len() as u32);
            }
            if g == "\t" {
                display.extend(std::iter::repeat_n(' ', w));
            } else {
                display.push_str(g);
            }
            col += w;
        }
        char_to_byte.push(display.len() as u32);
        let mut rows = vec![0];
        if wrap_cols > 0 {
            rows.extend(wrap_points(drawn, wrap_cols, tab));
        }
        Self {
            display,
            char_to_byte,
            chars,
            rows,
        }
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Chars drawn (at most [`MAX_RENDER_CHARS`]).
    pub fn drawn_chars(&self) -> usize {
        self.char_to_byte.len() - 1
    }

    /// Char range of row `r`.
    pub fn row_chars(&self, r: usize) -> std::ops::Range<usize> {
        let start = self.rows[r];
        let end = self.rows.get(r + 1).copied().unwrap_or(self.drawn_chars());
        start..end
    }

    /// Byte offset in `display` for char `col` (clamped to what is drawn).
    pub fn byte_of(&self, col: usize) -> usize {
        self.char_to_byte[col.min(self.drawn_chars())] as usize
    }

    /// Display text of row `r`.
    pub fn row_text(&self, r: usize) -> &str {
        let c = self.row_chars(r);
        &self.display[self.byte_of(c.start)..self.byte_of(c.end)]
    }

    /// The row containing char `col`. A position at a wrap point belongs to
    /// the row it starts.
    pub fn row_of(&self, col: usize) -> usize {
        self.rows.partition_point(|&s| s <= col).saturating_sub(1)
    }

    /// Byte offset within row `r`'s text for char `col` (clamped to it).
    pub fn byte_in_row(&self, r: usize, col: usize) -> usize {
        let c = self.row_chars(r);
        let col = col.clamp(c.start, c.end);
        self.byte_of(col) - self.byte_of(c.start)
    }

    /// The char whose boundary is nearest to byte `b` of row `r`'s text
    /// (inside an expanded tab, the nearer edge of the tab).
    pub fn char_at_row_byte(&self, r: usize, b: usize) -> usize {
        let c = self.row_chars(r);
        let abs = (self.byte_of(c.start) + b) as u32;
        let i = self.char_to_byte[c.start..=c.end].partition_point(|&x| x <= abs);
        let lo = c.start + i.saturating_sub(1);
        if lo >= c.end {
            return c.end;
        }
        let (a, z) = (self.char_to_byte[lo], self.char_to_byte[lo + 1]);
        if abs - a > z - abs { lo + 1 } else { lo }
    }
}

/// Rows per buffer line under soft wrap, with prefix sums for mapping
/// between rows and lines. Without wrap every line is one row and nothing
/// is stored.
#[derive(Clone, Debug, Default)]
pub struct WrapMap {
    cols: usize,
    tab: usize,
    rows: Vec<u32>,
    /// `prefix[i]` = rows before line `i` (`len = lines + 1`).
    prefix: Vec<u64>,
}

impl WrapMap {
    pub fn is_on(&self) -> bool {
        self.cols > 0
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    /// Recomputes for `cols` wrap columns (0 turns wrap off).
    pub fn rebuild(&mut self, buf: &Buffer, cols: usize, tab: usize) {
        self.cols = cols;
        self.tab = tab;
        self.rows.clear();
        self.prefix.clear();
        if cols == 0 {
            return;
        }
        self.rows.reserve(buf.len_lines());
        let mut s = String::new();
        for line in buf.rope().lines() {
            s.clear();
            for chunk in line.chunks() {
                s.push_str(chunk);
            }
            let t = s.trim_end_matches([
                '\n', '\r', '\u{0B}', '\u{0C}', '\u{85}', '\u{2028}', '\u{2029}',
            ]);
            self.rows.push(Self::count(t, cols, tab));
        }
        self.rows.truncate(buf.len_lines());
        self.rows.resize(buf.len_lines(), 1);
        self.prefix = vec![0; self.rows.len() + 1];
        self.sum_from(0);
    }

    fn count(text: &str, cols: usize, tab: usize) -> u32 {
        let drawn: &str = match text.char_indices().nth(MAX_RENDER_CHARS) {
            Some((b, _)) => &text[..b],
            None => text,
        };
        1 + wrap_points(drawn, cols, tab).len() as u32
    }

    fn sum_from(&mut self, line: usize) {
        self.prefix.resize(self.rows.len() + 1, 0);
        for l in line..self.rows.len() {
            self.prefix[l + 1] = self.prefix[l] + self.rows[l] as u64;
        }
    }

    /// Applies edits taken from the buffer. Returns false if the map had to
    /// be rebuilt from scratch.
    pub fn apply(&mut self, edits: &LineEdits, buf: &Buffer) -> bool {
        if !self.is_on() {
            return true;
        }
        match edits {
            LineEdits::None => true,
            LineEdits::All => {
                self.rebuild(buf, self.cols, self.tab);
                false
            }
            LineEdits::Some(list) => {
                // Splice placeholders per edit (indices are relative to the
                // buffer after the previous edits), then fill them in.
                let mut first = usize::MAX;
                for e in list {
                    let end = (e.start + e.old_len).min(self.rows.len());
                    let start = e.start.min(end);
                    self.rows
                        .splice(start..end, std::iter::repeat_n(0, e.new_len));
                    first = first.min(start);
                }
                if self.rows.len() != buf.len_lines() {
                    // Out of sync (should not happen): start over.
                    self.rebuild(buf, self.cols, self.tab);
                    return false;
                }
                // The prefix pass below is O(lines after `first`) anyway.
                let first = first.min(self.rows.len());
                for l in first..self.rows.len() {
                    if self.rows[l] == 0 {
                        self.rows[l] = Self::count(&buf.line_text(l), self.cols, self.tab);
                    }
                }
                debug_assert!(!self.rows.contains(&0));
                self.sum_from(first.min(self.rows.len()));
                true
            }
        }
    }

    /// Total rows; `lines` is the buffer's line count.
    pub fn total_rows(&self, lines: usize) -> u64 {
        if !self.is_on() {
            return lines as u64;
        }
        self.prefix[self.rows.len()]
    }

    /// Rows of `line`.
    pub fn rows_of(&self, line: usize) -> usize {
        if !self.is_on() {
            return 1;
        }
        self.rows.get(line).copied().unwrap_or(1) as usize
    }

    /// First row of `line`.
    pub fn line_to_row(&self, line: usize) -> u64 {
        if !self.is_on() {
            return line as u64;
        }
        self.prefix[line.min(self.rows.len())]
    }

    /// `(line, row within the line)` for a row (clamped to the last row).
    pub fn row_to_line(&self, row: u64, lines: usize) -> (usize, usize) {
        if !self.is_on() {
            return ((row as usize).min(lines.saturating_sub(1)), 0);
        }
        let n = self.rows.len();
        let total = self.prefix[n];
        let row = row.min(total.saturating_sub(1));
        // Last line whose first row is <= row.
        let line = self
            .prefix
            .partition_point(|&p| p <= row)
            .saturating_sub(1)
            .min(n.saturating_sub(1));
        (line, (row - self.prefix[line]) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_text::Editor;

    #[test]
    fn wraps_after_whitespace_or_anywhere() {
        assert_eq!(wrap_points("hello world", 20, 4), Vec::<usize>::new());
        assert_eq!(wrap_points("hello world", 8, 4), vec![6]);
        assert_eq!(wrap_points("abcdefghij", 4, 4), vec![4, 8]);
        // A soft break, then a word longer than a row.
        assert_eq!(wrap_points("ab cdefghij", 4, 4), vec![3, 7]);
        // Wide characters count two columns.
        assert_eq!(wrap_points("日本語の", 4, 4), vec![2]);
        // Tabs advance to the next stop.
        assert_eq!(wrap_points("\ta", 5, 4), Vec::<usize>::new());
        assert_eq!(wrap_points("\tabc", 5, 4), vec![2]);
        // Combining marks stay with their base.
        let s = "e\u{301}e\u{301}e\u{301}";
        assert_eq!(wrap_points(s, 2, 4), vec![4]);
    }

    #[test]
    fn line_layout_maps_tabs() {
        let l = LineLayout::new("\ta\tb", 0, 4);
        assert_eq!(l.display, "    a   b");
        assert_eq!(l.byte_of(1), 4);
        assert_eq!(l.byte_of(3), 8);
        assert_eq!(l.char_at_row_byte(0, 1), 0, "near the tab's start");
        assert_eq!(l.char_at_row_byte(0, 3), 1, "near the tab's end");
        assert_eq!(l.char_at_row_byte(0, 9), 4);
        assert_eq!(l.char_at_row_byte(0, 99), 4);
    }

    #[test]
    fn line_layout_rows() {
        let l = LineLayout::new("aaaa bbbb cccc", 6, 4);
        assert_eq!(l.rows, vec![0, 5, 10]);
        assert_eq!(l.row_text(1), "bbbb ");
        assert_eq!(l.row_of(4), 0);
        assert_eq!(l.row_of(5), 1);
        assert_eq!(l.row_of(14), 2);
        assert_eq!(l.byte_in_row(1, 7), 2);
        assert_eq!(l.byte_in_row(1, 0), 0, "clamped");
    }

    #[test]
    fn long_lines_are_cut() {
        let s = "x".repeat(MAX_RENDER_CHARS + 50);
        let l = LineLayout::new(&s, 0, 4);
        assert_eq!(l.chars, MAX_RENDER_CHARS + 50);
        assert_eq!(l.drawn_chars(), MAX_RENDER_CHARS);
        assert_eq!(l.byte_of(MAX_RENDER_CHARS + 10), MAX_RENDER_CHARS);
    }

    #[test]
    fn wrap_map_follows_edits() {
        let mut e = Editor::new(Buffer::from_str("aaaa aaaa\nb\ncccc cccc cccc\n"));
        let mut m = WrapMap::default();
        m.rebuild(e.buffer(), 5, 4);
        let m = &mut m;
        assert_eq!(m.total_rows(e.buffer().len_lines()), 2 + 1 + 3 + 1);
        assert_eq!(m.line_to_row(2), 3);
        assert_eq!(m.row_to_line(4, 4), (2, 1));
        assert_eq!(m.row_to_line(99, 4), (3, 0));
        e.set_caret(10);
        e.insert("bbbb bbbb\n");
        let edits = e.take_line_edits();
        assert!(m.apply(&edits, e.buffer()));
        let mut fresh = WrapMap::default();
        fresh.rebuild(e.buffer(), 5, 4);
        let lines = e.buffer().len_lines();
        assert_eq!(m.total_rows(lines), fresh.total_rows(lines));
        for l in 0..lines {
            assert_eq!(m.line_to_row(l), fresh.line_to_row(l), "line {l}");
        }
        assert!(e.undo());
        let edits = e.take_line_edits();
        assert!(m.apply(&edits, e.buffer()));
        assert_eq!(m.total_rows(e.buffer().len_lines()), 7);
    }

    #[test]
    fn wrap_off_is_identity() {
        let m = WrapMap::default();
        assert!(!m.is_on());
        assert_eq!(m.total_rows(10), 10);
        assert_eq!(m.line_to_row(3), 3);
        assert_eq!(m.row_to_line(30, 10), (9, 0));
    }
}
