//! Editor view tests through the real widget tree, without a GPU
//! (`MonoMeasure`: every grapheme is 8.4 px wide, rows are 20 px tall).

use crate::EditorView;
use patina_text::{Buffer, Editor, Selection, Selections};
use patina_ui::accesskit::{self, Role};
use patina_ui::event::{
    Event, ImeEvent, KeyEvent, Modifiers, NamedKey, PointerButton, ScrollPhase,
};
use patina_ui::geom::{Point, Size};
use patina_ui::{ActionKind, ClipboardKind, MonoMeasure, TextMeasure, TextStyle, Ui, WidgetId};

const ADV: f32 = 8.4;
const LH: f32 = 20.0;
/// Text area start: gutter (3 digits + 2 × 12 px) + 8 px padding.
const TEXT_X: f32 = 3.0 * ADV + 24.0 + 8.0;

struct T {
    ui: Ui,
    id: WidgetId,
    m: MonoMeasure,
}

impl T {
    fn new(text: &str) -> Self {
        Self::sized(text, 600.0, 400.0)
    }

    fn sized(text: &str, w: f32, h: f32) -> Self {
        let mut ui = Ui::new(patina_ui::theme::Theme::default());
        let id = ui.add(EditorView::new(Editor::new(Buffer::from_str(text))));
        ui.set_root(id);
        ui.set_viewport(Size::new(w, h));
        let mut m = MonoMeasure;
        ui.set_focus(Some(id), &mut m);
        ui.paint(&mut m);
        Self { ui, id, m }
    }

    fn view(&self) -> &EditorView {
        self.ui.widget::<EditorView>(self.id).expect("editor")
    }

    fn text(&self) -> String {
        self.view().editor().buffer().to_string()
    }

    fn sels(&self) -> Vec<(usize, usize)> {
        self.view()
            .editor()
            .selections()
            .iter()
            .map(|s| (s.anchor, s.head))
            .collect()
    }

    fn set(&mut self, f: impl FnOnce(&mut EditorView)) {
        self.ui.update(self.id, f);
        self.ui.request_paint(self.id);
    }

    fn ev(&mut self, e: Event) {
        self.ui.dispatch(e, &mut self.m);
    }

    fn key(&mut self, n: NamedKey, m: Modifiers) {
        self.ev(Event::Key(KeyEvent::named(n, m)));
    }

    fn ch(&mut self, c: &str, m: Modifiers) {
        self.ev(Event::Key(KeyEvent::character(c, m)));
    }

    fn typ(&mut self, s: &str) {
        for c in s.chars() {
            self.ch(&c.to_string(), Modifiers::NONE);
        }
    }

    /// Window position of (row, column) in the text area.
    fn at(row: usize, col: f32) -> Point {
        Point::new(TEXT_X + col * ADV + 1.0, row as f32 * LH + LH / 2.0)
    }

    fn click(&mut self, p: Point, m: Modifiers) {
        self.press(p, m, PointerButton::Primary);
        self.release(p, PointerButton::Primary);
    }

    fn press(&mut self, p: Point, m: Modifiers, button: PointerButton) {
        self.ev(Event::PointerMove {
            pos: p,
            modifiers: m,
        });
        self.ev(Event::PointerDown {
            pos: p,
            button,
            modifiers: m,
            clicks: 1,
        });
    }

    fn release(&mut self, p: Point, button: PointerButton) {
        self.ev(Event::PointerUp {
            pos: p,
            button,
            modifiers: Modifiers::NONE,
        });
    }

    fn paint(&mut self) -> patina_ui::Scene {
        self.ui.paint(&mut self.m)
    }
}

fn mods(ctrl: bool, shift: bool, alt: bool) -> Modifiers {
    Modifiers {
        ctrl,
        shift,
        alt,
        meta: false,
    }
}

#[test]
fn paints_lines_numbers_and_caret() {
    let mut t = T::new("fn main() {\n\tlet x = 1;\n}\n");
    let s = t.paint();
    let texts: Vec<&str> = s.texts().map(|p| p.text.as_str()).collect();
    assert!(texts.contains(&"fn main() {"));
    assert!(
        texts.contains(&"    let x = 1;"),
        "tabs expanded: {texts:?}"
    );
    for n in ["1", "2", "3", "4"] {
        assert!(texts.contains(&n), "line number {n}");
    }
    // A caret at the start of the first row (2 px wide), plus the current
    // line highlight.
    let caret_color = patina_ui::theme::Theme::default().colors.caret;
    let carets: Vec<_> = s.layers[0]
        .quads
        .iter()
        .filter(|q| q.color == caret_color && q.rect.w == 2.0)
        .collect();
    assert_eq!(carets.len(), 1);
    assert!((carets[0].rect.x - TEXT_X).abs() < 0.01);
    assert_eq!(t.ui.ime_area().map(|r| r.y), Some(0.0));
}

#[test]
fn typing_edits_and_reports() {
    let mut t = T::new("");
    t.typ("héllo");
    t.key(NamedKey::Enter, Modifiers::NONE);
    t.typ("x");
    assert_eq!(
        t.text(),
        format!("héllo{}x", patina_text::LineEnding::native().as_str())
    );
    let actions = t.ui.take_actions();
    assert!(
        actions
            .iter()
            .all(|a| matches!(a.kind, ActionKind::TextChanged | ActionKind::Focused))
    );
    t.key(NamedKey::ArrowLeft, Modifiers::NONE);
    let actions = t.ui.take_actions();
    assert_eq!(
        actions.last().map(|a| &a.kind),
        Some(&ActionKind::CaretMoved)
    );
    t.ch("z", Modifiers::CTRL);
    assert_eq!(
        t.text(),
        format!("héllo{}", patina_text::LineEnding::native().as_str())
    );
    t.ch("z", Modifiers::CTRL);
    t.ch("z", Modifiers::CTRL);
    assert_eq!(t.text(), "", "undo steps: typing, newline, typing");
    // Unbound shortcuts bubble (not handled).
    t.ch("q", Modifiers::CTRL);
    assert_eq!(t.text(), "");
}

#[test]
fn escape_bubbles_when_nothing_to_collapse() {
    let mut t = T::new("abc");
    t.set(|v| {
        v.editor_mut()
            .set_selections(Selections::single(Selection::new(0, 2)))
    });
    let mut cb = patina_ui::MemoryClipboard::default();
    assert!(
        t.ui.update(t.id, |v: &mut EditorView| v
            .run(&crate::Command::Collapse, &mut cb))
            .unwrap()
    );
    assert!(
        !t.ui
            .update(t.id, |v: &mut EditorView| v
                .run(&crate::Command::Collapse, &mut cb))
            .unwrap()
    );
}

#[test]
fn mouse_click_double_triple_and_drag() {
    let mut t = T::new("alpha beta gamma\nsecond line\n");
    t.click(T::at(0, 7.0), Modifiers::NONE);
    assert_eq!(t.sels(), vec![(7, 7)]);
    // Double click selects the word; triple click the line.
    let p = T::at(0, 7.0);
    for (clicks, want) in [(2u8, (6, 10)), (3, (0, 17))] {
        t.ev(Event::PointerDown {
            pos: p,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
            clicks,
        });
        t.release(p, PointerButton::Primary);
        assert_eq!(t.sels(), vec![want], "{clicks} clicks");
    }
    // Drag from (0,2) to (1,3).
    t.press(T::at(0, 2.0), Modifiers::NONE, PointerButton::Primary);
    t.ev(Event::PointerMove {
        pos: T::at(1, 3.0),
        modifiers: Modifiers::NONE,
    });
    t.release(T::at(1, 3.0), PointerButton::Primary);
    assert_eq!(t.sels(), vec![(2, 20)]);
    // The selection went to the primary clipboard.
    assert_eq!(
        t.ui.clipboard().get(ClipboardKind::Primary).as_deref(),
        Some("pha beta gamma\nsec")
    );
    // Shift+click extends.
    t.click(T::at(0, 1.0), Modifiers::SHIFT);
    assert_eq!(t.sels(), vec![(2, 1)]);
    // Clicking below the text goes to the end.
    t.click(Point::new(TEXT_X + 5.0, 300.0), Modifiers::NONE);
    assert_eq!(t.sels(), vec![(29, 29)]);
}

#[test]
fn alt_click_adds_and_removes_carets() {
    let mut t = T::new("aaaa\nbbbb\ncccc");
    t.click(T::at(0, 1.0), Modifiers::NONE);
    let alt = mods(false, false, true);
    t.click(T::at(1, 2.0), alt);
    t.click(T::at(2, 3.0), alt);
    assert_eq!(t.sels(), vec![(1, 1), (7, 7), (13, 13)]);
    t.typ("X");
    assert_eq!(t.text(), "aXaaa\nbbXbb\ncccXc");
    // Alt+click on an existing caret removes it.
    t.click(T::at(1, 3.0), alt);
    assert_eq!(t.sels().len(), 2);
}

#[test]
fn column_selection_with_shift_alt_and_middle_drag() {
    let mut t = T::new("abcdef\nab\nabcdef");
    t.click(T::at(0, 1.0), Modifiers::NONE);
    t.click(T::at(2, 4.0), mods(false, true, true));
    assert_eq!(t.sels(), vec![(1, 4), (8, 9), (11, 14)]);
    // Middle drag: a box from (0,2) to (2,5).
    t.press(T::at(0, 2.0), Modifiers::NONE, PointerButton::Middle);
    t.ev(Event::PointerMove {
        pos: T::at(2, 5.0),
        modifiers: Modifiers::NONE,
    });
    t.release(T::at(2, 5.0), PointerButton::Middle);
    assert_eq!(t.sels(), vec![(2, 5), (9, 9), (12, 15)]);
}

#[test]
fn gutter_click_selects_lines() {
    let mut t = T::new("one\ntwo\nthree\n");
    t.click(Point::new(5.0, LH * 1.5), Modifiers::NONE);
    assert_eq!(t.sels(), vec![(4, 8)]);
    t.click(Point::new(5.0, LH * 2.5), Modifiers::SHIFT);
    assert_eq!(t.sels(), vec![(4, 14)]);
}

#[test]
fn middle_click_pastes_primary() {
    let mut t = T::new("abc\n");
    t.ui.clipboard().set(ClipboardKind::Primary, "XY".into());
    let p = T::at(0, 1.0);
    t.press(p, Modifiers::NONE, PointerButton::Middle);
    t.release(p, PointerButton::Middle);
    assert_eq!(t.text(), "aXYbc\n");
}

#[test]
fn clipboard_multicursor_and_whole_lines() {
    let mut t = T::new("one\ntwo\n");
    t.ui.set_clipboard(Box::new(patina_ui::MemoryClipboard::default()));
    // Copy with an empty selection copies the line; paste puts it above.
    t.click(T::at(1, 1.0), Modifiers::NONE);
    t.ch("c", Modifiers::CTRL);
    assert_eq!(
        t.ui.clipboard().get(ClipboardKind::Clipboard).as_deref(),
        Some("two\n")
    );
    t.click(T::at(0, 2.0), Modifiers::NONE);
    t.ch("v", Modifiers::CTRL);
    assert_eq!(t.text(), "two\none\ntwo\n");
    assert_eq!(t.sels(), vec![(6, 6)], "caret stays in its line");
    // Two selections copied, pasted with two carets: one each.
    t.set(|v| {
        v.editor_mut().set_selections(Selections::new(
            vec![Selection::new(0, 3), Selection::new(4, 7)],
            0,
        ))
    });
    t.ch("c", Modifiers::CTRL);
    t.set(|v| {
        v.editor_mut().set_selections(Selections::new(
            vec![Selection::caret(11), Selection::caret(12)],
            0,
        ))
    });
    t.ch("v", Modifiers::CTRL);
    assert_eq!(t.text(), "two\none\ntwotwo\none");
    // Cut with an empty selection removes the line.
    t.click(T::at(0, 0.0), Modifiers::NONE);
    t.ch("x", Modifiers::CTRL);
    assert_eq!(t.text(), "one\ntwotwo\none");
    // Shift+Insert pastes it back above.
    t.key(NamedKey::Insert, Modifiers::SHIFT);
    assert_eq!(t.text(), "two\none\ntwotwo\none");
}

#[test]
fn ime_preedit_is_drawn_inline_and_commits() {
    let mut t = T::new("ab");
    t.click(T::at(0, 1.0), Modifiers::NONE);
    t.ev(Event::Ime(ImeEvent::Preedit("にほ".into(), Some((3, 3)))));
    let s = t.paint();
    assert!(s.texts().any(|p| p.text == "aにほb"), "pre-edit spliced in");
    // The IME area follows the pre-edit cursor (after "aに").
    let area = t.ui.ime_area().expect("ime area");
    assert!((area.x - (TEXT_X + 2.0 * ADV)).abs() < 0.01, "{area:?}");
    // Keys go to the IME while composing.
    t.typ("q");
    assert_eq!(t.text(), "ab");
    t.ev(Event::Ime(ImeEvent::Commit("日本".into())));
    assert_eq!(t.text(), "a日本b");
    assert_eq!(t.view().preedit(), None);
}

#[test]
fn horizontal_scroll_follows_the_caret() {
    let long = "x".repeat(300);
    let mut t = T::new(&long);
    t.paint();
    t.key(NamedKey::End, Modifiers::NONE);
    t.paint();
    let v = t.view();
    assert!(v.scroll_x() > 0.0, "scrolled right");
    let caret_x = TEXT_X + 300.0 * ADV - v.scroll_x();
    assert!(caret_x < 600.0, "caret visible at {caret_x}");
    // Shift+wheel scrolls horizontally.
    t.key(NamedKey::Home, Modifiers::NONE);
    t.paint();
    assert_eq!(t.view().scroll_x(), 0.0);
    t.ev(Event::Wheel {
        pos: Point::new(100.0, 10.0),
        dx: 0.0,
        dy: 50.0,
        phase: ScrollPhase::Moved,
        modifiers: Modifiers::SHIFT,
    });
    assert_eq!(t.view().scroll_x(), 50.0);
    assert_eq!(t.view().scroll_y(), 0.0);
}

#[test]
fn vertical_scroll_and_paging() {
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let mut t = T::new(&text);
    t.ev(Event::Wheel {
        pos: Point::new(100.0, 10.0),
        dx: 0.0,
        dy: 100.0,
        phase: ScrollPhase::Moved,
        modifiers: Modifiers::NONE,
    });
    let s = t.paint();
    assert_eq!(t.view().scroll_y(), 100.0);
    assert!(s.texts().any(|p| p.text == "line 5" && p.origin.y == 0.0));
    assert!(!s.texts().any(|p| p.text == "line 4"), "scrolled out");
    // Page down: the caret moves a page (19 rows) and so does the view.
    t.click(T::at(0, 0.0), Modifiers::NONE);
    let caret_before = t.sels()[0].1;
    t.key(NamedKey::PageDown, Modifiers::NONE);
    let line = t.view().editor().caret_line_col().0;
    assert_eq!(caret_before, t.view().editor().buffer().line_to_char(5));
    assert_eq!(line, 5 + 19);
    assert_eq!(t.view().scroll_y(), 100.0 + 19.0 * LH);
    // Ctrl+Down scrolls without moving the caret.
    t.key(NamedKey::ArrowDown, Modifiers::CTRL);
    assert_eq!(t.view().editor().caret_line_col().0, 24);
    assert_eq!(t.view().scroll_y(), 100.0 + 20.0 * LH);
    // The scroll range ends with the last line at the top.
    let v = t.view();
    assert_eq!(v.max_scroll_y(), 200.0 * LH);
}

#[test]
fn soft_wrap_rows_and_row_motion() {
    // 600 px wide: text area 600 - 57.2 - 8 = 534.8 px → 63 columns.
    let line = "word ".repeat(30); // 150 chars → 3 rows
    let mut t = T::new(&format!("{line}\nnext"));
    t.ch("z", mods(false, false, true)); // Alt+Z
    assert!(t.view().word_wrap());
    let s = t.paint();
    let rows: Vec<&str> = s
        .texts()
        .filter(|p| p.text.starts_with("word"))
        .map(|p| p.text.as_str())
        .collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows.iter().all(|r| r.len() <= 63));
    assert!(
        s.texts()
            .any(|p| p.text == "next" && p.origin.y == 3.0 * LH)
    );
    // Down moves by display rows, keeping the column.
    t.click(T::at(0, 2.0), Modifiers::NONE);
    t.key(NamedKey::ArrowDown, Modifiers::NONE);
    let first_row_len = rows[0].chars().count();
    assert_eq!(t.sels(), vec![(first_row_len + 2, first_row_len + 2)]);
    t.key(NamedKey::ArrowDown, Modifiers::NONE);
    t.key(NamedKey::ArrowDown, Modifiers::NONE);
    assert_eq!(t.view().editor().caret_line_col(), (1, 2));
    // Editing keeps the wrap map in sync.
    t.key(NamedKey::Home, mods(true, false, false));
    t.typ("prefix prefix ");
    let s = t.paint();
    assert!(s.texts().any(|p| p.text == "next"));
    t.ch("z", mods(false, false, true));
    assert!(!t.view().word_wrap());
}

#[test]
fn many_carets_paint_only_visible_ones() {
    let text: String = (0..5000).map(|_| "abc\n").collect();
    let mut t = T::new(&text);
    let sels: Vec<Selection> = (0..5000).map(|i| Selection::caret(i * 4 + 1)).collect();
    t.set(|v| v.editor_mut().set_selections(Selections::new(sels, 0)));
    let s = t.paint();
    let caret = patina_ui::theme::Theme::default().colors.caret;
    let n = s.layers[0]
        .quads
        .iter()
        .filter(|q| q.color == caret && q.rect.w == 2.0)
        .count();
    assert_eq!(n, 20, "visible rows only");
    t.typ("x");
    assert!(t.text().starts_with("axbc\naxbc\n"));
}

#[test]
fn unfocused_editor_hides_carets_and_dims_selection() {
    let mut t = T::new("abc");
    t.set(|v| {
        v.editor_mut()
            .set_selections(Selections::single(Selection::new(0, 2)))
    });
    t.ui.set_focus(None, &mut t.m);
    let s = t.paint();
    let th = patina_ui::theme::Theme::default();
    assert!(!s.layers[0].quads.iter().any(|q| q.color == th.colors.caret));
    assert!(
        s.layers[0]
            .quads
            .iter()
            .any(|q| q.color == th.colors.selection_inactive)
    );
}

#[test]
fn find_matches_are_painted_and_occurrence_commands_run() {
    let mut t = T::new("foo bar foo\nfoo");
    t.set(|v| v.set_find_matches(vec![0..3, 8..11, 12..15], Some(1)));
    let s = t.paint();
    let th = patina_ui::theme::Theme::default();
    let count = |color| {
        s.layers[0]
            .quads
            .iter()
            .filter(|q| q.color == color)
            .count()
    };
    assert_eq!(count(th.colors.find_match), 2);
    assert_eq!(count(th.colors.find_match_current), 1);
    // Ctrl+D through the command ID.
    t.set(|v| v.editor_mut().set_caret(1));
    t.set(|v| {
        let mut c = patina_ui::MemoryClipboard::default();
        let cmd =
            crate::Command::from_id("editor.action.addSelectionToNextFindMatch", None).unwrap();
        v.run(&cmd, &mut c);
        v.run(&cmd, &mut c);
    });
    let n =
        t.ui.widget::<EditorView>(t.id)
            .unwrap()
            .editor()
            .selections()
            .len();
    assert_eq!(n, 2);
}

/// Records prefetch hints.
#[derive(Default)]
struct Recorder {
    inner: MonoMeasure,
    prefetched: Vec<String>,
    /// Rows hinted with colored spans.
    colored: usize,
}

impl TextMeasure for Recorder {
    fn width(&mut self, text: &str, style: &TextStyle) -> f32 {
        self.inner.width(text, style)
    }
    fn x_for_index(&mut self, text: &str, style: &TextStyle, index: usize) -> f32 {
        self.inner.x_for_index(text, style, index)
    }
    fn index_for_x(&mut self, text: &str, style: &TextStyle, x: f32) -> usize {
        self.inner.index_for_x(text, style, x)
    }
    fn prefetch(&mut self, lines: &[String], _style: &TextStyle) {
        self.prefetched.extend_from_slice(lines);
    }
    fn prefetch_rich(&mut self, lines: &[(String, Vec<patina_ui::TextSpan>)], _style: &TextStyle) {
        self.prefetched.extend(lines.iter().map(|(t, _)| t.clone()));
        self.colored += lines.iter().filter(|(_, s)| !s.is_empty()).count();
    }
}

#[test]
fn shapes_the_next_page_in_the_scroll_direction() {
    let text: String = (0..100).map(|i| format!("l{i}\n")).collect();
    let mut t = T::new(&text);
    let mut r = Recorder::default();
    t.ui.request_paint(t.id);
    t.ui.paint(&mut r);
    assert_eq!(r.prefetched.first().map(String::as_str), Some("l21"));
    assert_eq!(r.prefetched.len(), 21);
    // Scrolling up asks for the rows above.
    t.ev(Event::Wheel {
        pos: Point::new(100.0, 10.0),
        dx: 0.0,
        dy: 1000.0,
        phase: ScrollPhase::Moved,
        modifiers: Modifiers::NONE,
    });
    t.ev(Event::Wheel {
        pos: Point::new(100.0, 10.0),
        dx: 0.0,
        dy: -100.0,
        phase: ScrollPhase::Moved,
        modifiers: Modifiers::NONE,
    });
    r.prefetched.clear();
    t.ui.paint(&mut r);
    // Top row is 45 (900 px); ahead: 44, 43, …
    assert_eq!(r.prefetched.first().map(String::as_str), Some("l44"));
}

// ----- accessibility ------------------------------------------------------

fn runs(update: &accesskit::TreeUpdate) -> Vec<&accesskit::Node> {
    update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::TextRun)
        .map(|(_, n)| n)
        .collect()
}

#[test]
fn a11y_exposes_lines_as_runs_with_paragraph_ends() {
    let mut t = T::new("fn main() {}\r\nsecond\nlast");
    let u = t.ui.accessibility(1.0, "w");
    let r = runs(&u);
    let values: Vec<&str> = r.iter().map(|n| n.value().unwrap()).collect();
    assert_eq!(values, vec!["fn main() {}\n", "second\n", "last"]);
    assert_eq!(r[0].word_starts(), &[0, 3]);
    let editor = u
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::MultilineTextInput)
        .expect("editor node")
        .1
        .clone();
    let sel = editor.text_selection().expect("selection");
    assert_eq!(sel.focus.character_index, 0);
    // Positions are on the grid.
    let x = r[1].character_positions().map(|p| p[2]).unwrap();
    assert!((x - 2.0 * ADV).abs() < 1e-3, "{x}");
}

#[test]
fn a11y_splits_long_lines_and_links_them() {
    let long = "ab ".repeat(150); // 450 chars
    let mut t = T::new(&long);
    let u = t.ui.accessibility(1.0, "w");
    let r = runs(&u);
    assert_eq!(r.len(), 3);
    assert!(
        r.iter()
            .all(|n| n.character_lengths().len() <= crate::MAX_RUN_CHARS)
    );
    assert!(r[0].next_on_line().is_some());
    assert!(r[1].previous_on_line().is_some() && r[1].next_on_line().is_some());
    assert!(r[2].next_on_line().is_none());
    let total: usize = r.iter().map(|n| n.character_lengths().len()).sum();
    assert_eq!(total, 450);
}

#[test]
fn a11y_window_follows_the_caret_in_large_documents() {
    let text: String = (0..10_000).map(|i| format!("{i}\n")).collect();
    let mut t = T::new(&text);
    let u = t.ui.accessibility(1.0, "w");
    assert_eq!(runs(&u).len(), crate::WINDOW_LINES / 2);
    t.key(NamedKey::End, Modifiers::CTRL);
    t.paint();
    let u = t.ui.accessibility(1.0, "w");
    let r = runs(&u);
    assert_eq!(r.last().unwrap().value(), Some(""), "last (empty) line");
    assert_eq!(r.first().unwrap().value(), Some("9800\n"));
}

#[test]
fn a11y_set_selection_moves_the_caret() {
    let mut t = T::new("hello\nworld\n");
    let u = t.ui.accessibility(1.0, "w");
    let (editor_id, _) = u
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::MultilineTextInput)
        .unwrap();
    let run_ids: Vec<accesskit::NodeId> = u
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::TextRun)
        .map(|(id, _)| *id)
        .collect();
    let pos = |node, i| accesskit::TextPosition {
        node,
        character_index: i,
    };
    let req = accesskit::ActionRequest {
        action: accesskit::Action::SetTextSelection,
        target_tree: accesskit::TreeId::ROOT,
        target_node: *editor_id,
        data: Some(accesskit::ActionData::SetTextSelection(
            accesskit::TextSelection {
                anchor: pos(run_ids[0], 1),
                focus: pos(run_ids[1], 3),
            },
        )),
    };
    t.ui.a11y_action(&req, &mut t.m);
    assert_eq!(t.sels(), vec![(1, 9)]);
}

#[test]
fn rows_ahead_are_prefetched_with_their_colors() {
    let text: String = (0..100).map(|i| format!("fn f{i}() {{}}\n")).collect();
    let mut t = T::new(&text);
    let lang = patina_syntax::languages::detect(Some(std::path::Path::new("a.rs")), "", &[]);
    t.ui.update::<EditorView, _>(t.id, |v| v.set_language(lang, std::sync::Arc::new(|| {})));
    let mut ok = false;
    t.ui.update::<EditorView, _>(t.id, |v| {
        ok = v.wait_syntax(std::time::Duration::from_secs(20))
    });
    assert!(ok);
    let mut r = Recorder::default();
    t.ui.request_paint(t.id);
    t.ui.paint(&mut r);
    assert!(!r.prefetched.is_empty());
    assert_eq!(
        r.colored,
        r.prefetched.len(),
        "every row ahead has its keyword colored"
    );
}

#[test]
fn markers_follow_edits_and_are_drawn_as_squiggles() {
    use crate::{Marker, Severity};
    let mut t = T::new("let bad = 1;\nok\n");
    t.set(|v| {
        v.set_markers(vec![
            Marker {
                bytes: 4..7,
                severity: Severity::Error,
            },
            Marker {
                bytes: 13..13,
                severity: Severity::Warning,
            },
            Marker {
                bytes: 0..3,
                severity: Severity::Hint,
            },
        ])
    });
    let s = t.paint();
    let th = patina_ui::theme::Theme::default();
    let quads = |s: &patina_ui::Scene, c| {
        s.layers[0]
            .quads
            .iter()
            .filter(|q| q.color == c)
            .map(|q| q.rect)
            .collect::<Vec<_>>()
    };
    let err = quads(&s, th.colors.error);
    // A wave of 2 px steps under "bad" (3 chars), alternating rows.
    assert_eq!(err.len(), (3.0 * ADV / 2.0).ceil() as usize);
    assert!(err.iter().all(|r| r.y >= LH - 4.0 && r.y < LH));
    assert!((err[0].x - TEXT_X).abs() < 1e-3 + 4.0 * ADV);
    // An empty range still shows; hints are not drawn.
    assert!(!quads(&s, th.colors.warning).is_empty());
    assert!(quads(&s, th.colors.info).is_empty());
    // Typing before them moves them (bytes).
    t.set(|v| v.editor_mut().set_caret(0));
    t.typ("éé");
    let m = t.view().markers().to_vec();
    assert_eq!(m[0].bytes, 4..7, "an insertion at a start pushes it");
    assert_eq!(m[1].bytes, 8..11);
    // Deleting the marked text collapses it.
    t.set(|v| {
        v.editor_mut()
            .set_selections(Selections::single(Selection::new(6, 9)));
    });
    t.key(NamedKey::Backspace, Modifiers::NONE);
    let m = t.view().markers().to_vec();
    assert_eq!(
        m.iter()
            .find(|m| m.severity == Severity::Error)
            .unwrap()
            .bytes,
        8..8
    );
}

#[test]
fn sync_edits_collect_until_taken() {
    use patina_text::TextEdits;
    let mut t = T::new("abc");
    // Not tracking: callers get "everything".
    t.set(|v| assert_eq!(v.take_sync_edits(), TextEdits::All));
    t.set(|v| v.track_edits(true));
    t.set(|v| assert_eq!(v.take_sync_edits(), TextEdits::All, "starts with all"));
    t.set(|v| assert_eq!(v.take_sync_edits(), TextEdits::None));
    t.set(|v| v.editor_mut().set_caret(3));
    t.typ("de");
    // The syntax already took the buffer's log at paint; the view kept
    // a copy.
    t.paint();
    t.set(|v| match v.take_sync_edits() {
        TextEdits::Some(e) => {
            assert_eq!(e.len(), 2);
            assert_eq!((e[1].start_byte, e[1].new_end_byte), (4, 5));
        }
        other => panic!("{other:?}"),
    });
    t.set(|v| v.set_editor(Editor::new(Buffer::from_str("new"))));
    t.set(|v| assert_eq!(v.take_sync_edits(), TextEdits::All));
}

#[test]
fn resting_pointer_reports_a_hover_target() {
    let mut t = T::new("hello world\n");
    t.set(|v| v.hover_delay = Some(std::time::Duration::from_millis(10)));
    let p = T::at(0, 7.0);
    t.ev(Event::PointerMove {
        pos: p,
        modifiers: Modifiers::NONE,
    });
    t.ui.take_actions();
    t.ui.tick(
        std::time::Instant::now() + std::time::Duration::from_millis(50),
        &mut t.m,
    );
    let acts = t.ui.take_actions();
    assert!(
        acts.iter().any(|a| a.kind == ActionKind::PointerRested),
        "{acts:?}"
    );
    assert_eq!(t.view().hover_target().map(|h| h.0), Some(7));
    // Leaving the shown range ends the hover.
    t.set(|v| v.set_hover_shown(Some(6..11)));
    t.ev(Event::PointerMove {
        pos: T::at(0, 1.0),
        modifiers: Modifiers::NONE,
    });
    let acts = t.ui.take_actions();
    assert!(acts.iter().any(|a| a.kind == ActionKind::HoverEnded));
}
