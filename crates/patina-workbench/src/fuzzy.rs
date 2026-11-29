//! A small fuzzy matcher for the command palette (decision D2: our own,
//! so no MPL-2.0 `nucleo`). Case-insensitive subsequence matching with a
//! score that prefers consecutive characters, word starts and prefixes,
//! found by dynamic programming over (query × candidate), so the best
//! alignment wins, not the first greedy one. Returns the matched char
//! positions for highlighting.
//!
//! Cost is O(query × candidate) per candidate: fine for hundreds of
//! commands. M6's file picker over 100k paths will need a prefilter.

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
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(Match {
            score: 0,
            positions: Vec::new(),
        });
    }
    let c: Vec<char> = candidate.chars().collect();
    let (n, m) = (q.len(), c.len());
    if n > m {
        return None;
    }
    let ql: Vec<char> = q.iter().map(|ch| lower(*ch)).collect();
    let cl: Vec<char> = c.iter().map(|ch| lower(*ch)).collect();
    // Quick subsequence check.
    {
        let mut i = 0;
        for &ch in &cl {
            if i < n && ch == ql[i] {
                i += 1;
            }
        }
        if i < n {
            return None;
        }
    }
    let bonus: Vec<i32> = (0..m)
        .map(|j| {
            if j == 0 {
                BONUS_WORD_START + BONUS_FIRST_CHAR
            } else if is_sep(c[j - 1]) && !is_sep(c[j]) {
                BONUS_WORD_START
            } else if c[j - 1].is_lowercase() && c[j].is_uppercase() {
                BONUS_WORD_START - 4
            } else {
                0
            }
        })
        .collect();
    const NEG: i32 = i32::MIN / 4;
    // best[i][j]: best score with q[..=i] matched and q[i] at c[j].
    // run[i][j]: whether that best ends a consecutive run.
    let mut best = vec![NEG; n * m];
    let mut from = vec![usize::MAX; n * m];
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
    let mut positions = vec![0; n];
    for i in (0..n).rev() {
        positions[i] = j;
        if i > 0 {
            j = from[i * m + j];
        }
    }
    Some(Match { score, positions })
}

fn lower(c: char) -> char {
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
