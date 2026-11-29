//! Incremental document sync: buffer byte edits → `didChange` events.
//!
//! The buffer's edit log ([`patina_text::TextEdits`]) has offsets but not
//! the inserted text. The client keeps the text the server last saw (a
//! rope, cheap to clone) and receives the new one. Edits are merged into
//! disjoint changed regions; each region becomes one content change, sent
//! from the last to the first so every range is still in the old text's
//! coordinates when the server applies it.

use crate::position::{Encoding, Lines};
use lsp_types::TextDocumentContentChangeEvent;
use patina_text::TextEdit;
use ropey::Rope;

/// A changed region: `old` bytes in the old text became `new` bytes in
/// the new text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub old_start: usize,
    pub old_end: usize,
    pub new_start: usize,
    pub new_end: usize,
}

/// Merges sequential edits (each in the coordinates of the text after the
/// previous ones) into sorted, disjoint regions. Touching regions merge.
pub fn compose(edits: &[TextEdit]) -> Vec<Region> {
    let mut regions: Vec<Region> = Vec::new();
    for e in edits {
        let (es, eoe, ene) = (e.start_byte, e.old_end_byte, e.new_end_byte);
        // Regions touching [es, eoe] (in current coordinates).
        let first = regions.partition_point(|r| r.new_end < es);
        let mut last = first;
        while last < regions.len() && regions[last].new_start <= eoe {
            last += 1;
        }
        let merged = if first == last {
            // Untouched text maps 1:1, shifted by the regions before it.
            let shift = |cur: usize| match first.checked_sub(1).map(|i| regions[i]) {
                Some(p) => p.old_end + (cur - p.new_end),
                None => cur,
            };
            Region {
                old_start: shift(es),
                old_end: shift(eoe),
                new_start: es,
                new_end: ene,
            }
        } else {
            let (a, z) = (regions[first], regions[last - 1]);
            let start = es.min(a.new_start);
            let end = eoe.max(z.new_end);
            Region {
                old_start: a.old_start - (a.new_start - start),
                old_end: z.old_end + (end - z.new_end),
                new_start: start,
                new_end: end - eoe + ene,
            }
        };
        let delta = ene as isize - eoe as isize;
        regions.splice(first..last, [merged]);
        for r in &mut regions[first + 1..] {
            r.new_start = (r.new_start as isize + delta) as usize;
            r.new_end = (r.new_end as isize + delta) as usize;
        }
    }
    regions
}

/// The content changes that turn `old` into `new`, given the edits
/// between them.
pub fn changes(
    old: &Rope,
    old_odd: bool,
    new: &Rope,
    edits: &[TextEdit],
    enc: Encoding,
) -> Vec<TextDocumentContentChangeEvent> {
    let lines = Lines::new(old, old_odd, enc);
    compose(edits)
        .iter()
        .rev()
        .map(|r| TextDocumentContentChangeEvent {
            range: Some(lines.range(r.old_start..r.old_end)),
            range_length: None,
            text: new.byte_slice(r.new_start..r.new_end).to_string(),
        })
        .collect()
}

/// Applies content changes to a string the way a server does (tests).
pub fn apply(text: &mut String, changes: &[TextDocumentContentChangeEvent], enc: Encoding) {
    for c in changes {
        match c.range {
            Some(r) => {
                let rope = Rope::from_str(text);
                let odd = crate::position::rope_has_odd_breaks(&rope);
                let b = Lines::new(&rope, odd, enc).bytes(r);
                text.replace_range(b, &c.text);
            }
            None => *text = c.text.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_text::{Buffer, TextEdits};
    use proptest::prelude::*;

    fn run(start: &str, ops: &[(usize, usize, String)], enc: Encoding) {
        let mut b = Buffer::from_str(start);
        let old = b.rope().clone();
        for (at, del, ins) in ops {
            let len = b.len_chars();
            let at = at % (len + 1);
            let end = (at + del).min(len);
            b.remove(at..end);
            b.insert(at, ins);
        }
        let new = b.rope().clone();
        let edits = match b.take_text_edits() {
            TextEdits::Some(v) => v,
            _ => Vec::new(),
        };
        let odd = crate::position::rope_has_odd_breaks(&old);
        let ch = changes(&old, odd, &new, &edits, enc);
        let regions = compose(&edits);
        for w in regions.windows(2) {
            assert!(w[0].new_end < w[1].new_start, "{regions:?}");
        }
        let mut text = start.to_owned();
        apply(&mut text, &ch, enc);
        assert_eq!(text, new.to_string(), "start {start:?} ops {ops:?}");
    }

    #[test]
    fn far_apart_edits_stay_separate() {
        let mut b = Buffer::from_str(&"x\n".repeat(1000));
        b.insert(0, "a");
        b.insert(1500, "b");
        let TextEdits::Some(edits) = b.take_text_edits() else {
            panic!()
        };
        let r = compose(&edits);
        assert_eq!(r.len(), 2);
        assert_eq!((r[1].old_start, r[1].new_start), (1499, 1500));
        run(
            "hello\nworld",
            &[(3, 1, "LL".into()), (0, 0, "€".into())],
            Encoding::Utf16,
        );
    }

    proptest! {
        // No CR: a position between CR and LF has no LSP equivalent (the
        // editor never splits a CRLF).
        #[test]
        fn changes_reproduce_the_new_text(
            start in "[a-c\\n€😀\u{2028}]{0,40}",
            ops in proptest::collection::vec((0usize..60, 0usize..6, "[x\\né\u{2029}]{0,4}"), 1..8),
            enc in prop_oneof![Just(Encoding::Utf8), Just(Encoding::Utf16), Just(Encoding::Utf32)],
        ) {
            run(&start, &ops, enc);
        }
    }
}
