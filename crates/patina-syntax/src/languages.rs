//! The language registry: VS Code language IDs, file associations,
//! comment tokens, TextMate root scopes and (for some) a bundled
//! tree-sitter grammar.

use std::path::Path;

/// Bundled tree-sitter grammars (ADR 0004: statically linked).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrammarId {
    Rust,
    Toml,
    Json,
    Markdown,
    MarkdownInline,
    JavaScript,
    TypeScript,
    Tsx,
    Python,
    C,
    Go,
    Yaml,
    Bash,
}

#[derive(Debug)]
pub struct Language {
    /// VS Code's language ID (`editorLangId`, `files.associations`).
    pub id: &'static str,
    /// Shown in the status bar and the language picker.
    pub name: &'static str,
    /// Lower-case, without the dot.
    pub extensions: &'static [&'static str],
    /// Exact file names (`Cargo.lock`, `Makefile`).
    pub filenames: &'static [&'static str],
    /// Interpreters on a `#!` first line (`python3`, `bash`).
    pub interpreters: &'static [&'static str],
    pub line_comment: Option<&'static str>,
    pub block_comment: Option<(&'static str, &'static str)>,
    /// TextMate root scope (`source.rust`), the outermost scope of every
    /// token for theme rules.
    pub scope: &'static str,
    /// Names injection queries use for this language (code fences).
    pub injection_names: &'static [&'static str],
    pub grammar: Option<GrammarId>,
}

const fn lang(id: &'static str, name: &'static str, scope: &'static str) -> Language {
    Language {
        id,
        name,
        extensions: &[],
        filenames: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: None,
        scope,
        injection_names: &[],
        grammar: None,
    }
}

pub static PLAIN_TEXT: Language = Language {
    extensions: &["txt"],
    ..lang("plaintext", "Plain Text", "text.plain")
};

static LANGUAGES: &[Language] = &[
    Language {
        extensions: &["rs"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["rust", "rs"],
        grammar: Some(GrammarId::Rust),
        ..lang("rust", "Rust", "source.rust")
    },
    Language {
        extensions: &["toml"],
        filenames: &["Cargo.lock", "Pipfile", "uv.lock", "poetry.lock"],
        line_comment: Some("#"),
        injection_names: &["toml"],
        grammar: Some(GrammarId::Toml),
        ..lang("toml", "TOML", "source.toml")
    },
    Language {
        extensions: &["json", "webmanifest", "jsonl", "geojson"],
        filenames: &[".prettierrc", "composer.lock", "flake.lock"],
        // VS Code's JSON language configuration has these too.
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["json"],
        grammar: Some(GrammarId::Json),
        ..lang("json", "JSON", "source.json")
    },
    Language {
        // Same grammar: tree-sitter-json accepts comments.
        extensions: &["jsonc", "code-workspace"],
        filenames: &[
            "settings.json",
            "keybindings.json",
            "tsconfig.json",
            "jsconfig.json",
            ".eslintrc.json",
            "devcontainer.json",
            "launch.json",
            "tasks.json",
            "extensions.json",
        ],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["jsonc"],
        grammar: Some(GrammarId::Json),
        ..lang("jsonc", "JSON with Comments", "source.json.comments")
    },
    Language {
        extensions: &["md", "markdown", "mdown", "mkd"],
        block_comment: Some(("<!--", "-->")),
        injection_names: &["markdown", "md"],
        grammar: Some(GrammarId::Markdown),
        ..lang("markdown", "Markdown", "text.html.markdown")
    },
    Language {
        extensions: &["js", "mjs", "cjs"],
        interpreters: &["node"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["javascript", "js"],
        grammar: Some(GrammarId::JavaScript),
        ..lang("javascript", "JavaScript", "source.js")
    },
    Language {
        extensions: &["jsx"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["jsx"],
        grammar: Some(GrammarId::JavaScript),
        ..lang("javascriptreact", "JavaScript JSX", "source.js.jsx")
    },
    Language {
        extensions: &["ts", "mts", "cts"],
        interpreters: &["deno", "ts-node"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["typescript", "ts"],
        grammar: Some(GrammarId::TypeScript),
        ..lang("typescript", "TypeScript", "source.ts")
    },
    Language {
        extensions: &["tsx"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["tsx"],
        grammar: Some(GrammarId::Tsx),
        ..lang("typescriptreact", "TypeScript JSX", "source.tsx")
    },
    Language {
        extensions: &["py", "pyw", "pyi"],
        filenames: &["SConstruct", "SConscript"],
        interpreters: &["python", "python2", "python3"],
        line_comment: Some("#"),
        injection_names: &["python", "py"],
        grammar: Some(GrammarId::Python),
        ..lang("python", "Python", "source.python")
    },
    Language {
        extensions: &["c", "h"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["c", "h"],
        grammar: Some(GrammarId::C),
        ..lang("c", "C", "source.c")
    },
    Language {
        extensions: &["go"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        injection_names: &["go", "golang"],
        grammar: Some(GrammarId::Go),
        ..lang("go", "Go", "source.go")
    },
    Language {
        extensions: &["yaml", "yml"],
        filenames: &[".clang-format", ".clangd"],
        line_comment: Some("#"),
        injection_names: &["yaml", "yml"],
        grammar: Some(GrammarId::Yaml),
        ..lang("yaml", "YAML", "source.yaml")
    },
    Language {
        extensions: &["sh", "bash", "zsh", "ksh", "ebuild", "bats"],
        filenames: &[
            ".bashrc",
            ".bash_profile",
            ".bash_aliases",
            ".profile",
            ".zshrc",
            ".zprofile",
            ".envrc",
            "PKGBUILD",
        ],
        interpreters: &["sh", "bash", "zsh", "ksh", "dash"],
        line_comment: Some("#"),
        injection_names: &["bash", "sh", "shell", "shellscript", "zsh", "console"],
        grammar: Some(GrammarId::Bash),
        ..lang("shellscript", "Shell Script", "source.shell")
    },
    // Languages without a bundled grammar: plain colors, but comments,
    // `files.associations` and `editorLangId` work.
    Language {
        extensions: &["cc", "cpp", "cxx", "hpp", "hh", "hxx"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        ..lang("cpp", "C++", "source.cpp")
    },
    Language {
        extensions: &["java"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        ..lang("java", "Java", "source.java")
    },
    Language {
        extensions: &["kt", "kts"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        ..lang("kotlin", "Kotlin", "source.kotlin")
    },
    Language {
        extensions: &["swift"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        ..lang("swift", "Swift", "source.swift")
    },
    Language {
        extensions: &["cs"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        ..lang("csharp", "C#", "source.cs")
    },
    Language {
        extensions: &["dart"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        ..lang("dart", "Dart", "source.dart")
    },
    Language {
        extensions: &["zig"],
        line_comment: Some("//"),
        ..lang("zig", "Zig", "source.zig")
    },
    Language {
        extensions: &["nix"],
        line_comment: Some("#"),
        block_comment: Some(("/*", "*/")),
        ..lang("nix", "Nix", "source.nix")
    },
    Language {
        extensions: &["rb"],
        filenames: &["Gemfile", "Rakefile"],
        interpreters: &["ruby"],
        line_comment: Some("#"),
        ..lang("ruby", "Ruby", "source.ruby")
    },
    Language {
        extensions: &["pl", "pm"],
        interpreters: &["perl"],
        line_comment: Some("#"),
        ..lang("perl", "Perl", "source.perl")
    },
    Language {
        extensions: &["r"],
        interpreters: &["Rscript"],
        line_comment: Some("#"),
        ..lang("r", "R", "source.r")
    },
    Language {
        extensions: &["lua"],
        interpreters: &["lua"],
        line_comment: Some("--"),
        block_comment: Some(("--[[", "]]")),
        ..lang("lua", "Lua", "source.lua")
    },
    Language {
        extensions: &["sql"],
        line_comment: Some("--"),
        block_comment: Some(("/*", "*/")),
        ..lang("sql", "SQL", "source.sql")
    },
    Language {
        extensions: &["hs"],
        line_comment: Some("--"),
        block_comment: Some(("{-", "-}")),
        ..lang("haskell", "Haskell", "source.haskell")
    },
    Language {
        extensions: &["html", "htm", "xhtml"],
        block_comment: Some(("<!--", "-->")),
        ..lang("html", "HTML", "text.html.basic")
    },
    Language {
        extensions: &["css"],
        block_comment: Some(("/*", "*/")),
        ..lang("css", "CSS", "source.css")
    },
    Language {
        extensions: &["xml", "svg", "xsd", "xsl", "plist"],
        block_comment: Some(("<!--", "-->")),
        ..lang("xml", "XML", "text.xml")
    },
    Language {
        filenames: &["Makefile", "makefile", "GNUmakefile"],
        extensions: &["mk"],
        line_comment: Some("#"),
        ..lang("makefile", "Makefile", "source.makefile")
    },
    Language {
        filenames: &["Dockerfile", "Containerfile"],
        extensions: &["dockerfile"],
        line_comment: Some("#"),
        ..lang("dockerfile", "Dockerfile", "source.dockerfile")
    },
    Language {
        extensions: &["ini", "cfg", "conf"],
        filenames: &[".gitconfig", ".editorconfig"],
        line_comment: Some(";"),
        ..lang("ini", "Ini", "source.ini")
    },
    Language {
        filenames: &[".gitignore", ".ignore", ".dockerignore", ".npmignore"],
        line_comment: Some("#"),
        ..lang("ignore", "Ignore", "source.ignore")
    },
];

/// Every language, plain text first.
pub fn all() -> impl Iterator<Item = &'static Language> {
    std::iter::once(&PLAIN_TEXT).chain(LANGUAGES.iter())
}

pub fn by_id(id: &str) -> Option<&'static Language> {
    all().find(|l| l.id == id)
}

/// The language an injection query names (`rust`, `py`, `markdown_inline`).
pub fn for_injection(name: &str) -> Option<InjectionTarget> {
    let name = name.trim().to_ascii_lowercase();
    if name == "markdown_inline" {
        return Some(InjectionTarget::MarkdownInline);
    }
    LANGUAGES
        .iter()
        .filter(|l| l.grammar.is_some())
        .find(|l| l.injection_names.contains(&name.as_str()) || l.id == name)
        .map(InjectionTarget::Language)
}

/// What an injection parses: a language, or Markdown's inline grammar
/// (which has no language of its own).
#[derive(Clone, Copy, Debug)]
pub enum InjectionTarget {
    Language(&'static Language),
    MarkdownInline,
}

impl InjectionTarget {
    pub fn grammar(self) -> Option<GrammarId> {
        match self {
            Self::Language(l) => l.grammar,
            Self::MarkdownInline => Some(GrammarId::MarkdownInline),
        }
    }
}

/// `files.associations`-style overrides: (glob or `*.ext`, language ID).
/// Patterns without a `/` match the file name, others the whole path.
pub type Associations<'a> = &'a [(String, String)];

fn glob_match(pat: &str, text: &str) -> bool {
    // `*` within a segment, `**` across segments, `?` one char.
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some((b'*', rest)) if rest.first() == Some(&b'*') => {
                let rest = &rest[1..];
                let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                (0..=t.len()).any(|i| go(rest, &t[i..]))
            }
            Some((b'*', rest)) => {
                for i in 0..=t.len() {
                    if go(rest, &t[i..]) {
                        return true;
                    }
                    if t.get(i) == Some(&b'/') {
                        break;
                    }
                }
                false
            }
            Some((b'?', rest)) => !t.is_empty() && t[0] != b'/' && go(rest, &t[1..]),
            Some((c, rest)) => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    go(pat.as_bytes(), text.as_bytes())
}

/// The language for a file: `files.associations` first, then exact file
/// names, extensions (longest first, so `d.ts` style suffixes work), then
/// a `#!` line. Plain text when nothing matches.
pub fn detect(
    path: Option<&Path>,
    first_line: &str,
    associations: Associations,
) -> &'static Language {
    if let Some(path) = path {
        let full = path.to_string_lossy().replace('\\', "/");
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for (pat, id) in associations {
            let hit = if pat.contains('/') {
                glob_match(pat, &full) || glob_match(&format!("**/{pat}"), &full)
            } else {
                glob_match(pat, &name)
            };
            if hit && let Some(l) = by_id(id) {
                return l;
            }
        }
        if let Some(l) = LANGUAGES
            .iter()
            .find(|l| l.filenames.contains(&name.as_str()))
        {
            return l;
        }
        let lower = name.to_ascii_lowercase();
        let mut best: Option<(&'static Language, usize)> = None;
        for l in all() {
            for ext in l.extensions {
                if lower.len() > ext.len()
                    && lower.ends_with(ext)
                    && lower.as_bytes()[lower.len() - ext.len() - 1] == b'.'
                    && best.is_none_or(|(_, n)| ext.len() > n)
                {
                    best = Some((l, ext.len()));
                }
            }
        }
        if let Some((l, _)) = best {
            return l;
        }
    }
    if let Some(rest) = first_line.strip_prefix("#!") {
        let mut words = rest.split_whitespace();
        let mut prog = words.next().unwrap_or("").rsplit('/').next().unwrap_or("");
        if prog == "env" {
            prog = words.find(|w| !w.starts_with('-')).unwrap_or("");
        }
        let prog = prog.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        if let Some(l) = LANGUAGES.iter().find(|l| {
            l.interpreters
                .iter()
                .any(|i| i.trim_end_matches(|c: char| c.is_ascii_digit()) == prog)
        }) {
            return l;
        }
    }
    &PLAIN_TEXT
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(path: &str, first: &str) -> &'static str {
        detect(Some(Path::new(path)), first, &[]).id
    }

    #[test]
    fn detects_by_name_extension_and_shebang() {
        assert_eq!(d("src/main.rs", ""), "rust");
        assert_eq!(d("Cargo.lock", ""), "toml");
        assert_eq!(d("a/.vscode/settings.json", ""), "jsonc");
        assert_eq!(d("package.json", ""), "json");
        assert_eq!(d("README.MD", ""), "markdown");
        assert_eq!(d("x.tsx", ""), "typescriptreact");
        assert_eq!(d("script", "#!/usr/bin/env python3"), "python");
        assert_eq!(d("run", "#!/bin/bash -e"), "shellscript");
        assert_eq!(d("run", "#!/usr/bin/env -S node --flag"), "javascript");
        assert_eq!(d("notes", ""), "plaintext");
        assert_eq!(d("Makefile", ""), "makefile");
        assert_eq!(detect(None, "", &[]).id, "plaintext");
    }

    #[test]
    fn associations_win() {
        let a = vec![
            ("*.conf".to_owned(), "shellscript".to_owned()),
            ("**/docs/*.txt".to_owned(), "markdown".to_owned()),
            ("bad".to_owned(), "no-such-language".to_owned()),
        ];
        let p = |s: &str| detect(Some(Path::new(s)), "", &a).id;
        assert_eq!(p("/etc/x.conf"), "shellscript");
        assert_eq!(p("/w/docs/a.txt"), "markdown");
        assert_eq!(p("/w/other/a.txt"), "plaintext");
        assert_eq!(p("bad"), "plaintext");
    }

    #[test]
    fn globs() {
        assert!(glob_match("*.rs", "a.rs"));
        assert!(!glob_match("*.rs", "a/b.rs"));
        assert!(glob_match("**/*.rs", "a/b/c.rs"));
        assert!(glob_match("**/*.rs", "c.rs"));
        assert!(glob_match("a?c", "abc"));
    }

    #[test]
    fn injection_names() {
        assert!(
            matches!(for_injection("Rust"), Some(InjectionTarget::Language(l)) if l.id == "rust")
        );
        assert!(
            matches!(for_injection("sh"), Some(InjectionTarget::Language(l)) if l.id == "shellscript")
        );
        assert!(matches!(
            for_injection("markdown_inline"),
            Some(InjectionTarget::MarkdownInline)
        ));
        assert!(for_injection("java").is_none(), "no grammar");
        assert!(for_injection("klingon").is_none());
    }

    #[test]
    fn ids_unique() {
        let mut ids: Vec<_> = all().map(|l| l.id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }
}
