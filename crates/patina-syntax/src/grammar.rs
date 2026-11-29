//! Bundled grammars and their compiled queries. Queries compile on first
//! use (the syntax worker thread asks first, so the UI thread never pays
//! for it) and live for the rest of the process.

use crate::highlights::{self, HighlightId};
use crate::languages::GrammarId;
use std::sync::OnceLock;
use std::time::Instant;
use tree_sitter::{Language, Query};

/// A grammar with its highlight query and, if it has one, its injection
/// query.
pub struct Grammar {
    pub id: GrammarId,
    pub language: Language,
    pub highlights: Query,
    /// Highlight of each capture of `highlights` (`None`: not a color).
    pub capture_highlights: Vec<Option<HighlightId>>,
    pub injections: Option<Injections>,
}

pub struct Injections {
    pub query: Query,
    pub content: Option<u32>,
    pub language: Option<u32>,
    /// Some pattern combines all its matches into one tree, so the query
    /// must always run over the whole layer.
    pub combined: bool,
}

impl std::fmt::Debug for Grammar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grammar")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

const ALL: [GrammarId; 13] = [
    GrammarId::Rust,
    GrammarId::Toml,
    GrammarId::Json,
    GrammarId::Markdown,
    GrammarId::MarkdownInline,
    GrammarId::JavaScript,
    GrammarId::TypeScript,
    GrammarId::Tsx,
    GrammarId::Python,
    GrammarId::C,
    GrammarId::Go,
    GrammarId::Yaml,
    GrammarId::Bash,
];

/// (language, highlight query parts in order, injection query).
/// For the same node a later pattern wins, so language-specific parts
/// come after the shared JavaScript ones.
fn sources(id: GrammarId) -> (Language, Vec<&'static str>, Option<&'static str>) {
    use GrammarId::*;
    let js = tree_sitter_javascript::HIGHLIGHT_QUERY;
    let jsx = tree_sitter_javascript::JSX_HIGHLIGHT_QUERY;
    let ts = tree_sitter_typescript::HIGHLIGHTS_QUERY;
    match id {
        Rust => (
            tree_sitter_rust::LANGUAGE.into(),
            vec![tree_sitter_rust::HIGHLIGHTS_QUERY],
            Some(tree_sitter_rust::INJECTIONS_QUERY),
        ),
        Toml => (
            tree_sitter_toml_ng::LANGUAGE.into(),
            vec![tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
            None,
        ),
        Json => (
            tree_sitter_json::LANGUAGE.into(),
            vec![tree_sitter_json::HIGHLIGHTS_QUERY],
            None,
        ),
        Markdown => (
            tree_sitter_md::LANGUAGE.into(),
            vec![tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
            Some(tree_sitter_md::INJECTION_QUERY_BLOCK),
        ),
        MarkdownInline => (
            tree_sitter_md::INLINE_LANGUAGE.into(),
            vec![tree_sitter_md::HIGHLIGHT_QUERY_INLINE],
            Some(tree_sitter_md::INJECTION_QUERY_INLINE),
        ),
        JavaScript => (
            tree_sitter_javascript::LANGUAGE.into(),
            vec![js, jsx],
            Some(tree_sitter_javascript::INJECTIONS_QUERY),
        ),
        TypeScript => (
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            vec![js, ts],
            Some(tree_sitter_javascript::INJECTIONS_QUERY),
        ),
        Tsx => (
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            vec![js, jsx, ts],
            Some(tree_sitter_javascript::INJECTIONS_QUERY),
        ),
        Python => (
            tree_sitter_python::LANGUAGE.into(),
            vec![tree_sitter_python::HIGHLIGHTS_QUERY],
            None,
        ),
        C => (
            tree_sitter_c::LANGUAGE.into(),
            vec![tree_sitter_c::HIGHLIGHT_QUERY],
            None,
        ),
        Go => (
            tree_sitter_go::LANGUAGE.into(),
            vec![tree_sitter_go::HIGHLIGHTS_QUERY],
            None,
        ),
        Yaml => (
            tree_sitter_yaml::LANGUAGE.into(),
            vec![tree_sitter_yaml::HIGHLIGHTS_QUERY],
            None,
        ),
        Bash => (
            tree_sitter_bash::LANGUAGE.into(),
            vec![tree_sitter_bash::HIGHLIGHT_QUERY],
            None,
        ),
    }
}

fn compile(id: GrammarId) -> Option<Grammar> {
    let t = Instant::now();
    let (language, parts, inj) = sources(id);
    let highlights = match Query::new(&language, &parts.join("\n")) {
        Ok(q) => q,
        Err(e) => {
            tracing::error!(?id, "highlight query does not compile: {e}");
            return None;
        }
    };
    let capture_highlights = highlights
        .capture_names()
        .iter()
        .map(|n| highlights::for_capture(n))
        .collect();
    let injections = inj.and_then(|src| match Query::new(&language, src) {
        Ok(query) => {
            let content = query.capture_index_for_name("injection.content");
            let language = query.capture_index_for_name("injection.language");
            let combined = (0..query.pattern_count()).any(|i| {
                query
                    .property_settings(i)
                    .iter()
                    .any(|p| &*p.key == "injection.combined")
            });
            Some(Injections {
                query,
                content,
                language,
                combined,
            })
        }
        Err(e) => {
            tracing::warn!(?id, "injection query does not compile: {e}");
            None
        }
    });
    tracing::debug!(
        ?id,
        ms = t.elapsed().as_secs_f64() * 1e3,
        "grammar queries compiled"
    );
    Some(Grammar {
        id,
        language,
        highlights,
        capture_highlights,
        injections,
    })
}

static GRAMMARS: [OnceLock<Option<Grammar>>; ALL.len()] = [const { OnceLock::new() }; ALL.len()];

/// The compiled grammar (compiled on first call; `None` if its queries do
/// not compile, which the tests rule out for bundled grammars).
pub fn get(id: GrammarId) -> Option<&'static Grammar> {
    let i = ALL
        .iter()
        .position(|g| *g == id)
        .expect("every grammar listed");
    GRAMMARS[i].get_or_init(|| compile(id)).as_ref()
}

/// Already compiled (never blocks on compilation).
pub fn get_ready(id: GrammarId) -> Option<&'static Grammar> {
    let i = ALL.iter().position(|g| *g == id)?;
    GRAMMARS[i].get().and_then(Option::as_ref)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_query_compiles() {
        for id in ALL {
            let g = get(id).unwrap_or_else(|| panic!("{id:?} compiles"));
            assert!(
                g.capture_highlights.iter().any(Option::is_some),
                "{id:?} has highlights"
            );
            if let Some(inj) = &g.injections {
                assert!(inj.content.is_some(), "{id:?} injections have content");
            }
        }
    }

    #[test]
    fn unknown_capture_names_are_few() {
        // Captures that map to nothing are fine (`@none`, `@spell`), but a
        // typo in the table would silently drop colors.
        let mut unknown = Vec::new();
        for id in ALL {
            let g = get(id).unwrap();
            for (i, n) in g.highlights.capture_names().iter().enumerate() {
                if g.capture_highlights[i].is_none() && !n.starts_with('_') && *n != "none" {
                    unknown.push(format!("{id:?}: {n}"));
                }
            }
        }
        assert!(unknown.is_empty(), "unmapped captures: {unknown:?}");
    }
}
