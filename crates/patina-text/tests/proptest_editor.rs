//! Property tests for the text model.

use patina_text::io::{TextEncoding, decode, encode};
use patina_text::{
    Assoc, Buffer, Change, ChangeSet, Editor, Motion, Selection, Selections, motion,
};
use proptest::prelude::*;
use std::collections::HashMap;

// ----- strategies -------------------------------------------------------

/// Text with the tricky parts: CRLF, lone CR, tabs, combining marks, emoji.
fn text_strategy(max: usize) -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            4 => Just("a"),
            2 => Just("bc"),
            2 => Just(" "),
            2 => Just("\n"),
            1 => Just("\r\n"),
            1 => Just("\r"),
            1 => Just("\t"),
            1 => Just("."),
            1 => Just("é"),
            1 => Just("e\u{301}"),
            1 => Just("🦀"),
            1 => Just("👍🏽"),
        ],
        0..max,
    )
    .prop_map(|v| v.concat())
}

fn ascii_strategy(max: usize) -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![Just('a'), Just('b'), Just('\n'), Just('.')],
        0..max,
    )
    .prop_map(|v| v.into_iter().collect())
}

fn selections_for(buf: &Buffer, raw: &[(usize, usize)]) -> Selections {
    let len = buf.len_chars();
    let snap = |p: usize| buf.snap_to_grapheme(p % (len + 1));
    let sels: Vec<Selection> = raw
        .iter()
        .map(|&(a, h)| Selection::new(snap(a), snap(h)))
        .collect();
    Selections::new(sels, 0)
}

fn editor_with(text: &str, raw: &[(usize, usize)]) -> Editor {
    let mut e = Editor::new(Buffer::from_str(text));
    let sels = selections_for(e.buffer(), raw);
    e.set_selections(sels);
    e
}

/// Lines each selection covers; an end at column 0 of a later line does not
/// count that line (as in the editor's line operations).
fn covered_lines(b: &Buffer, sels: &Selections) -> Vec<(usize, usize)> {
    sels.iter()
        .map(|s| {
            let l0 = b.char_to_line(s.start());
            let mut l1 = b.char_to_line(s.end());
            if !s.is_empty() && l1 > l0 && s.end() == b.line_to_char(l1) {
                l1 -= 1;
            }
            (l0, l1)
        })
        .collect()
}

fn assert_valid(e: &Editor) -> Result<(), TestCaseError> {
    let b = e.buffer();
    let s = e.selections().as_slice();
    for (i, sel) in s.iter().enumerate() {
        prop_assert!(sel.anchor <= b.len_chars() && sel.head <= b.len_chars());
        prop_assert!(b.is_grapheme_boundary(sel.anchor) && b.is_grapheme_boundary(sel.head));
        if i > 0 {
            prop_assert!(
                s[i - 1].end() <= sel.start(),
                "sorted and non-overlapping: {s:?}"
            );
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
enum Op {
    Insert(String),
    Paste(String),
    Newline,
    Tab,
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    MoveLines(bool),
    CopyLines(bool),
    DeleteLines,
    Indent,
    Outdent,
    Comment,
    LineBelow,
    LineAbove,
    Move(Motion, bool),
    AddCaret(bool),
    SetCaret(usize),
    Undo,
    Redo,
    Earlier,
    Later,
}

fn op_strategy() -> impl Strategy<Value = Op> {
    let motion = prop_oneof![
        Just(Motion::Left),
        Just(Motion::Right),
        Just(Motion::WordLeft),
        Just(Motion::WordRight),
        Just(Motion::Up),
        Just(Motion::Down),
        Just(Motion::LineStart),
        Just(Motion::LineEnd),
        (1usize..4).prop_map(Motion::PageDown),
        (1usize..4).prop_map(Motion::PageUp),
    ];
    prop_oneof![
        4 => text_strategy(3).prop_map(Op::Insert),
        1 => text_strategy(6).prop_map(Op::Paste),
        1 => Just(Op::Newline),
        1 => Just(Op::Tab),
        2 => Just(Op::Backspace),
        1 => Just(Op::Delete),
        1 => Just(Op::DeleteWordLeft),
        1 => Just(Op::DeleteWordRight),
        1 => any::<bool>().prop_map(Op::MoveLines),
        1 => any::<bool>().prop_map(Op::CopyLines),
        1 => Just(Op::DeleteLines),
        1 => Just(Op::Indent),
        1 => Just(Op::Outdent),
        1 => Just(Op::Comment),
        1 => Just(Op::LineBelow),
        1 => Just(Op::LineAbove),
        3 => (motion, any::<bool>()).prop_map(|(m, x)| Op::Move(m, x)),
        1 => any::<bool>().prop_map(Op::AddCaret),
        1 => (0usize..200).prop_map(Op::SetCaret),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
        1 => Just(Op::Earlier),
        1 => Just(Op::Later),
    ]
}

fn run(e: &mut Editor, op: &Op) {
    match op {
        Op::Insert(t) => e.insert(t),
        Op::Paste(t) => e.paste(t),
        Op::Newline => e.insert_newline(),
        Op::Tab => e.tab(),
        Op::Backspace => e.backspace(),
        Op::Delete => e.delete_forward(),
        Op::DeleteWordLeft => e.delete_word_left(),
        Op::DeleteWordRight => e.delete_word_right(),
        Op::MoveLines(d) => e.move_lines(*d),
        Op::CopyLines(d) => e.copy_lines(*d),
        Op::DeleteLines => e.delete_lines(),
        Op::Indent => e.indent_lines(),
        Op::Outdent => e.outdent_lines(),
        Op::Comment => e.toggle_line_comment("//"),
        Op::LineBelow => e.insert_line_below(),
        Op::LineAbove => e.insert_line_above(),
        Op::Move(m, x) => e.move_caret(*m, *x),
        Op::AddCaret(d) => e.add_caret_vertical(*d),
        Op::SetCaret(p) => e.set_caret(*p),
        Op::Undo => {
            e.undo();
        }
        Op::Redo => {
            e.redo();
        }
        Op::Earlier => {
            e.earlier();
        }
        Op::Later => {
            e.later();
        }
    }
}

fn is_history(op: &Op) -> bool {
    matches!(op, Op::Undo | Op::Redo | Op::Earlier | Op::Later)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// ChangeSet application agrees with a naive model; the inverse undoes
    /// it; mapping is monotonic and in bounds.
    #[test]
    fn changeset_apply_invert_map(
        text in text_strategy(30),
        raw in proptest::collection::vec((0usize..80, 0usize..6, text_strategy(3)), 0..6),
        probes in proptest::collection::vec(0usize..80, 0..8),
    ) {
        let mut buf = Buffer::from_str(&text);
        let len = buf.len_chars();
        let changes: Vec<Change> = raw.into_iter().map(|(s, l, t)| {
            let s = s % (len + 1);
            Change::new(s..(s + l).min(len), t)
        }).collect();
        let cs = ChangeSet::new(changes);
        // Model: apply the merged changes back to front on a char vector.
        let mut model: Vec<char> = text.chars().collect();
        for c in cs.changes().iter().rev() {
            model.splice(c.range.clone(), c.text.chars());
        }
        let inv = cs.apply(&mut buf);
        prop_assert_eq!(buf.to_string(), model.iter().collect::<String>());
        prop_assert_eq!(buf.len_chars() as isize, len as isize + cs.len_delta());
        inv.apply(&mut buf);
        prop_assert_eq!(buf.to_string(), text);

        let mut probes: Vec<usize> = probes.into_iter().map(|p| p % (len + 1)).collect();
        probes.sort_unstable();
        for assoc in [Assoc::Before, Assoc::After] {
            let mapped: Vec<usize> = probes.iter().map(|&p| cs.map(p, assoc)).collect();
            prop_assert!(mapped.windows(2).all(|w| w[0] <= w[1]), "monotonic: {mapped:?}");
            prop_assert!(mapped.iter().all(|&m| m <= model.len()));
        }
    }

    /// Multicursor typing / deleting matches a model (ASCII without CR, so
    /// chars are graphemes; tab-stop backspace disabled).
    #[test]
    fn multicursor_matches_model(
        text in ascii_strategy(40),
        raw in proptest::collection::vec((0usize..60, 0usize..60), 1..6),
        ops in proptest::collection::vec(prop_oneof![
            ascii_strategy(3).prop_map(Some),
            Just(None), // backspace
        ], 1..20),
    ) {
        let mut e = editor_with(&text, &raw);
        e.indent.insert_spaces = false;
        let mut model: Vec<char> = text.chars().collect();
        let mut sels: Vec<(usize, usize)> = e.selections().iter().map(|s| (s.start(), s.end())).collect();
        for op in ops {
            match &op {
                Some(t) => {
                    e.insert(t);
                    let k = t.chars().count();
                    let mut out = Vec::new();
                    let mut shift = 0isize;
                    for &(s, end) in &sels {
                        let s2 = (s as isize + shift) as usize;
                        let e2 = (end as isize + shift) as usize;
                        model.splice(s2..e2, t.chars());
                        shift += k as isize - (end - s) as isize;
                        out.push((s2 + k, s2 + k));
                    }
                    sels = out;
                }
                None => {
                    e.backspace();
                    let mut out = Vec::new();
                    let mut shift = 0isize;
                    for &(s, end) in &sels {
                        let (s, end) = if s == end { (s.saturating_sub(1), end) } else { (s, end) };
                        let s2 = (s as isize + shift) as usize;
                        let e2 = (end as isize + shift) as usize;
                        model.drain(s2..e2);
                        shift -= (end - s) as isize;
                        out.push((s2, s2));
                    }
                    sels = out;
                }
            }
            sels.dedup();
            prop_assert_eq!(e.buffer().to_string(), model.iter().collect::<String>());
            let got: Vec<(usize, usize)> = e.selections().iter().map(|s| (s.start(), s.end())).collect();
            prop_assert_eq!(&got, &sels);
        }
    }

    /// Any command followed by undo restores the exact text and selections;
    /// selections are always valid.
    #[test]
    fn every_edit_undoes_exactly(
        text in text_strategy(30),
        raw in proptest::collection::vec((0usize..60, 0usize..60), 1..4),
        ops in proptest::collection::vec(op_strategy(), 1..30),
    ) {
        let mut e = editor_with(&text, &raw);
        for op in ops {
            e.break_undo_group();
            let before_text = e.buffer().to_string();
            let before_sel = e.selections().clone();
            let rev = e.revision();
            run(&mut e, &op);
            assert_valid(&e)?;
            if !is_history(&op) && e.revision() != rev {
                let mut probe = e.clone();
                prop_assert!(probe.undo());
                prop_assert_eq!(probe.buffer().to_string(), before_text, "undo of {:?}", op);
                prop_assert_eq!(probe.selections(), &before_sel, "selections after undo of {:?}", op);
            }
        }
    }

    /// The line-edit log covers every changed line: replaying it on the
    /// old line list (marking replaced lines) leaves exactly the unchanged
    /// lines in place, for edits, undo and redo alike.
    #[test]
    fn line_edit_log_covers_changes(
        text in text_strategy(30),
        raw in proptest::collection::vec((0usize..60, 0usize..60), 1..4),
        ops in proptest::collection::vec(op_strategy(), 1..20),
    ) {
        let mut e = editor_with(&text, &raw);
        e.take_line_edits();
        for op in ops {
            let b = e.buffer();
            let mut lines: Vec<Option<String>> =
                (0..b.len_lines()).map(|l| Some(b.line_text(l))).collect();
            run(&mut e, &op);
            match e.take_line_edits() {
                patina_text::LineEdits::None => {
                    let b = e.buffer();
                    let now: Vec<Option<String>> =
                        (0..b.len_lines()).map(|l| Some(b.line_text(l))).collect();
                    prop_assert_eq!(&lines, &now, "unlogged change by {:?}", op);
                }
                patina_text::LineEdits::All => {}
                patina_text::LineEdits::Some(log) => {
                    for le in log {
                        prop_assert!(le.start + le.old_len <= lines.len());
                        lines.splice(le.start..le.start + le.old_len, vec![None; le.new_len]);
                    }
                    let b = e.buffer();
                    prop_assert_eq!(lines.len(), b.len_lines());
                    for (i, l) in lines.iter().enumerate() {
                        if let Some(l) = l {
                            prop_assert_eq!(l, &b.line_text(i), "line {} after {:?}", i, op);
                        }
                    }
                }
            }
        }
    }

    /// Navigating the undo tree always reproduces the exact text recorded
    /// for that state, across branches and typing groups.
    #[test]
    fn undo_tree_states_are_exact(
        text in text_strategy(20),
        ops in proptest::collection::vec(op_strategy(), 1..60),
    ) {
        let mut e = Editor::new(Buffer::from_str(&text));
        let mut states: HashMap<usize, String> = HashMap::new();
        states.insert(0, text.clone());
        for op in ops {
            run(&mut e, &op);
            let cur = e.history().current();
            let now = e.buffer().to_string();
            if is_history(&op) {
                prop_assert_eq!(states.get(&cur), Some(&now), "state {} after {:?}", cur, op);
            } else {
                // A new or (merged) updated state.
                states.insert(cur, now);
            }
            assert_valid(&e)?;
        }
        // Everything undoes back to the original.
        while e.undo() {}
        prop_assert_eq!(e.buffer().to_string(), text);
    }

    /// Line operations invert each other (single selection).
    #[test]
    fn line_ops_invert(
        text in text_strategy(30),
        a in 0usize..60, h in 0usize..60,
    ) {
        for (fwd, back) in [
            (Op::MoveLines(true), Op::MoveLines(false)),
            (Op::MoveLines(false), Op::MoveLines(true)),
            (Op::Indent, Op::Outdent),
            (Op::Comment, Op::Comment),
        ] {
            let mut e = editor_with(&text, &[(a, h)]);
            let t0 = e.buffer().to_string();
            let s0 = e.selections().clone();
            run(&mut e, &fwd);
            let grew = e.buffer().len_chars() > t0.chars().count();
            let changed = e.buffer().to_string() != t0;
            // Comment only inverts when the first toggle added comments.
            let orig_block = covered_lines(&Buffer::from_str(&t0), &s0)[0];
            // Moves that reach the last line borrow terminators; see the
            // known limitation on `Editor::move_lines`.
            let touches_end = orig_block.1 + 2 >= Buffer::from_str(&t0).len_lines();
            let applies = match fwd {
                Op::Comment => grew,
                Op::MoveLines(_) => changed && !touches_end,
                _ => changed,
            };
            if applies {
                run(&mut e, &back);
                prop_assert_eq!(e.buffer().to_string(), t0, "{:?} then {:?}", fwd, back);
                if matches!(fwd, Op::MoveLines(_)) {
                    // Same lines selected. (Exact positions can differ by the
                    // line terminator when a block moved into the last line,
                    // which has none.)
                    prop_assert_eq!(covered_lines(e.buffer(), e.selections()), covered_lines(e.buffer(), &s0));
                }
            }
        }
    }

    /// Grapheme and word motions stay on boundaries and move monotonically.
    #[test]
    fn motions_are_consistent(text in text_strategy(40), p in 0usize..100) {
        let b = Buffer::from_str(&text);
        let p = b.snap_to_grapheme(p % (b.len_chars() + 1));
        let n = b.next_grapheme_boundary(p);
        let q = b.prev_grapheme_boundary(p);
        prop_assert!(b.is_grapheme_boundary(n) && b.is_grapheme_boundary(q));
        prop_assert!(q <= p && p <= n);
        if p < b.len_chars() { prop_assert_eq!(b.prev_grapheme_boundary(n), p); }
        if p > 0 { prop_assert_eq!(b.next_grapheme_boundary(q), p); }
        let r = motion::word_end_right(&b, p);
        let l = motion::word_start_left(&b, p);
        prop_assert!(l <= p && p <= r);
        prop_assert!(r > p || p == b.len_chars());
        prop_assert!(l < p || p == 0);
        let w = motion::word_range_at(&b, p);
        prop_assert!(w.start <= p && p <= w.end);
    }

    /// Unicode encodings roundtrip; line endings are counted exactly.
    #[test]
    fn io_roundtrip(text in text_strategy(60)) {
        use encoding_rs::{UTF_8, UTF_16BE, UTF_16LE};
        let encs = [
            TextEncoding { encoding: UTF_8, bom: false },
            TextEncoding { encoding: UTF_8, bom: true },
            TextEncoding { encoding: UTF_16LE, bom: true },
            TextEncoding { encoding: UTF_16BE, bom: true },
        ];
        let buf = Buffer::from_str(&text);
        let crlf = text.matches("\r\n").count();
        let lf = text.matches('\n').count() - crlf;
        let cr = text.matches('\r').count() - crlf;
        for enc in encs {
            let mut bytes = Vec::new();
            encode(&buf, enc, &mut bytes).unwrap();
            let d = decode(&mut &bytes[..]).unwrap();
            prop_assert_eq!(d.buffer.to_string(), text.clone());
            prop_assert!(!d.lossy);
            prop_assert_eq!((d.line_endings.lf, d.line_endings.crlf, d.line_endings.cr), (lf, crlf, cr));
            // BOM-less UTF-8 is the only form detection must infer.
            prop_assert_eq!(d.encoding.encoding, enc.encoding);
        }
    }
}
