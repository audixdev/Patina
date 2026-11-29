//! LSP positions (line, column in the negotiated encoding) and byte
//! offsets in a rope.
//!
//! LSP lines end at `\n`, `\r\n` or `\r` only. Ropey also breaks lines at
//! VT, FF, NEL, LS and PS; documents containing those ("odd" breaks) take
//! a slow path that counts LSP lines itself.

use lsp_types::Position;
use ropey::Rope;

/// How LSP columns are counted (`positionEncoding`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    /// The protocol's default.
    #[default]
    Utf16,
    Utf32,
}

impl Encoding {
    pub fn from_kind(kind: Option<&lsp_types::PositionEncodingKind>) -> Self {
        match kind.map(|k| k.as_str()) {
            Some("utf-8") => Encoding::Utf8,
            Some("utf-32") => Encoding::Utf32,
            _ => Encoding::Utf16,
        }
    }

    fn width(self, c: char) -> u32 {
        match self {
            Encoding::Utf8 => c.len_utf8() as u32,
            Encoding::Utf16 => c.len_utf16() as u32,
            Encoding::Utf32 => 1,
        }
    }
}

/// True for line breaks ropey knows and LSP does not.
pub fn is_odd_break(c: char) -> bool {
    matches!(c, '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

pub fn has_odd_breaks(text: &str) -> bool {
    text.chars().any(is_odd_break)
}

pub fn rope_has_odd_breaks(rope: &Rope) -> bool {
    rope.chunks().any(has_odd_breaks)
}

/// A rope and whether it has odd line breaks.
#[derive(Clone, Copy)]
pub struct Lines<'a> {
    pub rope: &'a Rope,
    pub odd: bool,
    pub enc: Encoding,
}

impl<'a> Lines<'a> {
    pub fn new(rope: &'a Rope, odd: bool, enc: Encoding) -> Self {
        Self { rope, odd, enc }
    }

    /// (LSP line, byte offset where it starts) of the line containing
    /// `byte`.
    fn line_of(&self, byte: usize) -> (usize, usize) {
        if !self.odd {
            let l = self.rope.byte_to_line(byte);
            return (l, self.rope.line_to_byte(l));
        }
        let (mut line, mut start) = (0, 0);
        let mut prev_cr = false;
        for (i, b) in self.rope.bytes().enumerate().take(byte) {
            if b == b'\n' {
                line += 1;
                start = i + 1;
            } else if prev_cr {
                // A lone CR ended the previous line.
                line += 1;
                start = i;
            }
            prev_cr = b == b'\r';
        }
        if prev_cr && (byte >= self.rope.len_bytes() || self.rope.byte(byte) != b'\n') {
            line += 1;
            start = byte;
        }
        (line, start)
    }

    /// Byte offset where LSP line `line` starts; `None` past the end.
    fn line_start(&self, line: usize) -> Option<usize> {
        if !self.odd {
            return (line < self.rope.len_lines()).then(|| self.rope.line_to_byte(line));
        }
        if line == 0 {
            return Some(0);
        }
        let mut seen = 0;
        let mut prev_cr = false;
        let len = self.rope.len_bytes();
        for (i, b) in self.rope.bytes().enumerate() {
            if b == b'\n' || prev_cr {
                let start = if b == b'\n' { i + 1 } else { i };
                seen += 1;
                if seen == line {
                    return Some(start);
                }
            }
            prev_cr = b == b'\r';
        }
        (prev_cr && seen + 1 == line).then_some(len)
    }

    /// The LSP position of a byte offset (clamped to the text).
    pub fn position(&self, byte: usize) -> Position {
        let byte = byte.min(self.rope.len_bytes());
        let (line, start) = self.line_of(byte);
        let col = match self.enc {
            Encoding::Utf8 => (byte - start) as u32,
            enc => self
                .rope
                .byte_slice(start..byte)
                .chars()
                .map(|c| enc.width(c))
                .sum(),
        };
        Position::new(line as u32, col)
    }

    /// The byte offset of an LSP position. Columns past the line's end
    /// clamp to the end (before the line break), lines past the end to
    /// the end of the text; columns inside a character round down.
    pub fn byte(&self, p: Position) -> usize {
        let len = self.rope.len_bytes();
        let Some(start) = self.line_start(p.line as usize) else {
            return len;
        };
        let mut col = 0u32;
        let mut at = start;
        for c in self.rope.byte_slice(start..).chars() {
            if c == '\n' || c == '\r' || (!self.odd && is_odd_break(c)) {
                break;
            }
            let w = self.enc.width(c);
            if col + w > p.character {
                break;
            }
            col += w;
            at += c.len_utf8();
        }
        at
    }

    pub fn range(&self, bytes: std::ops::Range<usize>) -> lsp_types::Range {
        lsp_types::Range::new(self.position(bytes.start), self.position(bytes.end))
    }

    pub fn bytes(&self, r: lsp_types::Range) -> std::ops::Range<usize> {
        let a = self.byte(r.start);
        let b = self.byte(r.end).max(a);
        a..b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_and_utf8_columns() {
        let rope = Rope::from_str("a€😀b\nxy\r\nz");
        for enc in [Encoding::Utf8, Encoding::Utf16, Encoding::Utf32] {
            let l = Lines::new(&rope, false, enc);
            let b_at = "a€😀".len();
            let p = l.position(b_at);
            let want = match enc {
                Encoding::Utf8 => 8,
                Encoding::Utf16 => 4,
                Encoding::Utf32 => 3,
            };
            assert_eq!(p, Position::new(0, want), "{enc:?}");
            assert_eq!(l.byte(p), b_at);
            assert_eq!(l.byte(Position::new(1, 99)), "a€😀b\nxy".len());
            assert_eq!(l.byte(Position::new(2, 1)), rope.len_bytes());
            assert_eq!(l.byte(Position::new(9, 0)), rope.len_bytes());
        }
        // Inside a surrogate pair: round down.
        let l = Lines::new(&rope, false, Encoding::Utf16);
        assert_eq!(l.byte(Position::new(0, 3)), "a€".len());
    }

    #[test]
    fn odd_breaks_follow_lsp_lines() {
        let text = "a\u{2028}b\nc\rd";
        let rope = Rope::from_str(text);
        assert!(rope_has_odd_breaks(&rope));
        let l = Lines::new(&rope, true, Encoding::Utf16);
        // LS is not a line break for LSP: "a\u{2028}b" is line 0.
        let b = text.find('b').unwrap();
        assert_eq!(l.position(b), Position::new(0, 2));
        assert_eq!(l.byte(Position::new(0, 2)), b);
        let d = text.find('d').unwrap();
        assert_eq!(l.position(d), Position::new(2, 0));
        assert_eq!(l.byte(Position::new(2, 0)), d);
        assert_eq!(l.byte(Position::new(1, 5)), text.find('\r').unwrap());
        // The lone CR itself is still on line 1.
        assert_eq!(l.position(text.find('\r').unwrap()), Position::new(1, 1));
    }

    #[test]
    fn trailing_lone_cr_starts_a_line() {
        let rope = Rope::from_str("a\r");
        let l = Lines::new(&rope, true, Encoding::Utf16);
        assert_eq!(l.position(2), Position::new(1, 0));
        assert_eq!(l.byte(Position::new(1, 0)), 2);
    }
}
