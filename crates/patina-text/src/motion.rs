//! Word boundaries with VS Code's default `editor.wordSeparators`.

use crate::Buffer;
use std::ops::Range;

/// VS Code's default `editor.wordSeparators`.
pub const WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    LineBreak,
    Space,
    Separator,
    Word,
}

fn class(c: char) -> Class {
    match c {
        '\n' | '\r' => Class::LineBreak,
        c if c.is_whitespace() => Class::Space,
        c if WORD_SEPARATORS.contains(c) => Class::Separator,
        _ => Class::Word,
    }
}

/// Ctrl+Right: end of the next word or separator run. A line break is a
/// stop of its own: at a line end, moves to the start of the next line.
pub fn word_end_right(buf: &Buffer, pos: usize) -> usize {
    let len = buf.len_chars();
    if pos >= len {
        return len;
    }
    if class(buf.char(pos)) == Class::LineBreak {
        return buf.next_grapheme_boundary(pos);
    }
    let mut chars = buf.rope().chars_at(pos).peekable();
    let mut p = pos;
    while chars.peek().is_some_and(|c| class(*c) == Class::Space) {
        chars.next();
        p += 1;
    }
    if let Some(&c) = chars.peek() {
        let k = class(c);
        if k != Class::LineBreak {
            while chars.peek().is_some_and(|c| class(*c) == k) {
                chars.next();
                p += 1;
            }
        }
    }
    p
}

/// Ctrl+Left: start of the previous word or separator run. At a line
/// start, moves to the end of the previous line.
pub fn word_start_left(buf: &Buffer, pos: usize) -> usize {
    if pos == 0 {
        return 0;
    }
    let pos = pos.min(buf.len_chars());
    if class(buf.char(pos - 1)) == Class::LineBreak {
        return buf.prev_grapheme_boundary(pos);
    }
    let mut chars = buf.rope().chars_at(pos);
    let mut p = pos;
    let mut prev = chars.prev();
    while prev.is_some_and(|c| class(c) == Class::Space) {
        p -= 1;
        prev = chars.prev();
    }
    if let Some(c) = prev {
        let k = class(c);
        if k != Class::LineBreak {
            while prev.is_some_and(|c| class(c) == k) {
                p -= 1;
                prev = chars.prev();
            }
        }
    }
    p
}

/// The word (or separator run) at `pos`, for double-click and "select
/// word". Prefers the run after `pos`, then the one before it; returns an
/// empty range between two spaces or at a line break.
pub fn word_range_at(buf: &Buffer, pos: usize) -> Range<usize> {
    let len = buf.len_chars();
    let pos = pos.min(len);
    let after = (pos < len).then(|| class(buf.char(pos)));
    let before = (pos > 0).then(|| class(buf.char(pos - 1)));
    let k = match (after, before) {
        (Some(k @ (Class::Word | Class::Separator)), _) => k,
        (_, Some(k @ (Class::Word | Class::Separator))) => k,
        _ => return pos..pos,
    };
    let mut start = pos;
    let mut it = buf.rope().chars_at(pos);
    while let Some(c) = it.prev() {
        if class(c) != k {
            break;
        }
        start -= 1;
    }
    let end = pos
        + buf
            .rope()
            .chars_at(pos)
            .take_while(|c| class(*c) == k)
            .count();
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_right_and_left() {
        let b = Buffer::from_str("let foo_bar = a.b(1);\n  next");
        let stops: Vec<usize> = std::iter::successors(Some(0), |&p| {
            let n = word_end_right(&b, p);
            (n != p).then_some(n)
        })
        .collect();
        // let| foo_bar| =| a|.|b|(|1|);|\n|  next|
        assert_eq!(stops, vec![0, 3, 11, 13, 15, 16, 17, 18, 19, 21, 22, 28]);
        assert_eq!(word_start_left(&b, 28), 24);
        assert_eq!(
            word_start_left(&b, 24),
            22,
            "skips indentation to line start"
        );
        assert_eq!(
            word_start_left(&b, 22),
            21,
            "line start goes to previous line end"
        );
        assert_eq!(word_start_left(&b, 21), 19);
        assert_eq!(word_start_left(&b, 11), 4);
    }

    #[test]
    fn crlf_is_one_stop() {
        let b = Buffer::from_str("ab\r\ncd");
        assert_eq!(word_end_right(&b, 2), 4);
        assert_eq!(word_start_left(&b, 4), 2);
    }

    #[test]
    fn word_ranges() {
        let b = Buffer::from_str("foo  bar.baz");
        assert_eq!(word_range_at(&b, 1), 0..3);
        assert_eq!(word_range_at(&b, 3), 0..3, "end of word selects it");
        assert_eq!(word_range_at(&b, 4), 4..4, "between spaces");
        assert_eq!(word_range_at(&b, 8), 8..9, "separator run");
        assert_eq!(word_range_at(&b, 12), 9..12);
    }
}
