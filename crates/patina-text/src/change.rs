//! Change sets: the single representation of every edit.
//!
//! A [`ChangeSet`] is a sorted list of non-overlapping replacements, all in
//! the coordinates of the text *before* the edit. Applying one returns its
//! inverse, and positions (selections, later decorations and diagnostics)
//! are mapped through it in O(log n).

use crate::Buffer;
use std::ops::Range;

/// Replace `range` (char indices, pre-edit) with `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub range: Range<usize>,
    pub text: String,
}

impl Change {
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }

    pub fn insert(pos: usize, text: impl Into<String>) -> Self {
        Self::new(pos..pos, text)
    }

    pub fn delete(range: Range<usize>) -> Self {
        Self::new(range, String::new())
    }
}

/// Which side a position sticks to when text is inserted exactly at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assoc {
    /// Stay before inserted text.
    Before,
    /// Move after inserted text.
    After,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeSet {
    changes: Vec<Change>,
    /// Inserted length in chars, per change.
    ins_len: Vec<usize>,
    /// `delta_before[i]` = total length change of changes `0..i`.
    delta_before: Vec<isize>,
}

impl ChangeSet {
    /// Sorts changes and merges overlapping ones (ranges unite, texts
    /// concatenate in order). No-op changes are dropped. Several insertions
    /// at the same position are kept, in the given order.
    pub fn new(mut changes: Vec<Change>) -> Self {
        changes.retain(|c| !(c.range.is_empty() && c.text.is_empty()));
        changes.sort_by_key(|c| (c.range.start, c.range.end));
        let mut merged: Vec<Change> = Vec::with_capacity(changes.len());
        for c in changes {
            match merged.last_mut() {
                Some(last) if c.range.start < last.range.end => {
                    last.range.end = last.range.end.max(c.range.end);
                    last.text.push_str(&c.text);
                }
                _ => merged.push(c),
            }
        }
        let ins_len: Vec<usize> = merged.iter().map(|c| c.text.chars().count()).collect();
        let mut delta_before = Vec::with_capacity(merged.len() + 1);
        let mut d = 0isize;
        delta_before.push(0);
        for (c, &k) in merged.iter().zip(&ins_len) {
            d += k as isize - c.range.len() as isize;
            delta_before.push(d);
        }
        Self {
            changes: merged,
            ins_len,
            delta_before,
        }
    }

    pub fn single(change: Change) -> Self {
        Self::new(vec![change])
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// Net change in length (chars).
    pub fn len_delta(&self) -> isize {
        self.delta_before.last().copied().unwrap_or(0)
    }

    /// Applies the changes and returns the inverse change set, whose ranges
    /// are in post-edit coordinates.
    pub fn apply(&self, buf: &mut Buffer) -> ChangeSet {
        // Back to front, so earlier ranges stay valid.
        let mut removed = vec![String::new(); self.changes.len()];
        for (i, c) in self.changes.iter().enumerate().rev() {
            if !c.range.is_empty() {
                removed[i] = buf.slice_to_string(c.range.clone());
                buf.remove(c.range.clone());
            }
            if !c.text.is_empty() {
                buf.insert(c.range.start, &c.text);
            }
        }
        let inverse = self
            .changes
            .iter()
            .zip(removed)
            .enumerate()
            .map(|(i, (c, old))| {
                let start = (c.range.start as isize + self.delta_before[i]) as usize;
                Change::new(start..start + self.ins_len[i], old)
            })
            .collect();
        ChangeSet::new(inverse)
    }

    /// Maps a pre-edit position to its post-edit position. A position inside
    /// a replaced range moves to the start of the replacement (`Before`) or
    /// its end (`After`).
    pub fn map(&self, pos: usize, assoc: Assoc) -> usize {
        // Changes entirely before `pos`.
        let i = self.changes.partition_point(|c| {
            c.range.end < pos
                || (c.range.end == pos && (!c.range.is_empty() || assoc == Assoc::After))
        });
        let shifted = (pos as isize + self.delta_before[i]) as usize;
        match self.changes.get(i) {
            Some(c) if c.range.start < pos => {
                // Strictly inside a replaced range.
                let start = (c.range.start as isize + self.delta_before[i]) as usize;
                match assoc {
                    Assoc::Before => start,
                    Assoc::After => start + self.ins_len[i],
                }
            }
            _ => shifted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_and_invert() {
        let mut b = Buffer::from_str("hello world");
        let cs = ChangeSet::new(vec![
            Change::new(6..11, "patina"),
            Change::insert(0, ">> "),
            Change::delete(4..5),
        ]);
        let inv = cs.apply(&mut b);
        assert_eq!(b.to_string(), ">> hell patina");
        inv.apply(&mut b);
        assert_eq!(b.to_string(), "hello world");
    }

    #[test]
    fn overlapping_changes_merge() {
        let cs = ChangeSet::new(vec![Change::delete(2..5), Change::delete(4..7)]);
        assert_eq!(cs.changes(), &[Change::delete(2..7)]);
        let cs = ChangeSet::new(vec![Change::insert(3, ""), Change::delete(1..1)]);
        assert!(cs.is_empty());
    }

    #[test]
    fn mapping() {
        // "abcdef": replace "cd" (2..4) with "XYZ", insert "!" at 0.
        let cs = ChangeSet::new(vec![Change::new(2..4, "XYZ"), Change::insert(0, "!")]);
        assert_eq!(cs.map(0, Assoc::Before), 0);
        assert_eq!(cs.map(0, Assoc::After), 1);
        assert_eq!(cs.map(1, Assoc::Before), 2);
        assert_eq!(cs.map(2, Assoc::Before), 3); // start of replaced range
        assert_eq!(cs.map(3, Assoc::Before), 3); // inside
        assert_eq!(cs.map(3, Assoc::After), 6);
        assert_eq!(cs.map(4, Assoc::Before), 6); // end of replaced range
        assert_eq!(cs.map(6, Assoc::Before), 8);
        assert_eq!(cs.len_delta(), 2);
    }
}
