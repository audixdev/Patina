//! Accessibility for the editor (AccessKit).
//!
//! # Design: a moving window over the whole document
//!
//! The editor is a `MultilineTextInput` whose text is a sequence of
//! `TextRun` children. Exposing every line of a large file is not possible
//! (a 100 MB file has millions of lines and the tree is rebuilt on every
//! change), and exposing only the visible lines breaks reading by caret:
//! a screen reader moving line by line would hit the end of the text at
//! the bottom of the viewport.
//!
//! So the editor exposes a **window of [`WINDOW_LINES`] lines centred on
//! the primary caret**, widened to include the visible lines when they are
//! close by. The window moves with the caret, so caret navigation (arrow
//! keys, Orca's say-all, which moves the caret as it reads) always has
//! text before and after it; jumps (Ctrl+End, go to line) land in a fresh
//! window. The text selection is reported for the primary selection when
//! both ends are inside the window.
//!
//! Runs follow AccessKit's model:
//! - one run per display row (soft-wrapped lines give several visual
//!   lines); a row longer than [`MAX_RUN_CHARS`] is split into runs linked
//!   with `next_on_line`/`previous_on_line`, because word starts are `u8`
//!   indices;
//! - the last run of a line ends with `\n` (a paragraph end), except on the
//!   buffer's last line; CR LF counts as that one character;
//! - character positions and widths come from the monospace grid (tabs
//!   expanded), relative to the run's bounds, so caret and character
//!   extents are available to magnifiers;
//! - word starts from Unicode word boundaries.
//!
//! Lines are cut at [`crate::layout::MAX_RENDER_CHARS`] here as on screen.
//! Assistive technologies can set the selection (`SetTextSelection`),
//! which moves the carets.
//!
//! Node ids of runs: `(line mod 2^20) << 12 | run index`, unique inside any
//! window. Verified with unit tests; Orca verification is M10.

use crate::layout::LineLayout;
use crate::view::EditorView;
use patina_text::{Selection, Selections};
use patina_ui::A11yCx;
use patina_ui::accesskit::{Action, ActionData, Node, Role, TextPosition, TextSelection};
use patina_ui::geom::Rect;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Lines exposed around the primary caret.
pub const WINDOW_LINES: usize = 400;
/// Characters per text run at most (AccessKit word starts are `u8`).
pub const MAX_RUN_CHARS: usize = 200;

/// One text run: chars `start..end` of `line` (row `row` of the line).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunInfo {
    pub line: usize,
    pub row: usize,
    pub index: usize,
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// Ends with the line's `\n` (paragraph end).
    pub newline: bool,
    /// Continues on the same visual line in the next run.
    pub continues: bool,
}

pub(crate) fn item_of(line: usize, index: usize) -> u32 {
    (((line & 0xF_FFFF) as u32) << 12) | (index as u32 & 0xFFF)
}

fn split_item(item: u32) -> (usize, usize) {
    ((item >> 12) as usize, (item & 0xFFF) as usize)
}

/// The runs of one line.
pub(crate) fn runs_of_line(v: &EditorView, line: usize) -> Vec<RunInfo> {
    let b = v.editor().buffer();
    let text = b.line_text(line);
    let l = LineLayout::new(&text, v.wrap_cols(), v.tab());
    let last_line = line + 1 == b.len_lines();
    let mut out = Vec::new();
    // Char index → byte offset in `text` for slicing.
    let byte = |c: usize| {
        text.char_indices()
            .nth(c)
            .map(|(i, _)| i)
            .unwrap_or(text.len())
    };
    for r in 0..l.row_count() {
        let rc = l.row_chars(r);
        let (b0, b1) = (byte(rc.start), byte(rc.end));
        let row_text = &text[b0..b1];
        // Split at grapheme boundaries into runs of at most MAX_RUN_CHARS.
        let mut start = rc.start;
        let mut chunk = String::new();
        let mut n = 0;
        let mut runs_in_row = Vec::new();
        for g in row_text.graphemes(true) {
            let k = g.chars().count();
            if n + k > MAX_RUN_CHARS && n > 0 {
                runs_in_row.push((start, start + n, std::mem::take(&mut chunk)));
                start += n;
                n = 0;
            }
            chunk.push_str(g);
            n += k;
        }
        runs_in_row.push((start, start + n, chunk));
        let last_row = r + 1 == l.row_count();
        let count = runs_in_row.len();
        for (i, (s, e, t)) in runs_in_row.into_iter().enumerate() {
            let newline = last_row && i + 1 == count && !last_line;
            out.push(RunInfo {
                line,
                row: r,
                index: out.len(),
                start: s,
                end: e,
                text: if newline { format!("{t}\n") } else { t },
                newline,
                continues: i + 1 < count,
            });
        }
    }
    out
}

/// The lines to expose: around the caret, widened to the visible lines
/// when they are near.
fn window(v: &EditorView, visible: (usize, usize)) -> (usize, usize) {
    let b = v.editor().buffer();
    let lines = b.len_lines();
    let caret = b.char_to_line(v.editor().primary().head);
    let half = WINDOW_LINES / 2;
    let mut lo = caret.saturating_sub(half);
    let mut hi = (caret + half).min(lines);
    let (vl, vh) = visible;
    if vl.min(lo) + 2 * WINDOW_LINES >= vh.max(hi) {
        lo = lo.min(vl);
        hi = hi.max(vh).min(lines);
    }
    (lo, hi)
}

/// Where a buffer position is in the exposed runs.
fn position(v: &EditorView, runs: &[RunInfo], pos: usize, cx: &A11yCx) -> Option<TextPosition> {
    let b = v.editor().buffer();
    let (line, col) = b.char_to_line_col(pos.min(b.len_chars()));
    let of_line: Vec<&RunInfo> = runs.iter().filter(|r| r.line == line).collect();
    let last = of_line.last()?;
    let run = of_line
        .iter()
        .find(|r| col >= r.start && col < r.end)
        .copied()
        .unwrap_or(last);
    let index = col.saturating_sub(run.start).min(run.end - run.start);
    Some(TextPosition {
        node: cx.child_id(item_of(run.line, run.index)),
        character_index: index,
    })
}

pub(crate) fn build(v: &EditorView, cx: &mut A11yCx) {
    let m = *v.metrics();
    let rect = cx.rect();
    let b = v.editor().buffer();
    let lines = b.len_lines();
    let wrap = v.wrap_map();
    let first_row = (v.scroll_y() / m.lh).floor().max(0.0) as u64;
    let last_row = first_row + (m.view_h / m.lh).ceil() as u64;
    let visible = (
        wrap.row_to_line(first_row, lines).0,
        (wrap.row_to_line(last_row, lines).0 + 1).min(lines),
    );
    let (lo, hi) = window(v, visible);
    v.a11y_window.set((lo, hi));

    let label = v.label().to_owned();
    {
        let n = cx.node();
        n.set_label(label);
        n.add_action(Action::SetTextSelection);
    }
    let text_left = rect.x + m.text_x - v.scroll_x();
    let mut all = Vec::new();
    for line in lo..hi {
        let runs = runs_of_line(v, line);
        let text = b.line_text(line);
        let layout = LineLayout::new(&text, v.wrap_cols(), v.tab());
        let line_row = wrap.line_to_row(line);
        for (k, run) in runs.iter().enumerate() {
            let mut node = Node::new(Role::TextRun);
            node.set_value(run.text.as_str());
            node.set_character_lengths(
                run.text
                    .chars()
                    .map(|c| c.len_utf8() as u8)
                    .collect::<Vec<_>>(),
            );
            // Grid positions relative to the run's start.
            let row_start = layout.byte_of(layout.row_chars(run.row).start);
            let grid = |c: usize| layout.display[row_start..layout.byte_of(c)].width() as f32;
            let x0 = grid(run.start);
            let mut pos = Vec::with_capacity(run.end - run.start + 1);
            let mut widths = Vec::with_capacity(run.end - run.start + 1);
            for c in run.start..run.end {
                pos.push((grid(c) - x0) * m.char_w);
                widths.push((grid(c + 1) - grid(c)) * m.char_w);
            }
            let run_w = (grid(run.end) - x0) * m.char_w;
            if run.newline {
                pos.push(run_w);
                widths.push(m.char_w * 0.6);
            }
            node.set_character_positions(pos);
            node.set_character_widths(widths);
            let mut starts = Vec::new();
            let mut ci = 0usize;
            for w in run.text.split_word_bounds() {
                if w.chars().any(char::is_alphanumeric) {
                    starts.push(ci as u8);
                }
                ci += w.chars().count();
            }
            node.set_word_starts(starts);
            let y = rect.y + (line_row + run.row as u64) as f32 * m.lh - v.scroll_y();
            let bounds = Rect::new(text_left + x0 * m.char_w, y, run_w.max(1.0), m.lh);
            node.set_bounds(cx.bounds(bounds));
            if k > 0 && runs[k - 1].continues {
                node.set_previous_on_line(cx.child_id(item_of(line, k - 1)));
            }
            if run.continues {
                node.set_next_on_line(cx.child_id(item_of(line, k + 1)));
            }
            cx.push_child(item_of(line, k), node);
        }
        all.extend(runs);
    }
    let p = v.editor().primary();
    if let (Some(anchor), Some(focus)) = (
        position(v, &all, p.anchor, cx),
        position(v, &all, p.head, cx),
    ) {
        cx.node()
            .set_text_selection(TextSelection { anchor, focus });
    }
}

/// A buffer position for an AccessKit text position in the current window.
fn buffer_pos(v: &EditorView, p: &TextPosition) -> Option<usize> {
    let item = patina_ui::a11y_virtual_item(p.node)?;
    let (line_bits, index) = split_item(item);
    let (lo, hi) = v.a11y_window.get();
    let line = (lo..hi).find(|l| l & 0xF_FFFF == line_bits)?;
    let run = runs_of_line(v, line).into_iter().nth(index)?;
    let col = (run.start + p.character_index).min(run.end);
    let b = v.editor().buffer();
    Some(b.snap_to_grapheme(b.line_to_char(line) + col))
}

impl EditorView {
    /// Handles an assistive-technology action. Returns whether handled.
    pub(crate) fn a11y_action(&mut self, action: Action, data: Option<&ActionData>) -> bool {
        match (action, data) {
            (Action::SetTextSelection, Some(ActionData::SetTextSelection(sel))) => {
                let (Some(a), Some(h)) =
                    (buffer_pos(self, &sel.anchor), buffer_pos(self, &sel.focus))
                else {
                    return false;
                };
                self.editor_mut()
                    .set_selections(Selections::single(Selection::new(a, h)));
                self.request_reveal();
                true
            }
            _ => false,
        }
    }
}
