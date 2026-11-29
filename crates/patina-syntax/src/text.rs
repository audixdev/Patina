//! Feeding a rope to tree-sitter without copying it.

use ropey::Rope;
use std::ops::Range;

/// The bytes from `byte` to the end of its rope chunk (the parser's
/// input callback). Empty at the end of the text.
pub(crate) fn parse_input(rope: &Rope, byte: usize) -> &[u8] {
    if byte >= rope.len_bytes() {
        return &[];
    }
    let (chunk, chunk_byte, _, _) = rope.chunk_at_byte(byte);
    &chunk.as_bytes()[byte - chunk_byte..]
}

/// The bytes of `range` as rope chunks (for query text predicates). Works
/// on bytes, so a range that is off by an edit never panics.
pub(crate) fn node_text(rope: &Rope, range: Range<usize>) -> impl Iterator<Item = &[u8]> {
    let end = range.end.min(rope.len_bytes());
    let start = range.start.min(end);
    let (chunks, chunk_byte, _, _) = rope.chunks_at_byte(start);
    let mut pos = chunk_byte;
    chunks.map_while(move |c| {
        if pos >= end {
            return None;
        }
        let b = c.as_bytes();
        let s = start.saturating_sub(pos).min(b.len());
        let e = (end - pos).min(b.len());
        pos += b.len();
        Some(&b[s..e.max(s)])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_text_spans_chunks() {
        let s: String = (0..5000)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let rope = Rope::from_str(&s);
        assert!(rope.chunks().count() > 2);
        for (a, z) in [(0, 0), (0, 10), (900, 3100), (4990, 5000), (4999, 7000)] {
            let got: Vec<u8> = node_text(&rope, a..z).flatten().copied().collect();
            let z = z.min(s.len());
            assert_eq!(got, s.as_bytes()[a.min(z)..z], "{a}..{z}");
        }
        let mut b = 0;
        let mut all = Vec::new();
        loop {
            let c = parse_input(&rope, b);
            if c.is_empty() {
                break;
            }
            all.extend_from_slice(c);
            b += c.len();
        }
        assert_eq!(all, s.as_bytes());
    }
}
