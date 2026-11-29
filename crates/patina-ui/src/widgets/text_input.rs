use super::{TextRole, pad};
use crate::clipboard::{Clipboard, ClipboardKind};
use crate::event::{Event, ImeEvent, Key, KeyEvent, NamedKey, PointerButton};
use crate::geom::{Point, Rect, Size};
use crate::text::TextStyle;
use crate::widget::{A11yCx, ActionKind, CursorIcon, EventCx, MeasureCx, PaintCx, Widget};
use patina_theme::Theme;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const MIN_WIDTH: f32 = 48.0;

/// A single-line text field with selection, word motions, mouse selection
/// and IME composition, and clipboard (Ctrl+C/X/V). Emits
/// [`ActionKind::TextChanged`] and [`ActionKind::Submitted`] (Enter).
pub struct TextInput {
    text: String,
    placeholder: String,
    /// Byte offsets, always on grapheme boundaries.
    caret: usize,
    anchor: usize,
    preedit: Option<(String, Option<(usize, usize)>)>,
    scroll_x: f32,
    dragging: bool,
    width: f32,
}

impl TextInput {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            placeholder: String::new(),
            caret: 0,
            anchor: 0,
            preedit: None,
            scroll_x: 0.0,
            dragging: false,
            width: 240.0,
        }
    }

    pub fn placeholder(mut self, p: impl Into<String>) -> Self {
        self.placeholder = p.into();
        self
    }

    /// Preferred width in logical pixels (it still flexes).
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }

    pub fn with_text(mut self, t: impl Into<String>) -> Self {
        self.set_text(t);
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text and puts the caret at the end.
    pub fn set_text(&mut self, t: impl Into<String>) {
        self.text = t.into();
        self.caret = self.text.len();
        self.anchor = self.caret;
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The selected byte range (empty when there is just a caret).
    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn preedit(&self) -> Option<&str> {
        self.preedit.as_ref().map(|p| p.0.as_str())
    }

    fn style(theme: &Theme) -> TextStyle {
        TextRole::Body.style(theme)
    }

    fn prev_boundary(&self, i: usize) -> usize {
        self.text[..i]
            .grapheme_indices(true)
            .next_back()
            .map(|(b, _)| b)
            .unwrap_or(0)
    }

    fn next_boundary(&self, i: usize) -> usize {
        self.text[i..]
            .graphemes(true)
            .next()
            .map(|g| i + g.len())
            .unwrap_or(self.text.len())
    }

    /// Start of the word at or before `i` (skipping whitespace first).
    fn word_left(&self, i: usize) -> usize {
        let mut last_word = None;
        for (b, w) in self.text[..i].split_word_bound_indices() {
            if w.chars().any(|c| !c.is_whitespace()) {
                last_word = Some(b);
            }
        }
        last_word.unwrap_or(0)
    }

    /// End of the word at or after `i` (skipping whitespace first).
    fn word_right(&self, i: usize) -> usize {
        for (b, w) in self.text[i..].split_word_bound_indices() {
            if w.chars().any(|c| !c.is_whitespace()) {
                return i + b + w.len();
            }
        }
        self.text.len()
    }

    fn word_at(&self, i: usize) -> Range<usize> {
        for (b, w) in self.text.split_word_bound_indices() {
            if i >= b && i < b + w.len() {
                return b..b + w.len();
            }
        }
        self.text.len()..self.text.len()
    }

    fn move_to(&mut self, pos: usize, extend: bool) {
        self.caret = pos;
        if !extend {
            self.anchor = pos;
        }
    }

    /// Selects the whole text (e.g. when a find field opens).
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Replaces the selection with `s`.
    pub fn insert(&mut self, s: &str) {
        let r = self.selection();
        self.text.replace_range(r.clone(), s);
        self.caret = r.start + s.len();
        self.anchor = self.caret;
    }

    fn delete(&mut self, r: Range<usize>) -> bool {
        if r.is_empty() {
            return false;
        }
        self.text.replace_range(r.clone(), "");
        self.caret = r.start;
        self.anchor = r.start;
        true
    }

    /// Copy, cut and paste. Returns (handled, text changed).
    fn clipboard_key(&mut self, k: &KeyEvent, cb: &mut dyn Clipboard) -> (bool, bool) {
        let m = k.modifiers;
        let Key::Character(c) = &k.key else {
            // Shift+Delete cuts, Shift+Insert pastes, Ctrl+Insert copies.
            return match &k.key {
                Key::Named(NamedKey::Delete) if m.shift => self.cut(cb),
                Key::Named(NamedKey::Insert) if m.shift => self.paste(cb),
                Key::Named(NamedKey::Insert) if m.ctrl => {
                    self.copy(cb);
                    (true, false)
                }
                _ => (false, false),
            };
        };
        if !m.primary() || m.alt {
            return (false, false);
        }
        match c.to_ascii_lowercase().as_str() {
            "c" => {
                self.copy(cb);
                (true, false)
            }
            "x" => self.cut(cb),
            "v" => self.paste(cb),
            _ => (false, false),
        }
    }

    fn copy(&self, cb: &mut dyn Clipboard) {
        let sel = self.selection();
        if !sel.is_empty() {
            cb.set(ClipboardKind::Clipboard, self.text[sel].to_owned());
        }
    }

    fn cut(&mut self, cb: &mut dyn Clipboard) -> (bool, bool) {
        let sel = self.selection();
        if sel.is_empty() {
            return (true, false);
        }
        self.copy(cb);
        (true, self.delete(sel))
    }

    fn paste(&mut self, cb: &mut dyn Clipboard) -> (bool, bool) {
        // Single line: newlines become spaces.
        match cb.get(ClipboardKind::Clipboard) {
            Some(t) if !t.is_empty() => {
                let t: String = t
                    .trim_end_matches(['\r', '\n'])
                    .chars()
                    .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                    .collect();
                self.insert(&t);
                (true, true)
            }
            _ => (true, false),
        }
    }

    /// Applies one key. Returns (handled, text changed).
    fn key(&mut self, k: &KeyEvent) -> (bool, bool) {
        let m = k.modifiers;
        let word = m.ctrl || m.alt;
        let sel = self.selection();
        match &k.key {
            Key::Named(n) => match n {
                NamedKey::ArrowLeft => {
                    let to = if word {
                        self.word_left(self.caret)
                    } else if !sel.is_empty() && !m.shift {
                        sel.start
                    } else {
                        self.prev_boundary(self.caret)
                    };
                    self.move_to(to, m.shift);
                    (true, false)
                }
                NamedKey::ArrowRight => {
                    let to = if word {
                        self.word_right(self.caret)
                    } else if !sel.is_empty() && !m.shift {
                        sel.end
                    } else {
                        self.next_boundary(self.caret)
                    };
                    self.move_to(to, m.shift);
                    (true, false)
                }
                NamedKey::Home => {
                    self.move_to(0, m.shift);
                    (true, false)
                }
                NamedKey::End => {
                    self.move_to(self.text.len(), m.shift);
                    (true, false)
                }
                NamedKey::Backspace => {
                    let r = if !sel.is_empty() {
                        sel
                    } else if word {
                        self.word_left(self.caret)..self.caret
                    } else {
                        self.prev_boundary(self.caret)..self.caret
                    };
                    (true, self.delete(r))
                }
                NamedKey::Delete => {
                    let r = if !sel.is_empty() {
                        sel
                    } else if word {
                        self.caret..self.word_right(self.caret)
                    } else {
                        self.caret..self.next_boundary(self.caret)
                    };
                    (true, self.delete(r))
                }
                NamedKey::Escape if !sel.is_empty() => {
                    self.anchor = self.caret;
                    (true, false)
                }
                NamedKey::Space if !m.ctrl && !m.meta => {
                    self.insert(" ");
                    (true, true)
                }
                _ => (false, false),
            },
            Key::Character(c) if m.primary() => {
                if c.eq_ignore_ascii_case("a") {
                    self.anchor = 0;
                    self.caret = self.text.len();
                    (true, false)
                } else {
                    (false, false)
                }
            }
            _ => match &k.text {
                Some(t) if !t.is_empty() && !t.chars().any(char::is_control) => {
                    self.insert(t);
                    (true, true)
                }
                _ => (false, false),
            },
        }
    }

    /// Text as displayed: the pre-edit string spliced in at the caret.
    fn display(&self) -> (String, usize, Option<Range<usize>>) {
        match &self.preedit {
            Some((p, _)) => {
                let at = self.selection().start;
                let mut s = String::with_capacity(self.text.len() + p.len());
                s.push_str(&self.text[..at]);
                s.push_str(p);
                s.push_str(&self.text[self.selection().end..]);
                let caret = match self.preedit.as_ref().and_then(|p| p.1) {
                    Some((_, end)) => at + end.min(p.len()),
                    None => at + p.len(),
                };
                (s, caret, Some(at..at + p.len()))
            }
            None => (self.text.clone(), self.caret, None),
        }
    }

    fn text_box(theme: &Theme, r: Rect) -> Rect {
        r.inset_xy(theme.spacing.md + 1.0, 1.0)
    }

    fn index_at(&self, cx: &mut EventCx, pos: Point) -> usize {
        let theme = cx.theme();
        let style = Self::style(theme);
        let x = pos.x - Self::text_box(theme, cx.rect()).x + self.scroll_x;
        cx.text().index_for_x(&self.text, &style, x)
    }
}

impl Default for TextInput {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for TextInput {
    fn style(&self, theme: &Theme) -> taffy::Style {
        taffy::Style {
            padding: pad(theme.spacing.md, theme.spacing.xs),
            border: pad(1.0, 1.0),
            flex_shrink: 1.0,
            min_size: taffy::Size {
                width: taffy::LengthPercentageAuto::length(MIN_WIDTH),
                height: taffy::LengthPercentageAuto::auto(),
            },
            ..Default::default()
        }
    }

    fn measures(&self) -> bool {
        true
    }

    fn measure(
        &mut self,
        cx: &mut MeasureCx,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
    ) -> Size {
        let lh = Self::style(cx.theme()).line_height;
        // Preferred width, but able to shrink to the minimum when space is
        // tight (min-content sizing of the parent).
        let w = match available.width {
            taffy::AvailableSpace::MinContent => MIN_WIDTH,
            _ => self.width,
        };
        Size::new(known.width.unwrap_or(w), lh)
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

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        match event {
            Event::FocusGained => {
                cx.request_paint();
                true
            }
            Event::FocusLost => {
                self.preedit = None;
                self.dragging = false;
                cx.request_paint();
                true
            }
            Event::PointerDown {
                pos,
                button: PointerButton::Primary,
                modifiers,
                clicks,
            } => {
                let i = self.index_at(cx, *pos);
                match clicks {
                    1 => self.move_to(i, modifiers.shift),
                    2 => {
                        let w = self.word_at(i);
                        self.anchor = w.start;
                        self.caret = w.end;
                    }
                    _ => {
                        self.anchor = 0;
                        self.caret = self.text.len();
                    }
                }
                self.dragging = *clicks == 1;
                cx.request_paint();
                true
            }
            Event::PointerMove { pos, .. } if self.dragging && cx.has_capture() => {
                let i = self.index_at(cx, *pos);
                if i != self.caret {
                    self.caret = i;
                    cx.request_paint();
                }
                true
            }
            Event::PointerUp { .. } => {
                self.dragging = false;
                true
            }
            Event::Key(k) => {
                if self.preedit.is_some() {
                    // The IME owns the keyboard while composing.
                    return true;
                }
                if k.is(NamedKey::Enter) {
                    cx.emit(ActionKind::Submitted);
                    return true;
                }
                let (handled, changed) = match self.clipboard_key(k, cx.clipboard()) {
                    (false, _) => self.key(k),
                    r => r,
                };
                if handled {
                    cx.request_paint();
                }
                if changed {
                    cx.emit(ActionKind::TextChanged);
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
                        self.insert(s);
                        cx.emit(ActionKind::TextChanged);
                    }
                    ImeEvent::Disabled => self.preedit = None,
                    ImeEvent::Enabled => {}
                }
                cx.request_paint();
                true
            }
            _ => false,
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let theme = cx.theme().clone();
        let c = &theme.colors;
        let focused = cx.is_focused();
        let style = Self::style(&theme);
        let tb = Self::text_box(&theme, r);
        let y = r.y + ((r.h - style.line_height) / 2.0).max(0.0);
        let (shown, caret, preedit) = self.display();

        let text = cx.text();
        let caret_x = text.x_for_index(&shown, &style, caret);
        let total = text.width(&shown, &style);
        // Keep the caret in view, with a pixel of room for the caret itself.
        let room = (tb.w - 2.0).max(0.0);
        if caret_x - self.scroll_x > room {
            self.scroll_x = caret_x - room;
        }
        if caret_x < self.scroll_x {
            self.scroll_x = caret_x;
        }
        self.scroll_x = self.scroll_x.clamp(0.0, (total - room).max(0.0));
        let x0 = tb.x - self.scroll_x;
        let sel = self.selection();
        let sel_x = (!sel.is_empty() && preedit.is_none()).then(|| {
            (
                text.x_for_index(&self.text, &style, sel.start),
                text.x_for_index(&self.text, &style, sel.end),
            )
        });
        let pre_x = preedit.as_ref().map(|p| {
            (
                text.x_for_index(&shown, &style, p.start),
                text.x_for_index(&shown, &style, p.end),
            )
        });

        let border = if focused { c.accent } else { c.input_border };
        let scene = cx.scene();
        scene.bordered(r, theme.radii.sm, c.input_bg, 1.0, border);
        let prev = scene.push_clip(tb);
        if let Some((a, b)) = sel_x {
            let col = if focused { c.selection } else { c.list_hover };
            scene.fill(Rect::new(x0 + a, y, b - a, style.line_height), col);
        }
        if shown.is_empty() {
            scene.text(
                Point::new(tb.x, y),
                &self.placeholder,
                style,
                c.text_muted,
                tb.w,
            );
        } else {
            scene.text(Point::new(x0, y), &shown, style, c.text, total);
        }
        if let Some((a, b)) = pre_x {
            scene.fill(
                Rect::new(x0 + a, y + style.line_height - 2.0, b - a, 1.0),
                c.preedit_underline,
            );
        }
        let caret_rect = Rect::new(x0 + caret_x, y, 2.0, style.line_height);
        if focused {
            scene.fill(caret_rect, c.caret);
        }
        scene.set_clip(prev);
        if focused {
            cx.set_ime_area(caret_rect);
        }
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::TextInput
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        let rect = cx.rect();
        let n = cx.node();
        n.set_value(self.text.as_str());
        if !self.placeholder.is_empty() {
            n.set_placeholder(self.placeholder.as_str());
        }
        // One text run carries the characters so the selection can be
        // expressed (AccessKit positions are character indices in a run).
        let mut run = accesskit::Node::new(accesskit::Role::TextRun);
        run.set_value(self.text.as_str());
        run.set_character_lengths(
            self.text
                .chars()
                .map(|ch| ch.len_utf8() as u8)
                .collect::<Vec<_>>(),
        );
        run.set_bounds(cx.bounds(rect));
        let run_id = cx.child_id(0);
        let pos = |b: usize| accesskit::TextPosition {
            node: run_id,
            character_index: self.text[..b].chars().count(),
        };
        cx.node().set_text_selection(accesskit::TextSelection {
            anchor: pos(self.anchor),
            focus: pos(self.caret),
        });
        cx.push_child(0, run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Modifiers;

    fn key(n: NamedKey, m: Modifiers) -> KeyEvent {
        KeyEvent::named(n, m)
    }

    #[test]
    fn typing_and_grapheme_deletion() {
        let mut t = TextInput::new();
        for s in ["h", "e\u{301}", "y"] {
            t.key(&KeyEvent::character(s, Modifiers::NONE));
        }
        assert_eq!(t.text(), "he\u{301}y");
        t.key(&key(NamedKey::ArrowLeft, Modifiers::NONE));
        t.key(&key(NamedKey::Backspace, Modifiers::NONE));
        assert_eq!(t.text(), "hy", "combining sequence deleted as one");
        t.key(&key(NamedKey::Delete, Modifiers::NONE));
        assert_eq!(t.text(), "h");
    }

    #[test]
    fn word_motion_and_selection() {
        let mut t = TextInput::new().with_text("foo bar-baz qux");
        t.key(&key(NamedKey::ArrowLeft, Modifiers::CTRL));
        assert_eq!(t.caret(), 12);
        t.key(&key(
            NamedKey::ArrowLeft,
            Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::NONE
            },
        ));
        assert_eq!(t.selection(), 8..12);
        t.key(&KeyEvent::character("X", Modifiers::NONE));
        assert_eq!(t.text(), "foo bar-Xqux");
        t.key(&key(NamedKey::Home, Modifiers::NONE));
        t.key(&key(NamedKey::Delete, Modifiers::CTRL));
        assert_eq!(t.text(), " bar-Xqux");
        t.key(&key(NamedKey::End, Modifiers::NONE));
        t.key(&key(NamedKey::Backspace, Modifiers::CTRL));
        assert_eq!(t.text(), " bar-");
    }

    #[test]
    fn select_all_and_replace() {
        let mut t = TextInput::new().with_text("abc");
        assert_eq!(
            t.key(&KeyEvent::character("a", Modifiers::CTRL)),
            (true, false)
        );
        assert_eq!(t.selection(), 0..3);
        t.key(&KeyEvent::character("z", Modifiers::NONE));
        assert_eq!(t.text(), "z");
        // Shortcuts without text are not handled (they bubble).
        assert_eq!(
            t.key(&KeyEvent::character("k", Modifiers::CTRL)),
            (false, false)
        );
    }

    #[test]
    fn clipboard_copy_cut_paste() {
        use crate::clipboard::MemoryClipboard;
        let mut cb = MemoryClipboard::default();
        let mut t = TextInput::new().with_text("hello world");
        t.anchor = 0;
        t.caret = 5;
        let ctrl = |c: &str| KeyEvent::character(c, Modifiers::CTRL);
        assert_eq!(t.clipboard_key(&ctrl("c"), &mut cb), (true, false));
        assert_eq!(cb.clipboard.as_deref(), Some("hello"));
        assert_eq!(t.clipboard_key(&ctrl("x"), &mut cb), (true, true));
        assert_eq!(t.text(), " world");
        cb.clipboard = Some("a\nb\n".into());
        assert_eq!(t.clipboard_key(&ctrl("v"), &mut cb), (true, true));
        assert_eq!(t.text(), "a b world");
    }

    #[test]
    fn preedit_display() {
        let mut t = TextInput::new().with_text("ab");
        t.caret = 1;
        t.anchor = 1;
        t.preedit = Some(("にほ".into(), Some((3, 3))));
        let (shown, caret, range) = t.display();
        assert_eq!(shown, "aにほb");
        assert_eq!(caret, 4);
        assert_eq!(range, Some(1..7));
    }
}
