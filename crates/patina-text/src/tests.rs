//! Editor behaviour tests. Notation: in `ed("a|b")`, `|` marks a caret;
//! `[..]` marks a selection with the caret at the `]` end and `<..>` one
//! with the caret at the `<` end. `text()` renders the same notation back.

use crate::*;

fn ed(marked: &str) -> Editor {
    let mut text = String::new();
    let mut sels = Vec::new();
    let mut open: Option<(usize, char)> = None;
    for c in marked.chars() {
        let pos = text.chars().count();
        match c {
            '|' => sels.push(Selection::caret(pos)),
            '[' | '<' => open = Some((pos, c)),
            ']' => sels.push(Selection::new(open.take().unwrap().0, pos)),
            '>' => sels.push(Selection::new(pos, open.take().unwrap().0)),
            _ => text.push(c),
        }
    }
    let mut e = Editor::new(Buffer::from_str(&text));
    if !sels.is_empty() {
        let n = sels.len();
        e.set_selections(Selections::new(sels, n - 1));
    }
    e
}

fn text(e: &Editor) -> String {
    let t: Vec<char> = e.buffer().to_string().chars().collect();
    let mut marks: Vec<(usize, &str)> = Vec::new();
    for s in e.selections().iter() {
        if s.is_empty() {
            marks.push((s.head, "|"));
        } else if s.is_forward() {
            marks.push((s.anchor, "["));
            marks.push((s.head, "]"));
        } else {
            marks.push((s.head, "<"));
            marks.push((s.anchor, ">"));
        }
    }
    marks.sort_by_key(|(p, m)| (*p, *m == "[" || *m == "<"));
    let mut out = String::new();
    let mut mi = 0;
    for i in 0..=t.len() {
        while mi < marks.len() && marks[mi].0 == i {
            out.push_str(marks[mi].1);
            mi += 1;
        }
        if i < t.len() {
            out.push(t[i]);
        }
    }
    out
}

#[test]
fn multicursor_typing_and_deleting() {
    let mut e = ed("a|b\nc|d\n|");
    e.insert("X");
    assert_eq!(text(&e), "aX|b\ncX|d\nX|");
    e.backspace();
    e.backspace();
    // The third caret was at the start of an empty line: its second
    // backspace joins that line with the one above.
    assert_eq!(text(&e), "|b\n|d|");
    e.delete_forward();
    assert_eq!(text(&e), "|\n|", "the last two carets met and merged");
}

#[test]
fn typing_replaces_selections() {
    let mut e = ed("[foo] = [foo]");
    e.insert("bar");
    assert_eq!(text(&e), "bar| = bar|");
}

#[test]
fn carets_merge_when_they_meet() {
    let mut e = ed("ab|c|");
    e.backspace();
    e.backspace();
    assert_eq!(text(&e), "|");
    assert_eq!(e.selections().len(), 1);
}

#[test]
fn undo_groups_typing_until_caret_moves() {
    let mut e = ed("|");
    for c in ["h", "e", "l", "l", "o"] {
        e.insert(c);
    }
    e.move_caret(Motion::Left, false);
    e.insert("!");
    assert_eq!(text(&e), "hell!|o");
    assert!(e.undo());
    assert_eq!(
        text(&e),
        "hell|o",
        "undo restores the selection before the edit"
    );
    assert!(e.undo());
    assert_eq!(text(&e), "|");
    assert!(!e.undo());
    assert!(e.redo());
    assert_eq!(text(&e), "hello|");
}

#[test]
fn newline_ends_a_typing_group() {
    let mut e = ed("|");
    e.insert("a");
    e.insert_newline();
    e.insert("b");
    e.undo();
    assert_eq!(e.buffer().to_string(), "a\n");
    e.undo();
    assert_eq!(e.buffer().to_string(), "a");
}

#[test]
fn undo_tree_keeps_branches() {
    let mut e = ed("|");
    e.insert("a"); // state 1
    e.break_undo_group();
    e.insert("b"); // state 2: "ab"
    e.undo(); // back to "a"
    e.insert("c"); // state 3: "ac" (new branch)
    assert_eq!(e.buffer().to_string(), "ac");
    assert!(e.earlier());
    assert_eq!(
        e.buffer().to_string(),
        "ab",
        "earlier crosses into the old branch"
    );
    assert!(e.earlier());
    assert_eq!(e.buffer().to_string(), "a");
    assert!(e.later());
    assert!(e.later());
    assert_eq!(e.buffer().to_string(), "ac");
    assert!(!e.later());
}

#[test]
fn modified_tracking() {
    let mut e = ed("|");
    assert!(!e.is_modified());
    e.insert("a");
    assert!(e.is_modified());
    e.mark_saved();
    assert!(!e.is_modified());
    e.insert("b"); // must not merge into the saved node
    e.undo();
    assert!(!e.is_modified());
    e.undo();
    assert!(e.is_modified());
}

#[test]
fn smart_home_and_end() {
    let mut e = ed("    foo|");
    e.move_caret(Motion::LineStart, false);
    assert_eq!(text(&e), "    |foo");
    e.move_caret(Motion::LineStart, false);
    assert_eq!(text(&e), "|    foo");
    e.move_caret(Motion::LineStart, false);
    assert_eq!(text(&e), "    |foo");
    e.move_caret(Motion::LineEnd, true);
    assert_eq!(text(&e), "    [foo]");
}

#[test]
fn vertical_motion_uses_visual_goal_column() {
    let mut e = ed("\tab|c\nx\nabcdefgh");
    // tab_size 4: caret at visual column 6.
    e.move_caret(Motion::Down, false);
    assert_eq!(e.caret_line_col(), (1, 1));
    e.move_caret(Motion::Down, false);
    assert_eq!(e.caret_line_col(), (2, 6));
}

#[test]
fn grapheme_motion() {
    let mut e = ed("|e\u{301}👍🏽x");
    e.move_caret(Motion::Right, false);
    assert_eq!(e.primary().head, 2);
    e.move_caret(Motion::Right, false);
    assert_eq!(e.primary().head, 4, "emoji with skin tone is one cluster");
    e.backspace();
    assert_eq!(e.buffer().to_string(), "e\u{301}x");
}

#[test]
fn word_motion_and_deletion() {
    let mut e = ed("foo.bar baz|");
    e.delete_word_left();
    assert_eq!(text(&e), "foo.bar |");
    e.move_caret(Motion::WordLeft, false);
    assert_eq!(text(&e), "foo.|bar ");
    e.delete_word_right();
    assert_eq!(text(&e), "foo.| ");
}

#[test]
fn enter_keeps_indentation() {
    let mut e = ed("    fn x() {|}");
    e.insert_newline();
    assert_eq!(text(&e), "    fn x() {\n    |}");
    let mut e = ed("  |  x");
    e.insert_newline();
    assert_eq!(
        text(&e),
        "  \n  |  x",
        "copies indentation only up to the caret"
    );
}

#[test]
fn enter_uses_document_line_ending() {
    let mut e = ed("a\r\nb|");
    assert_eq!(e.line_ending, LineEnding::CrLf);
    e.insert_newline();
    assert_eq!(e.buffer().to_string(), "a\r\nb\r\n");
}

#[test]
fn tab_and_backspace_use_tab_stops() {
    let mut e = ed("ab|");
    e.tab();
    assert_eq!(text(&e), "ab  |");
    let mut e = ed("      |x");
    e.backspace();
    assert_eq!(text(&e), "    |x");
    e.backspace();
    assert_eq!(text(&e), "|x");
}

#[test]
fn tab_indents_multiline_selection() {
    let mut e = ed("[a\n\nb]");
    e.tab();
    assert_eq!(
        e.buffer().to_string(),
        "    a\n\n    b",
        "blank line skipped"
    );
    e.outdent_lines();
    assert_eq!(e.buffer().to_string(), "a\n\nb");
}

#[test]
fn paste_spreads_lines_over_carets() {
    let mut e = ed("|\n|\n|");
    e.paste("one\ntwo\nthree\n");
    assert_eq!(text(&e), "one|\ntwo|\nthree|");
    let mut e = ed("|\n|");
    e.paste("x\ny\nz");
    assert_eq!(
        text(&e),
        "x\ny\nz|\nx\ny\nz|",
        "line count mismatch: paste whole text"
    );
}

#[test]
fn clipboard_text_with_empty_selections_copies_lines() {
    let e = ed("ab|c\ndef\ng|hi");
    assert_eq!(e.clipboard_text(), "abc\nghi\n");
    let e = ed("[ab]c [de]f");
    assert_eq!(e.clipboard_text(), "ab\nde");
}

#[test]
fn move_lines_down_and_up() {
    let mut e = ed("a\nb|\nc\nd");
    e.move_lines(true);
    assert_eq!(text(&e), "a\nc\nb|\nd");
    e.move_lines(true);
    assert_eq!(
        text(&e),
        "a\nc\nd\nb|",
        "into the last line (no terminator)"
    );
    e.move_lines(true);
    assert_eq!(text(&e), "a\nc\nd\nb|", "cannot move past the end");
    e.move_lines(false);
    e.move_lines(false);
    e.move_lines(false);
    assert_eq!(text(&e), "b|\na\nc\nd");
}

#[test]
fn move_multiline_selection_and_crlf() {
    let mut e = ed("x\r\n[a\r\nb]\r\ny");
    e.move_lines(false);
    assert_eq!(text(&e), "[a\r\nb]\r\nx\r\ny");
    e.move_lines(true);
    e.move_lines(true);
    assert_eq!(text(&e), "x\r\ny\r\n[a\r\nb]");
}

#[test]
fn copy_and_delete_lines() {
    let mut e = ed("a|b\nc");
    e.copy_lines(true);
    assert_eq!(text(&e), "ab\na|b\nc");
    e.copy_lines(false);
    assert_eq!(text(&e), "ab\na|b\nab\nc");
    e.delete_lines();
    assert_eq!(text(&e), "ab\n|ab\nc");
    let mut e = ed("a\nb|");
    e.copy_lines(true);
    assert_eq!(text(&e), "a\nb\nb|");
    e.delete_lines();
    assert_eq!(text(&e), "a\nb|");
}

#[test]
fn toggle_comment() {
    let mut e = ed("  [a\n\n    b]");
    e.toggle_line_comment("//");
    assert_eq!(e.buffer().to_string(), "  // a\n\n  //   b");
    e.toggle_line_comment("//");
    assert_eq!(e.buffer().to_string(), "  a\n\n    b");
}

#[test]
fn insert_line_below_and_above() {
    let mut e = ed("  a|b");
    e.insert_line_below();
    assert_eq!(text(&e), "  ab\n  |");
    let mut e = ed("  a|b");
    e.insert_line_above();
    assert_eq!(text(&e), "  |\n  ab");
}

#[test]
fn column_select_with_tabs() {
    let mut e = ed("abcdef\n\tx\nabcdefgh");
    // From (0, col 1) to (2, col 5): visual columns 1..5.
    e.column_select(1, e.buffer().line_col_to_char(2, 5));
    assert_eq!(text(&e), "a[bcde]f\n[\tx]\na[bcde]fgh");
    assert_eq!(e.primary().start(), e.buffer().line_col_to_char(2, 1));
}

#[test]
fn add_caret_below_and_toggle() {
    let mut e = ed("ab|cd\nx\nabcd");
    e.add_caret_vertical(true);
    e.add_caret_vertical(true);
    assert_eq!(text(&e), "ab|cd\nx|\nab|cd");
    assert_eq!(e.caret_line_col(), (2, 2), "newest caret is primary");
    e.toggle_caret(e.buffer().line_col_to_char(1, 1));
    assert_eq!(text(&e), "ab|cd\nx\nab|cd");
    e.collapse_selections();
    assert_eq!(e.selections().len(), 1);
}

#[test]
fn select_word_and_line() {
    let mut e = ed("foo bar\nbaz");
    e.select_word_at(5);
    assert_eq!(text(&e), "foo [bar]\nbaz");
    e.select_line(0);
    assert_eq!(text(&e), "[foo bar\n]baz");
}

#[test]
fn shift_motion_extends_and_collapses() {
    let mut e = ed("ab|cdef");
    e.move_caret(Motion::Right, true);
    e.move_caret(Motion::Right, true);
    assert_eq!(text(&e), "ab[cd]ef");
    e.move_caret(Motion::Left, false);
    assert_eq!(text(&e), "ab|cdef");
    e.move_caret(Motion::Left, true);
    assert_eq!(text(&e), "a<b>cdef");
}

#[test]
fn line_moves_never_fuse_cr_and_lf() {
    // Line 2 ends in a lone CR; moving it in front of the empty LF line
    // would create "\r\n" and swallow a line. The move is skipped.
    let mut e = ed("x\r\n\n|a\rb");
    let before = e.buffer().to_string();
    e.move_lines(false);
    assert_eq!(e.buffer().to_string(), before);
    assert_eq!(e.buffer().len_lines(), 4);
}

#[test]
fn paste_lines_goes_above_the_caret_line() {
    let mut e = Editor::new(Buffer::from_str("one\ntwo\n"));
    e.line_ending = LineEnding::Lf;
    e.set_caret(5); // "t|wo"
    e.paste_lines("copied\n");
    assert_eq!(e.buffer().to_string(), "one\ncopied\ntwo\n");
    assert_eq!(e.primary().head, 12, "caret stays after the t");
    // Without a trailing newline one is added.
    e.set_caret(0);
    e.paste_lines("x");
    assert_eq!(e.buffer().to_string(), "x\none\ncopied\ntwo\n");
    // A selection is replaced like a normal paste.
    e.set_selections(Selections::single(Selection::new(0, 1)));
    e.paste_lines("y\n");
    assert_eq!(e.buffer().to_string(), "y\n\none\ncopied\ntwo\n");
}

#[test]
fn paste_lines_spreads_one_line_per_caret() {
    let mut e = Editor::new(Buffer::from_str("a\nb\n"));
    e.line_ending = LineEnding::Lf;
    e.set_selections(Selections::new(
        vec![Selection::caret(0), Selection::caret(2)],
        0,
    ));
    e.paste_lines("1\n2\n");
    assert_eq!(e.buffer().to_string(), "1\na\n2\nb\n");
    assert!(e.undo());
    assert_eq!(e.buffer().to_string(), "a\nb\n");
    assert!(matches!(e.take_line_edits(), LineEdits::Some(_)));
}

#[test]
fn column_select_visual_past_line_ends() {
    let mut e = Editor::new(Buffer::from_str("abcdef\nab\nabcdef"));
    e.column_select_visual((0, 4), (2, 6));
    let r: Vec<_> = e.selections().iter().map(|s| s.range()).collect();
    assert_eq!(r, vec![4..6, 9..9, 14..16]);
    assert_eq!(e.selections().primary_index(), 2);
}

#[test]
fn next_occurrence_commands() {
    let mut e = Editor::new(Buffer::from_str("foo bar foo food Foo foo"));
    e.set_caret(1);
    // First Ctrl+D selects the word, then whole-word, case-sensitive matches.
    assert!(e.add_next_occurrence());
    assert_eq!(e.selected_text(), "foo");
    assert!(e.add_next_occurrence());
    assert!(e.add_next_occurrence());
    let r: Vec<_> = e.selections().iter().map(|s| s.range()).collect();
    assert_eq!(r, [0..3, 8..11, 21..24]);
    assert_eq!(e.primary().range(), 21..24);
    // Wrapping onto an already selected match stops.
    assert!(!e.add_next_occurrence());
    // Move the primary instead of adding.
    e.set_selections(Selections::single(Selection::new(0, 3)));
    assert!(e.move_to_next_occurrence());
    let r: Vec<_> = e.selections().iter().map(|s| s.range()).collect();
    assert_eq!(r, vec![8..11; 1]);
    // Select all occurrences of a non-word selection (case-insensitive).
    e.set_selections(Selections::single(Selection::new(0, 2)));
    assert!(e.select_all_occurrences());
    assert_eq!(e.selections().len(), 5);
}

#[test]
fn edit_maps_selections_and_undoes() {
    let mut e = Editor::new(Buffer::from_str("aXbXc"));
    e.set_caret(5);
    e.edit(vec![Change::new(1..2, "--"), Change::new(3..4, "--")]);
    assert_eq!(e.buffer().rope().to_string(), "a--b--c");
    assert_eq!(e.primary().head, 7);
    e.undo();
    assert_eq!(e.buffer().rope().to_string(), "aXbXc");
    e.replace_range_select(0..1, "ZZ");
    assert_eq!(e.selected_text(), "ZZ");
}
