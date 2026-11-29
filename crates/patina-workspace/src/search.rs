//! Workspace search with ripgrep's libraries (`grep-searcher`,
//! `grep-regex`) over the parallel walker of [`crate::files`]: results
//! stream to a callback file by file, the search can be cancelled, and it
//! stops at a result limit (VS Code's `search.maxResults`, 20,000).
//! Binary files are skipped. Replace in files reuses the editor's find
//! semantics ([`patina_text::find`]) and keeps each file's encoding.

use crate::files::{WalkOptions, walker};
use grep_matcher::Matcher;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
use ignore::WalkState;
use patina_text::find::{FindQuery, replace_all_str};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// VS Code's `search.maxResults`.
pub const MAX_RESULTS: usize = 20_000;
/// Longest line text kept per match (bytes); ranges past it are dropped.
const MAX_LINE: usize = 1000;

#[derive(Clone, Debug, Default)]
pub struct SearchQuery {
    pub find: FindQuery,
    pub walk: WalkOptions,
    pub max_results: usize,
}

/// One matching line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMatch {
    /// 0-based line number.
    pub line: u64,
    /// The line's text (cut at about 1,000 bytes, no terminator).
    pub text: String,
    /// Byte ranges of the matches in `text`.
    pub ranges: Vec<Range<usize>>,
}

impl LineMatch {
    /// Char columns of the first match (for selecting it in an editor).
    pub fn first_columns(&self) -> Option<Range<usize>> {
        let r = self.ranges.first()?;
        let s = self.text[..r.start].chars().count();
        Some(s..s + self.text[r.clone()].chars().count())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatches {
    pub path: PathBuf,
    pub matches: Vec<LineMatch>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchStats {
    pub files: usize,
    pub matches: usize,
    /// Stopped at `max_results`.
    pub limit_hit: bool,
    pub cancelled: bool,
}

fn matcher(q: &FindQuery) -> Result<RegexMatcher, String> {
    // Validate with the regex crate first: same syntax as the editor's
    // find, and its error messages.
    q.build()?;
    RegexMatcherBuilder::new()
        .case_insensitive(!q.case_sensitive)
        .fixed_strings(!q.regex)
        .word(q.whole_word)
        .multi_line(true)
        .crlf(true)
        .line_terminator(Some(b'\n'))
        .build(&q.pattern)
        .map_err(|e| e.to_string())
}

struct Collect<'a> {
    matcher: &'a RegexMatcher,
    out: Vec<LineMatch>,
    budget: &'a AtomicUsize,
    max: usize,
    limit_hit: bool,
}

impl Sink for Collect<'_> {
    type Error = std::io::Error;

    fn matched(&mut self, _: &Searcher, m: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        let line = m.line_number().unwrap_or(1).saturating_sub(1);
        let mut bytes = m.bytes();
        while let [rest @ .., b'\n' | b'\r'] = bytes {
            bytes = rest;
        }
        let mut ranges = Vec::new();
        let _ = self.matcher.find_iter(bytes, |r| {
            if !r.is_empty() {
                ranges.push(r.start()..r.end());
            }
            true
        });
        if ranges.is_empty() {
            return Ok(true);
        }
        let used = self.budget.fetch_add(ranges.len(), Ordering::Relaxed);
        if used >= self.max {
            self.limit_hit = true;
            return Ok(false);
        }
        let keep = (self.max - used).min(ranges.len());
        ranges.truncate(keep);
        let mut text = String::from_utf8_lossy(bytes).into_owned();
        if text.len() > MAX_LINE {
            let mut cut = MAX_LINE;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            ranges.retain(|r| r.end <= cut);
        }
        // Lossy decoding may shift bytes; drop ranges that no longer fit.
        ranges.retain(|r| text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
        self.out.push(LineMatch { line, text, ranges });
        Ok(used + keep < self.max)
    }
}

/// Searches every file under `root`; `found` is called once per file with
/// matches, from the walker threads.
pub fn search(
    root: &Path,
    q: &SearchQuery,
    cancel: &AtomicBool,
    found: &(dyn Fn(FileMatches) + Sync),
) -> Result<SearchStats, String> {
    if q.find.pattern.is_empty() {
        return Ok(SearchStats::default());
    }
    let matcher = matcher(&q.find)?;
    let w = walker(root, &q.walk)?;
    let max = if q.max_results == 0 {
        MAX_RESULTS
    } else {
        q.max_results
    };
    let budget = AtomicUsize::new(0);
    let files = AtomicUsize::new(0);
    let limit = AtomicBool::new(false);
    w.build_parallel().run(|| {
        let matcher = &matcher;
        let (budget, files, limit) = (&budget, &files, &limit);
        let mut searcher = SearcherBuilder::new()
            .binary_detection(BinaryDetection::quit(0))
            .line_number(true)
            .build();
        Box::new(move |r| {
            if cancel.load(Ordering::Relaxed) || limit.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let Ok(e) = r else {
                return WalkState::Continue;
            };
            if !e.file_type().is_some_and(|t| t.is_file()) {
                return WalkState::Continue;
            }
            let mut sink = Collect {
                matcher,
                out: Vec::new(),
                budget,
                max,
                limit_hit: false,
            };
            if let Err(err) = searcher.search_path(matcher, e.path(), &mut sink) {
                tracing::debug!(path = %e.path().display(), "search: {err}");
            }
            if sink.limit_hit {
                limit.store(true, Ordering::Relaxed);
            }
            if !sink.out.is_empty() {
                files.fetch_add(1, Ordering::Relaxed);
                found(FileMatches {
                    path: e.into_path(),
                    matches: sink.out,
                });
            }
            if limit.load(Ordering::Relaxed) {
                WalkState::Quit
            } else {
                WalkState::Continue
            }
        })
    });
    let matches = budget.load(Ordering::Relaxed).min(max);
    Ok(SearchStats {
        files: files.load(Ordering::Relaxed),
        matches,
        limit_hit: limit.load(Ordering::Relaxed),
        cancelled: cancel.load(Ordering::Relaxed),
    })
}

/// Replaces every match of `q` in the file at `path` (on disk), keeping
/// its encoding and line endings. Returns the number of replacements.
pub fn replace_in_file(path: &Path, q: &FindQuery, replacement: &str) -> Result<usize, String> {
    let re = q.build()?;
    let loaded = patina_text::io::load(path, &Default::default()).map_err(|e| e.to_string())?;
    if loaded.decoded.lossy {
        return Err("the file is not valid in its encoding".into());
    }
    let text = loaded.decoded.buffer.rope().to_string();
    let (new, n) = replace_all_str(&text, q, &re, replacement);
    if n > 0 {
        let buf = patina_text::Buffer::from_str(&new);
        patina_text::io::save(path, &buf, loaded.decoded.encoding).map_err(|e| e.to_string())?;
    }
    Ok(n)
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use crate::ignores::tests::scratch;
    use std::sync::Mutex;

    fn run(root: &Path, q: &SearchQuery) -> (Vec<FileMatches>, SearchStats) {
        let out = Mutex::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let stats = search(root, q, &cancel, &|f| out.lock().unwrap().push(f)).unwrap();
        let mut v = out.into_inner().unwrap();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        (v, stats)
    }

    fn query(p: &str) -> SearchQuery {
        SearchQuery {
            find: FindQuery::literal(p),
            ..Default::default()
        }
    }

    #[test]
    fn finds_lines_skips_binary_and_ignored() {
        let d = scratch("search");
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir_all(d.join("target")).unwrap();
        std::fs::write(
            d.join("src/a.rs"),
            "fn main() {}\n// TODO: x\r\nlet todo = 1; // todo\n",
        )
        .unwrap();
        std::fs::write(d.join("src/b.rs"), "nothing here\n").unwrap();
        std::fs::write(d.join("target/c.rs"), "TODO in build output\n").unwrap();
        std::fs::write(d.join("bin.dat"), b"TODO\0\0\x01binary").unwrap();
        std::fs::write(d.join(".gitignore"), "target/\n").unwrap();

        let (v, stats) = run(&d, &query("todo"));
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].path, d.join("src/a.rs"));
        let m = &v[0].matches;
        assert_eq!(m[0].line, 1);
        assert_eq!(m[0].text, "// TODO: x");
        assert_eq!(m[0].ranges, [3..7]);
        assert_eq!(m[1].ranges, [4..8, 17..21]);
        assert_eq!((stats.files, stats.matches), (1, 3));

        let mut q = query("todo");
        q.find.case_sensitive = true;
        q.find.whole_word = true;
        let (v, _) = run(&d, &q);
        assert_eq!(v[0].matches.len(), 1);
        assert_eq!(v[0].matches[0].first_columns(), Some(4..8));

        let mut q = query(r"fn \w+");
        q.find.regex = true;
        q.walk.use_ignore_files = false;
        let (v, _) = run(&d, &q);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].matches[0].ranges, [0..7]);

        let mut q = query("(");
        q.find.regex = true;
        let cancel = AtomicBool::new(false);
        assert!(search(&d, &q, &cancel, &|_| {}).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn stops_at_the_limit() {
        let d = scratch("search-limit");
        for i in 0..20 {
            std::fs::write(d.join(format!("f{i}.txt")), "x x x\n".repeat(10)).unwrap();
        }
        let mut q = query("x");
        q.max_results = 50;
        let (v, stats) = run(&d, &q);
        let n: usize = v
            .iter()
            .flat_map(|f| &f.matches)
            .map(|m| m.ranges.len())
            .sum();
        assert!(stats.limit_hit);
        assert_eq!(n, 50);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn replaces_on_disk_keeping_line_endings() {
        let d = scratch("replace");
        let f = d.join("a.txt");
        std::fs::write(&f, "one two\r\ntwo one\r\n").unwrap();
        let mut q = FindQuery::literal("TWO");
        q.whole_word = true;
        assert_eq!(replace_in_file(&f, &q, "2"), Ok(2));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "one 2\r\n2 one\r\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
