//! `TerminalView`: paints a [`Session`]'s grid and turns input into bytes
//! for the shell.
//!
//! Painting locks the grid once per frame and draws every visible row as
//! colored text runs (split after wide characters so columns stay aligned)
//! over merged background runs. Keys arrive only when the workbench's
//! keybindings did not claim them (see `App::key`); clipboard and scrolling
//! commands arrive as `Event::Command`.
//!
//! Actions: `Activated(0)` when a link was Ctrl+clicked (read it with
//! [`TerminalView::take_link`]), `Dismissed` when a key was pressed in a
//! terminal whose shell has exited.

use crate::input::{KeyModes, encode_key, paste_bytes};
use crate::links::{LinkTarget, link_at};
use crate::session::{GridSize, Session};
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors as TermColors;
use alacritty_terminal::term::{Term, TermMode, point_to_viewport, viewport_to_point};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Processor, Rgb};
use patina_theme::{Color, FontRole, TerminalColors};
use patina_ui::event::{Event, ImeEvent, Modifiers, PointerButton};
use patina_ui::geom::{Point, Rect};
use patina_ui::text::{TextSpan, TextStyle};
use patina_ui::theme::Theme;
use patina_ui::{A11yCx, ActionKind, ClipboardKind, CursorIcon, EventCx, PaintCx, Widget};
use std::ops::Range;

/// Inner padding around the grid.
const PAD: f32 = 6.0;
const SCROLLBAR_W: f32 = 8.0;

/// One painted row: text runs and colored backgrounds, in columns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowPaint {
    /// (start column, text, spans) — a new run starts after a wide char.
    pub runs: Vec<(usize, String, Vec<TextSpan>)>,
    /// Background runs: columns and color.
    pub backgrounds: Vec<(Range<usize>, Color)>,
    /// Underlines and strike-throughs: columns, color, y offset kind.
    pub lines: Vec<(Range<usize>, Color, bool)>,
}

/// A row's text with the byte offset of each column (for links).
fn row_text<T: EventListener>(term: &Term<T>, line: Line) -> (String, Vec<usize>) {
    let cols = term.columns();
    let row = &term.grid()[line];
    let mut text = String::with_capacity(cols);
    let mut starts = Vec::with_capacity(cols + 1);
    for col in 0..cols {
        starts.push(text.len());
        let cell = &row[Column(col)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        text.push(cell.c);
        if let Some(zw) = cell.zerowidth() {
            text.extend(zw);
        }
    }
    starts.push(text.len());
    (text, starts)
}

fn rgb8(r: u8, g: u8, b: u8) -> Color {
    Color::rgba(r, g, b, 255)
}

fn rgb(c: Rgb) -> Color {
    rgb8(c.r, c.g, c.b)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    rgb8(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b))
}

/// The xterm 256-color palette above the 16 ANSI colors.
fn indexed(i: u8, palette: &TerminalColors) -> Color {
    match i {
        0..=15 => palette.ansi[i as usize],
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            rgb8(level(i / 36), level((i / 6) % 6), level(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            rgb8(v, v, v)
        }
    }
}

struct Resolver<'a> {
    palette: &'a TerminalColors,
    colors: &'a TermColors,
}

impl Resolver<'_> {
    fn named(&self, n: NamedColor) -> Color {
        if let Some(c) = self.colors[n] {
            return rgb(c);
        }
        let p = self.palette;
        let i = n as usize;
        match n {
            _ if i < 16 => p.ansi[i],
            NamedColor::Foreground | NamedColor::BrightForeground => p.foreground,
            NamedColor::Background => p.background,
            NamedColor::Cursor => p.cursor,
            NamedColor::DimForeground => mix(p.foreground, p.background, 0.34),
            // DimBlack..DimWhite follow Cursor.
            _ => {
                let base = i - NamedColor::DimBlack as usize;
                mix(p.ansi[base.min(7)], p.background, 0.34)
            }
        }
    }

    fn fg(&self, c: AnsiColor, flags: Flags) -> Color {
        match c {
            AnsiColor::Spec(c) => {
                let c = rgb(c);
                if flags.contains(Flags::DIM) {
                    mix(c, self.palette.background, 0.34)
                } else {
                    c
                }
            }
            AnsiColor::Indexed(i) => {
                let c = self.colors[i as usize].map(rgb).unwrap_or_else(|| {
                    // Bold as bright for the first eight.
                    if i < 8 && flags.contains(Flags::BOLD) {
                        indexed(i + 8, self.palette)
                    } else {
                        indexed(i, self.palette)
                    }
                });
                if flags.contains(Flags::DIM) {
                    mix(c, self.palette.background, 0.34)
                } else {
                    c
                }
            }
            AnsiColor::Named(n) => {
                let n = if flags.contains(Flags::DIM_BOLD) {
                    n
                } else if flags.contains(Flags::BOLD) && (n as usize) < 8 {
                    n.to_bright()
                } else if flags.contains(Flags::DIM) {
                    n.to_dim()
                } else {
                    n
                };
                self.named(n)
            }
        }
    }

    fn bg(&self, c: AnsiColor) -> Color {
        match c {
            AnsiColor::Spec(c) => rgb(c),
            AnsiColor::Indexed(i) => self.colors[i as usize]
                .map(rgb)
                .unwrap_or_else(|| indexed(i, self.palette)),
            AnsiColor::Named(n) => self.named(n),
        }
    }
}

/// What the cursor looks like this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CursorPaint {
    row: usize,
    col: usize,
    shape: CursorShape,
    wide: bool,
}

/// The visible grid as rows of runs (the pure part of painting; tested
/// without a GPU or a shell).
fn build_rows<T: EventListener>(
    term: &Term<T>,
    palette: &TerminalColors,
    cursor_block: Option<(usize, usize)>,
) -> Vec<RowPaint> {
    let content = term.renderable_content();
    let res = Resolver {
        palette,
        colors: content.colors,
    };
    let default_bg = res.named(NamedColor::Background);
    let selection = content.selection;
    let offset = content.display_offset;
    let rows = term.screen_lines();
    let cols = term.columns();
    let mut out = vec![RowPaint::default(); rows];

    for indexed_cell in content.display_iter {
        let Some(vp) = point_to_viewport(offset, indexed_cell.point) else {
            continue;
        };
        let (r, c) = (vp.line, vp.column.0);
        if r >= rows || c >= cols {
            continue;
        }
        let cell = indexed_cell.cell;
        let flags = cell.flags;
        let row = &mut out[r];

        let mut fg = res.fg(cell.fg, flags);
        let mut bg = res.bg(cell.bg);
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        let selected = selection.is_some_and(|s| s.contains(indexed_cell.point));
        if selected {
            bg = palette.selection;
            if flags.contains(Flags::INVERSE) {
                fg = palette.foreground;
            }
        }
        if cursor_block == Some((r, c)) {
            fg = default_bg;
        }
        let width = if flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        if bg != default_bg {
            match row.backgrounds.last_mut() {
                Some((range, color)) if range.end == c && *color == bg => range.end = c + width,
                _ => row.backgrounds.push((c..c + width, bg)),
            }
        }
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        if flags.intersects(Flags::ALL_UNDERLINES) {
            row.lines.push((c..c + width, fg, false));
        }
        if flags.contains(Flags::STRIKEOUT) {
            row.lines.push((c..c + width, fg, true));
        }

        // Start a run at the first cell or after a wide character.
        let new_run = match row.runs.last() {
            None => true,
            Some(_) => {
                c > 0 && {
                    let prev = &term.grid()[indexed_cell.point.line][Column(c.saturating_sub(1))];
                    prev.flags.contains(Flags::WIDE_CHAR_SPACER)
                }
            }
        };
        if new_run {
            row.runs.push((c, String::new(), Vec::new()));
        }
        let (_, text, spans) = row.runs.last_mut().expect("a run");
        let start = text.len() as u32;
        text.push(cell.c);
        if let Some(zw) = cell.zerowidth() {
            text.extend(zw);
        }
        let end = text.len() as u32;
        if cell.c == ' ' && !flags.intersects(Flags::ALL_UNDERLINES) {
            // Spaces need no color; keeps spans short.
            continue;
        }
        let bold = flags.contains(Flags::BOLD);
        let italic = flags.contains(Flags::ITALIC);
        match spans.last_mut() {
            Some(s) if s.end == start && s.color == fg && s.bold == bold && s.italic == italic => {
                s.end = end
            }
            _ => spans.push(TextSpan {
                start,
                end,
                color: fg,
                bold,
                italic,
            }),
        }
    }
    // Trailing spaces cost shaping for nothing.
    for row in &mut out {
        for (_, text, spans) in &mut row.runs {
            let trimmed = text.trim_end_matches(' ').len() as u32;
            text.truncate(trimmed as usize);
            spans.retain(|s| s.start < trimmed);
            for s in spans.iter_mut() {
                s.end = s.end.min(trimmed);
            }
        }
        row.runs.retain(|(_, t, _)| !t.is_empty());
    }
    out
}

/// Builds the rows of a screen (benchmarks): the UI thread's per-frame
/// work before shaping.
#[doc(hidden)]
pub fn bench_build_rows<T: EventListener>(term: &Term<T>, palette: &TerminalColors) -> usize {
    build_rows(term, palette, None)
        .iter()
        .map(|r| r.runs.len())
        .sum()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cells {
    style: TextStyle,
    cell_w: f32,
    line_h: f32,
}

pub struct TerminalView {
    session: Session,
    cells: Option<Cells>,
    font_size: Option<f32>,
    /// The theme the query palette was filled from.
    palette_for: Option<String>,
    /// A mouse selection is being dragged.
    selecting: bool,
    /// A mouse button is held down and reported to the application.
    reported_button: Option<u8>,
    wheel_acc: f32,
    /// The link under the pointer while Ctrl is held: viewport row, columns.
    hover_link: Option<(usize, Range<usize>)>,
    pending_link: Option<LinkTarget>,
    /// Set when the shell exited and the view stays open.
    exit_note: Option<String>,
    label: String,
}

impl TerminalView {
    pub fn new(session: Session, label: impl Into<String>) -> Self {
        Self {
            session,
            cells: None,
            font_size: None,
            palette_for: None,
            selecting: false,
            reported_button: None,
            wheel_acc: 0.0,
            hover_link: None,
            pending_link: None,
            exit_note: None,
            label: label.into(),
        }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    /// `terminal.integrated.fontSize`; `None`: the editor's code size.
    pub fn set_font_size(&mut self, size: Option<f32>) {
        self.font_size = size.filter(|s| *s >= 6.0);
    }

    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    /// Keeps the view open after the shell exited, showing `note`; the
    /// next key emits `Dismissed`.
    pub fn set_exit_note(&mut self, note: impl Into<String>) {
        self.exit_note = Some(note.into());
    }

    /// Feeds bytes straight into the emulator, as if the shell wrote
    /// them (benchmarks and tests; the shell does not see them).
    pub fn feed(&self, bytes: &[u8]) {
        let mut term = self.session.lock();
        let mut parser: Processor = Processor::new();
        parser.advance(&mut *term, bytes);
    }

    /// Lines above the screen, and how far the view is scrolled back.
    pub fn scroll_state(&self) -> (usize, usize) {
        let term = self.session.lock();
        (term.grid().history_size(), term.grid().display_offset())
    }

    /// Rows on screen and the row height, once painted.
    pub fn rows_and_line_height(&self) -> Option<(usize, f32)> {
        Some((self.session.size().rows as usize, self.cells?.line_h))
    }

    pub fn exit_note(&self) -> Option<&str> {
        self.exit_note.as_deref()
    }

    pub fn take_link(&mut self) -> Option<LinkTarget> {
        self.pending_link.take()
    }

    /// The selected text, if any.
    pub fn selection_text(&self) -> Option<String> {
        self.session
            .lock()
            .selection_to_string()
            .filter(|s| !s.is_empty())
    }

    /// All lines (scrollback and screen) as text, for tests and
    /// "select all".
    pub fn text(&self) -> String {
        let term = self.session.lock();
        let top = -(term.grid().history_size() as i32);
        let bottom = term.screen_lines() as i32;
        let mut out = String::new();
        for l in top..bottom {
            let (t, _) = row_text(&term, Line(l));
            out.push_str(t.trim_end());
            out.push('\n');
        }
        while out.ends_with("\n\n") {
            out.pop();
        }
        out
    }

    /// The visible screen as text (rows trimmed), for tests.
    pub fn screen_text(&self) -> Vec<String> {
        let term = self.session.lock();
        let offset = term.grid().display_offset() as i32;
        (0..term.screen_lines() as i32)
            .map(|r| row_text(&term, Line(r - offset)).0.trim_end().to_owned())
            .collect()
    }

    fn metrics(&mut self, theme: &Theme, text: &mut dyn patina_ui::TextMeasure) -> Cells {
        let mut style = TextStyle::from_step(FontRole::Mono, theme.type_scale.code);
        if let Some(size) = self.font_size {
            let ratio = style.line_height / style.size;
            style.size = size;
            style.line_height = (size * ratio).round();
        }
        if let Some(c) = self.cells
            && c.style == style
        {
            return c;
        }
        let mut cell_w = text.width("0000000000", &style) / 10.0;
        if cell_w <= 0.0 {
            cell_w = style.size * 0.6;
        }
        let c = Cells {
            style,
            cell_w,
            line_h: style.line_height,
        };
        self.cells = Some(c);
        c
    }

    fn grid_size(&self, rect: Rect, c: Cells) -> GridSize {
        let cols = ((rect.w - 2.0 * PAD - SCROLLBAR_W) / c.cell_w)
            .floor()
            .max(2.0);
        let rows = ((rect.h - 2.0 * PAD) / c.line_h).floor().max(1.0);
        GridSize {
            cols: cols.min(u16::MAX as f32) as u16,
            rows: rows.min(u16::MAX as f32) as u16,
            cell_w: c.cell_w.round() as u16,
            cell_h: c.line_h.round() as u16,
        }
    }

    /// The middle of viewport cell (row, col) in window coordinates, once
    /// painted (`rect`: the view's rectangle).
    pub fn cell_center(&self, rect: Rect, row: usize, col: usize) -> Option<Point> {
        let c = self.cells?;
        Some(Point::new(
            rect.x + PAD + (col as f32 + 0.5) * c.cell_w,
            rect.y + PAD + (row as f32 + 0.5) * c.line_h,
        ))
    }

    /// The viewport cell under `pos` (clamped) and which half of it.
    fn cell_at(&self, rect: Rect, pos: Point) -> Option<(usize, usize, Side)> {
        let c = self.cells?;
        let size = self.session.size();
        let x = (pos.x - rect.x - PAD) / c.cell_w;
        let y = (pos.y - rect.y - PAD) / c.line_h;
        let col = x.floor().clamp(0.0, size.cols.saturating_sub(1) as f32) as usize;
        let row = y.floor().clamp(0.0, size.rows.saturating_sub(1) as f32) as usize;
        let side = if x - x.floor() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        Some((row, col, side))
    }

    fn grid_point<T: EventListener>(term: &Term<T>, row: usize, col: usize) -> GridPoint {
        viewport_to_point(
            term.grid().display_offset(),
            GridPoint::new(row, Column(col)),
        )
    }

    fn link_under(&self, rect: Rect, pos: Point) -> Option<(usize, Range<usize>, LinkTarget)> {
        let (row, col, _) = self.cell_at(rect, pos)?;
        let term = self.session.lock();
        let line = Self::grid_point(&term, row, col).line;
        let (text, starts) = row_text(&term, line);
        let link = link_at(&text, starts[col])?;
        let to_col = |b: usize| {
            starts
                .iter()
                .position(|&s| s >= b)
                .unwrap_or(starts.len() - 1)
        };
        Some((
            row,
            to_col(link.range.start)..to_col(link.range.end),
            link.target,
        ))
    }

    fn mode(&self) -> TermMode {
        *self.session.lock().mode()
    }

    fn write(&mut self, bytes: Vec<u8>) {
        {
            let mut term = self.session.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
        }
        self.session.write(bytes);
    }

    fn paste(&mut self, text: &str) {
        let bracketed = self.mode().contains(TermMode::BRACKETED_PASTE);
        self.write(paste_bytes(text, bracketed));
    }

    /// Mouse report for button `b` (0 left, 1 middle, 2 right, 64/65
    /// wheel, +32 motion) at viewport cell (row, col).
    fn report_mouse(&self, b: u8, row: usize, col: usize, mods: Modifiers, pressed: bool) {
        let mode = self.mode();
        let b = b
            + if mods.shift { 4 } else { 0 }
            + if mods.alt { 8 } else { 0 }
            + if mods.ctrl { 16 } else { 0 };
        let bytes = if mode.contains(TermMode::SGR_MOUSE) {
            let end = if pressed { 'M' } else { 'm' };
            format!("\x1b[<{b};{};{}{end}", col + 1, row + 1).into_bytes()
        } else {
            let b = if pressed { b } else { 3 + (b & !3) };
            let (x, y) = (col + 1, row + 1);
            if x > 222 || y > 222 {
                return;
            }
            vec![0x1b, b'[', b'M', 32 + b, 32 + x as u8, 32 + y as u8]
        };
        self.session.write(bytes);
    }

    fn scroll_lines(&mut self, lines: i32) {
        self.session.lock().scroll_display(Scroll::Delta(lines));
    }

    fn command(&mut self, cx: &mut EventCx, id: &str) -> bool {
        match id {
            "workbench.action.terminal.copySelection" | "editor.action.clipboardCopyAction" => {
                if let Some(text) = self.selection_text() {
                    cx.clipboard().set(ClipboardKind::Clipboard, text);
                }
                self.session.lock().selection = None;
            }
            "workbench.action.terminal.paste" | "editor.action.clipboardPasteAction" => {
                if let Some(text) = cx.clipboard().get(ClipboardKind::Clipboard) {
                    self.paste(&text);
                }
            }
            "workbench.action.terminal.selectAll" | "editor.action.selectAll" => {
                let mut term = self.session.lock();
                let top = GridPoint::new(Line(-(term.grid().history_size() as i32)), Column(0));
                let mut sel = Selection::new(SelectionType::Simple, top, Side::Left);
                let last = GridPoint::new(
                    Line(term.screen_lines() as i32 - 1),
                    Column(term.columns() - 1),
                );
                sel.update(last, Side::Right);
                term.selection = Some(sel);
            }
            "workbench.action.terminal.clear" => {
                {
                    let mut term = self.session.lock();
                    term.grid_mut().clear_history();
                    term.scroll_display(Scroll::Bottom);
                    term.selection = None;
                }
                // Ctrl+L: the shell clears the screen and redraws its prompt.
                self.session.write(&b"\x0c"[..]);
            }
            "workbench.action.terminal.scrollUp" => self.scroll_lines(1),
            "workbench.action.terminal.scrollDown" => self.scroll_lines(-1),
            "workbench.action.terminal.scrollUpPage" => {
                self.session.lock().scroll_display(Scroll::PageUp)
            }
            "workbench.action.terminal.scrollDownPage" => {
                self.session.lock().scroll_display(Scroll::PageDown)
            }
            "workbench.action.terminal.scrollToTop" => {
                self.session.lock().scroll_display(Scroll::Top)
            }
            "workbench.action.terminal.scrollToBottom" => {
                self.session.lock().scroll_display(Scroll::Bottom)
            }
            _ => return false,
        }
        cx.request_paint();
        true
    }

    fn update_query_palette(&mut self, theme: &Theme) {
        if self.palette_for.as_deref() == Some(theme.name.as_str()) {
            return;
        }
        let t = &theme.terminal;
        let to_rgb = |c: Color| Rgb {
            r: c.r,
            g: c.g,
            b: c.b,
        };
        if let Ok(mut p) = self.session.query_palette().lock() {
            p.clear();
            for i in 0..=255u8 {
                p.insert(i as usize, to_rgb(indexed(i, t)));
            }
            p.insert(NamedColor::Foreground as usize, to_rgb(t.foreground));
            p.insert(NamedColor::Background as usize, to_rgb(t.background));
            p.insert(NamedColor::Cursor as usize, to_rgb(t.cursor));
        }
        self.palette_for = Some(theme.name.clone());
    }
}

impl Widget for TerminalView {
    fn style(&self, _theme: &Theme) -> patina_ui::taffy::Style {
        use patina_ui::taffy::{LengthPercentageAuto, Size, Style};
        Style {
            flex_grow: 1.0,
            flex_shrink: 1.0,
            min_size: Size {
                width: LengthPercentageAuto::length(0.0),
                height: LengthPercentageAuto::length(0.0),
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
        if self.hover_link.is_some() {
            CursorIcon::Pointer
        } else {
            CursorIcon::Text
        }
    }

    fn clips_children(&self) -> bool {
        true
    }

    fn role(&self) -> patina_ui::accesskit::Role {
        patina_ui::accesskit::Role::Terminal
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        let node = cx.node();
        node.set_label(self.label.clone());
        node.set_value(self.screen_text().join("\n"));
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        let rect = cx.rect();
        match event {
            Event::Key(k) => {
                if self.exit_note.is_some() || self.session.has_exited() {
                    cx.emit(ActionKind::Dismissed);
                    return true;
                }
                let modes = KeyModes {
                    app_cursor: self.mode().contains(TermMode::APP_CURSOR),
                };
                match encode_key(k, modes) {
                    Some(bytes) => {
                        self.write(bytes);
                        cx.request_paint();
                        true
                    }
                    None => false,
                }
            }
            Event::Ime(ImeEvent::Commit(text)) => {
                self.write(text.as_bytes().to_vec());
                cx.request_paint();
                true
            }
            Event::Ime(_) => true,
            Event::Command { id, .. } => self.command(cx, id),
            Event::FocusGained | Event::FocusLost => {
                if self.mode().contains(TermMode::FOCUS_IN_OUT) {
                    let seq: &'static [u8] = if matches!(event, Event::FocusGained) {
                        b"\x1b[I"
                    } else {
                        b"\x1b[O"
                    };
                    self.session.write(seq);
                }
                cx.request_paint();
                false
            }
            Event::PointerDown {
                pos,
                button,
                modifiers,
                clicks,
            } => {
                cx.request_focus();
                let Some((row, col, side)) = self.cell_at(rect, *pos) else {
                    return true;
                };
                let mode = self.mode();
                // Applications that track the mouse get the clicks; Shift
                // keeps selection available.
                if mode.intersects(TermMode::MOUSE_MODE) && !modifiers.shift {
                    let b = match button {
                        PointerButton::Primary => 0,
                        PointerButton::Middle => 1,
                        PointerButton::Secondary => 2,
                        PointerButton::Other(_) => return true,
                    };
                    self.reported_button = Some(b);
                    self.report_mouse(b, row, col, Modifiers::NONE, true);
                    return true;
                }
                match button {
                    PointerButton::Primary if modifiers.primary() => {
                        if let Some((_, _, target)) = self.link_under(rect, *pos) {
                            self.pending_link = Some(target);
                            cx.emit(ActionKind::Activated(0));
                        }
                    }
                    PointerButton::Primary => {
                        let mut term = self.session.lock();
                        let point = Self::grid_point(&term, row, col);
                        if modifiers.shift
                            && let Some(sel) = term.selection.as_mut()
                        {
                            sel.update(point, side);
                        } else {
                            let ty = match clicks {
                                2 => SelectionType::Semantic,
                                3.. => SelectionType::Lines,
                                _ if modifiers.alt => SelectionType::Block,
                                _ => SelectionType::Simple,
                            };
                            term.selection = Some(Selection::new(ty, point, side));
                        }
                        self.selecting = true;
                    }
                    PointerButton::Middle => {
                        if let Some(text) = cx.clipboard().get(ClipboardKind::Primary) {
                            self.paste(&text);
                        }
                    }
                    _ => {}
                }
                cx.request_paint();
                true
            }
            Event::PointerMove { pos, modifiers } => {
                if let Some(b) = self.reported_button {
                    if self.mode().contains(TermMode::MOUSE_DRAG)
                        && let Some((row, col, _)) = self.cell_at(rect, *pos)
                    {
                        self.report_mouse(b + 32, row, col, Modifiers::NONE, true);
                    }
                    return true;
                }
                if self.selecting {
                    if let Some((row, col, side)) = self.cell_at(rect, *pos) {
                        let mut term = self.session.lock();
                        let point = Self::grid_point(&term, row, col);
                        if let Some(sel) = term.selection.as_mut() {
                            sel.update(point, side);
                        }
                    }
                    cx.request_paint();
                    return true;
                }
                let hover = if modifiers.primary() {
                    self.link_under(rect, *pos).map(|(r, cols, _)| (r, cols))
                } else {
                    None
                };
                if hover != self.hover_link {
                    self.hover_link = hover;
                    cx.request_paint();
                }
                false
            }
            Event::PointerUp { pos, .. } => {
                if let Some(b) = self.reported_button.take() {
                    if let Some((row, col, _)) = self.cell_at(rect, *pos) {
                        self.report_mouse(b, row, col, Modifiers::NONE, false);
                    }
                    return true;
                }
                if self.selecting {
                    self.selecting = false;
                    let empty = self
                        .session
                        .lock()
                        .selection
                        .as_ref()
                        .is_none_or(|s| s.is_empty());
                    if empty {
                        self.session.lock().selection = None;
                    } else if let Some(text) = self.selection_text() {
                        cx.clipboard().set(ClipboardKind::Primary, text);
                    }
                    cx.request_paint();
                }
                true
            }
            Event::PointerLeave => {
                if self.hover_link.take().is_some() {
                    cx.request_paint();
                }
                false
            }
            Event::Wheel { pos, dy, .. } => {
                let Some(c) = self.cells else { return false };
                self.wheel_acc += dy / c.line_h;
                let lines = self.wheel_acc.trunc() as i32;
                if lines == 0 {
                    return true;
                }
                self.wheel_acc -= lines as f32;
                let mode = self.mode();
                if mode.intersects(TermMode::MOUSE_MODE) {
                    if let Some((row, col, _)) = self.cell_at(rect, *pos) {
                        let b = if lines > 0 { 65 } else { 64 };
                        for _ in 0..lines.unsigned_abs().min(10) {
                            self.report_mouse(b, row, col, Modifiers::NONE, true);
                        }
                    }
                } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                    let app = mode.contains(TermMode::APP_CURSOR);
                    let seq: &[u8] = match (lines > 0, app) {
                        (true, true) => b"\x1bOB",
                        (true, false) => b"\x1b[B",
                        (false, true) => b"\x1bOA",
                        (false, false) => b"\x1b[A",
                    };
                    let mut bytes = Vec::new();
                    for _ in 0..lines.unsigned_abs().min(20) {
                        bytes.extend_from_slice(seq);
                    }
                    self.session.write(bytes);
                } else {
                    // Positive dy reveals what is below: towards the bottom.
                    self.scroll_lines(-lines);
                    cx.request_paint();
                }
                true
            }
            _ => false,
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let rect = cx.rect();
        let theme = cx.theme().clone();
        let focused = cx.is_focused();
        let c = self.metrics(&theme, cx.text());
        self.update_query_palette(&theme);
        let size = self.grid_size(rect, c);
        self.session.resize(size);
        self.session.take_wakeup();

        let palette = &theme.terminal;
        let (rows, cursor, history, offset, bg) = {
            let term = self.session.lock();
            let content = term.renderable_content();
            let offset = content.display_offset;
            let colors = content.colors;
            let bg = colors[NamedColor::Background].map_or(palette.background, rgb);
            let cursor_color = colors[NamedColor::Cursor].map_or(palette.cursor, rgb);
            let cursor = point_to_viewport(offset, content.cursor.point).map(|p| {
                let cell = &term.grid()[content.cursor.point];
                (
                    CursorPaint {
                        row: p.line,
                        col: p.column.0,
                        shape: content.cursor.shape,
                        wide: cell.flags.contains(Flags::WIDE_CHAR),
                    },
                    cursor_color,
                )
            });
            let block = cursor
                .filter(|(cp, _)| focused && cp.shape == CursorShape::Block)
                .map(|(cp, _)| (cp.row, cp.col));
            let rows = build_rows(&term, palette, block);
            (rows, cursor, term.grid().history_size(), offset, bg)
        };

        let scene = cx.scene();
        let prev = scene.push_clip(rect);
        scene.fill(rect, bg);
        let left = rect.x + PAD;
        let top = rect.y + PAD;
        let x_of = |col: usize| left + col as f32 * c.cell_w;
        for (r, row) in rows.iter().enumerate() {
            let y = top + r as f32 * c.line_h;
            for (cols, color) in &row.backgrounds {
                let w = (cols.end - cols.start) as f32 * c.cell_w;
                scene.fill(Rect::new(x_of(cols.start), y, w, c.line_h), *color);
            }
        }
        if let Some((cp, color)) = cursor {
            let w = if cp.wide { 2.0 } else { 1.0 } * c.cell_w;
            let cell = Rect::new(x_of(cp.col), top + cp.row as f32 * c.line_h, w, c.line_h);
            match cp.shape {
                CursorShape::Hidden => {}
                CursorShape::Block if focused => scene.fill(cell, color),
                CursorShape::Beam if focused => {
                    scene.fill(Rect::new(cell.x, cell.y, 2.0, cell.h), color)
                }
                CursorShape::Underline if focused => {
                    scene.fill(Rect::new(cell.x, cell.bottom() - 2.0, cell.w, 2.0), color)
                }
                _ => scene.bordered(cell, 0.0, Color::TRANSPARENT, 1.0, color),
            }
        }
        for (r, row) in rows.into_iter().enumerate() {
            let y = top + r as f32 * c.line_h;
            for (col, text, spans) in row.runs {
                let w = text.chars().count() as f32 * c.cell_w;
                scene.rich_text(
                    Point::new(x_of(col), y),
                    &text,
                    c.style,
                    palette.foreground,
                    w,
                    spans,
                );
            }
            for (cols, color, strike) in row.lines {
                let w = (cols.end - cols.start) as f32 * c.cell_w;
                let ly = if strike {
                    y + c.line_h * 0.5
                } else {
                    y + c.line_h - 2.0
                };
                scene.fill(Rect::new(x_of(cols.start), ly, w, 1.0), color);
            }
        }
        if let Some((r, cols)) = &self.hover_link {
            let y = top + (*r as f32 + 1.0) * c.line_h - 2.0;
            let w = (cols.end - cols.start) as f32 * c.cell_w;
            scene.fill(Rect::new(x_of(cols.start), y, w, 1.0), palette.foreground);
        }
        // Scrollbar: only while scrolled back or hovered.
        if history > 0 && (offset > 0 || cx.is_hovered()) {
            let scene = cx.scene();
            let total = (history + size.rows as usize) as f32;
            let track = rect.h - 2.0 * PAD;
            let h = (size.rows as f32 / total * track).max(20.0).min(track);
            let frac = 1.0 - (offset as f32 / history as f32);
            let y = rect.y + PAD + frac * (track - h);
            let bar = Rect::new(rect.right() - SCROLLBAR_W, y, SCROLLBAR_W - 2.0, h);
            scene.rounded(bar, 3.0, theme.colors.scrollbar_thumb);
        }
        if let Some(note) = &self.exit_note {
            let scene = cx.scene();
            let y = rect.bottom() - c.line_h - PAD;
            let band = Rect::new(rect.x, y - 2.0, rect.w, c.line_h + 4.0);
            scene.fill(band, theme.colors.surface_raised);
            scene.text(
                Point::new(left, y),
                note,
                c.style,
                theme.colors.text_muted,
                rect.w,
            );
        }
        if focused {
            let caret = cursor.map(|(cp, _)| {
                Rect::new(
                    x_of(cp.col),
                    top + cp.row as f32 * c.line_h,
                    c.cell_w,
                    c.line_h,
                )
            });
            if let Some(r) = caret {
                cx.set_ime_area(r);
            }
        }
        cx.scene().set_clip(prev);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;

    fn term(cols: usize, rows: usize, input: &str) -> Term<VoidListener> {
        let size = GridSize {
            cols: cols as u16,
            rows: rows as u16,
            cell_w: 8,
            cell_h: 16,
        };
        let mut t = Term::new(Config::default(), &size, VoidListener);
        let mut p: Processor = Processor::new();
        p.advance(&mut t, input.as_bytes());
        t
    }

    fn palette() -> TerminalColors {
        Theme::verdigris_dark().terminal
    }

    #[test]
    fn rows_carry_text_colors_and_backgrounds() {
        let t = term(20, 3, "ab\x1b[31mred\x1b[0m \x1b[44m  \x1b[0m\r\nnext");
        let p = palette();
        let rows = build_rows(&t, &p, None);
        assert_eq!(rows.len(), 3);
        let (col, text, spans) = &rows[0].runs[0];
        assert_eq!((*col, text.as_str()), (0, "abred"));
        let red = spans.iter().find(|s| s.start == 2).unwrap();
        assert_eq!((red.end, red.color), (5, p.ansi[1]));
        assert_eq!(rows[0].backgrounds, vec![(6..8, p.ansi[4])]);
        assert_eq!(rows[1].runs[0].1, "next");
        assert!(rows[2].runs.is_empty());
    }

    #[test]
    fn bold_is_bright_and_inverse_swaps() {
        let t = term(10, 1, "\x1b[1;32mB\x1b[0m\x1b[7mI");
        let p = palette();
        let rows = build_rows(&t, &p, None);
        let spans = &rows[0].runs[0].2;
        assert_eq!(spans[0].color, p.ansi[10]);
        assert!(spans[0].bold);
        assert_eq!(spans[1].color, p.background);
        assert_eq!(rows[0].backgrounds, vec![(1..2, p.foreground)]);
    }

    #[test]
    fn truecolor_and_256_colors() {
        let t = term(10, 1, "\x1b[38;2;1;2;3mx\x1b[38;5;196my\x1b[38;5;244mz");
        let rows = build_rows(&t, &palette(), None);
        let spans = &rows[0].runs[0].2;
        assert_eq!(spans[0].color, rgb8(1, 2, 3));
        assert_eq!(spans[1].color, rgb8(255, 0, 0));
        assert_eq!(spans[2].color, rgb8(128, 128, 128));
    }

    #[test]
    fn wide_characters_start_a_new_run() {
        let t = term(10, 1, "a漢b");
        let rows = build_rows(&t, &palette(), None);
        let runs: Vec<_> = rows[0]
            .runs
            .iter()
            .map(|(c, t, _)| (*c, t.as_str()))
            .collect();
        assert_eq!(runs, [(0, "a漢"), (3, "b")]);
    }

    #[test]
    fn the_block_cursor_cell_is_drawn_in_the_background_color() {
        let t = term(10, 1, "xy");
        let p = palette();
        let rows = build_rows(&t, &p, Some((0, 1)));
        let spans = &rows[0].runs[0].2;
        assert_eq!(spans.last().unwrap().color, p.background);
    }

    #[test]
    fn row_text_maps_columns_to_bytes() {
        let t = term(10, 1, "é漢x");
        let (text, starts) = row_text(&t, Line(0));
        assert!(text.starts_with("é漢x"));
        assert_eq!(&starts[..4], &[0, 2, 5, 5]);
    }
}
