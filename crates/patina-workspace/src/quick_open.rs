//! Quick Open (Ctrl+P): fuzzy matching over every path in the workspace.
//!
//! The palette matcher ([`crate::fuzzy`]) is O(query × path) per
//! candidate, so for 100k paths this adds:
//! - a 64-bit "char bag" per path: a candidate is scored only if it has
//!   every char of the query (one AND per path);
//! - narrowing: when the query extends the previous one, only the previous
//!   matches are searched again;
//! - match positions are computed only for the shown (top `limit`) rows.
//!
//! Ranking (VS Code-like): paths whose file name matches the whole query
//! come first, then matches across the full path; shorter names, then
//! shorter paths win ties.
//! A query containing `/` matches the full path only.

use crate::fuzzy::{AsciiScratch, Scorer, ascii_bonus, lower, score_ascii};

/// Paths relative to the workspace root, with `/` separators.
#[derive(Clone, Debug, Default)]
pub struct PathIndex {
    paths: Vec<String>,
    bags: Vec<u64>,
    /// Char index of the file name in each path.
    name_at: Vec<u32>,
    /// Byte index of the file name in each path.
    name_byte: Vec<u32>,
    /// All paths lowercased (ASCII paths only; others are empty) and their
    /// match bonuses, concatenated; `offsets[i]..offsets[i + 1]`.
    lower: Vec<u8>,
    bonus: Vec<i8>,
    offsets: Vec<usize>,
}

/// One result: `positions` are char indices into the path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathMatch {
    pub index: usize,
    pub score: i32,
    pub positions: Vec<usize>,
}

fn bit(c: char) -> u64 {
    let c = lower(c);
    let b = match c {
        'a'..='z' => c as u32 - 'a' as u32,
        '0'..='9' => 26 + c as u32 - '0' as u32,
        _ => 36 + (c as u32 % 28),
    };
    1u64 << b
}

fn bag(s: &str) -> u64 {
    s.chars().fold(0, |b, c| b | bit(c))
}

/// Files whose name matches outrank path-only matches by this much.
const NAME_TIER: i32 = 1 << 20;

impl PathIndex {
    pub fn new(paths: Vec<String>) -> Self {
        let bags = paths.iter().map(|p| bag(p)).collect();
        let name_at = paths
            .iter()
            .map(|p| {
                let byte = p.rfind('/').map_or(0, |i| i + 1);
                p[..byte].chars().count() as u32
            })
            .collect();
        let name_byte = paths
            .iter()
            .map(|p| p.rfind('/').map_or(0, |i| i + 1) as u32)
            .collect();
        let mut lower = Vec::new();
        let mut bonus = Vec::new();
        let mut offsets = vec![0];
        for p in &paths {
            if p.is_ascii() {
                lower.extend(p.bytes().map(|b| b.to_ascii_lowercase()));
                ascii_bonus(p.as_bytes(), &mut bonus);
            }
            offsets.push(lower.len());
        }
        Self {
            paths,
            bags,
            name_at,
            name_byte,
            lower,
            bonus,
            offsets,
        }
    }

    /// Lowercased bytes and bonuses of path `i` (empty if not ASCII).
    fn ascii(&self, i: usize) -> (&[u8], &[i8]) {
        let r = self.offsets[i]..self.offsets[i + 1];
        (&self.lower[r.clone()], &self.bonus[r])
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn path(&self, i: usize) -> &str {
        &self.paths[i]
    }

    pub fn paths(&self) -> &[String] {
        &self.paths
    }

    fn name(&self, i: usize) -> &str {
        let p = &self.paths[i];
        p.rfind('/').map_or(p.as_str(), |b| &p[b + 1..])
    }
}

/// Searches a [`PathIndex`], remembering the last query's matches for
/// narrowing.
#[derive(Clone, Debug, Default)]
pub struct PathSearch {
    scorer: Scorer,
    ascii: AsciiScratch,
    last_query: String,
    /// Indices that matched `last_query` (None: not searched yet).
    last: Option<Vec<u32>>,
    /// The index length `last` was computed for.
    last_len: usize,
}

impl PathSearch {
    /// Forgets the last query (call when the index changed).
    pub fn reset(&mut self) {
        self.last = None;
        self.last_query.clear();
    }

    /// The best `limit` matches, best first, and the total number of
    /// matches. An empty query returns the first `limit` paths.
    pub fn search(
        &mut self,
        index: &PathIndex,
        query: &str,
        limit: usize,
    ) -> (Vec<PathMatch>, usize) {
        let query: String = query.chars().filter(|c| !c.is_whitespace()).collect();
        if query.is_empty() {
            self.reset();
            let v = (0..index.len().min(limit))
                .map(|i| PathMatch {
                    index: i,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect();
            return (v, index.len());
        }
        self.scorer.set_query(&query);
        let qbag = bag(&query);
        let path_only = query.contains('/') || query.contains('\\');
        let narrowing = self.last.is_some()
            && self.last_len == index.len()
            && !self.last_query.is_empty()
            && query.starts_with(&self.last_query);
        let candidates: Box<dyn Iterator<Item = usize>> = match (&self.last, narrowing) {
            (Some(prev), true) => Box::new(prev.clone().into_iter().map(|i| i as usize)),
            _ => Box::new(0..index.len()),
        };
        // (Reverse(score), name length, path length, index): sorts best first.
        let mut hits: Vec<(std::cmp::Reverse<i32>, u16, u16, u32)> = Vec::new();
        let ascii_query = query.is_ascii();
        let qb = query.as_bytes();
        let qlb = query.to_ascii_lowercase();
        let qlb = qlb.as_bytes();
        for i in candidates {
            if index.bags[i] & qbag != qbag {
                continue;
            }
            let path = &index.paths[i];
            let (cl, bonus) = index.ascii(i);
            let s = if ascii_query && cl.len() == path.len() {
                let c = path.as_bytes();
                let nb = index.name_byte[i] as usize;
                let name = if path_only {
                    None
                } else {
                    score_ascii(qb, qlb, &c[nb..], &cl[nb..], &bonus[nb..], &mut self.ascii)
                };
                match name {
                    Some(s) => Some(s + NAME_TIER),
                    None => score_ascii(qb, qlb, c, cl, bonus, &mut self.ascii),
                }
            } else if !path_only && let Some(s) = self.scorer.score(index.name(i), None) {
                Some(s + NAME_TIER)
            } else {
                self.scorer.score(path, None)
            };
            if let Some(s) = s {
                let nl = path.len() - index.name_byte[i] as usize;
                let clamp = |v: usize| v.min(u16::MAX as usize) as u16;
                hits.push((std::cmp::Reverse(s), clamp(nl), clamp(path.len()), i as u32));
            }
        }
        self.last = Some(hits.iter().map(|h| h.3).collect());
        self.last_query = query;
        self.last_len = index.len();
        let total = hits.len();
        if hits.len() > limit && limit > 0 {
            hits.select_nth_unstable(limit - 1);
            hits.truncate(limit);
        }
        hits.sort_unstable();
        let mut out = Vec::with_capacity(hits.len());
        for (std::cmp::Reverse(score), _, _, i) in hits {
            let i = i as usize;
            let mut positions = Vec::new();
            if score >= NAME_TIER {
                self.scorer.score(index.name(i), Some(&mut positions));
                let at = index.name_at[i] as usize;
                positions.iter_mut().for_each(|p| *p += at);
            } else {
                self.scorer.score(&index.paths[i], Some(&mut positions));
            }
            out.push(PathMatch {
                index: i,
                score,
                positions,
            });
        }
        (out, total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(paths: &[&str]) -> PathIndex {
        PathIndex::new(paths.iter().map(|s| s.to_string()).collect())
    }

    fn names(ix: &PathIndex, r: &[PathMatch]) -> Vec<String> {
        r.iter().map(|m| ix.path(m.index).to_owned()).collect()
    }

    #[test]
    fn file_names_rank_first_and_positions_are_in_the_path() {
        let ix = idx(&[
            "crates/patina-ui/src/widgets/tree.rs",
            "crates/patina-text/src/editor.rs",
            "docs/editor-notes.md",
            "src/ed/it/or.rs",
        ]);
        let mut s = PathSearch::default();
        let (r, total) = s.search(&ix, "editor", 10);
        assert_eq!(total, 3);
        let n = names(&ix, &r);
        assert_eq!(n[0], "crates/patina-text/src/editor.rs");
        assert_eq!(n[2], "src/ed/it/or.rs", "path-only match last");
        let chars: Vec<char> = n[0].chars().collect();
        let picked: String = r[0].positions.iter().map(|&p| chars[p]).collect();
        assert_eq!(picked, "editor");
        // A slash matches across the path.
        let (r, _) = s.search(&ix, "ui/tree", 10);
        assert_eq!(names(&ix, &r), ["crates/patina-ui/src/widgets/tree.rs"]);
    }

    #[test]
    fn narrowing_gives_the_same_results() {
        let paths: Vec<String> = (0..2000)
            .map(|i| format!("dir{}/sub{}/file_{i}.rs", i % 7, i % 13))
            .collect();
        let ix = PathIndex::new(paths);
        let mut a = PathSearch::default();
        let mut fresh = PathSearch::default();
        for q in ["f", "fi", "fil", "file_1", "file_12", "file_123"] {
            let (r1, t1) = a.search(&ix, q, 20);
            fresh.reset();
            let (r2, t2) = fresh.search(&ix, q, 20);
            assert_eq!((t1, &r1), (t2, &r2), "query {q}");
        }
        // Not an extension: a full search.
        let (r, _) = a.search(&ix, "sub3", 5);
        assert!(!r.is_empty());
    }

    #[test]
    fn empty_query_lists_paths() {
        let ix = idx(&["a", "b", "c"]);
        let (r, t) = PathSearch::default().search(&ix, " ", 2);
        assert_eq!((r.len(), t), (2, 3));
    }
}
