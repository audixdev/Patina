//! Tree-sitter capture names and the TextMate scopes they stand for.
//!
//! Themes (Patina's and imported VS Code themes) color TextMate scopes, so
//! each capture name is translated once into the scope a VS Code grammar
//! would give the same token. Capture names follow tree-sitter's
//! conventions (`function.method`, `string.escape`) plus the `text.*`
//! names of the Markdown grammar and the `markup.*` names newer queries
//! use. A capture without its own entry uses its longest listed prefix
//! (`keyword.return` → `keyword`); names starting with `_` and `none`
//! are not highlights.

/// Index into [`HIGHLIGHTS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HighlightId(pub u16);

/// (capture name, TextMate scope).
pub const HIGHLIGHTS: &[(&str, &str)] = &[
    ("attribute", "entity.other.attribute-name"),
    ("boolean", "constant.language.boolean"),
    ("comment", "comment"),
    ("comment.documentation", "comment.block.documentation"),
    ("constant", "variable.other.constant"),
    ("constant.builtin", "constant.language"),
    ("constant.numeric", "constant.numeric"),
    ("constructor", "entity.name.type"),
    ("delimiter", "punctuation.definition"),
    ("embedded", "meta.embedded"),
    ("escape", "constant.character.escape"),
    ("function", "entity.name.function"),
    ("function.builtin", "support.function"),
    ("function.call", "entity.name.function"),
    ("function.macro", "entity.name.function.macro"),
    ("function.method", "entity.name.function.member"),
    ("function.special", "entity.name.function.preprocessor"),
    ("keyword", "keyword"),
    ("keyword.control", "keyword.control"),
    ("keyword.operator", "keyword.operator.word"),
    ("keyword.storage", "storage.type"),
    ("label", "entity.name.label"),
    ("markup.bold", "markup.bold"),
    ("markup.heading", "markup.heading"),
    ("markup.italic", "markup.italic"),
    ("markup.link", "markup.underline.link"),
    ("markup.list", "markup.list"),
    ("markup.quote", "markup.quote"),
    ("markup.raw", "markup.inline.raw"),
    ("module", "entity.name.namespace"),
    ("namespace", "entity.name.namespace"),
    ("number", "constant.numeric"),
    ("operator", "keyword.operator"),
    ("property", "variable.other.property"),
    ("punctuation", "punctuation"),
    ("punctuation.bracket", "punctuation.bracket"),
    ("punctuation.delimiter", "punctuation.separator"),
    ("punctuation.special", "punctuation.special"),
    ("string", "string"),
    ("string.escape", "constant.character.escape"),
    ("string.regexp", "string.regexp"),
    ("string.special", "string.regexp"),
    ("string.special.key", "support.type.property-name"),
    ("string.special.symbol", "constant.other.symbol"),
    ("tag", "entity.name.tag"),
    ("tag.attribute", "entity.other.attribute-name"),
    ("text.emphasis", "markup.italic"),
    ("text.literal", "markup.inline.raw"),
    ("text.reference", "string.other.link"),
    ("text.strong", "markup.bold"),
    ("text.title", "markup.heading"),
    ("text.uri", "markup.underline.link"),
    ("type", "entity.name.type"),
    ("type.builtin", "support.type"),
    ("type.definition", "entity.name.type"),
    ("variable", "variable"),
    ("variable.builtin", "variable.language"),
    ("variable.member", "variable.other.property"),
    ("variable.parameter", "variable.parameter"),
];

/// The highlight for a capture name, by its longest listed prefix.
pub fn for_capture(name: &str) -> Option<HighlightId> {
    if name.starts_with('_') || name == "none" || name.is_empty() {
        return None;
    }
    let mut n = name;
    loop {
        if let Some(i) = HIGHLIGHTS.iter().position(|(c, _)| *c == n) {
            return Some(HighlightId(i as u16));
        }
        n = &n[..n.rfind('.')?];
    }
}

impl HighlightId {
    pub fn name(self) -> &'static str {
        HIGHLIGHTS[self.0 as usize].0
    }

    /// The TextMate scope themes color this highlight by.
    pub fn scope(self) -> &'static str {
        HIGHLIGHTS[self.0 as usize].1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_and_ignored_names() {
        assert_eq!(for_capture("keyword").unwrap().scope(), "keyword");
        assert_eq!(for_capture("keyword.return").unwrap().scope(), "keyword");
        assert_eq!(
            for_capture("function.method.call").unwrap().name(),
            "function.method"
        );
        assert_eq!(
            for_capture("string.special.key").unwrap().scope(),
            "support.type.property-name"
        );
        assert_eq!(for_capture("none"), None);
        assert_eq!(for_capture("_private"), None);
        assert_eq!(for_capture("injection.content"), None);
        assert_eq!(for_capture("spell"), None);
    }

    #[test]
    fn names_unique() {
        for (i, (a, _)) in HIGHLIGHTS.iter().enumerate() {
            assert!(HIGHLIGHTS[i + 1..].iter().all(|(b, _)| a != b), "{a}");
        }
    }
}
