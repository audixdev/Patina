//! A small fuzzy matcher for the command palette (decision D2: our own,
//! so no MPL-2.0 `nucleo`). Case-insensitive subsequence matching with a
//! score that prefers consecutive characters, word starts and prefixes,
//! found by dynamic programming over (query × candidate), so the best
//! alignment wins, not the first greedy one. Returns the matched char
//! positions for highlighting.
//!
//! Cost is O(query × candidate) per candidate. [`Scorer`] keeps its
//! buffers between candidates; [`crate::quick_open`] adds a prefilter for
//! many paths.

/// A match: higher scores are better. `positions` are char indices into
/// the candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    pub positions: Vec<usize>,
}

const SCORE_MATCH: i32 = 16;
const BONUS_CONSECUTIVE: i32 = 24;
const BONUS_WORD_START: i32 = 20;
const BONUS_FIRST_CHAR: i32 = 12;
const BONUS_CASE: i32 = 1;
const PENALTY_GAP_START: i32 = 3;
const PENALTY_GAP: i32 = 1;

fn is_sep(c: char) -> bool {
    matches!(
        c,
        ' ' | '.' | ':' | '/' | '\\' | '_' | '-' | '(' | ')' | ','
    )
}

/// Scores `candidate` against `query`. Spaces in the query are ignored
/// (VS Code-style "words"). `None` if not every query char is found in
/// order. An empty query matches everything with score 0.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<Match> {
    let mut s = Scorer::default();
    s.set_query(query);
    let mut positions = Vec::new();
    let score = s.score(candidate, Some(&mut positions))?;
    Some(Match { score, positions })
}

const NEG: i32 = i32::MIN / 4;

/// The matcher with its buffers, for scoring many candidates against one
/// query without allocating per candidate.
#[derive(Clone, Debug, Default)]
pub struct Scorer {
    q: Vec<char>,
    ql: Vec<char>,
    c: Vec<char>,
    cl: Vec<char>,
    bonus: Vec<i32>,
    best: Vec<i32>,
    from: Vec<usize>,
}

impl Scorer {
    pub fn set_query(&mut self, query: &str) {
        self.q.clear();
        self.q.extend(query.chars().filter(|c| !c.is_whitespace()));
        self.ql.clear();
        self.ql.extend(self.q.iter().map(|&c| lower(c)));
    }

    /// The query's chars, lowercased (spaces removed).
    pub fn query_lower(&self) -> &[char] {
        &self.ql
    }

    /// Scores `candidate`; fills `positions` (char indices) if given.
    pub fn score(&mut self, candidate: &str, positions: Option<&mut Vec<usize>>) -> Option<i32> {
        let n = self.q.len();
        if n == 0 {
            if let Some(p) = positions {
                p.clear();
            }
            return Some(0);
        }
        // Quick subsequence check before any work.
        {
            let mut i = 0;
            for ch in candidate.chars() {
                if i < n && lower(ch) == self.ql[i] {
                    i += 1;
                    if i == n {
                        break;
                    }
                }
            }
            if i < n {
                return None;
            }
        }
        self.c.clear();
        self.c.extend(candidate.chars());
        self.cl.clear();
        self.cl.extend(self.c.iter().map(|&ch| lower(ch)));
        let m = self.c.len();
        let (q, ql, c, cl) = (&self.q, &self.ql, &self.c, &self.cl);
        self.bonus.clear();
        self.bonus.extend((0..m).map(|j| {
            if j == 0 {
                BONUS_WORD_START + BONUS_FIRST_CHAR
            } else if is_sep(c[j - 1]) && !is_sep(c[j]) {
                BONUS_WORD_START
            } else if c[j - 1].is_lowercase() && c[j].is_uppercase() {
                BONUS_WORD_START - 4
            } else {
                0
            }
        }));
        let bonus = &self.bonus;
        // best[i][j]: best score with q[..=i] matched and q[i] at c[j].
        self.best.clear();
        self.best.resize(n * m, NEG);
        self.from.clear();
        self.from.resize(n * m, usize::MAX);
        let (best, from) = (&mut self.best, &mut self.from);
        for i in 0..n {
            // Best predecessor so far for row i-1, carried with gap penalties.
            let mut carry = NEG;
            let mut carry_j = usize::MAX;
            for j in 0..m {
                if i > 0 && j > 0 {
                    let prev = best[(i - 1) * m + j - 1];
                    // Moving the carry one column further costs a gap.
                    if carry > NEG {
                        carry -= PENALTY_GAP;
                    }
                    if prev > NEG && prev - PENALTY_GAP_START > carry {
                        carry = prev - PENALTY_GAP_START;
                        carry_j = j - 1;
                    }
                }
                if cl[j] != ql[i] {
                    continue;
                }
                let mut s = SCORE_MATCH + bonus[j];
                if q[i] == c[j] {
                    s += BONUS_CASE;
                }
                if i == 0 {
                    // Leading gap is cheap but not free.
                    best[j] = s - (j as i32).min(10);
                    continue;
                }
                let mut b = NEG;
                let mut bj = usize::MAX;
                if j > 0 {
                    let prev = best[(i - 1) * m + j - 1];
                    if prev > NEG {
                        b = prev + s + BONUS_CONSECUTIVE;
                        bj = j - 1;
                    }
                }
                if carry > NEG && carry + s > b {
                    b = carry + s;
                    bj = carry_j;
                }
                if b > NEG {
                    best[i * m + j] = b;
                    from[i * m + j] = bj;
                }
            }
        }
        let last = &best[(n - 1) * m..];
        let (mut j, &score) = last
            .iter()
            .enumerate()
            .max_by_key(|&(j, s)| (*s, std::cmp::Reverse(j)))?;
        if score <= NEG {
            return None;
        }
        if let Some(positions) = positions {
            positions.clear();
            positions.resize(n, 0);
            for i in (0..n).rev() {
                positions[i] = j;
                if i > 0 {
                    j = from[i * m + j];
                }
            }
        }
        Some(score)
    }
}

/// The bonus for each byte of an ASCII candidate (as [`Scorer`] computes
/// it); index 0 is always a first char.
pub(crate) fn ascii_bonus(c: &[u8], out: &mut Vec<i8>) {
    for j in 0..c.len() {
        let b = if j == 0 {
            BONUS_WORD_START + BONUS_FIRST_CHAR
        } else {
            let (p, x) = (c[j - 1] as char, c[j] as char);
            if is_sep(p) && !is_sep(x) {
                BONUS_WORD_START
            } else if p.is_ascii_lowercase() && x.is_ascii_uppercase() {
                BONUS_WORD_START - 4
            } else {
                0
            }
        };
        out.push(b as i8);
    }
}

/// Buffers for [`score_ascii`].
#[derive(Clone, Debug, Default)]
pub(crate) struct AsciiScratch {
    prev: Vec<i32>,
    cur: Vec<i32>,
    lo: Vec<usize>,
    hi: Vec<usize>,
}

/// [`Scorer::score`] for ASCII query and candidate, score only: `cl` is
/// the lowercased candidate, `bonus` its [`ascii_bonus`] (index 0 is
/// treated as a first char whatever it holds). Only the band of columns
/// where each query char can still lead to a full match is computed, with
/// two DP rows. Gives exactly the same score as `Scorer`.
pub(crate) fn score_ascii(
    q: &[u8],
    ql: &[u8],
    c: &[u8],
    cl: &[u8],
    bonus: &[i8],
    sc: &mut AsciiScratch,
) -> Option<i32> {
    let (n, m) = (ql.len(), cl.len());
    if n == 0 {
        return Some(0);
    }
    if n > m {
        return None;
    }
    // Earliest and latest column for each query char.
    sc.lo.clear();
    let mut j = 0;
    for &ch in ql {
        while j < m && cl[j] != ch {
            j += 1;
        }
        if j == m {
            return None;
        }
        sc.lo.push(j);
        j += 1;
    }
    sc.hi.clear();
    sc.hi.resize(n, 0);
    let mut j = m;
    for i in (0..n).rev() {
        loop {
            j -= 1;
            if cl[j] == ql[i] {
                break;
            }
        }
        sc.hi[i] = j;
    }
    sc.prev.clear();
    sc.prev.resize(m, NEG);
    sc.cur.clear();
    sc.cur.resize(m, NEG);
    let bonus_at = |j: usize| {
        if j == 0 {
            BONUS_WORD_START + BONUS_FIRST_CHAR
        } else {
            i32::from(bonus[j])
        }
    };
    for i in 0..n {
        let (prev, cur) = (&sc.prev, &mut sc.cur);
        let start = if i == 0 { sc.lo[0] } else { sc.lo[i - 1] + 1 };
        let mut carry = NEG;
        for j in start..=sc.hi[i] {
            let p = if i > 0 && j > 0 { prev[j - 1] } else { NEG };
            if i > 0 && j > 0 {
                if carry > NEG {
                    carry -= PENALTY_GAP;
                }
                if p > NEG && p - PENALTY_GAP_START > carry {
                    carry = p - PENALTY_GAP_START;
                }
            }
            if cl[j] != ql[i] {
                continue;
            }
            let mut s = SCORE_MATCH + bonus_at(j);
            if q[i] == c[j] {
                s += BONUS_CASE;
            }
            if i == 0 {
                cur[j] = s - (j as i32).min(10);
                continue;
            }
            let mut b = NEG;
            if p > NEG {
                b = p + s + BONUS_CONSECUTIVE;
            }
            if carry > NEG && carry + s > b {
                b = carry + s;
            }
            cur[j] = b;
        }
        if i + 1 < n {
            std::mem::swap(&mut sc.prev, &mut sc.cur);
            sc.cur.fill(NEG);
        }
    }
    let best = sc.cur[sc.lo[n - 1]..=sc.hi[n - 1]].iter().copied().max()?;
    (best > NEG).then_some(best)
}

pub(crate) fn lower(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(q: &str, c: &str) -> i32 {
        fuzzy_match(q, c).map(|m| m.score).unwrap_or(i32::MIN)
    }

    #[test]
    fn subsequence_required() {
        assert!(fuzzy_match("tsb", "View: Toggle Side Bar Visibility").is_some());
        assert!(fuzzy_match("xyz", "View: Toggle Side Bar").is_none());
        assert!(fuzzy_match("", "anything").is_some());
        assert!(fuzzy_match("toggle side", "View: Toggle Side Bar").is_some());
    }

    #[test]
    fn positions_prefer_word_starts() {
        let m = fuzzy_match("tsb", "View: Toggle Side Bar").unwrap();
        let c: Vec<char> = "View: Toggle Side Bar".chars().collect();
        let picked: String = m.positions.iter().map(|&p| c[p]).collect();
        assert_eq!(picked, "TSB");
        assert_eq!(m.positions, vec![6, 13, 18]);
    }

    #[test]
    fn ascii_scores_equal_the_general_scorer() {
        let cands = [
            "crates/patina-ui/src/widgets/tree.rs",
            "src/EditorView.ts",
            "a_b-c.d/e f",
            "aaaaabbbbbaaaaab",
            "x",
            "README.md",
        ];
        let queries = [
            "e", "ed", "src", "ab", "aab", "abab", "tree", "EV", "x", "md", "ree", "zzz", "rs",
        ];
        let mut sc = AsciiScratch::default();
        for c in cands {
            let mut bonus = Vec::new();
            ascii_bonus(c.as_bytes(), &mut bonus);
            let cl = c.to_ascii_lowercase();
            for q in queries {
                let ql = q.to_ascii_lowercase();
                let fast = score_ascii(
                    q.as_bytes(),
                    ql.as_bytes(),
                    c.as_bytes(),
                    cl.as_bytes(),
                    &bonus,
                    &mut sc,
                );
                assert_eq!(fast, fuzzy_match(q, c).map(|m| m.score), "{q} in {c}");
                // A suffix (file name) with its own first-char bonus.
                if let Some(k) = c.rfind('/') {
                    let (n, nl) = (&c[k + 1..], &cl[k + 1..]);
                    let fast = score_ascii(
                        q.as_bytes(),
                        ql.as_bytes(),
                        n.as_bytes(),
                        nl.as_bytes(),
                        &bonus[k + 1..],
                        &mut sc,
                    );
                    assert_eq!(fast, fuzzy_match(q, n).map(|m| m.score), "{q} in {n}");
                }
            }
        }
    }

    #[test]
    fn ranking() {
        // Word starts beat scattered letters.
        assert!(score("sb", "Toggle Side Bar") > score("sb", "Close Subwindow"));
        // Consecutive beats scattered.
        assert!(score("save", "File: Save") > score("save", "Select All Visible Editors"));
        // A prefix beats a later match.
        assert!(score("split", "Split Editor") > score("split", "View: Split Editor"));
        // Unicode case folding.
        assert!(fuzzy_match("ÄB", "äbc").is_some());
    }
}
