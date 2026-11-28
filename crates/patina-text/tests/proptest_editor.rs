//! Property tests: the Editor must agree with a naive `Vec<char>` model, and
//! the selection must always stay inside the buffer.

use patina_text::{Buffer, Editor, Motion, Selection};
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    Insert(String),
    Backspace,
    Delete,
    Move(Motion, bool),
    SetCaret(usize),
    ExtendTo(usize),
    SelectAll,
}

fn text_strategy() -> impl Strategy<Value = String> {
    // Mix ASCII, newlines (incl. CRLF), and multi-byte chars.
    proptest::collection::vec(
        prop_oneof![
            Just("a".to_string()),
            Just("xyz".to_string()),
            Just("\n".to_string()),
            Just("\r\n".to_string()),
            Just("\r".to_string()),
            Just("é".to_string()),
            Just("日本".to_string()),
            Just("🦀".to_string()),
        ],
        0..4,
    )
    .prop_map(|v| v.concat())
}

fn motion_strategy() -> impl Strategy<Value = Motion> {
    prop_oneof![
        Just(Motion::Left),
        Just(Motion::Right),
        Just(Motion::Up),
        Just(Motion::Down),
        Just(Motion::LineStart),
        Just(Motion::LineEnd),
        Just(Motion::BufferStart),
        Just(Motion::BufferEnd),
        (0usize..5).prop_map(Motion::PageUp),
        (0usize..5).prop_map(Motion::PageDown),
    ]
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => text_strategy().prop_map(Op::Insert),
        1 => Just(Op::Backspace),
        1 => Just(Op::Delete),
        3 => (motion_strategy(), any::<bool>()).prop_map(|(m, e)| Op::Move(m, e)),
        1 => (0usize..64).prop_map(Op::SetCaret),
        1 => (0usize..64).prop_map(Op::ExtendTo),
        1 => Just(Op::SelectAll),
    ]
}

/// Model of the edit operations on a plain char vector.
struct Model {
    chars: Vec<char>,
}

impl Model {
    fn apply_insert(&mut self, sel: Selection, text: &str) {
        let r = sel.range();
        self.chars.splice(r, text.chars());
    }
    fn remove(&mut self, r: std::ops::Range<usize>) {
        self.chars.drain(r);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn editor_matches_model(initial in text_strategy(), ops in proptest::collection::vec(op_strategy(), 0..60)) {
        let mut ed = Editor::new(Buffer::from_str(&initial));
        let mut model = Model { chars: initial.chars().collect() };

        for op in ops {
            let before = ed.selection;
            let len_before = ed.buffer.len_chars();
            match op {
                Op::Insert(t) => {
                    model.apply_insert(before, &t);
                    ed.insert(&t);
                    // Caret lands after the inserted text, or one further if
                    // the insert completed a "\r\n" pair across the caret.
                    let expect = before.range().start + t.chars().count();
                    prop_assert!(ed.selection.is_empty());
                    prop_assert!(ed.selection.head == expect || ed.selection.head == expect + 1);
                }
                Op::Backspace => {
                    ed.backspace();
                    let removed = len_before - ed.buffer.len_chars();
                    if before.is_empty() {
                        prop_assert!(removed <= 2);
                        model.remove(before.head - removed..before.head);
                    } else {
                        prop_assert_eq!(removed, before.range().len());
                        model.remove(before.range());
                    }
                }
                Op::Delete => {
                    ed.delete_forward();
                    let removed = len_before - ed.buffer.len_chars();
                    if before.is_empty() {
                        prop_assert!(removed <= 2);
                        model.remove(before.head..before.head + removed);
                    } else {
                        model.remove(before.range());
                    }
                }
                Op::Move(m, extend) => {
                    ed.move_caret(m, extend);
                    if extend {
                        prop_assert_eq!(ed.selection.anchor, before.anchor);
                    }
                }
                Op::SetCaret(p) => ed.set_caret(p),
                Op::ExtendTo(p) => ed.extend_to(p),
                Op::SelectAll => ed.select_all(),
            }
            let len = ed.buffer.len_chars();
            prop_assert!(ed.selection.anchor <= len && ed.selection.head <= len);
            // Carets never land between '\r' and '\n'.
            let rope = ed.buffer.rope();
            let h = ed.selection.head;
            prop_assert!(!(h > 0 && h < len && rope.char(h - 1) == '\r' && rope.char(h) == '\n'));
        }
        prop_assert_eq!(ed.buffer.to_string(), model.chars.iter().collect::<String>());
    }

    #[test]
    fn line_col_roundtrip(text in text_strategy(), pos in 0usize..64) {
        let b = Buffer::from_str(&text);
        let pos = pos.min(b.len_chars());
        let (l, c) = b.char_to_line_col(pos);
        // Positions inside a terminator clamp to the line end; everything else roundtrips.
        let back = b.line_col_to_char(l, c);
        prop_assert!(back <= pos);
        if c <= b.line_len(l) {
            prop_assert_eq!(back, pos);
        }
    }
}
