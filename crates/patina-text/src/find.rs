//! Find and replace in a buffer: literal or regex, case and whole-word
//! options, all matches (capped), next/previous with wrap-around, and
//! replacement text with `$1` expansion in regex mode.
//!
//! Patterns are matched line by line (without terminators, so `^` and `$`
//! work per line, also with CRLF), like VS Code, unless the pattern can
//! match a line break (a `\n` in it): then the whole text is searched.
//! Zero-length matches are skipped (they cannot be highlighted or
//! selected visibly). "Whole word" means the match is not touching a word
//! char (alphanumeric or `_`) on either side.

use crate::Buffer;
use regex::{Regex, RegexBuilder};
use std::borrow::Cow;
use std::ops::Range;

/// VS Code stops counting matches here (`19999+`).
pub const MATCH_LIMIT: usize = 19_999;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindQuery {
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
}

impl FindQuery {
    pub fn literal(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            ..Default::default()
        }
    }

    /// Whether the pattern can span lines.
    pub fn is_multiline(&self) -> bool {
        self.pattern.contains('\n') || (self.regex && self.pattern.contains("\\n"))
    }

    /// The compiled pattern (the whole-word check is applied by the
    /// search functions, not the regex).
    pub fn build(&self) -> Result<Regex, String> {
        let src: Cow<str> = if self.regex {
            Cow::Borrowed(&self.pattern)
        } else {
            Cow::Owned(regex::escape(&self.pattern))
        };
        RegexBuilder::new(&src)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .crlf(true)
            .size_limit(64 << 20)
            .build()
            .map_err(|e| match e {
                regex::Error::Syntax(s) => s.lines().last().unwrap_or("invalid pattern").to_owned(),
                e => e.to_string(),
            })
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `text[r]` is a whole word inside `text`.
pub fn is_whole_word(text: &str, r: &Range<usize>) -> bool {
    let before = text[..r.start].chars().next_back();
    let after = text[r.end..].chars().next();
    let first = text[r.clone()].chars().next();
    let last = text[r.clone()].chars().next_back();
    let ok_start = !(before.is_some_and(is_word) && first.is_some_and(is_word));
    let ok_end = !(after.is_some_and(is_word) && last.is_some_and(is_word));
    ok_start && ok_end
}

/// Byte ranges of the matches in `text` (non-empty, whole-word filtered).
pub fn find_in_str<'a>(
    text: &'a str,
    re: &'a Regex,
    whole_word: bool,
) -> impl Iterator<Item = Range<usize>> + 'a {
    re.find_iter(text)
        .map(|m| m.range())
        .filter(move |r| !r.is_empty() && (!whole_word || is_whole_word(text, r)))
}

/// Lines are searched in blocks of about this many bytes (tiny in unit
/// tests, so block boundaries are exercised).
const BLOCK: usize = if cfg!(test) { 16 } else { 64 * 1024 };

/// Converts sorted byte ranges within `text` (starting at char `base`) to
/// char ranges without rescanning from the start for each match.
fn to_chars(
    text: &str,
    base: usize,
    ranges: impl Iterator<Item = Range<usize>>,
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut byte, mut ch) = (0usize, 0usize);
    for r in ranges {
        ch += text[byte..r.start].chars().count();
        let s = ch;
        ch += text[r.start..r.end].chars().count();
        byte = r.end;
        out.push(base + s..base + ch);
    }
    out
}

/// The text of lines `a..b` (with terminators) and its first char index.
fn block(buf: &Buffer, a: usize, b: usize) -> (usize, Cow<'_, str>) {
    let rope = buf.rope();
    let s = rope.line_to_char(a);
    let e = if b >= buf.len_lines() {
        rope.len_chars()
    } else {
        rope.line_to_char(b)
    };
    let slice = rope.slice(s..e);
    let text = match slice.as_str() {
        Some(t) => Cow::Borrowed(t),
        None => Cow::Owned(slice.to_string()),
    };
    (s, text)
}

/// The end of the block of lines starting at `a` (about [`BLOCK`] bytes,
/// at least one line).
fn block_end(buf: &Buffer, a: usize) -> usize {
    let rope = buf.rope();
    let n = buf.len_lines();
    let target = rope.line_to_byte(a) + BLOCK;
    if target >= rope.len_bytes() {
        return n;
    }
    (rope.byte_to_line(target) + 1).clamp(a + 1, n)
}

/// The start of the block of lines ending at `b` (exclusive).
fn block_start(buf: &Buffer, b: usize) -> usize {
    let rope = buf.rope();
    let end = if b >= buf.len_lines() {
        rope.len_bytes()
    } else {
        rope.line_to_byte(b)
    };
    rope.byte_to_line(end.saturating_sub(BLOCK))
        .min(b.saturating_sub(1))
}

/// Matches (char ranges) in lines `a..b`, searched as one block of text;
/// if a match spans a line break, the lines are searched one by one
/// instead (line semantics, as in VS Code).
fn matches_in_lines(
    buf: &Buffer,
    q: &FindQuery,
    re: &Regex,
    a: usize,
    b: usize,
) -> Vec<Range<usize>> {
    let (at, text) = block(buf, a, b);
    let found: Vec<Range<usize>> = find_in_str(&text, re, q.whole_word).collect();
    if !found.iter().any(|r| text[r.clone()].contains(['\n', '\r'])) {
        return to_chars(&text, at, found.into_iter());
    }
    let mut out = Vec::new();
    for l in a..b.min(buf.len_lines()) {
        let at = buf.line_to_char(l);
        let line = buf.line_text(l);
        out.extend(to_chars(&line, at, find_in_str(&line, re, q.whole_word)));
    }
    out
}

/// All matches as char ranges, at most `limit`; the bool is true if the
/// limit cut the list short.
pub fn find_all(
    buf: &Buffer,
    q: &FindQuery,
    re: &Regex,
    limit: usize,
) -> (Vec<Range<usize>>, bool) {
    if q.pattern.is_empty() {
        return (Vec::new(), false);
    }
    let mut out = Vec::new();
    if q.is_multiline() {
        let text = buf.rope().to_string();
        for r in find_in_str(&text, re, q.whole_word) {
            if out.len() >= limit {
                return (out, true);
            }
            out.push(buf.byte_to_char(r.start)..buf.byte_to_char(r.end));
        }
        return (out, false);
    }
    let n = buf.len_lines();
    let mut a = 0;
    while a < n {
        let b = block_end(buf, a);
        for r in matches_in_lines(buf, q, re, a, b) {
            if out.len() >= limit {
                return (out, true);
            }
            out.push(r);
        }
        a = b;
    }
    (out, false)
}

/// The next match starting at or after `from` (forward), or the last one
/// ending before `from` (backward), wrapping around the buffer.
pub fn find_next(
    buf: &Buffer,
    q: &FindQuery,
    re: &Regex,
    from: usize,
    forward: bool,
) -> Option<Range<usize>> {
    if q.pattern.is_empty() {
        return None;
    }
    let from = from.min(buf.len_chars());
    if q.is_multiline() {
        let text = buf.rope().to_string();
        let all: Vec<Range<usize>> = find_in_str(&text, re, q.whole_word)
            .map(|r| buf.byte_to_char(r.start)..buf.byte_to_char(r.end))
            .collect();
        return pick(&all, from, forward);
    }
    let first = buf.char_to_line(from);
    let n = buf.len_lines();
    if forward {
        // From this line to the end, then wrap to the start.
        let mut a = first;
        while a < n {
            let b = block_end(buf, a);
            if let Some(r) = matches_in_lines(buf, q, re, a, b)
                .into_iter()
                .find(|r| r.start >= from)
            {
                return Some(r);
            }
            a = b;
        }
        let mut a = 0;
        while a <= first {
            let b = block_end(buf, a).min(first + 1);
            if let Some(r) = matches_in_lines(buf, q, re, a, b).into_iter().next() {
                return Some(r);
            }
            a = b;
        }
        None
    } else {
        // From this line back to the start, then wrap from the end.
        let mut b = first + 1;
        while b > 0 {
            let a = block_start(buf, b);
            if let Some(r) = matches_in_lines(buf, q, re, a, b)
                .into_iter()
                .rev()
                .find(|r| r.end <= from && r.start < from)
            {
                return Some(r);
            }
            b = a;
        }
        let mut b = n;
        while b > first {
            let a = block_start(buf, b).max(first);
            if let Some(r) = matches_in_lines(buf, q, re, a, b).pop() {
                return Some(r);
            }
            b = a;
        }
        None
    }
}

fn pick(all: &[Range<usize>], from: usize, forward: bool) -> Option<Range<usize>> {
    if forward {
        all.iter()
            .find(|r| r.start >= from)
            .or(all.first())
            .cloned()
    } else {
        all.iter()
            .rev()
            .find(|r| r.end <= from && r.start < from)
            .or(all.last())
            .cloned()
    }
}

/// The replacement for one match: `$1`, `${name}` and `$$` are expanded in
/// regex mode; literal mode inserts `replacement` as is.
pub fn expand(re: &Regex, matched: &str, replacement: &str, regex: bool) -> String {
    if !regex {
        return replacement.to_owned();
    }
    let mut out = String::new();
    match re.captures(matched) {
        Some(caps) => caps.expand(&unescape(replacement), &mut out),
        None => out.push_str(replacement),
    }
    out
}

/// `\n`, `\t` and `\\` in a regex-mode replacement (as in VS Code).
fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('\\') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    Cow::Owned(out)
}

/// Replaces every match in `text`; returns the new text and the count.
pub fn replace_all_str(
    text: &str,
    q: &FindQuery,
    re: &Regex,
    replacement: &str,
) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut n = 0;
    let multiline = q.is_multiline();
    let mut push_matches = |chunk_start: usize, chunk: &str, out: &mut String| {
        for r in find_in_str(chunk, re, q.whole_word) {
            let (s, e) = (chunk_start + r.start, chunk_start + r.end);
            out.push_str(&text[last..s]);
            out.push_str(&expand(re, &text[s..e], replacement, q.regex));
            last = e;
            n += 1;
        }
    };
    if multiline {
        push_matches(0, text, &mut out);
    } else {
        // Line by line, without terminators (as in the editor).
        let mut start = 0;
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches(['\n', '\r']);
            push_matches(start, body, &mut out);
            start += line.len();
        }
    }
    out.push_str(&text[last..]);
    (out, n)
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn q(p: &str) -> FindQuery {
        FindQuery::literal(p)
    }

    fn all(text: &str, q: &FindQuery) -> Vec<Range<usize>> {
        let b = Buffer::from_str(text);
        find_all(&b, q, &q.build().unwrap(), MATCH_LIMIT).0
    }

    #[test]
    fn literal_case_and_word() {
        let t = "Foo foo food\r\nfoo_bar (foo)";
        assert_eq!(all(t, &q("foo")).len(), 5);
        let mut c = q("foo");
        c.case_sensitive = true;
        assert_eq!(all(t, &c).len(), 4);
        let mut w = q("foo");
        w.whole_word = true;
        assert_eq!(all(t, &w), [0..3, 4..7, 23..26]);
        // Punctuation at the edges of the needle.
        let mut p = q("(foo)");
        p.whole_word = true;
        assert_eq!(all(t, &p), [22..27]);
        // Literal mode escapes regex syntax.
        assert_eq!(all("a.b axb", &q("a.b")), [0..3]);
    }

    #[test]
    fn regex_lines_and_multiline() {
        let mut r = q("^f\\w+$");
        r.regex = true;
        assert_eq!(all("foo\r\nbar\nfab", &r), [0..3, 9..12]);
        let mut m = q("o\\nb");
        m.regex = true;
        assert_eq!(all("foo\nbar", &m), [2..5]);
        // Zero-length matches are skipped.
        let mut z = q("x*");
        z.regex = true;
        assert_eq!(all("axxb", &z), [1..3]);
        // Invalid patterns report an error.
        let mut bad = q("(");
        bad.regex = true;
        assert!(bad.build().is_err());
        // Char (not byte) positions.
        assert_eq!(all("äöü ö", &q("ö")), [1..2, 4..5]);
    }

    #[test]
    fn blocks_keep_line_semantics() {
        // `\s+` could join lines in a block; per line it must not.
        let mut r = q("a\\s+b");
        r.regex = true;
        assert_eq!(all("a\nb a  b\n", &r), vec![4..8]);
        // Many blocks: every match found once, in order, with char indices.
        let text = "äx needle y\n".repeat(20_000);
        let f = q("needle");
        let b = Buffer::from_str(&text);
        let re = f.build().unwrap();
        let (v, _) = find_all(&b, &f, &re, usize::MAX);
        assert_eq!(v.len(), 20_000);
        assert!(
            v.iter()
                .enumerate()
                .all(|(i, r)| r.start == i * 12 + 3 && r.len() == 6)
        );
        // Next/previous across block boundaries, with wrap-around.
        assert_eq!(
            find_next(&b, &f, &re, 150_000, true),
            Some(150_003..150_009)
        );
        assert_eq!(
            find_next(&b, &f, &re, 150_003, false),
            Some(149_991..149_997)
        );
        assert_eq!(find_next(&b, &f, &re, 239_999, true), Some(3..9));
        assert_eq!(find_next(&b, &f, &re, 2, false), Some(239_991..239_997));
    }

    #[test]
    fn next_and_previous_wrap() {
        let b = Buffer::from_str("ab\nab ab\nx");
        let f = q("ab");
        let re = f.build().unwrap();
        assert_eq!(find_next(&b, &f, &re, 0, true), Some(0..2));
        assert_eq!(find_next(&b, &f, &re, 1, true), Some(3..5));
        assert_eq!(find_next(&b, &f, &re, 7, true), Some(0..2), "wraps");
        assert_eq!(find_next(&b, &f, &re, 6, false), Some(3..5));
        assert_eq!(find_next(&b, &f, &re, 0, false), Some(6..8), "wraps back");
        assert_eq!(
            find_next(&b, &q("zz"), &q("zz").build().unwrap(), 0, true),
            None
        );
    }

    #[test]
    fn limit_and_replace() {
        let b = Buffer::from_str(&"a ".repeat(50));
        let f = q("a");
        let (v, hit) = find_all(&b, &f, &f.build().unwrap(), 10);
        assert_eq!((v.len(), hit), (10, true));

        let mut r = q("(\\w+)@(\\w+)");
        r.regex = true;
        let re = r.build().unwrap();
        let (s, n) = replace_all_str("x@y\r\nab@cd", &r, &re, "$2\\t$1");
        assert_eq!((s.as_str(), n), ("y\tx\r\ncd\tab", 2));
        let lit = q("$1");
        let (s, n) = replace_all_str("a$1b", &lit, &lit.build().unwrap(), "$$");
        assert_eq!((s.as_str(), n), ("a$$b", 1));
        let mut w = q("ab");
        w.whole_word = true;
        let (s, n) = replace_all_str("ab abc ab", &w, &w.build().unwrap(), "X");
        assert_eq!((s.as_str(), n), ("X abc X", 2));
    }

    /// Reference: every line on its own, without terminators.
    fn naive(text: &str, q: &FindQuery) -> Vec<Range<usize>> {
        let re = q.build().unwrap();
        let b = Buffer::from_str(text);
        let mut out = Vec::new();
        for l in 0..b.len_lines() {
            let at = b.line_to_char(l);
            let line = b.line_text(l);
            out.extend(to_chars(&line, at, find_in_str(&line, &re, q.whole_word)));
        }
        out
    }

    proptest::proptest! {
        #[test]
        fn blocks_match_line_by_line(
            text in "[ab \\n\\r_ä]{0,400}",
            pat in proptest::sample::select(vec!["a", "ab", "ba", "aab", r"a\s+b", r"b\W*a", "^a", "b$", r"\bab", "ä"]),
            word in proptest::bool::ANY,
            case in proptest::bool::ANY,
        ) {
            let q = FindQuery { pattern: pat.to_owned(), regex: true, case_sensitive: case, whole_word: word };
            let b = Buffer::from_str(&text);
            let re = q.build().unwrap();
            let want = naive(&text, &q);
            proptest::prop_assert_eq!(find_all(&b, &q, &re, usize::MAX).0, want.clone());
            // find_next agrees with the list.
            for from in [0, b.len_chars() / 2, b.len_chars()] {
                let next = find_next(&b, &q, &re, from, true);
                let expect = want.iter().find(|r| r.start >= from).or(want.first()).cloned();
                proptest::prop_assert_eq!(next, expect);
                let prev = find_next(&b, &q, &re, from, false);
                let expect = want
                    .iter()
                    .rev()
                    .find(|r| r.end <= from && r.start < from)
                    .or(want.last())
                    .cloned();
                proptest::prop_assert_eq!(prev, expect);
            }
        }
    }
}
