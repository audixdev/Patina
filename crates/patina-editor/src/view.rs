//! [`EditorView`]: the editor widget.

use crate::command::{Command, Move, default_binding};
use crate::layout::{LineLayout, MAX_WRAP_BYTES, WrapMap};
use patina_text::{Editor, Selection, Selections};
use patina_ui::event::{Event, ImeEvent, Modifiers, PointerButton, ScrollPhase};
use patina_ui::geom::{Point, Rect};
use patina_ui::theme::{FontRole, Theme};
use patina_ui::widgets::{SCROLLBAR_W, ScrollbarDrag, paint_hscrollbar, paint_scrollbar};
use patina_ui::{
    A11yCx, ActionKind, Clipboard, ClipboardKind, CursorIcon, EventCx, PaintCx, Scroller,
    TextMeasure, TextStyle, Widget,
};
use std::collections::BTreeSet;
use std::ops::Range;
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

/// The primary selection is only offered up to this many chars (copying a
/// select-all of a huge file on every selection change would stall).
const MAX_PRIMARY_CHARS: usize = 4 * 1024 * 1024;
const CARET_W: f32 = 2.0;

/// Geometry derived from the theme, the font and the widget size. Offsets
/// are relative to the widget's rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Metrics {
    pub style: TextStyle,
    pub lh: f32,
    pub char_w: f32,
    pub gutter_w: f32,
    /// Start of the text area (gutter plus padding).
    pub text_x: f32,
    pub text_w: f32,
    pub view_h: f32,
}

impl Metrics {
    fn new(theme: &Theme) -> Self {
        let style = TextStyle::from_step(FontRole::Mono, theme.type_scale.code);
        Self {
            style,
            lh: style.line_height,
            char_w: style.size * 0.6,
            gutter_w: 0.0,
            text_x: 0.0,
            text_w: 0.0,
            view_h: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum DragKind {
    Chars,
    /// The word double-clicked first.
    Words(Range<usize>),
    /// The line triple-clicked (or the gutter line) first.
    Lines(usize),
    /// Box selection from (line, visual column).
    Column(usize, usize),
    /// Middle button: a click pastes the primary selection, a drag selects
    /// a box.
    Middle {
        start: Point,
        anchor: (usize, usize),
        moved: bool,
    },
}

#[derive(Clone, Debug)]
struct Drag {
    kind: DragKind,
    anchor: usize,
    /// Selections kept while dragging a new one (Alt+drag).
    keep: Vec<Selection>,
    pointer: Point,
}

/// What a hit test found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hit {
    pos: usize,
    line: usize,
    /// Visual column (tabs expanded, not clamped to the line) for box
    /// selection.
    vcol: usize,
}

/// One painted row.
struct Row {
    line: usize,
    sub: usize,
    y: f32,
}

/// The editor widget: a [`patina_text::Editor`] with rendering, scrolling,
/// mouse and keyboard input, IME, clipboard and accessibility.
///
/// Emits [`ActionKind::TextChanged`] after edits and
/// [`ActionKind::CaretMoved`] when only the selection moved.
pub struct EditorView {
    editor: Editor,
    m: Metrics,
    wrap_on: bool,
    wrap: WrapMap,
    sy: Scroller,
    sx: Scroller,
    /// Widest row painted so far (horizontal scroll range).
    max_row_w: f32,
    drag: Option<Drag>,
    preedit: Option<(String, Option<(usize, usize)>)>,
    /// What our last copy put on the clipboard, and whether it was whole
    /// lines (copied from empty selections).
    last_copy: Option<(String, bool)>,
    reveal: bool,
    /// Direction of the last vertical scroll (for shaping ahead).
    scroll_dir: f32,
    /// `editor.selectionClipboard`: offer selections as the primary
    /// selection, paste it on middle click.
    pub selection_clipboard: bool,
    /// Line comment prefix for Ctrl+/ (set from the language; M7).
    pub comment_prefix: Option<String>,
    /// Handle shortcuts with the built-in VS Code Linux keymap
    /// ([`crate::default_binding`]). The workbench turns this off and sends
    /// [`Event::Command`]s from its keybinding engine instead; typing and
    /// Enter are always handled here.
    pub builtin_keymap: bool,
    /// Dragging a scrollbar thumb.
    bar_drag: Option<ScrollbarDrag>,
    label: String,
    /// Lines exposed to accessibility (see `a11y.rs`).
    pub(crate) a11y_window: std::cell::Cell<(usize, usize)>,
    /// Lines shaped ahead by the last paint (for tests and stats).
    pub prefetched: usize,
    /// Find matches to highlight (sorted char ranges) and the current one.
    find_matches: Vec<std::ops::Range<usize>>,
    find_current: Option<usize>,
}

impl EditorView {
    pub fn new(editor: Editor) -> Self {
        Self {
            editor,
            m: Metrics::new(&Theme::default()),
            wrap_on: false,
            wrap: WrapMap::default(),
            sy: Scroller::default(),
            sx: Scroller::default(),
            max_row_w: 0.0,
            drag: None,
            preedit: None,
            last_copy: None,
            reveal: false,
            scroll_dir: 1.0,
            selection_clipboard: cfg!(target_os = "linux"),
            comment_prefix: None,
            builtin_keymap: true,
            bar_drag: None,
            label: "Editor".into(),
            a11y_window: std::cell::Cell::new((0, 0)),
            prefetched: 0,
            find_matches: Vec::new(),
            find_current: None,
        }
    }

    /// Highlights find matches (sorted, non-overlapping char ranges);
    /// `current` indexes the one shown stronger.
    pub fn set_find_matches(
        &mut self,
        matches: Vec<std::ops::Range<usize>>,
        current: Option<usize>,
    ) {
        self.find_current = current.filter(|&c| c < matches.len());
        self.find_matches = matches;
    }

    pub fn find_matches(&self) -> &[std::ops::Range<usize>] {
        &self.find_matches
    }

    pub fn find_current(&self) -> Option<usize> {
        self.find_current
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Mutable access to the model. Call [`patina_ui::Ui::request_paint`]
    /// afterwards; line changes are picked up at the next event or paint.
    pub fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }

    /// Replaces the document (e.g. after loading a file).
    pub fn set_editor(&mut self, editor: Editor) {
        self.editor = editor;
        self.editor.take_line_edits();
        self.wrap = WrapMap::default();
        self.sy.scroll_to(0.0);
        self.sx.scroll_to(0.0);
        self.max_row_w = 0.0;
        self.drag = None;
        self.preedit = None;
    }

    /// Accessible name (e.g. the file name).
    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// Changes `editor.tabSize` / `editor.insertSpaces` for this document.
    pub fn set_indent(&mut self, indent: patina_text::IndentStyle) {
        if self.editor.indent != indent {
            self.editor.indent = indent;
            // Tab stops change row widths: rebuild the wrap map.
            self.wrap = WrapMap::default();
        }
    }

    pub fn word_wrap(&self) -> bool {
        self.wrap_on
    }

    pub fn set_word_wrap(&mut self, on: bool) {
        self.wrap_on = on;
        if !on {
            self.wrap = WrapMap::default();
        }
        self.sx.scroll_to(0.0);
    }

    pub fn scroll_y(&self) -> f32 {
        self.sy.offset()
    }

    pub fn max_scroll_y(&self) -> f32 {
        self.sy.max()
    }

    pub fn scroll_x(&self) -> f32 {
        self.sx.offset()
    }

    /// Height of the text area at the last layout.
    pub fn viewport_height(&self) -> f32 {
        self.m.view_h
    }

    pub fn preedit(&self) -> Option<&str> {
        self.preedit.as_ref().map(|p| p.0.as_str())
    }

    /// Scroll the primary caret into view at the next event or paint.
    pub fn request_reveal(&mut self) {
        self.reveal = true;
    }

    pub(crate) fn metrics(&self) -> &Metrics {
        &self.m
    }

    pub(crate) fn wrap_map(&self) -> &WrapMap {
        &self.wrap
    }

    pub(crate) fn wrap_cols(&self) -> usize {
        self.wrap.cols()
    }

    pub(crate) fn tab(&self) -> usize {
        self.editor.indent.tab_size.max(1)
    }

    // ----- geometry -------------------------------------------------------

    /// Brings metrics, the wrap map and scroll ranges up to date.
    fn prepare(&mut self, text: &mut dyn TextMeasure, theme: &Theme, rect: Rect) {
        let mut m = Metrics::new(theme);
        m.char_w = text.width("0000000000", &m.style) / 10.0;
        if m.char_w <= 0.0 {
            m.char_w = m.style.size * 0.6;
        }
        let digits = self.editor.buffer().len_lines().to_string().len().max(3);
        m.gutter_w = digits as f32 * m.char_w + 2.0 * theme.spacing.lg;
        m.text_x = m.gutter_w + theme.spacing.md;
        m.text_w = (rect.w - m.text_x - SCROLLBAR_W).max(m.char_w);
        m.view_h = rect.h.max(m.lh);
        self.m = m;

        let edits = self.editor.take_line_edits();
        let tab = self.tab();
        let want = if self.wrap_on && self.editor.buffer().len_bytes() <= MAX_WRAP_BYTES {
            ((m.text_w - CARET_W) / m.char_w).floor().max(1.0) as usize
        } else {
            0
        };
        if want != self.wrap.cols() {
            self.wrap.rebuild(self.editor.buffer(), want, tab);
        } else {
            self.wrap.apply(&edits, self.editor.buffer());
        }

        let lines = self.editor.buffer().len_lines();
        let rows = self.wrap.total_rows(lines);
        // Scrolling past the end until the last line is at the top.
        self.sy.set_max(rows.saturating_sub(1) as f32 * m.lh);
        let max_x = if self.wrap.is_on() {
            0.0
        } else {
            (self.max_row_w + m.char_w * 2.0 - m.text_w).max(0.0)
        };
        self.sx.set_max(max_x);
        if self.reveal {
            self.reveal = false;
            self.reveal_primary(text);
        }
    }

    fn layout_line(&self, line: usize) -> LineLayout {
        LineLayout::new(
            &self.editor.buffer().line_text(line),
            self.wrap_cols(),
            self.tab(),
        )
    }

    /// `(line, layout, row in line, column)` of a char position.
    fn locate(&self, pos: usize) -> (usize, LineLayout, usize, usize) {
        let b = self.editor.buffer();
        let (line, col) = b.char_to_line_col(pos.min(b.len_chars()));
        let l = self.layout_line(line);
        let r = l.row_of(col);
        (line, l, r, col)
    }

    /// x of char `col` in row `r` of `l`, relative to the text area start.
    fn x_of(&self, text: &mut dyn TextMeasure, l: &LineLayout, r: usize, col: usize) -> f32 {
        text.x_for_index(l.row_text(r), &self.m.style, l.byte_in_row(r, col))
    }

    fn reveal_primary(&mut self, text: &mut dyn TextMeasure) {
        let head = self.editor.primary().head;
        let (line, l, r, col) = self.locate(head);
        let lh = self.m.lh;
        let top = (self.wrap.line_to_row(line) + r as u64) as f32 * lh;
        self.sy.ensure_visible(top, top + lh, self.m.view_h);
        if !self.wrap.is_on() {
            let x = self.x_of(text, &l, r, col);
            self.max_row_w = self.max_row_w.max(x + CARET_W);
            self.sx
                .set_max((self.max_row_w + self.m.char_w * 2.0 - self.m.text_w).max(0.0));
            let margin = self.m.char_w * 4.0;
            self.sx
                .ensure_visible((x - margin).max(0.0), x + CARET_W + margin, self.m.text_w);
        }
    }

    fn hit(&self, text: &mut dyn TextMeasure, rect: Rect, p: Point) -> Hit {
        let b = self.editor.buffer();
        let lines = b.len_lines();
        let y = p.y - rect.y + self.sy.offset();
        let total = self.wrap.total_rows(lines);
        if y >= total as f32 * self.m.lh {
            let pos = b.len_chars();
            let (line, col) = b.char_to_line_col(pos);
            return Hit {
                pos,
                line,
                vcol: b.visual_col(line, col, self.tab()),
            };
        }
        let row = (y / self.m.lh).floor().max(0.0) as u64;
        let (line, sub) = self.wrap.row_to_line(row, lines);
        let l = self.layout_line(line);
        let sub = sub.min(l.row_count() - 1);
        let x = p.x - rect.x - self.m.text_x + self.sx.offset();
        let byte = text.index_for_x(l.row_text(sub), &self.m.style, x);
        let mut col = l.char_at_row_byte(sub, byte);
        // A position at a wrap point shows on the next row; clicking past
        // the end of a wrapped row puts the caret before its last char.
        if sub + 1 < l.row_count() && col >= l.rows[sub + 1] {
            col = l.rows[sub + 1].saturating_sub(1).max(l.rows[sub]);
        }
        let col = col.min(l.chars);
        let start = b.line_to_char(line);
        let pos = b.snap_to_grapheme(start + col);
        let row_vcol = if sub == 0 {
            0
        } else {
            b.visual_col(line, l.rows[sub], self.tab())
        };
        let vcol = row_vcol + (x / self.m.char_w).round().max(0.0) as usize;
        Hit { pos, line, vcol }
    }

    /// Display-grid column of `col` within row `r` (for vertical moves
    /// under soft wrap).
    fn grid_col(l: &LineLayout, r: usize, col: usize) -> usize {
        let start = l.byte_of(l.row_chars(r).start);
        l.display[start..l.byte_of(col)].width()
    }

    fn col_for_grid(l: &LineLayout, r: usize, goal: usize) -> usize {
        let chars = l.row_chars(r);
        let last = if r + 1 < l.row_count() {
            chars.end.saturating_sub(1).max(chars.start)
        } else {
            chars.end.min(l.chars)
        };
        let mut best = chars.start;
        for c in chars.start..=last {
            if Self::grid_col(l, r, c) <= goal {
                best = c;
            } else {
                break;
            }
        }
        best
    }

    /// Up/Down by display rows (soft wrap on). `goal` keeps the grid column.
    fn move_rows(&mut self, down: bool, rows: usize, extend: bool) {
        let lines = self.editor.buffer().len_lines();
        let total = self.wrap.total_rows(lines);
        let moved = {
            let this = &*self;
            let b = this.editor.buffer();
            this.editor.selections().transform(|s| {
                let (line, l, r, col) = this.locate(s.head);
                let goal = s.goal.unwrap_or_else(|| Self::grid_col(&l, r, col));
                let row = this.wrap.line_to_row(line) + r as u64;
                let target = if down {
                    row + rows as u64
                } else {
                    row.saturating_sub(rows as u64)
                };
                let head = if !down && row == 0 {
                    0
                } else if down && target >= total {
                    b.len_chars()
                } else {
                    let (tl, tr) = this.wrap.row_to_line(target, lines);
                    let tlay = this.layout_line(tl);
                    let tr = tr.min(tlay.row_count() - 1);
                    b.snap_to_grapheme(b.line_to_char(tl) + Self::col_for_grid(&tlay, tr, goal))
                };
                Selection {
                    anchor: if extend { s.anchor } else { head },
                    head,
                    goal: Some(goal),
                }
            })
        };
        self.editor.set_selections(moved);
    }

    // ----- commands -------------------------------------------------------

    /// Runs a command. Returns false if it does not apply (so the key
    /// bubbles), e.g. Escape with nothing to collapse.
    pub fn run(&mut self, cmd: &Command, clipboard: &mut dyn Clipboard) -> bool {
        use Command as C;
        let page = ((self.m.view_h / self.m.lh).floor() as usize)
            .saturating_sub(1)
            .max(1);
        let e = &mut self.editor;
        match cmd {
            C::Move(mv, select) => {
                let rowwise = self.wrap.is_on();
                match mv {
                    Move::Up | Move::Down if rowwise => {
                        self.move_rows(*mv == Move::Down, 1, *select)
                    }
                    Move::PageUp | Move::PageDown => {
                        let down = *mv == Move::PageDown;
                        if rowwise {
                            self.move_rows(down, page, *select);
                        } else {
                            self.editor.move_caret(mv.motion(page), *select);
                        }
                        // The view moves by a page too, keeping the caret's
                        // place on screen.
                        let d = page as f32 * self.m.lh;
                        let off = self.sy.offset() + if down { d } else { -d };
                        self.sy.scroll_to(off);
                        self.scroll_dir = if down { 1.0 } else { -1.0 };
                    }
                    _ => e.move_caret(mv.motion(page), *select),
                }
            }
            C::ScrollLine { down } => {
                let d = if *down { self.m.lh } else { -self.m.lh };
                self.sy.scroll_to(self.sy.offset() + d);
                self.scroll_dir = d.signum();
                return true;
            }
            C::AddCaret { down } => e.add_caret_vertical(*down),
            C::SelectAll => e.select_all(),
            C::ExpandLineSelection => {
                // Whole caret lines; again, one more line.
                let b = e.buffer();
                let p = e.primary();
                let start = b.line_to_char(b.char_to_line(p.start()));
                let next = b.char_to_line(p.end()) + 1;
                let end = if next >= b.len_lines() {
                    b.len_chars()
                } else {
                    b.line_to_char(next)
                };
                e.set_selections(Selections::single(Selection::new(start, end)));
            }
            C::Collapse => {
                let s = e.selections();
                if s.len() == 1 && s.primary().is_empty() {
                    return false;
                }
                e.collapse_selections();
            }
            C::Undo => {
                e.undo();
            }
            C::Redo => {
                e.redo();
            }
            C::Copy => {
                self.copy(clipboard);
                return true;
            }
            C::Cut => {
                let whole = self.copy(clipboard);
                if whole {
                    self.editor.delete_lines();
                } else {
                    self.editor.insert("");
                }
            }
            C::Paste => {
                let Some(t) = clipboard.get(ClipboardKind::Clipboard) else {
                    return true;
                };
                match &self.last_copy {
                    Some((ours, true)) if *ours == t => self.editor.paste_lines(&t),
                    _ => self.editor.paste(&t),
                }
            }
            C::Type(t) => e.insert(t),
            C::Newline => e.insert_newline(),
            C::Tab => e.tab(),
            C::Outdent => e.outdent_lines(),
            C::Indent => e.indent_lines(),
            C::Backspace => e.backspace(),
            C::Delete => e.delete_forward(),
            C::DeleteWordLeft => e.delete_word_left(),
            C::DeleteWordRight => e.delete_word_right(),
            C::DeleteLines => e.delete_lines(),
            C::MoveLines { down } => e.move_lines(*down),
            C::CopyLines { down } => e.copy_lines(*down),
            C::InsertLineBelow => e.insert_line_below(),
            C::InsertLineAbove => e.insert_line_above(),
            C::ToggleLineComment => match self.comment_prefix.clone() {
                Some(p) => self.editor.toggle_line_comment(&p),
                None => return true,
            },
            C::ToggleWordWrap => {
                let on = !self.wrap_on;
                self.set_word_wrap(on);
            }
            C::AddNextOccurrence => {
                e.add_next_occurrence();
            }
            C::MoveToNextOccurrence => {
                e.move_to_next_occurrence();
            }
            C::SelectAllOccurrences => {
                e.select_all_occurrences();
            }
        }
        self.reveal = true;
        true
    }

    /// Copies; returns whether whole lines were copied.
    fn copy(&mut self, clipboard: &mut dyn Clipboard) -> bool {
        let whole = self.editor.selections().iter().all(Selection::is_empty);
        let t = self.editor.clipboard_text();
        clipboard.set(ClipboardKind::Clipboard, t.clone());
        self.last_copy = Some((t, whole));
        whole
    }

    /// Offers the primary selection's text to the primary clipboard.
    fn offer_primary(&self, clipboard: &mut dyn Clipboard) {
        let p = self.editor.primary();
        if !self.selection_clipboard || p.is_empty() || p.range().len() > MAX_PRIMARY_CHARS {
            return;
        }
        clipboard.set(ClipboardKind::Primary, self.editor.selected_text());
    }

    // ----- mouse ----------------------------------------------------------

    fn in_gutter(&self, rect: Rect, p: Point) -> bool {
        p.x < rect.x + self.m.gutter_w
    }

    /// The area the horizontal scrollbar spans (the text, not the gutter).
    fn hbar_area(&self, r: Rect) -> Rect {
        Rect::new(
            r.x + self.m.text_x,
            r.y,
            (r.w - self.m.text_x - SCROLLBAR_W).max(0.0),
            r.h,
        )
    }

    /// A press on a scrollbar: jump there and start dragging the thumb.
    fn start_bar_drag(&mut self, r: Rect, pos: Point) -> bool {
        if let Some((d, off)) = ScrollbarDrag::begin(r, true, self.sy.offset(), self.sy.max(), pos)
        {
            self.sy.scroll_to(off);
            self.bar_drag = Some(d);
            return true;
        }
        let area = self.hbar_area(r);
        if let Some((d, off)) =
            ScrollbarDrag::begin(area, false, self.sx.offset(), self.sx.max(), pos)
        {
            self.sx.scroll_to(off);
            self.bar_drag = Some(d);
            return true;
        }
        false
    }

    fn pointer_down(
        &mut self,
        cx: &mut EventCx,
        pos: Point,
        button: PointerButton,
        mods: Modifiers,
        clicks: u8,
    ) -> bool {
        let rect = cx.rect();
        let h = self.hit(cx.text(), rect, pos);
        let gutter = self.in_gutter(rect, pos);
        let tab = self.tab();
        let e = &mut self.editor;
        match button {
            PointerButton::Primary => {}
            PointerButton::Middle => {
                self.drag = Some(Drag {
                    kind: DragKind::Middle {
                        start: pos,
                        anchor: (h.line, h.vcol),
                        moved: false,
                    },
                    anchor: h.pos,
                    keep: Vec::new(),
                    pointer: pos,
                });
                return true;
            }
            _ => return false,
        }
        let mut keep = Vec::new();
        let kind = if gutter {
            if mods.shift {
                let a = e.primary().anchor;
                let al = e.buffer().char_to_line(a);
                Self::select_lines(e, al, h.line, &[]);
                DragKind::Lines(al)
            } else {
                Self::select_lines(e, h.line, h.line, &[]);
                DragKind::Lines(h.line)
            }
        } else {
            match clicks {
                1 if mods.shift && mods.alt => {
                    let p = e.primary().anchor;
                    let b = e.buffer();
                    let (al, ac) = b.char_to_line_col(p);
                    let av = b.visual_col(al, ac, tab);
                    e.column_select_visual((al, av), (h.line, h.vcol));
                    DragKind::Column(al, av)
                }
                1 if mods.shift => {
                    e.extend_to(h.pos);
                    DragKind::Chars
                }
                1 if mods.alt => {
                    keep = e.selections().iter().copied().collect();
                    e.toggle_caret(h.pos);
                    if e.selections().len() < keep.len() {
                        // Alt+click on a caret removed it: no drag.
                        self.reveal = false;
                        return true;
                    }
                    DragKind::Chars
                }
                1 => {
                    e.set_caret(h.pos);
                    DragKind::Chars
                }
                2 => {
                    let r = patina_text::motion::word_range_at(e.buffer(), h.pos);
                    if mods.alt {
                        keep = e.selections().iter().copied().collect();
                        let mut s = e.selections().clone();
                        s.push(Selection::new(r.start, r.end));
                        e.set_selections(s);
                    } else {
                        e.select_word_at(h.pos);
                    }
                    DragKind::Words(r)
                }
                _ => {
                    e.select_line(h.line);
                    DragKind::Lines(h.line)
                }
            }
        };
        let anchor = self.editor.primary().anchor;
        self.drag = Some(Drag {
            kind,
            anchor,
            keep,
            pointer: pos,
        });
        true
    }

    fn select_lines(e: &mut Editor, a: usize, b: usize, keep: &[Selection]) {
        let buf = e.buffer();
        let end_of = |l: usize| {
            if l + 1 >= buf.len_lines() {
                buf.len_chars()
            } else {
                buf.line_to_char(l + 1)
            }
        };
        let sel = if b >= a {
            Selection::new(buf.line_to_char(a), end_of(b))
        } else {
            Selection::new(end_of(a), buf.line_to_char(b))
        };
        Self::set_with_kept(e, sel, keep);
    }

    fn set_with_kept(e: &mut Editor, sel: Selection, keep: &[Selection]) {
        let mut all: Vec<Selection> = keep.to_vec();
        all.push(sel);
        let n = all.len() - 1;
        e.set_selections(Selections::new(all, n));
    }

    fn column_select(&mut self, a: (usize, usize), h: (usize, usize)) {
        self.editor.column_select_visual(a, h);
    }

    fn drag_to(&mut self, text: &mut dyn TextMeasure, rect: Rect, pos: Point) {
        let Some(mut d) = self.drag.take() else {
            return;
        };
        d.pointer = pos;
        let h = self.hit(text, rect, pos);
        let e = &mut self.editor;
        match &mut d.kind {
            DragKind::Chars => {
                let mut s = Selection::new(d.anchor, h.pos);
                s.goal = None;
                Self::set_with_kept(e, s, &d.keep);
            }
            DragKind::Words(origin) => {
                let w = patina_text::motion::word_range_at(e.buffer(), h.pos);
                let s = if h.pos >= origin.start {
                    Selection::new(origin.start, w.end.max(origin.end))
                } else {
                    Selection::new(origin.end, w.start)
                };
                Self::set_with_kept(e, s, &d.keep);
            }
            DragKind::Lines(origin) => {
                Self::select_lines(e, *origin, h.line, &d.keep);
            }
            DragKind::Column(al, av) => {
                let a = (*al, *av);
                self.column_select(a, (h.line, h.vcol));
            }
            DragKind::Middle {
                start,
                anchor,
                moved,
            } => {
                if !*moved && start.distance(pos) > 3.0 {
                    *moved = true;
                }
                if *moved {
                    let a = *anchor;
                    self.column_select(a, (h.line, h.vcol));
                }
            }
        }
        self.drag = Some(d);
    }

    /// Scroll speed while drag-selecting outside the view (px per frame).
    fn autoscroll_delta(&self, rect: Rect, p: Point) -> (f32, f32) {
        let dy = if p.y < rect.y {
            p.y - rect.y
        } else if p.y > rect.bottom() {
            p.y - rect.bottom()
        } else {
            0.0
        };
        let left = rect.x + self.m.text_x;
        let dx = if self.wrap.is_on() {
            0.0
        } else if p.x < left {
            p.x - left
        } else if p.x > rect.right() {
            p.x - rect.right()
        } else {
            0.0
        };
        let speed = |d: f32| (d * 0.25).clamp(-self.m.lh * 3.0, self.m.lh * 3.0);
        (speed(dx), speed(dy))
    }

    fn changed(&mut self, cx: &mut EventCx, rev: u64, sels: &Selections) {
        if self.editor.revision() != rev {
            cx.emit(ActionKind::TextChanged);
        } else if self.editor.selections() != sels {
            cx.emit(ActionKind::CaretMoved);
        }
        cx.request_paint();
    }

    // ----- painting -------------------------------------------------------

    /// Rows visible from the current scroll offset (plus one partly
    /// visible), with their layouts.
    fn visible_rows(&self, rect: Rect) -> (Vec<Row>, Vec<(usize, LineLayout)>) {
        let lh = self.m.lh;
        let lines = self.editor.buffer().len_lines();
        let off = self.sy.offset().round();
        let first = (off / lh).floor() as u64;
        let n = (rect.h / lh).ceil() as usize + 1;
        let (mut line, mut sub) = self.wrap.row_to_line(first, lines);
        let mut y = rect.y + first as f32 * lh - off;
        let mut rows = Vec::with_capacity(n);
        let mut layouts: Vec<(usize, LineLayout)> = Vec::new();
        let total = self.wrap.total_rows(lines);
        if first >= total {
            return (rows, layouts);
        }
        while rows.len() < n && line < lines {
            if layouts.last().map(|l| l.0) != Some(line) {
                layouts.push((line, self.layout_line(line)));
            }
            let count = layouts.last().expect("pushed").1.row_count();
            if sub >= count {
                line += 1;
                sub = 0;
                continue;
            }
            rows.push(Row { line, sub, y });
            y += lh;
            sub += 1;
        }
        (rows, layouts)
    }

    /// Display texts of the rows just past the viewport in the scroll
    /// direction (a page), for shaping ahead.
    fn rows_ahead(&self, rows: &[Row]) -> Vec<String> {
        let lines = self.editor.buffer().len_lines();
        let n = rows.len();
        let mut out = Vec::with_capacity(n * 2);
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
            return out;
        };
        if self.scroll_dir >= 0.0 {
            let mut line = last.line;
            let mut skip = last.sub + 1;
            while out.len() < n && line < lines {
                let l = self.layout_line(line);
                for r in skip..l.row_count() {
                    out.push(l.row_text(r).to_owned());
                }
                skip = 0;
                line += 1;
            }
        } else {
            let mut line = first.line;
            let mut upto = first.sub;
            loop {
                let l = self.layout_line(line);
                for r in (0..upto.min(l.row_count())).rev() {
                    out.push(l.row_text(r).to_owned());
                }
                if out.len() >= n || line == 0 {
                    break;
                }
                line -= 1;
                upto = usize::MAX;
            }
        }
        out.truncate(n);
        out
    }

    fn paint_rows(&mut self, cx: &mut PaintCx, rows: &[Row], layouts: &[(usize, LineLayout)]) {
        let r = cx.rect();
        let theme = cx.theme().clone();
        let c = &theme.colors;
        let m = self.m;
        let focused = cx.is_focused();
        let b = self.editor.buffer();
        let sels = self.editor.selections().as_slice();
        let primary = self.editor.primary();
        let text_left = r.x + m.text_x - self.sx.offset();
        let text_area = Rect::new(r.x + m.gutter_w, r.y, r.w - m.gutter_w, r.h);
        let layout_of = |line: usize| {
            &layouts
                .iter()
                .find(|(l, _)| *l == line)
                .expect("layout for every row")
                .1
        };

        let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
            return;
        };
        let vis_start = b.line_to_char(first.line);
        let vis_end = b.line_end(last.line);
        let i0 = sels.partition_point(|s| s.end() < vis_start);
        let visible_sels: Vec<Selection> = sels[i0..]
            .iter()
            .take_while(|s| s.start() <= vis_end)
            .copied()
            .collect();
        let head_lines: BTreeSet<usize> = visible_sels
            .iter()
            .map(|s| b.char_to_line(s.head))
            .collect();
        let highlight_lines: BTreeSet<usize> = visible_sels
            .iter()
            .filter(|s| s.is_empty())
            .map(|s| b.char_to_line(s.head))
            .collect();

        // Pre-edit text is spliced into the primary caret's row.
        let (p_line, p_col) = b.char_to_line_col(primary.head);
        let pre = self.preedit.clone().filter(|_| focused);

        let mut carets: Vec<Rect> = Vec::new();
        let mut ime_rect = None;
        for row in rows {
            let l = layout_of(row.line);
            let line_start = b.line_to_char(row.line);
            let rc = l.row_chars(row.sub);
            let last_row = row.sub + 1 == l.row_count();
            let (abs0, abs1) = (line_start + rc.start, line_start + rc.end);
            let line_end_abs = line_start + l.chars;
            let mut shown = l.row_text(row.sub).to_owned();
            let mut pre_range = None;
            let mut caret_byte_override = None;
            if let Some((p, cursor)) = &pre
                && row.line == p_line
                && l.row_of(p_col) == row.sub
            {
                let at = l.byte_in_row(row.sub, p_col);
                shown.insert_str(at, p);
                pre_range = Some(at..at + p.len());
                caret_byte_override =
                    Some(at + cursor.map(|c| c.1.min(p.len())).unwrap_or(p.len()));
            }

            let scene_y = row.y;
            if highlight_lines.contains(&row.line) && focused {
                let scene = cx.scene();
                scene.fill(
                    Rect::new(text_area.x, scene_y, text_area.w, m.lh),
                    c.current_line,
                );
            }

            // Find matches (under the selections).
            let m0 = self.find_matches.partition_point(|f| f.end < abs0);
            for (k, f) in self.find_matches[m0..].iter().enumerate() {
                if f.start > line_end_abs {
                    break;
                }
                let a = f.start.max(abs0);
                let z = if last_row {
                    f.end.min(line_end_abs)
                } else {
                    f.end.min(abs1)
                };
                if a >= z && !(last_row && f.end > line_end_abs) {
                    continue;
                }
                let color = if self.find_current == Some(m0 + k) {
                    c.find_match_current
                } else {
                    c.find_match
                };
                let text = cx.text();
                let x0 = text.x_for_index(&shown, &m.style, l.byte_in_row(row.sub, a - line_start));
                let mut x1 =
                    text.x_for_index(&shown, &m.style, l.byte_in_row(row.sub, z - line_start));
                if last_row && f.end > line_end_abs {
                    x1 += m.char_w * 0.6;
                }
                let scene = cx.scene();
                let prev = scene.push_clip(text_area);
                scene.fill(Rect::new(text_left + x0, scene_y, x1 - x0, m.lh), color);
                scene.set_clip(prev);
            }

            // Selections.
            let sel_color = if focused {
                c.selection
            } else {
                c.selection_inactive
            };
            for s in &visible_sels {
                if s.is_empty() || s.end() < abs0 || s.start() > line_end_abs {
                    continue;
                }
                let a = s.start().max(abs0);
                let z = if last_row {
                    s.end().min(line_end_abs)
                } else {
                    s.end().min(abs1)
                };
                if a > z || (a == z && !(last_row && s.end() > line_end_abs)) {
                    continue;
                }
                let text = cx.text();
                let x0 = text.x_for_index(&shown, &m.style, l.byte_in_row(row.sub, a - line_start));
                let mut x1 =
                    text.x_for_index(&shown, &m.style, l.byte_in_row(row.sub, z - line_start));
                if last_row && s.end() > line_end_abs {
                    x1 += m.char_w * 0.6; // the selected line break
                }
                let scene = cx.scene();
                let prev = scene.push_clip(text_area);
                scene.fill(Rect::new(text_left + x0, scene_y, x1 - x0, m.lh), sel_color);
                scene.set_clip(prev);
            }

            // Text.
            let w = cx.text().width(&shown, &m.style);
            self.max_row_w = self.max_row_w.max(w);
            {
                let scene = cx.scene();
                let prev = scene.push_clip(text_area);
                scene.text(Point::new(text_left, scene_y), &shown, m.style, c.text, w);
                scene.set_clip(prev);
            }
            if let Some(pr) = &pre_range {
                let text = cx.text();
                let x0 = text.x_for_index(&shown, &m.style, pr.start);
                let x1 = text.x_for_index(&shown, &m.style, pr.end);
                let scene = cx.scene();
                let prev = scene.push_clip(text_area);
                scene.fill(
                    Rect::new(text_left + x0, scene_y + m.lh - 2.0, x1 - x0, 1.0),
                    c.preedit_underline,
                );
                scene.set_clip(prev);
            }

            // Carets: heads in this row (a head at a wrap point belongs to
            // the next row).
            for s in &visible_sels {
                if s.head < abs0 || s.head > line_end_abs {
                    continue;
                }
                let col = s.head - line_start;
                if l.row_of(col.min(l.drawn_chars())) != row.sub {
                    continue;
                }
                let is_primary = *s == primary;
                let byte = match caret_byte_override {
                    Some(bo) if is_primary => bo,
                    _ => l.byte_in_row(row.sub, col),
                };
                let x = cx.text().x_for_index(&shown, &m.style, byte);
                let rect = Rect::new(text_left + x, scene_y, CARET_W, m.lh);
                if is_primary {
                    ime_rect = Some(rect);
                }
                carets.push(rect);
            }

            // Gutter number.
            if row.sub == 0 {
                let num = (row.line + 1).to_string();
                let text = cx.text();
                let nw = text.width(&num, &m.style);
                let color = if head_lines.contains(&row.line) {
                    c.line_number_active
                } else {
                    c.line_number
                };
                let x = r.x + m.gutter_w - theme.spacing.lg - nw;
                cx.scene()
                    .text(Point::new(x, scene_y), &num, m.style, color, nw);
            }
        }
        if focused {
            let scene = cx.scene();
            let prev = scene.push_clip(text_area);
            for cr in carets {
                scene.fill(cr, c.caret);
            }
            scene.set_clip(prev);
            if let Some(ir) = ime_rect {
                cx.set_ime_area(ir);
            }
        }
    }
}

impl Widget for EditorView {
    fn style(&self, _theme: &Theme) -> patina_ui::taffy::Style {
        patina_ui::taffy::Style {
            flex_grow: 1.0,
            flex_shrink: 1.0,
            min_size: patina_ui::taffy::Size {
                width: patina_ui::taffy::LengthPercentageAuto::length(0.0),
                height: patina_ui::taffy::LengthPercentageAuto::length(0.0),
            },
            ..Default::default()
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text_input(&self) -> bool {
        true
    }

    fn cursor(&self) -> CursorIcon {
        CursorIcon::Text
    }

    fn clips_children(&self) -> bool {
        true
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        let theme = cx.theme().clone();
        let rect = cx.rect();
        self.prepare(cx.text(), &theme, rect);
        let rev = self.editor.revision();
        let before = self.editor.selections().clone();
        let handled = match event {
            Event::FocusGained => {
                cx.request_paint();
                true
            }
            Event::FocusLost => {
                self.preedit = None;
                self.drag = None;
                self.editor.break_undo_group();
                cx.request_paint();
                true
            }
            Event::PointerDown {
                pos,
                button: PointerButton::Primary,
                ..
            } if self.start_bar_drag(rect, *pos) => {
                cx.request_paint();
                true
            }
            Event::PointerMove { pos, .. } if self.bar_drag.is_some() && cx.has_capture() => {
                let d = self.bar_drag.expect("checked");
                if d.is_vertical() {
                    self.sy.scroll_to(d.offset_for(rect, self.sy.max(), *pos));
                } else {
                    let area = self.hbar_area(rect);
                    self.sx.scroll_to(d.offset_for(area, self.sx.max(), *pos));
                }
                cx.request_paint();
                return true;
            }
            Event::PointerUp { .. } if self.bar_drag.is_some() => {
                self.bar_drag = None;
                return true;
            }
            Event::PointerDown {
                pos,
                button,
                modifiers,
                clicks,
            } => {
                let h = self.pointer_down(cx, *pos, *button, *modifiers, *clicks);
                if h {
                    cx.request_focus();
                    self.reveal = true;
                }
                h
            }
            Event::PointerMove { pos, .. } if self.drag.is_some() && cx.has_capture() => {
                self.drag_to(cx.text(), rect, *pos);
                let (dx, dy) = self.autoscroll_delta(rect, *pos);
                if dx != 0.0 || dy != 0.0 {
                    cx.request_anim_frame();
                } else {
                    self.reveal = true;
                }
                true
            }
            Event::PointerUp { pos, button, .. } => {
                let Some(d) = self.drag.take() else {
                    return false;
                };
                match (d.kind, button) {
                    (DragKind::Middle { moved: false, .. }, PointerButton::Middle) => {
                        if self.selection_clipboard
                            && let Some(t) = cx.clipboard().get(ClipboardKind::Primary)
                        {
                            let h = self.hit(cx.text(), rect, *pos);
                            self.editor.set_caret(h.pos);
                            self.editor.paste(&t);
                            self.reveal = true;
                        }
                    }
                    _ => self.offer_primary(cx.clipboard()),
                }
                true
            }
            Event::Wheel {
                dx,
                dy,
                phase,
                modifiers,
                ..
            } => {
                let (mut dx, mut dy) = (*dx, *dy);
                if modifiers.shift && dx == 0.0 {
                    std::mem::swap(&mut dx, &mut dy);
                }
                let reduced = theme.motion.reduced;
                let now = Instant::now();
                let mut anim = false;
                if dy != 0.0 || *phase == ScrollPhase::Ended {
                    anim |= self.sy.wheel(dy, *phase, now, reduced);
                    if dy != 0.0 {
                        self.scroll_dir = dy.signum();
                    }
                }
                if !self.wrap.is_on() && (dx != 0.0 || *phase == ScrollPhase::Ended) {
                    anim |= self.sx.wheel(dx, *phase, now, reduced);
                }
                if anim {
                    cx.request_anim_frame();
                }
                cx.request_paint();
                return true;
            }
            Event::AnimFrame { now } => {
                let mut more = self.sy.tick(*now);
                more |= self.sx.tick(*now);
                if let Some(p) = self.drag.as_ref().map(|d| d.pointer) {
                    let (dx, dy) = self.autoscroll_delta(rect, p);
                    if dx != 0.0 || dy != 0.0 {
                        self.sy.scroll_to(self.sy.offset() + dy);
                        self.sx.scroll_to(self.sx.offset() + dx);
                        self.drag_to(cx.text(), rect, p);
                        more = true;
                    }
                }
                if more {
                    cx.request_anim_frame();
                }
                cx.request_paint();
                true
            }
            Event::Key(k) => {
                if self.preedit.is_some() {
                    return true;
                }
                let Some(cmd) = default_binding(k).filter(|c| {
                    self.builtin_keymap || matches!(c, Command::Type(_) | Command::Newline)
                }) else {
                    return false;
                };
                let handled = self.run(&cmd, cx.clipboard());
                if handled
                    && matches!(cmd, Command::Move(_, true) | Command::SelectAll)
                    && !k.repeat
                {
                    self.offer_primary(cx.clipboard());
                }
                handled
            }
            Event::Ime(ime) => {
                match ime {
                    ImeEvent::Preedit(s, cursor) => {
                        self.preedit = (!s.is_empty()).then(|| (s.clone(), *cursor));
                    }
                    ImeEvent::Commit(s) => {
                        self.preedit = None;
                        self.editor.insert(s);
                        self.reveal = true;
                    }
                    ImeEvent::Disabled => self.preedit = None,
                    ImeEvent::Enabled => {}
                }
                cx.request_paint();
                true
            }
            Event::Command { id, arg } => {
                if self.preedit.is_some() {
                    return true;
                }
                let Some(cmd) = Command::from_id(id, arg.as_deref()) else {
                    return false;
                };
                let handled = self.run(&cmd, cx.clipboard());
                if handled && matches!(cmd, Command::Move(_, true) | Command::SelectAll) {
                    self.offer_primary(cx.clipboard());
                }
                handled
            }
            Event::A11yAction { action, data, .. } => self.a11y_action(*action, data.as_ref()),
            _ => false,
        };
        if handled {
            // Apply line edits and reveal the caret before the next frame.
            self.prepare(cx.text(), &theme, rect);
            self.changed(cx, rev, &before);
        }
        handled
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let theme = cx.theme().clone();
        let r = cx.rect();
        self.prepare(cx.text(), &theme, r);
        let c = &theme.colors;
        {
            let scene = cx.scene();
            scene.fill(r, c.editor_bg);
            scene.fill(Rect::new(r.x, r.y, self.m.gutter_w, r.h), c.gutter_bg);
        }
        let (rows, layouts) = self.visible_rows(r);
        self.paint_rows(cx, &rows, &layouts);
        // Shape the next page in the scroll direction off the UI thread.
        let ahead = self.rows_ahead(&rows);
        self.prefetched = ahead.len();
        if !ahead.is_empty() {
            cx.text().prefetch(&ahead, &self.m.style);
        }
        // The row width may have grown while painting.
        if !self.wrap.is_on() {
            self.sx
                .set_max((self.max_row_w + self.m.char_w * 2.0 - self.m.text_w).max(0.0));
        }
    }

    fn paint_over(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let hover = cx.is_hovered();
        paint_scrollbar(cx, r, self.sy.offset(), self.sy.max(), hover);
        let text_area = self.hbar_area(r);
        paint_hscrollbar(cx, text_area, self.sx.offset(), self.sx.max(), hover);
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::MultilineTextInput
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        crate::a11y::build(self, cx);
    }
}

use patina_ui::accesskit;
