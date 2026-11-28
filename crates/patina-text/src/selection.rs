//! Selections: one or more ranges with a caret (`head`) each.

use crate::change::{Assoc, ChangeSet};
use std::ops::Range;

/// A selection: `anchor` stays put while `head` (the caret) moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    /// Visual column the caret returns to on vertical movement.
    pub goal: Option<usize>,
}

impl Selection {
    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            goal: None,
        }
    }

    pub fn caret(pos: usize) -> Self {
        Self::new(pos, pos)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    /// Whether the head is after the anchor.
    pub fn is_forward(&self) -> bool {
        self.head >= self.anchor
    }

    pub fn map(&self, cs: &ChangeSet) -> Self {
        // Carets follow typed text; range edges keep the range covering it.
        let (a, h) = if self.is_empty() {
            let p = cs.map(self.head, Assoc::After);
            (p, p)
        } else if self.is_forward() {
            (
                cs.map(self.anchor, Assoc::Before),
                cs.map(self.head, Assoc::After),
            )
        } else {
            (
                cs.map(self.anchor, Assoc::After),
                cs.map(self.head, Assoc::Before),
            )
        };
        Self::new(a, h)
    }
}

/// A non-empty set of selections, sorted by position and never
/// overlapping. One of them is the primary selection (the one that drives
/// scrolling, IME placement and single-selection commands).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selections {
    ranges: Vec<Selection>,
    primary: usize,
}

impl Default for Selections {
    fn default() -> Self {
        Self::single(Selection::caret(0))
    }
}

impl Selections {
    pub fn single(sel: Selection) -> Self {
        Self {
            ranges: vec![sel],
            primary: 0,
        }
    }

    /// Builds a normalised set; `primary` indexes into `ranges`.
    pub fn new(ranges: Vec<Selection>, primary: usize) -> Self {
        assert!(!ranges.is_empty(), "selections must not be empty");
        let mut s = Self {
            primary: primary.min(ranges.len() - 1),
            ranges,
        };
        s.normalize();
        s
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    /// Always false; a selection set has at least one member.
    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn iter(&self) -> impl Iterator<Item = &Selection> {
        self.ranges.iter()
    }

    pub fn as_slice(&self) -> &[Selection] {
        &self.ranges
    }

    pub fn primary(&self) -> Selection {
        self.ranges[self.primary]
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }

    /// Adds a selection and makes it primary.
    pub fn push(&mut self, sel: Selection) {
        self.ranges.push(sel);
        self.primary = self.ranges.len() - 1;
        self.normalize();
    }

    /// Keeps only the primary selection.
    pub fn keep_primary(&mut self) {
        let p = self.primary();
        self.ranges = vec![p];
        self.primary = 0;
    }

    /// Applies `f` to every selection, then normalises.
    pub fn transform(&self, mut f: impl FnMut(Selection) -> Selection) -> Self {
        Self::new(self.ranges.iter().map(|s| f(*s)).collect(), self.primary)
    }

    pub fn map(&self, cs: &ChangeSet) -> Self {
        self.transform(|s| s.map(cs))
    }

    /// Clamps every position to `len`.
    pub fn clamp(&self, len: usize) -> Self {
        self.transform(|s| Selection {
            anchor: s.anchor.min(len),
            head: s.head.min(len),
            goal: s.goal,
        })
    }

    /// Sorts and merges overlapping selections. Carets at the same position
    /// merge; a caret touching a range edge merges into the range; two
    /// non-empty ranges that only touch stay separate.
    fn normalize(&mut self) {
        if self.ranges.len() == 1 {
            return;
        }
        let primary = self.ranges[self.primary];
        let mut indexed: Vec<(usize, Selection)> = self.ranges.drain(..).enumerate().collect();
        indexed.sort_by_key(|(_, s)| (s.start(), s.end()));
        let primary_orig = self.primary;
        let mut out: Vec<Selection> = Vec::with_capacity(indexed.len());
        let mut new_primary = 0;
        for (orig, s) in indexed {
            if let Some(last) = out.last_mut() {
                let overlaps = s.start() < last.end()
                    || (s.start() == last.end() && (s.is_empty() || last.is_empty()));
                if overlaps {
                    let start = last.start();
                    let end = last.end().max(s.end());
                    // Keep the direction of the selection we merge into,
                    // unless the primary is the one being absorbed.
                    let forward = if orig == primary_orig {
                        primary.is_forward()
                    } else {
                        last.is_forward()
                    };
                    *last = if forward {
                        Selection::new(start, end)
                    } else {
                        Selection::new(end, start)
                    };
                    if orig == primary_orig {
                        new_primary = out.len() - 1;
                    }
                    continue;
                }
            }
            if orig == primary_orig {
                new_primary = out.len();
            }
            out.push(s);
        }
        self.ranges = out;
        self.primary = new_primary;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_merges_and_tracks_primary() {
        let s = Selections::new(
            vec![
                Selection::caret(10),
                Selection::new(2, 5),
                Selection::caret(5),  // touches the range end: merges
                Selection::caret(10), // duplicate caret
                Selection::new(7, 8),
            ],
            3,
        );
        assert_eq!(
            s.as_slice(),
            &[
                Selection::new(2, 5),
                Selection::new(7, 8),
                Selection::caret(10)
            ]
        );
        assert_eq!(s.primary(), Selection::caret(10));
    }

    #[test]
    fn touching_ranges_stay_separate() {
        let s = Selections::new(vec![Selection::new(0, 2), Selection::new(2, 4)], 0);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn backward_selection_maps_edges() {
        use crate::change::Change;
        // "abcdef", selection head=1 anchor=4 (backward); insert at 4 and 1.
        let sel = Selection::new(4, 1);
        let cs = ChangeSet::new(vec![Change::insert(4, "X"), Change::insert(1, "Y")]);
        let m = sel.map(&cs);
        // Head at 1 stays before "Y"; anchor at 4 moves after "X": covers both.
        assert_eq!((m.head, m.anchor), (1, 6));
    }
}
