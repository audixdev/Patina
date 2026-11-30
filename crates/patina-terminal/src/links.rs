//! Links in terminal output: URLs and `path[:line[:column]]` references
//! (compiler errors, grep output, stack traces).
//!
//! Detection is textual; the workbench checks that a file exists before
//! opening it, so false positives cost nothing but an underline on hover.

use regex::Regex;
use std::ops::Range;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    /// A path as written (maybe relative), with a 1-based line and column.
    File {
        path: String,
        line: Option<u32>,
        column: Option<u32>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Byte range in the line.
    pub range: Range<usize>,
    pub target: LinkTarget,
}

fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\b(?:https?|file)://[^\s<>"'`]+"#).expect("valid url regex"))
}

fn path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // A path has a slash or a file extension; then optional `:line`,
    // `:line:col`, or `(line,col)` / `(line)` (MSBuild style).
    RE.get_or_init(|| {
        Regex::new(
            r"(?x)
            (?P<path>
                (?:~|\.{1,2})?/?
                (?:[\w.\-@+]+/)*
                [\w\-@+]+(?:\.[\w\-]+)*
            )
            (?:
                :(?P<line>\d+)(?::(?P<col>\d+))?
              | \((?P<pline>\d+)(?:,\s?(?P<pcol>\d+))?\)
            )?",
        )
        .expect("valid path regex")
    })
}

/// Trailing characters that end a sentence rather than a URL.
fn trim_url(s: &str) -> &str {
    let mut end = s.len();
    loop {
        let t = &s[..end];
        let Some(c) = t.chars().last() else { break };
        let unbalanced = |open: char, close: char| {
            c == close && t.matches(open).count() < t.matches(close).count()
        };
        if matches!(c, '.' | ',' | ';' | ':' | '!' | '?')
            || unbalanced('(', ')')
            || unbalanced('[', ']')
        {
            end -= c.len_utf8();
        } else {
            break;
        }
    }
    &s[..end]
}

/// All links in `line`, left to right, not overlapping.
pub fn find_links(line: &str) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    for m in url_re().find_iter(line) {
        let url = trim_url(m.as_str());
        out.push(Link {
            range: m.start()..m.start() + url.len(),
            target: LinkTarget::Url(url.to_owned()),
        });
    }
    for caps in path_re().captures_iter(line) {
        let whole = caps.get(0).expect("match");
        if out
            .iter()
            .any(|l| l.range.start < whole.end() && whole.start() < l.range.end)
        {
            continue;
        }
        let path = caps.name("path").expect("path group").as_str();
        let line_no = caps
            .name("line")
            .or(caps.name("pline"))
            .and_then(|m| m.as_str().parse().ok());
        let column = caps
            .name("col")
            .or(caps.name("pcol"))
            .and_then(|m| m.as_str().parse().ok());
        let has_slash = path.contains('/');
        let has_ext = path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.trim_start_matches('.').contains('.'));
        // Bare words are not links; neither are version numbers ("1.2.3")
        // or a path that is only dots and slashes.
        if !(has_slash || has_ext && line_no.is_some() || has_ext && is_filename(path)) {
            continue;
        }
        if path.chars().all(|c| c == '.' || c == '/' || c == '~') {
            continue;
        }
        if path.chars().all(|c| c.is_ascii_digit() || c == '.') {
            continue;
        }
        out.push(Link {
            range: whole.start()..whole.end(),
            target: LinkTarget::File {
                path: path.to_owned(),
                line: line_no,
                column,
            },
        });
    }
    out.sort_by_key(|l| l.range.start);
    out
}

/// A name whose extension starts with a letter (`main.rs`, not `3.14` or
/// `1.25s`).
fn is_filename(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && ext.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
    })
}

/// The link covering byte `index` of `line`.
pub fn link_at(line: &str, index: usize) -> Option<Link> {
    find_links(line)
        .into_iter()
        .find(|l| l.range.start <= index && index < l.range.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, line: Option<u32>, column: Option<u32>) -> LinkTarget {
        LinkTarget::File {
            path: path.into(),
            line,
            column,
        }
    }

    fn targets(s: &str) -> Vec<LinkTarget> {
        find_links(s).into_iter().map(|l| l.target).collect()
    }

    #[test]
    fn compiler_and_grep_output() {
        assert_eq!(
            targets("  --> crates/patina-ui/src/ui.rs:120:9"),
            [file("crates/patina-ui/src/ui.rs", Some(120), Some(9))]
        );
        assert_eq!(
            targets("src/main.rs:3:fn main() {"),
            [file("src/main.rs", Some(3), None)]
        );
        assert_eq!(
            targets("error at ./a/b.ts(12,4): bad"),
            [file("./a/b.ts", Some(12), Some(4))]
        );
        assert_eq!(targets("see Cargo.toml"), [file("Cargo.toml", None, None)]);
        assert_eq!(
            targets("/etc/hosts and ~/notes.md:2"),
            [
                file("/etc/hosts", None, None),
                file("~/notes.md", Some(2), None)
            ]
        );
    }

    #[test]
    fn urls_trim_punctuation() {
        assert_eq!(
            targets("docs at https://example.org/a_(b). Done"),
            [LinkTarget::Url("https://example.org/a_(b)".into())]
        );
        assert_eq!(
            targets("(see https://example.org/x)"),
            [LinkTarget::Url("https://example.org/x".into())]
        );
    }

    #[test]
    fn plain_words_and_numbers_are_not_links() {
        assert!(targets("Compiling patina v0.0.1 in 1.25s").is_empty());
        assert!(targets("hello world").is_empty());
        assert!(targets("version 1.2.3").is_empty());
        assert!(targets("..").is_empty());
    }

    #[test]
    fn link_at_finds_the_covering_link() {
        let s = "x src/a.rs:4 y";
        assert_eq!(link_at(s, 0), None);
        let l = link_at(s, 5).unwrap();
        assert_eq!(&s[l.range.clone()], "src/a.rs:4");
        assert_eq!(link_at(s, 13), None);
    }
}
