//! Text model for Patina: a rope-backed [`Buffer`] plus an [`Editor`] that owns
//! a selection and implements cursor movement and edits.
//!
//! Positions are **char indices** into the rope. Grapheme-cluster aware
//! movement, multicursor and the undo tree are Phase 1 work (see
//! `docs/roadmap.md`).

use ropey::Rope;
use std::io;
use std::ops::Range;

/// A text buffer backed by a rope.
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

    /// Streams text from a reader (used for large files; does not need the
    /// whole file as one `String`).
    pub fn from_reader(reader: impl io::Read) -> io::Result<Self> {
        Ok(Self {
            rope: Rope::from_reader(reader)?,
        })
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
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

    /// Length of `line` in chars, excluding its line terminator.
    pub fn line_len(&self, line: usize) -> usize {
        let slice = self.rope.line(line);
        let mut len = slice.len_chars();
        // Strip "\n", "\r\n" or a lone "\r".
        if len > 0 && slice.char(len - 1) == '\n' {
            len -= 1;
        }
        if len > 0 && slice.char(len - 1) == '\r' {
            len -= 1;
        }
        len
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
}

impl std::fmt::Display for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for chunk in self.rope.chunks() {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

/// A selection: `anchor` stays put while `head` (the caret) moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// Direction for caret movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    LineStart,
    LineEnd,
    PageUp(usize),
    PageDown(usize),
    BufferStart,
    BufferEnd,
}

/// Buffer plus a single selection. Phase 1 generalises this to multiple
/// selections and adds the undo tree.
#[derive(Clone, Debug, Default)]
pub struct Editor {
    pub buffer: Buffer,
    pub selection: Selection,
    /// Column the caret tries to return to on vertical movement.
    preferred_col: Option<usize>,
    /// Incremented on every content change; cheap change detection for views.
    revision: u64,
}

impl Editor {
    pub fn new(buffer: Buffer) -> Self {
        Self {
            buffer,
            ..Self::default()
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn caret_line_col(&self) -> (usize, usize) {
        self.buffer.char_to_line_col(self.selection.head)
    }

    pub fn selected_text(&self) -> String {
        self.buffer.slice_to_string(self.selection.range())
    }

    /// Replaces the selection with `text` and leaves a caret after it.
    pub fn insert(&mut self, text: &str) {
        let range = self.selection.range();
        if !range.is_empty() {
            self.buffer.remove(range.clone());
        }
        self.buffer.insert(range.start, text);
        // Inserting "\r" before "\n" (or "\n" after "\r") can create a new
        // CRLF pair around the caret; snap() keeps the caret off its middle.
        self.selection = Selection::caret(self.snap(range.start + text.chars().count()));
        self.preferred_col = None;
        self.revision += 1;
    }

    /// Deletes the selection, or the char before the caret.
    pub fn backspace(&mut self) {
        let mut range = self.selection.range();
        if range.is_empty() {
            if range.start == 0 {
                return;
            }
            range.start = self.prev_boundary(range.start);
        }
        self.delete_range(range);
    }

    /// Deletes the selection, or the char after the caret.
    pub fn delete_forward(&mut self) {
        let mut range = self.selection.range();
        if range.is_empty() {
            if range.end >= self.buffer.len_chars() {
                return;
            }
            range.end = self.next_boundary(range.end);
        }
        self.delete_range(range);
    }

    fn delete_range(&mut self, range: Range<usize>) {
        self.buffer.remove(range.clone());
        self.selection = Selection::caret(self.snap(range.start));
        self.preferred_col = None;
        self.revision += 1;
    }

    /// Moves the caret. With `extend`, the anchor stays (shift+motion).
    pub fn move_caret(&mut self, motion: Motion, extend: bool) {
        let sel = self.selection;
        // Collapsing a non-empty selection with left/right jumps to its edge.
        if !extend && !sel.is_empty() {
            match motion {
                Motion::Left => return self.set_caret(sel.range().start),
                Motion::Right => return self.set_caret(sel.range().end),
                _ => {}
            }
        }
        let (line, col) = self.buffer.char_to_line_col(sel.head);
        let last_line = self.buffer.len_lines() - 1;
        let mut keep_preferred = false;
        let head = match motion {
            Motion::Left => self.prev_boundary(sel.head),
            Motion::Right => self.next_boundary(sel.head),
            Motion::LineStart => self.buffer.line_to_char(line),
            Motion::LineEnd => self.buffer.line_to_char(line) + self.buffer.line_len(line),
            Motion::BufferStart => 0,
            Motion::BufferEnd => self.buffer.len_chars(),
            Motion::Up | Motion::Down | Motion::PageUp(_) | Motion::PageDown(_) => {
                keep_preferred = true;
                let target = match motion {
                    Motion::Up => line.checked_sub(1),
                    Motion::Down => (line < last_line).then_some(line + 1),
                    Motion::PageUp(n) => Some(line.saturating_sub(n.max(1))),
                    Motion::PageDown(n) => Some((line + n.max(1)).min(last_line)),
                    _ => unreachable!(),
                };
                let want = *self.preferred_col.get_or_insert(col);
                match target {
                    Some(t) => self.buffer.line_col_to_char(t, want),
                    // Moving past the first/last line goes to its edge.
                    None if motion == Motion::Up => 0,
                    None => self.buffer.len_chars(),
                }
            }
        };
        if !keep_preferred {
            self.preferred_col = None;
        }
        self.selection = Selection {
            anchor: if extend { sel.anchor } else { head },
            head,
        };
    }

    pub fn set_caret(&mut self, pos: usize) {
        self.selection = Selection::caret(self.snap(pos));
        self.preferred_col = None;
    }

    /// Moves only the head (mouse drag).
    pub fn extend_to(&mut self, pos: usize) {
        self.selection.head = self.snap(pos);
        self.preferred_col = None;
    }

    pub fn select_all(&mut self) {
        self.selection = Selection {
            anchor: 0,
            head: self.buffer.len_chars(),
        };
    }

    /// Clamps `pos` into the buffer and moves it off the middle of a "\r\n".
    fn snap(&self, pos: usize) -> usize {
        let rope = self.buffer.rope();
        let pos = pos.min(rope.len_chars());
        if pos > 0 && pos < rope.len_chars() && rope.char(pos - 1) == '\r' && rope.char(pos) == '\n'
        {
            pos + 1
        } else {
            pos
        }
    }

    /// Previous caret stop; treats "\r\n" as one unit.
    fn prev_boundary(&self, pos: usize) -> usize {
        let rope = self.buffer.rope();
        if pos >= 2 && rope.char(pos - 1) == '\n' && rope.char(pos - 2) == '\r' {
            pos - 2
        } else {
            pos.saturating_sub(1)
        }
    }

    /// Next caret stop; treats "\r\n" as one unit.
    fn next_boundary(&self, pos: usize) -> usize {
        let rope = self.buffer.rope();
        let len = rope.len_chars();
        if pos + 1 < len && rope.char(pos) == '\r' && rope.char(pos + 1) == '\n' {
            pos + 2
        } else {
            (pos + 1).min(len)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(text: &str) -> Editor {
        Editor::new(Buffer::from_str(text))
    }

    #[test]
    fn insert_replaces_selection() {
        let mut e = ed("hello world");
        e.selection = Selection {
            anchor: 6,
            head: 11,
        };
        e.insert("patina");
        assert_eq!(e.buffer.to_string(), "hello patina");
        assert_eq!(e.selection, Selection::caret(12));
    }

    #[test]
    fn backspace_and_delete_at_edges_are_noops() {
        let mut e = ed("ab");
        e.backspace();
        assert_eq!(e.buffer.to_string(), "ab");
        e.set_caret(2);
        e.delete_forward();
        assert_eq!(e.buffer.to_string(), "ab");
    }

    #[test]
    fn crlf_is_one_caret_stop() {
        let mut e = ed("a\r\nb");
        e.set_caret(1);
        e.move_caret(Motion::Right, false);
        assert_eq!(e.selection.head, 3);
        e.backspace();
        assert_eq!(e.buffer.to_string(), "ab");
    }

    #[test]
    fn vertical_motion_keeps_preferred_column() {
        let mut e = ed("long line\nx\nanother line");
        e.set_caret(7);
        e.move_caret(Motion::Down, false);
        assert_eq!(e.caret_line_col(), (1, 1));
        e.move_caret(Motion::Down, false);
        assert_eq!(e.caret_line_col(), (2, 7));
    }

    #[test]
    fn up_on_first_line_goes_to_start() {
        let mut e = ed("abc\ndef");
        e.set_caret(2);
        e.move_caret(Motion::Up, false);
        assert_eq!(e.selection.head, 0);
    }

    #[test]
    fn shift_motion_extends_and_plain_motion_collapses() {
        let mut e = ed("abcdef");
        e.set_caret(2);
        e.move_caret(Motion::Right, true);
        e.move_caret(Motion::Right, true);
        assert_eq!(e.selected_text(), "cd");
        e.move_caret(Motion::Left, false);
        assert_eq!(e.selection, Selection::caret(2));
    }

    #[test]
    fn line_len_strips_terminators() {
        let b = Buffer::from_str("a\r\nbb\ncc\r");
        assert_eq!(b.line_len(0), 1);
        assert_eq!(b.line_len(1), 2);
        assert_eq!(b.line_len(2), 2);
        assert_eq!(b.line_text(1), "bb");
    }
}
