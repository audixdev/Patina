//! LSP snippet syntax (a subset of TextMate's): `$1`, `${1}`,
//! `${1:placeholder}` (nested), `${1|a,b|}` (first choice), `$0`,
//! variables (`$TM_FILENAME`, `${VAR:default}`: their default or
//! nothing; mirrors of `$1` start empty) and `\$ \} \\` escapes.

use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    /// Tab stops in visiting order (`$1`, `$2`, …, then `$0`), each with
    /// the byte ranges of its occurrences in `text`. Always ends with the
    /// final stop (`$0`, or the end of the text).
    pub stops: Vec<Vec<Range<usize>>>,
}

pub fn parse(src: &str) -> Snippet {
    let mut text = String::with_capacity(src.len());
    let mut stops: Vec<(u32, Range<usize>)> = Vec::new();
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    parse_into(&chars, &mut i, &mut text, &mut stops, false);
    let mut idx: Vec<u32> = stops.iter().map(|s| s.0).collect();
    idx.sort_unstable();
    idx.dedup();
    let order = idx
        .iter()
        .filter(|&&n| n != 0)
        .chain(idx.iter().filter(|&&n| n == 0));
    let mut out: Vec<Vec<Range<usize>>> = order
        .map(|&n| {
            stops
                .iter()
                .filter(|s| s.0 == n)
                .map(|s| s.1.clone())
                .collect()
        })
        .collect();
    if !idx.contains(&0) {
        let end = text.len();
        out.push(std::iter::once(end..end).collect());
    }
    Snippet { text, stops: out }
}

fn parse_into(
    c: &[char],
    i: &mut usize,
    text: &mut String,
    stops: &mut Vec<(u32, Range<usize>)>,
    nested: bool,
) {
    while *i < c.len() {
        match c[*i] {
            '\\' if *i + 1 < c.len() && matches!(c[*i + 1], '$' | '}' | '\\' | ',' | '|') => {
                text.push(c[*i + 1]);
                *i += 2;
            }
            '}' if nested => return,
            '$' => {
                *i += 1;
                if *i >= c.len() {
                    text.push('$');
                    return;
                }
                if c[*i].is_ascii_digit() {
                    let n = number(c, i);
                    stops.push((n, text.len()..text.len()));
                } else if c[*i] == '{' {
                    *i += 1;
                    if *i < c.len() && c[*i].is_ascii_digit() {
                        let n = number(c, i);
                        let start = text.len();
                        match c.get(*i) {
                            Some(':') => {
                                *i += 1;
                                parse_into(c, i, text, stops, true);
                            }
                            Some('|') => {
                                *i += 1;
                                let mut first = true;
                                while *i < c.len() && c[*i] != '|' {
                                    if c[*i] == ',' {
                                        first = false;
                                    } else if c[*i] == '\\' && *i + 1 < c.len() {
                                        *i += 1;
                                        if first {
                                            text.push(c[*i]);
                                        }
                                    } else if first {
                                        text.push(c[*i]);
                                    }
                                    *i += 1;
                                }
                                *i += 1; // '|'
                            }
                            _ => {}
                        }
                        if c.get(*i) == Some(&'}') {
                            *i += 1;
                        }
                        stops.push((n, start..text.len()));
                    } else {
                        let name = ident(c, i);
                        let value = variable(&name);
                        match c.get(*i) {
                            Some(':') => {
                                *i += 1;
                                let mut def = String::new();
                                let mut inner = Vec::new();
                                parse_into(c, i, &mut def, &mut inner, true);
                                let base = text.len();
                                match value {
                                    Some(v) => text.push_str(&v),
                                    None => {
                                        text.push_str(&def);
                                        stops.extend(
                                            inner
                                                .into_iter()
                                                .map(|(n, r)| (n, r.start + base..r.end + base)),
                                        );
                                    }
                                }
                            }
                            _ => {
                                // `${VAR/regex/format/}` transforms: skip.
                                while *i < c.len() && c[*i] != '}' {
                                    *i += 1;
                                }
                                text.push_str(&value.unwrap_or_default());
                            }
                        }
                        if c.get(*i) == Some(&'}') {
                            *i += 1;
                        }
                    }
                } else if c[*i].is_ascii_alphabetic() || c[*i] == '_' {
                    let name = ident(c, i);
                    text.push_str(&variable(&name).unwrap_or_default());
                } else {
                    text.push('$');
                }
            }
            ch => {
                text.push(ch);
                *i += 1;
            }
        }
    }
}

fn number(c: &[char], i: &mut usize) -> u32 {
    let mut n = 0u32;
    while *i < c.len() && c[*i].is_ascii_digit() {
        n = n
            .saturating_mul(10)
            .saturating_add(c[*i] as u32 - '0' as u32);
        *i += 1;
    }
    n
}

fn ident(c: &[char], i: &mut usize) -> String {
    let mut s = String::new();
    while *i < c.len() && (c[*i].is_ascii_alphanumeric() || c[*i] == '_') {
        s.push(c[*i]);
        *i += 1;
    }
    s
}

/// Variables need editor context (selection, file name, clipboard) that
/// completions do not have here: all resolve to their default.
fn variable(_name: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_stops_and_placeholders() {
        let s = parse("fn ${1:name}(${2:args}) {\n\t$0\n}");
        assert_eq!(s.text, "fn name(args) {\n\t\n}");
        assert_eq!(s.stops, vec![vec![3..7], vec![8..12], vec![17..17]]);
    }

    #[test]
    fn mirrors_choices_nesting_escapes() {
        let s = parse("${1:a${2:b}c} $1 ${3|x,y|} \\$5 \\} $");
        assert_eq!(s.text, "abc  x $5 } $");
        assert_eq!(s.stops[0], vec![0..3, 4..4]);
        assert_eq!(s.stops[1], vec![1..2]);
        assert_eq!(s.stops[2], vec![5..6]);
        assert_eq!(s.stops[3], vec![13..13], "implicit final stop");
    }

    #[test]
    fn variables() {
        let s = parse("${TM_SELECTED_TEXT:sel}-$UNKNOWN-${VAR/(.*)/$1/}");
        assert_eq!(s.text, "sel--");
        assert_eq!(parse("foo($0)").stops, vec![vec![4..4]]);
        assert_eq!(parse("plain").stops, vec![vec![5..5]]);
    }
}
