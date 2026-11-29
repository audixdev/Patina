//! The editing model: a buffer, a selection set and an undo tree, with the
//! commands the editor view binds to keys. Every edit applies to all
//! selections at once and is one undo step (or joins a typing group).

use crate::change::{Assoc, Change, ChangeSet};
use crate::history::{EditKind, History};
use crate::{Buffer, LineEnding, Selection, Selections, motion};
use std::collections::BTreeSet;
use unicode_segmentation::UnicodeSegmentation;

/// Caret movements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    /// Smart Home: first non-blank character, or column 0 if already there.
    LineStart,
    LineEnd,
    PageUp(usize),
    PageDown(usize),
    BufferStart,
    BufferEnd,
}

/// Indentation settings (`editor.tabSize`, `editor.insertSpaces`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndentStyle {
    pub tab_size: usize,
    pub insert_spaces: bool,
}

impl Default for IndentStyle {
    fn default() -> Self {
        Self {
            tab_size: 4,
            insert_spaces: true,
        }
    }
}

impl IndentStyle {
    pub fn unit(&self) -> String {
        if self.insert_spaces {
            " ".repeat(self.tab_size.max(1))
        } else {
            "\t".into()
        }
    }
}

#[derive(Clone, Debug)]
pub struct Editor {
    buffer: Buffer,
    selections: Selections,
    history: History,
    /// Line ending inserted by Enter and line operations.
    pub line_ending: LineEnding,
    pub indent: IndentStyle,
    group_open: bool,
    last_kind: EditKind,
    revision: u64,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new(Buffer::new())
    }
}

impl Editor {
    /// Detects the line ending from the first 1,000 lines.
    pub fn new(buffer: Buffer) -> Self {
        let line_ending = LineEnding::detect(&buffer, 1000).unwrap_or_else(LineEnding::native);
        Self {
            buffer,
            selections: Selections::default(),
            history: History::new(),
            line_ending,
            indent: IndentStyle::default(),
            group_open: false,
            last_kind: EditKind::Other,
            revision: 0,
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn selections(&self) -> &Selections {
        &self.selections
    }

    pub fn primary(&self) -> Selection {
        self.selections.primary()
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// Which lines changed since the last call (see [`Buffer::take_line_edits`]).
    pub fn take_line_edits(&mut self) -> crate::LineEdits {
        self.buffer.take_line_edits()
    }

    /// Byte edits since the last call (see [`Buffer::take_text_edits`]).
    pub fn take_text_edits(&mut self) -> crate::TextEdits {
        self.buffer.take_text_edits()
    }

    /// Incremented on every content change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_modified(&self) -> bool {
        self.history.is_modified()
    }

    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
        self.group_open = false;
    }

    /// `(line, column)` of the primary caret.
    pub fn caret_line_col(&self) -> (usize, usize) {
        self.buffer.char_to_line_col(self.primary().head)
    }

    /// Text of the primary selection.
    pub fn selected_text(&self) -> String {
        self.buffer.slice_to_string(self.primary().range())
    }

    /// What Copy puts on the clipboard: selected texts joined by line
    /// endings, or the caret lines when nothing is selected (VS Code's
    /// `editor.emptySelectionClipboard`).
    pub fn clipboard_text(&self) -> String {
        let le = self.line_ending.as_str();
        if self.selections.iter().all(Selection::is_empty) {
            let lines: BTreeSet<usize> = self
                .selections
                .iter()
                .map(|s| self.buffer.char_to_line(s.head))
                .collect();
            lines
                .into_iter()
                .map(|l| format!("{}{le}", self.buffer.line_text(l)))
                .collect()
        } else {
            self.selections
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| self.buffer.slice_to_string(s.range()))
                .collect::<Vec<_>>()
                .join(le)
        }
    }

    // ----- selection commands (never edit, always close the undo group) --

    /// Replaces all selections (clamped and snapped to grapheme boundaries).
    pub fn set_selections(&mut self, sels: Selections) {
        self.selections = self.fix(sels);
        self.group_open = false;
    }

    pub fn set_caret(&mut self, pos: usize) {
        self.set_selections(Selections::single(Selection::caret(pos)));
    }

    /// Moves the primary head (shift+click); drops other selections.
    pub fn extend_to(&mut self, pos: usize) {
        let mut p = self.primary();
        p.head = pos;
        p.goal = None;
        self.set_selections(Selections::single(p));
    }

    /// Alt+click: adds a caret, or removes the caret already there.
    pub fn toggle_caret(&mut self, pos: usize) {
        let pos = self.buffer.snap_to_grapheme(pos);
        let existing: Vec<Selection> = self.selections.iter().copied().collect();
        if existing.len() > 1 && existing.contains(&Selection::caret(pos)) {
            let rest: Vec<Selection> = existing
                .into_iter()
                .filter(|s| *s != Selection::caret(pos))
                .collect();
            let n = rest.len();
            self.set_selections(Selections::new(rest, n - 1));
        } else {
            let mut s = self.selections.clone();
            s.push(Selection::caret(pos));
            self.set_selections(s);
        }
    }

    pub fn select_all(&mut self) {
        self.set_selections(Selections::single(Selection::new(
            0,
            self.buffer.len_chars(),
        )));
    }

    /// Double-click.
    pub fn select_word_at(&mut self, pos: usize) {
        let r = motion::word_range_at(&self.buffer, pos);
        self.set_selections(Selections::single(Selection::new(r.start, r.end)));
    }

    /// The query for "next occurrence" commands: the primary selection's
    /// text; whole-word and case-sensitive if it is exactly one word (as
    /// after Ctrl+D on a caret). `None` for an empty selection.
    fn occurrence_query(&self) -> Option<crate::find::FindQuery> {
        let p = self.primary();
        if p.is_empty() {
            return None;
        }
        let text = self.buffer.slice_to_string(p.range());
        let word = motion::word_range_at(&self.buffer, p.start()) == p.range()
            && text.chars().all(|c| c.is_alphanumeric() || c == '_');
        Some(crate::find::FindQuery {
            pattern: text,
            regex: false,
            case_sensitive: word,
            whole_word: word,
        })
    }

    /// Selects the word at the primary caret if nothing is selected.
    /// Returns true if it did (the command is then done).
    fn select_word_if_empty(&mut self) -> bool {
        if self.selections.len() != 1 || !self.primary().is_empty() {
            return false;
        }
        let r = motion::word_range_at(&self.buffer, self.primary().head);
        if r.is_empty()
            || !self
                .buffer
                .slice_to_string(r.clone())
                .chars()
                .any(|c| c.is_alphanumeric() || c == '_')
        {
            return true;
        }
        self.set_selections(Selections::single(Selection::new(r.start, r.end)));
        true
    }

    /// The next match of the primary selection's text after it (wrapping),
    /// if not selected already.
    fn next_occurrence(&self) -> Option<Selection> {
        let q = self.occurrence_query()?;
        let re = q.build().ok()?;
        let p = self.primary();
        let r = crate::find::find_next(&self.buffer, &q, &re, p.end(), true)?;
        let sel = Selection::new(r.start, r.end);
        (!self.selections.iter().any(|s| s.range() == r)).then_some(sel)
    }

    /// Ctrl+D (`editor.action.addSelectionToNextFindMatch`): selects the
    /// word at the caret, then adds the next occurrence as a selection.
    pub fn add_next_occurrence(&mut self) -> bool {
        if self.select_word_if_empty() {
            return true;
        }
        let Some(sel) = self.next_occurrence() else {
            return false;
        };
        let mut s = self.selections.clone();
        s.push(sel);
        self.set_selections(s);
        true
    }

    /// Ctrl+K Ctrl+D (`editor.action.moveSelectionToNextFindMatch`):
    /// moves the primary selection to the next occurrence.
    pub fn move_to_next_occurrence(&mut self) -> bool {
        if self.select_word_if_empty() {
            return true;
        }
        let Some(sel) = self.next_occurrence() else {
            return false;
        };
        let mut v: Vec<Selection> = self.selections.iter().copied().collect();
        v[self.selections.primary_index()] = sel;
        let n = self.selections.primary_index();
        self.set_selections(Selections::new(v, n));
        true
    }

    /// Ctrl+Shift+L (`editor.action.selectHighlights`): selects every
    /// occurrence of the primary selection (or of the word at the caret).
    pub fn select_all_occurrences(&mut self) -> bool {
        if self.selections.len() == 1 && self.primary().is_empty() {
            self.select_word_if_empty();
            if self.primary().is_empty() {
                return false;
            }
        }
        let Some(q) = self.occurrence_query() else {
            return false;
        };
        let Ok(re) = q.build() else {
            return false;
        };
        let (all, _) = crate::find::find_all(&self.buffer, &q, &re, usize::MAX);
        self.select_ranges(&all)
    }

    /// Selects `ranges` (char ranges, sorted); the one at or after the
    /// primary caret becomes primary. False if `ranges` is empty.
    pub fn select_ranges(&mut self, ranges: &[std::ops::Range<usize>]) -> bool {
        if ranges.is_empty() {
            return false;
        }
        let head = self.primary().start();
        let primary = ranges.iter().position(|r| r.start >= head).unwrap_or(0);
        let sels = ranges
            .iter()
            .map(|r| Selection::new(r.start, r.end))
            .collect();
        self.set_selections(Selections::new(sels, primary));
        true
    }

    /// Triple-click: the whole line including its terminator.
    pub fn select_line(&mut self, line: usize) {
        let line = line.min(self.buffer.len_lines() - 1);
        let start = self.buffer.line_to_char(line);
        let end = start + self.buffer.rope().line(line).len_chars();
        self.set_selections(Selections::single(Selection::new(start, end)));
    }

    /// Escape: several selections → keep the primary; one → collapse it.
    pub fn collapse_selections(&mut self) {
        let mut s = self.selections.clone();
        if s.len() > 1 {
            s.keep_primary();
        } else {
            s = Selections::single(Selection::caret(s.primary().head));
        }
        self.set_selections(s);
    }

    /// Box selection between two positions, using visual columns, one
    /// selection per line. The selection on the head's line is primary.
    pub fn column_select(&mut self, anchor: usize, head: usize) {
        let tab = self.indent.tab_size;
        let b = &self.buffer;
        let (al, ac) = b.char_to_line_col(anchor);
        let (hl, hc) = b.char_to_line_col(head);
        let (av, hv) = (b.visual_col(al, ac, tab), b.visual_col(hl, hc, tab));
        self.column_select_visual((al, av), (hl, hv));
    }

    /// Box selection between `(line, visual column)` corners. Columns may
    /// lie past a line's end (mouse box selection); each line's selection
    /// is clamped to it.
    pub fn column_select_visual(&mut self, (al, av): (usize, usize), (hl, hv): (usize, usize)) {
        let tab = self.indent.tab_size;
        let b = &self.buffer;
        let last = b.len_lines() - 1;
        let (al, hl) = (al.min(last), hl.min(last));
        let lines: Vec<usize> = if al <= hl {
            (al..=hl).collect()
        } else {
            (hl..=al).rev().collect()
        };
        let sels: Vec<Selection> = lines
            .iter()
            .map(|&l| {
                let start = b.line_to_char(l);
                let mut s = Selection::new(
                    start + b.col_for_visual(l, av, tab),
                    start + b.col_for_visual(l, hv, tab),
                );
                s.goal = Some(hv);
                s
            })
            .collect();
        let primary = sels.len() - 1;
        self.set_selections(Selections::new(sels, primary));
    }

    /// Ctrl+Alt+Up / Down: a caret on the line above (below) each
    /// selection. The new caret furthest in that direction becomes primary.
    pub fn add_caret_vertical(&mut self, down: bool) {
        let tab = self.indent.tab_size;
        let b = &self.buffer;
        let last = b.len_lines() - 1;
        let added: Vec<(usize, Selection)> = self
            .selections
            .iter()
            .filter_map(|s| {
                let (line, col) = b.char_to_line_col(s.head);
                let goal = s.goal.unwrap_or_else(|| b.visual_col(line, col, tab));
                let t = if down {
                    (line < last).then_some(line + 1)?
                } else {
                    line.checked_sub(1)?
                };
                let mut c = Selection::caret(b.line_to_char(t) + b.col_for_visual(t, goal, tab));
                c.goal = Some(goal);
                Some((t, c))
            })
            .collect();
        let best = if down {
            added.iter().enumerate().max_by_key(|(_, (t, _))| *t)
        } else {
            added.iter().enumerate().min_by_key(|(_, (t, _))| *t)
        };
        let Some((best, _)) = best else { return };
        let mut all: Vec<Selection> = self.selections.iter().copied().collect();
        let primary = all.len() + best;
        all.extend(added.into_iter().map(|(_, c)| c));
        self.set_selections(Selections::new(all, primary));
    }

    pub fn move_caret(&mut self, motion: Motion, extend: bool) {
        let tab = self.indent.tab_size;
        let b = &self.buffer;
        let moved = self.selections.transform(|s| {
            if !extend && !s.is_empty() {
                match motion {
                    Motion::Left => return Selection::caret(s.start()),
                    Motion::Right => return Selection::caret(s.end()),
                    _ => {}
                }
            }
            let (head, goal) = motion_target(b, s, motion, tab);
            Selection {
                anchor: if extend { s.anchor } else { head },
                head,
                goal,
            }
        });
        self.set_selections(moved);
    }

    // ----- edits ---------------------------------------------------------

    /// Types `text` at every selection (replacing selected text).
    pub fn insert(&mut self, text: &str) {
        let kind = if text.graphemes(true).count() == 1 && !text.contains(['\n', '\r']) {
            EditKind::Typing
        } else {
            EditKind::Other
        };
        let changes = self
            .selections
            .iter()
            .map(|s| Change::new(s.range(), text))
            .collect();
        self.apply(changes, kind, carets_after_insert);
    }

    /// Paste: if there is one clipboard line per selection, each selection
    /// gets its own line (VS Code's `editor.multiCursorPaste: spread`).
    pub fn paste(&mut self, text: &str) {
        let n = self.selections.len();
        if n > 1 {
            let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
            if lines.len() == n || (lines.len() == n + 1 && lines[n].is_empty()) {
                lines.truncate(n);
                let changes = self
                    .selections
                    .iter()
                    .zip(lines)
                    .map(|(s, l)| {
                        let l = l.strip_suffix('\n').unwrap_or(l);
                        Change::new(s.range(), l.strip_suffix('\r').unwrap_or(l))
                    })
                    .collect();
                self.apply(changes, EditKind::Other, carets_after_insert);
                return;
            }
        }
        self.insert(text);
    }

    /// Paste of text that Copy took from empty selections (whole lines, see
    /// [`Editor::clipboard_text`]): it goes above each caret's line and the
    /// carets stay where they are in their lines, as in VS Code. With one
    /// line per caret, each caret's line gets its own. If anything is
    /// selected this is a normal [`Editor::paste`].
    pub fn paste_lines(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.selections.iter().all(Selection::is_empty) {
            return self.paste(text);
        }
        let le = self.line_ending.as_str();
        let with_eol = |t: &str| {
            if t.ends_with(['\n', '\r']) {
                t.to_owned()
            } else {
                format!("{t}{le}")
            }
        };
        let b = &self.buffer;
        let lines: Vec<usize> = self
            .selections
            .iter()
            .map(|s| b.char_to_line(s.head))
            .collect();
        let pieces: Vec<&str> = text.split_inclusive('\n').collect();
        let spread = lines.len() > 1 && pieces.len() == lines.len();
        let mut seen = BTreeSet::new();
        let changes = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| seen.insert(**l))
            .map(|(i, &l)| {
                let t = if spread { pieces[i] } else { text };
                Change::insert(b.line_to_char(l), with_eol(t))
            })
            .collect();
        self.apply(changes, EditKind::Other, |cs, before, _| {
            before.transform(|s| Selection::caret(cs.map(s.head, Assoc::After)))
        });
    }

    /// Enter: line ending plus the current line's indentation (up to the
    /// caret).
    pub fn insert_newline(&mut self) {
        let le = self.line_ending.as_str();
        let b = &self.buffer;
        let changes = self
            .selections
            .iter()
            .map(|s| {
                let (line, col) = b.char_to_line_col(s.start());
                let indent = b.indent_len(line).min(col);
                let start = b.line_to_char(line);
                Change::new(
                    s.range(),
                    format!("{le}{}", b.slice_to_string(start..start + indent)),
                )
            })
            .collect();
        self.apply(changes, EditKind::Other, carets_after_insert);
    }

    /// Tab: indents the lines when a selection spans lines, otherwise
    /// inserts spaces to the next tab stop (or a tab character).
    pub fn tab(&mut self) {
        let b = &self.buffer;
        if self
            .selections
            .iter()
            .any(|s| b.char_to_line(s.start()) != b.char_to_line(s.end()))
        {
            return self.indent_lines();
        }
        let tab = self.indent.tab_size.max(1);
        let spaces = self.indent.insert_spaces;
        let changes = self
            .selections
            .iter()
            .map(|s| {
                let (line, col) = b.char_to_line_col(s.start());
                let text = if spaces {
                    " ".repeat(tab - b.visual_col(line, col, tab) % tab)
                } else {
                    "\t".into()
                };
                Change::new(s.range(), text)
            })
            .collect();
        self.apply(changes, EditKind::Typing, carets_after_insert);
    }

    pub fn backspace(&mut self) {
        let b = &self.buffer;
        let tab = self.indent.tab_size.max(1);
        let spaces = self.indent.insert_spaces;
        let changes = self
            .selections
            .iter()
            .map(|s| {
                if !s.is_empty() {
                    return Change::delete(s.range());
                }
                let (line, col) = b.char_to_line_col(s.head);
                let start = b.line_to_char(line);
                // In leading spaces: back to the previous tab stop.
                if spaces && col > 0 && b.indent_len(line) >= col {
                    let all_spaces = b.rope().slice(start..s.head).chars().all(|c| c == ' ');
                    if all_spaces {
                        let n = (col - 1) % tab + 1;
                        return Change::delete(s.head - n..s.head);
                    }
                }
                Change::delete(b.prev_grapheme_boundary(s.head)..s.head)
            })
            .collect();
        self.apply(changes, EditKind::Deleting, |cs, before, _| before.map(cs));
    }

    pub fn delete_forward(&mut self) {
        self.delete_with(EditKind::Deleting, |b, pos| {
            pos..b.next_grapheme_boundary(pos)
        });
    }

    /// Ctrl+Backspace.
    pub fn delete_word_left(&mut self) {
        self.delete_with(EditKind::Deleting, |b, pos| {
            motion::word_start_left(b, pos)..pos
        });
    }

    /// Ctrl+Delete.
    pub fn delete_word_right(&mut self) {
        self.delete_with(EditKind::Deleting, |b, pos| {
            pos..motion::word_end_right(b, pos)
        });
    }

    fn delete_with(
        &mut self,
        kind: EditKind,
        range: impl Fn(&Buffer, usize) -> std::ops::Range<usize>,
    ) {
        let b = &self.buffer;
        let changes = self
            .selections
            .iter()
            .map(|s| {
                if s.is_empty() {
                    Change::delete(range(b, s.head))
                } else {
                    Change::delete(s.range())
                }
            })
            .collect();
        self.apply(changes, kind, |cs, before, _| before.map(cs));
    }

    // ----- line operations ----------------------------------------------

    /// Inclusive line ranges covered by the selections, merged. A selection
    /// ending at column 0 of a later line does not include that line.
    fn line_blocks(&self) -> Vec<(usize, usize)> {
        let b = &self.buffer;
        let mut blocks: Vec<(usize, usize)> = self
            .selections
            .iter()
            .map(|s| {
                let l0 = b.char_to_line(s.start());
                let mut l1 = b.char_to_line(s.end());
                if !s.is_empty() && l1 > l0 && s.end() == b.line_to_char(l1) {
                    l1 -= 1;
                }
                (l0, l1)
            })
            .collect();
        blocks.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(blocks.len());
        for (a, z) in blocks {
            match merged.last_mut() {
                Some(last) if a <= last.1 + 1 => last.1 = last.1.max(z),
                _ => merged.push((a, z)),
            }
        }
        merged
    }

    /// Index of the block containing `line`.
    fn block_of(blocks: &[(usize, usize)], line: usize) -> Option<usize> {
        let i = blocks.partition_point(|&(_, z)| z < line);
        (i < blocks.len() && blocks[i].0 <= line).then_some(i)
    }

    /// Alt+Up / Alt+Down.
    ///
    /// Moving a block past the last line (which has no terminator) swaps
    /// terminators: the line that moves up takes the block's last
    /// terminator. Known limitation: if the block's last line is empty, it
    /// becomes an empty last line, and a selection ending there no longer
    /// covers it, so moving back covers one line less.
    pub fn move_lines(&mut self, down: bool) {
        let b = &self.buffer;
        let last = b.len_lines() - 1;
        let blocks = self.line_blocks();
        let mut changes = Vec::new();
        let mut deltas = vec![0isize; blocks.len()];
        for (i, &(a, z)) in blocks.iter().enumerate() {
            if down {
                if z >= last {
                    continue;
                }
                let next = z + 1;
                let ns = b.line_to_char(next);
                let moved = if b.line_terminator_len(next) > 0 {
                    let end = b.line_to_char(next + 1);
                    changes.push(Change::delete(ns..end));
                    b.slice_to_string(ns..end)
                } else {
                    // `next` is the last line: borrow `z`'s terminator.
                    let ze = b.line_end(z);
                    changes.push(Change::delete(ze..b.len_chars()));
                    b.line_text(next) + &b.slice_to_string(ze..ns)
                };
                deltas[i] = moved.chars().count() as isize;
                changes.push(Change::insert(b.line_to_char(a), moved));
            } else {
                if a == 0 {
                    continue;
                }
                let ps = b.line_to_char(a - 1);
                let bs = b.line_to_char(a);
                changes.push(Change::delete(ps..bs));
                if b.line_terminator_len(z) > 0 {
                    changes.push(Change::insert(
                        b.line_to_char(z + 1),
                        b.slice_to_string(ps..bs),
                    ));
                } else {
                    let term = b.slice_to_string(b.line_end(a - 1)..bs);
                    changes.push(Change::insert(b.len_chars(), term + &b.line_text(a - 1)));
                }
                deltas[i] = -((bs - ps) as isize);
            }
        }
        let after = self.selections.transform(|s| {
            let d = Self::block_of(&blocks, b.char_to_line(s.start()))
                .map(|i| deltas[i])
                .unwrap_or(0);
            let shift = |p: usize| (p as isize + d) as usize;
            Selection {
                anchor: shift(s.anchor),
                head: shift(s.head),
                goal: s.goal,
            }
        });
        let lines = b.len_lines();
        self.apply_line_op(changes, lines, move |_, _, _| after);
    }

    /// Shift+Alt+Up / Shift+Alt+Down: duplicate the lines. Down moves the
    /// selections to the copy below; up keeps them on the copy above.
    pub fn copy_lines(&mut self, down: bool) {
        let b = &self.buffer;
        let le = self.line_ending.as_str();
        let blocks = self.line_blocks();
        let mut changes = Vec::new();
        let mut shift_before = vec![0usize; blocks.len()];
        let mut own = vec![0usize; blocks.len()];
        let mut offset = 0;
        for (i, &(a, z)) in blocks.iter().enumerate() {
            let start = b.line_to_char(a);
            let (text, at) = if b.line_terminator_len(z) > 0 {
                let end = b.line_to_char(z + 1);
                let t = b.slice_to_string(start..end);
                (t, if down { end } else { start })
            } else if down {
                (
                    format!("{le}{}", b.slice_to_string(start..b.len_chars())),
                    b.len_chars(),
                )
            } else {
                (
                    format!("{}{le}", b.slice_to_string(start..b.len_chars())),
                    start,
                )
            };
            let n = text.chars().count();
            shift_before[i] = offset;
            own[i] = if down { n } else { 0 };
            offset += n;
            changes.push(Change::insert(at, text));
        }
        let after = self.selections.transform(|s| {
            let i = Self::block_of(&blocks, b.char_to_line(s.start())).unwrap_or(0);
            let d = shift_before[i] + own[i];
            Selection {
                anchor: s.anchor + d,
                head: s.head + d,
                goal: s.goal,
            }
        });
        let lines = b.len_lines() + blocks.iter().map(|(a, z)| z - a + 1).sum::<usize>();
        self.apply_line_op(changes, lines, move |_, _, _| after);
    }

    /// Ctrl+Shift+K.
    pub fn delete_lines(&mut self) {
        let b = &self.buffer;
        let changes = self
            .line_blocks()
            .into_iter()
            .map(|(a, z)| {
                if b.line_terminator_len(z) > 0 {
                    Change::delete(b.line_to_char(a)..b.line_to_char(z + 1))
                } else if a > 0 {
                    Change::delete(b.line_end(a - 1)..b.len_chars())
                } else {
                    Change::delete(0..b.len_chars())
                }
            })
            .collect();
        self.apply(changes, EditKind::Other, |cs, before, _| {
            before.transform(|s| Selection::caret(cs.map(s.start(), Assoc::Before)))
        });
    }

    fn block_lines(&self) -> Vec<usize> {
        self.line_blocks()
            .into_iter()
            .flat_map(|(a, z)| a..=z)
            .collect()
    }

    /// Ctrl+]: indents every selected line (blank lines are skipped when
    /// more than one line is selected).
    pub fn indent_lines(&mut self) {
        let b = &self.buffer;
        let unit = self.indent.unit();
        let lines = self.block_lines();
        let multi = lines.len() > 1;
        let changes = lines
            .into_iter()
            .filter(|&l| !(multi && b.line_len(l) == 0))
            .map(|l| Change::insert(b.line_to_char(l), unit.clone()))
            .collect();
        self.apply(changes, EditKind::Other, |cs, before, _| before.map(cs));
    }

    /// Ctrl+[ / Shift+Tab: removes one level of indentation (a tab, or up
    /// to `tab_size` spaces).
    pub fn outdent_lines(&mut self) {
        let b = &self.buffer;
        let tab = self.indent.tab_size.max(1);
        let changes = self
            .block_lines()
            .into_iter()
            .filter_map(|l| {
                let start = b.line_to_char(l);
                let mut chars = b.rope().line(l).chars();
                let n = match chars.next() {
                    Some('\t') => 1,
                    Some(' ') => 1 + chars.take(tab - 1).take_while(|c| *c == ' ').count(),
                    _ => 0,
                };
                (n > 0).then(|| Change::delete(start..start + n))
            })
            .collect();
        self.apply(changes, EditKind::Other, |cs, before, _| before.map(cs));
    }

    /// Ctrl+/: comments the selected lines with `prefix` (e.g. `//`), or
    /// uncomments them if every non-blank line is already commented.
    pub fn toggle_line_comment(&mut self, prefix: &str) {
        let b = &self.buffer;
        let lines: Vec<usize> = self
            .block_lines()
            .into_iter()
            .filter(|&l| b.indent_len(l) < b.line_len(l))
            .collect();
        if lines.is_empty() || prefix.is_empty() {
            return;
        }
        let after_indent = |l: usize| {
            let s = b.line_to_char(l) + b.indent_len(l);
            (s, b.slice_to_string(s..b.line_end(l)))
        };
        let commented = lines.iter().all(|&l| after_indent(l).1.starts_with(prefix));
        let plen = prefix.chars().count();
        let changes: Vec<Change> = if commented {
            lines
                .iter()
                .map(|&l| {
                    let (s, rest) = after_indent(l);
                    let extra = usize::from(rest[prefix.len()..].starts_with(' '));
                    Change::delete(s..s + plen + extra)
                })
                .collect()
        } else {
            let min_indent = lines.iter().map(|&l| b.indent_len(l)).min().unwrap_or(0);
            lines
                .iter()
                .map(|&l| Change::insert(b.line_to_char(l) + min_indent, format!("{prefix} ")))
                .collect()
        };
        self.apply(changes, EditKind::Other, |cs, before, _| before.map(cs));
    }

    /// Ctrl+Enter: a new line below each caret's line, with its indentation.
    pub fn insert_line_below(&mut self) {
        self.insert_line(false);
    }

    /// Ctrl+Shift+Enter: a new line above each caret's line.
    pub fn insert_line_above(&mut self) {
        self.insert_line(true);
    }

    fn insert_line(&mut self, above: bool) {
        let b = &self.buffer;
        let le = self.line_ending.as_str();
        let lines: BTreeSet<usize> = self
            .selections
            .iter()
            .map(|s| b.char_to_line(s.head))
            .collect();
        let mut targets = Vec::new();
        let changes = lines
            .into_iter()
            .map(|l| {
                let start = b.line_to_char(l);
                let indent = b.slice_to_string(start..start + b.indent_len(l));
                let n = indent.chars().count();
                if above {
                    targets.push((start, n));
                    Change::insert(start, format!("{indent}{le}"))
                } else {
                    targets.push((b.line_end(l), 0));
                    Change::insert(b.line_end(l), format!("{le}{indent}"))
                }
            })
            .collect();
        self.apply(changes, EditKind::Other, move |cs, _, _| {
            let carets = targets
                .iter()
                .map(|&(p, n)| {
                    Selection::caret(if above {
                        cs.map(p, Assoc::Before) + n
                    } else {
                        cs.map(p, Assoc::After)
                    })
                })
                .collect();
            Selections::new(carets, 0)
        });
    }

    /// Applies `changes` (char ranges in the current text) as one undoable
    /// edit, mapping the selections through it (replace, replace all).
    pub fn edit(&mut self, changes: Vec<Change>) {
        self.apply(changes, EditKind::Other, |cs, before, _| before.map(cs));
    }

    /// Replaces `range` and selects the new text (find widget "Replace").
    pub fn replace_range_select(&mut self, range: std::ops::Range<usize>, text: &str) {
        let start = range.start;
        let n = text.chars().count();
        self.apply(
            vec![Change::new(range, text)],
            EditKind::Other,
            move |_, _, _| Selections::single(Selection::new(start, start + n)),
        );
    }

    // ----- history ---------------------------------------------------------

    pub fn undo(&mut self) -> bool {
        let r = self.history.undo(&mut self.buffer);
        self.restore(r)
    }

    pub fn redo(&mut self) -> bool {
        let r = self.history.redo(&mut self.buffer);
        self.restore(r)
    }

    /// Previous state in time, across branches.
    pub fn earlier(&mut self) -> bool {
        let r = self.history.earlier(&mut self.buffer);
        self.restore(r)
    }

    /// Next state in time, across branches.
    pub fn later(&mut self) -> bool {
        let r = self.history.later(&mut self.buffer);
        self.restore(r)
    }

    /// Ends the current typing group (e.g. on focus loss).
    pub fn break_undo_group(&mut self) {
        self.group_open = false;
    }

    fn restore(&mut self, sels: Option<Selections>) -> bool {
        let Some(sels) = sels else { return false };
        self.selections = self.fix(sels);
        self.group_open = false;
        self.revision += 1;
        true
    }

    // ----- internals -------------------------------------------------------

    /// Clamps and snaps selections to grapheme boundaries.
    fn fix(&self, sels: Selections) -> Selections {
        let b = &self.buffer;
        // One pass (one normalisation) for clamping and snapping.
        sels.transform(|s| Selection {
            anchor: b.snap_to_grapheme(s.anchor),
            head: b.snap_to_grapheme(s.head),
            goal: s.goal,
        })
    }

    fn apply(
        &mut self,
        changes: Vec<Change>,
        kind: EditKind,
        after: impl FnOnce(&ChangeSet, &Selections, &Buffer) -> Selections,
    ) {
        self.apply_set(ChangeSet::new(changes), kind, after);
    }

    /// Applies a line operation only if it leaves `expected_lines` lines.
    /// In files mixing lone `\r` and `\n` endings, moving a `\r`-terminated
    /// line in front of a `\n` would fuse them into one `\r\n` break and
    /// silently join lines; such operations are skipped instead.
    fn apply_line_op(
        &mut self,
        changes: Vec<Change>,
        expected_lines: usize,
        after: impl FnOnce(&ChangeSet, &Selections, &Buffer) -> Selections,
    ) {
        let cs = ChangeSet::new(changes);
        let mut probe = self.buffer.clone(); // O(1): ropes share structure
        cs.apply(&mut probe);
        if probe.len_lines() == expected_lines {
            self.apply_set(cs, EditKind::Other, after);
        }
    }

    fn apply_set(
        &mut self,
        cs: ChangeSet,
        kind: EditKind,
        after: impl FnOnce(&ChangeSet, &Selections, &Buffer) -> Selections,
    ) {
        if cs.is_empty() {
            return;
        }
        let before = self.selections.clone();
        let inverse = cs.apply(&mut self.buffer);
        let new = after(&cs, &before, &self.buffer);
        let new = self.fix(new);
        let merge = self.group_open && self.last_kind == kind;
        self.history
            .record(cs, inverse, before, new.clone(), kind, merge);
        self.selections = new;
        self.group_open = kind != EditKind::Other;
        self.last_kind = kind;
        self.revision += 1;
    }
}

/// After replacing each selection, a caret at the end of its new text.
fn carets_after_insert(cs: &ChangeSet, before: &Selections, _: &Buffer) -> Selections {
    before.transform(|s| Selection::caret(cs.map(s.end(), Assoc::After)))
}

fn motion_target(b: &Buffer, s: Selection, motion: Motion, tab: usize) -> (usize, Option<usize>) {
    // Only line-based motions need the line; word and char motions skip it.
    let line_of = || b.char_to_line(s.head);
    let last = b.len_lines() - 1;
    let vertical = |target: Option<usize>, edge: usize| {
        let line = line_of();
        let col = s.head - b.line_to_char(line);
        let goal = s.goal.unwrap_or_else(|| b.visual_col(line, col, tab));
        match target {
            Some(t) => {
                let p = b.line_to_char(t) + b.col_for_visual(t, goal, tab);
                (b.snap_to_grapheme(p), Some(goal))
            }
            None => (edge, None),
        }
    };
    match motion {
        Motion::Left => (b.prev_grapheme_boundary(s.head), None),
        Motion::Right => (b.next_grapheme_boundary(s.head), None),
        Motion::WordLeft => (motion::word_start_left(b, s.head), None),
        Motion::WordRight => (motion::word_end_right(b, s.head), None),
        Motion::LineStart => {
            let line = line_of();
            let start = b.line_to_char(line);
            let first = start + b.indent_len(line).min(b.line_len(line));
            (if s.head == first { start } else { first }, None)
        }
        Motion::LineEnd => (b.line_end(line_of()), None),
        Motion::BufferStart => (0, None),
        Motion::BufferEnd => (b.len_chars(), None),
        Motion::Up => vertical(line_of().checked_sub(1), 0),
        Motion::Down => {
            let line = line_of();
            vertical((line < last).then_some(line + 1), b.len_chars())
        }
        Motion::PageUp(n) => {
            let line = line_of();
            vertical((line > 0).then(|| line.saturating_sub(n.max(1))), 0)
        }
        Motion::PageDown(n) => {
            let line = line_of();
            vertical(
                (line < last).then(|| (line + n.max(1)).min(last)),
                b.len_chars(),
            )
        }
    }
}
