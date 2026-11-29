//! Syntax token colors: TextMate scope selector rules (a VS Code theme's
//! `tokenColors`) and semantic token rules (`semanticTokenColors`).
//!
//! Highlighters (tree-sitter today, TextMate grammars in Phase 2) name
//! each token by a TextMate scope stack, outermost first, e.g.
//! `["source.rust", "entity.name.function"]`. [`TokenTheme::resolve`]
//! picks the style the way VS Code does:
//!
//! - A rule selector is a space-separated path such as
//!   `"meta.function string"`. Its last part must be a dot-segment prefix
//!   of a scope in the stack (`string` matches `string.quoted.double`);
//!   the earlier parts must match outer scopes, in order.
//! - The rule whose last part matches the innermost scope wins; then the
//!   one matching more segments; then the one with more parent parts;
//!   then the later rule. Foreground and font style are decided
//!   separately, so a rule that only sets `fontStyle` keeps the color.
//! - Exclusions (`a - b`) are not supported; such selectors are skipped.

use crate::Color;

/// Bold / italic / underline / strikethrough flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FontStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
}

impl FontStyle {
    pub const NONE: FontStyle = FontStyle {
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
    };

    /// Parses a TextMate `fontStyle` (`"italic bold"`, `""` resets).
    pub fn parse(s: &str) -> Self {
        let mut f = Self::NONE;
        for w in s.split_whitespace() {
            match w {
                "bold" => f.bold = true,
                "italic" => f.italic = true,
                "underline" => f.underline = true,
                "strikethrough" => f.strikethrough = true,
                _ => {}
            }
        }
        f
    }
}

/// What a rule sets; `None` leaves the property to other rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TokenStyle {
    pub foreground: Option<Color>,
    pub font_style: Option<FontStyle>,
}

impl TokenStyle {
    pub const fn fg(c: Color) -> Self {
        Self {
            foreground: Some(c),
            font_style: None,
        }
    }

    pub const fn with_font(self, f: FontStyle) -> Self {
        Self {
            font_style: Some(f),
            ..self
        }
    }

    pub fn is_empty(&self) -> bool {
        self.foreground.is_none() && self.font_style.is_none()
    }
}

/// One parsed selector: `path` is the space-separated parts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Selector {
    path: Vec<String>,
}

/// Number of dot segments of `scope` matched by `sel`, if `sel` is a
/// segment prefix of it.
fn prefix_segments(sel: &str, scope: &str) -> Option<usize> {
    if sel.is_empty() {
        return None;
    }
    if scope == sel || (scope.starts_with(sel) && scope.as_bytes().get(sel.len()) == Some(&b'.')) {
        Some(sel.split('.').count())
    } else {
        None
    }
}

/// (innermost depth matched, segments, parents): higher is more specific.
type Score = (usize, usize, usize);

impl Selector {
    fn parse(s: &str) -> Option<Self> {
        if s.contains(" - ") || s.starts_with('-') || s.contains('(') || s.contains('|') {
            return None;
        }
        let path: Vec<String> = s
            .split_whitespace()
            .filter(|p| *p != ">")
            .map(str::to_owned)
            .collect();
        (!path.is_empty()).then_some(Self { path })
    }

    fn score(&self, stack: &[&str]) -> Option<Score> {
        let (last, parents) = self.path.split_last()?;
        // The innermost scope the last part matches.
        let (depth, segs) = stack
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, s)| prefix_segments(last, s).map(|n| (i, n)))?;
        // Parents must match outer scopes in order (right to left).
        let mut limit = depth;
        for p in parents.iter().rev() {
            let found = stack[..limit]
                .iter()
                .rposition(|s| prefix_segments(p, s).is_some())?;
            limit = found;
        }
        Some((depth + 1, segs, parents.len()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenRule {
    selectors: Vec<Selector>,
    pub style: TokenStyle,
}

impl TokenRule {
    /// A rule for comma-separated selectors (`"comment, string.quoted"`).
    pub fn new(scopes: &str, style: TokenStyle) -> Self {
        Self::from_list(scopes.split(','), style)
    }

    pub fn from_list<'a>(scopes: impl IntoIterator<Item = &'a str>, style: TokenStyle) -> Self {
        Self {
            selectors: scopes
                .into_iter()
                .flat_map(|s| s.split(','))
                .filter_map(|s| Selector::parse(s.trim()))
                .collect(),
            style,
        }
    }

    fn score(&self, stack: &[&str]) -> Option<Score> {
        self.selectors.iter().filter_map(|s| s.score(stack)).max()
    }
}

/// A theme's `tokenColors`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenTheme {
    pub rules: Vec<TokenRule>,
}

impl TokenTheme {
    pub fn new(rules: Vec<TokenRule>) -> Self {
        Self { rules }
    }

    /// The style for a scope stack (outermost first). Unset properties
    /// mean "the editor's foreground, regular".
    pub fn resolve(&self, stack: &[&str]) -> TokenStyle {
        let mut fg: Option<(Score, Color)> = None;
        let mut font: Option<(Score, FontStyle)> = None;
        for rule in &self.rules {
            if rule.style.is_empty() {
                continue;
            }
            let Some(score) = rule.score(stack) else {
                continue;
            };
            if let Some(c) = rule.style.foreground
                && fg.is_none_or(|(s, _)| score >= s)
            {
                fg = Some((score, c));
            }
            if let Some(f) = rule.style.font_style
                && font.is_none_or(|(s, _)| score >= s)
            {
                font = Some((score, f));
            }
        }
        TokenStyle {
            foreground: fg.map(|f| f.1),
            font_style: font.map(|f| f.1),
        }
    }

    /// Every foreground color the rules use (contrast tests).
    pub fn foregrounds(&self) -> impl Iterator<Item = Color> + '_ {
        self.rules.iter().filter_map(|r| r.style.foreground)
    }
}

/// One `semanticTokenColors` entry: `type.modifier1.modifier2:language`,
/// where the type may be `*`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticRule {
    token_type: String,
    modifiers: Vec<String>,
    language: Option<String>,
    pub style: TokenStyle,
}

impl SemanticRule {
    pub fn new(selector: &str, style: TokenStyle) -> Self {
        let (sel, language) = match selector.split_once(':') {
            Some((s, l)) => (s, Some(l.trim().to_owned())),
            None => (selector, None),
        };
        let mut parts = sel.trim().split('.');
        let token_type = parts.next().unwrap_or("*").to_owned();
        Self {
            token_type,
            modifiers: parts.map(str::to_owned).collect(),
            language,
            style,
        }
    }

    fn score(&self, token_type: &str, modifiers: &[&str], language: &str) -> Option<usize> {
        let type_ok = self.token_type == "*" || self.token_type == token_type;
        let mods_ok = self
            .modifiers
            .iter()
            .all(|m| modifiers.contains(&m.as_str()));
        let lang_ok = self.language.as_deref().is_none_or(|l| l == language);
        (type_ok && mods_ok && lang_ok).then(|| {
            usize::from(self.token_type != "*") * 100
                + self.modifiers.len() * 10
                + usize::from(self.language.is_some())
        })
    }
}

/// VS Code's standard mapping from semantic token types (and modifiers)
/// to TextMate scopes, used when no semantic rule matches. The first
/// entry matching the type and whose modifiers are all present wins.
const SEMANTIC_FALLBACKS: &[(&str, &[&str], &[&str])] = &[
    ("comment", &[], &["comment"]),
    ("string", &[], &["string"]),
    ("keyword", &[], &["keyword.control"]),
    ("number", &[], &["constant.numeric"]),
    ("regexp", &[], &["constant.regexp"]),
    ("operator", &[], &["keyword.operator"]),
    ("namespace", &[], &["entity.name.namespace"]),
    ("type", &[], &["entity.name.type", "support.type"]),
    ("struct", &[], &["entity.name.type.struct"]),
    ("class", &[], &["entity.name.type.class", "support.class"]),
    ("interface", &[], &["entity.name.type.interface"]),
    ("enum", &[], &["entity.name.type.enum"]),
    ("typeParameter", &[], &["entity.name.type.parameter"]),
    (
        "function",
        &[],
        &["entity.name.function", "support.function"],
    ),
    (
        "member",
        &[],
        &["entity.name.function.member", "support.function"],
    ),
    (
        "method",
        &[],
        &["entity.name.function.member", "support.function"],
    ),
    ("macro", &[], &["entity.name.function.preprocessor"]),
    ("variable", &["readonly"], &["variable.other.constant"]),
    (
        "variable",
        &[],
        &["variable.other.readwrite", "entity.name.variable"],
    ),
    ("parameter", &[], &["variable.parameter"]),
    (
        "property",
        &["readonly"],
        &["variable.other.constant.property"],
    ),
    ("property", &[], &["variable.other.property"]),
    ("enumMember", &[], &["variable.other.enummember"]),
    ("event", &[], &["variable.other.event"]),
    (
        "decorator",
        &[],
        &["entity.name.decorator", "entity.name.function"],
    ),
    ("label", &[], &["entity.name.label"]),
];

/// A theme's `semanticTokenColors` and `semanticHighlighting`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SemanticTheme {
    /// Whether semantic tokens (from language servers) are applied at all.
    pub enabled: bool,
    pub rules: Vec<SemanticRule>,
}

impl SemanticTheme {
    /// The style of a semantic token: the best `semanticTokenColors`
    /// rule, else the token theme through VS Code's TextMate fallbacks.
    /// `None` when semantic highlighting is off or nothing applies (keep
    /// the syntax highlighter's style).
    pub fn resolve(
        &self,
        tokens: &TokenTheme,
        token_type: &str,
        modifiers: &[&str],
        language: &str,
        root_scope: &str,
    ) -> Option<TokenStyle> {
        if !self.enabled {
            return None;
        }
        let best = self
            .rules
            .iter()
            .filter_map(|r| r.score(token_type, modifiers, language).map(|s| (s, r)))
            .filter(|(_, r)| !r.style.is_empty())
            .max_by_key(|(s, _)| *s);
        if let Some((_, r)) = best {
            return Some(r.style);
        }
        let (_, _, scopes) = SEMANTIC_FALLBACKS
            .iter()
            .find(|(t, mods, _)| *t == token_type && mods.iter().all(|m| modifiers.contains(m)))?;
        scopes.iter().find_map(|s| {
            let style = tokens.resolve(&[root_scope, s]);
            (!style.is_empty()).then_some(style)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::hex(0xff0000);
    const GREEN: Color = Color::hex(0x00ff00);
    const BLUE: Color = Color::hex(0x0000ff);

    fn fg(c: Color) -> TokenStyle {
        TokenStyle::fg(c)
    }

    #[test]
    fn prefix_matching_by_segments() {
        assert_eq!(prefix_segments("string", "string.quoted"), Some(1));
        assert_eq!(prefix_segments("string.quoted", "string.quoted"), Some(2));
        assert_eq!(prefix_segments("str", "string"), None);
        assert_eq!(
            prefix_segments("string.quoted.double", "string.quoted"),
            None
        );
    }

    #[test]
    fn longer_prefix_and_later_rules_win() {
        let t = TokenTheme::new(vec![
            TokenRule::new("string", fg(RED)),
            TokenRule::new("string.quoted", fg(GREEN)),
            TokenRule::new("keyword", fg(RED)),
            TokenRule::new("keyword", fg(BLUE)),
        ]);
        assert_eq!(
            t.resolve(&["source.x", "string.quoted.double"]).foreground,
            Some(GREEN)
        );
        assert_eq!(
            t.resolve(&["source.x", "string.unquoted"]).foreground,
            Some(RED)
        );
        assert_eq!(
            t.resolve(&["source.x", "keyword.control"]).foreground,
            Some(BLUE)
        );
        assert_eq!(t.resolve(&["source.x", "variable"]).foreground, None);
    }

    #[test]
    fn inner_scope_beats_outer_and_parents_count() {
        let t = TokenTheme::new(vec![
            TokenRule::new("source.rust string", fg(BLUE)),
            TokenRule::new("meta.embedded", fg(RED)),
            TokenRule::new("string", fg(GREEN)),
        ]);
        // `string` matches the innermost scope; `meta.embedded` an outer one.
        assert_eq!(
            t.resolve(&["source.md", "meta.embedded", "string"])
                .foreground,
            Some(GREEN)
        );
        // Same depth and segments: the parent part makes it more specific.
        assert_eq!(t.resolve(&["source.rust", "string"]).foreground, Some(BLUE));
        assert_eq!(t.resolve(&["source.go", "string"]).foreground, Some(GREEN));
    }

    #[test]
    fn font_style_and_color_resolve_separately() {
        let t = TokenTheme::new(vec![
            TokenRule::new("comment", fg(RED)),
            TokenRule::new(
                "comment.line",
                TokenStyle {
                    foreground: None,
                    font_style: Some(FontStyle::parse("italic")),
                },
            ),
        ]);
        let s = t.resolve(&["source.x", "comment.line.double-slash"]);
        assert_eq!(s.foreground, Some(RED));
        assert!(s.font_style.unwrap().italic);
    }

    #[test]
    fn lists_and_unsupported_selectors() {
        let r = TokenRule::from_list(["comment, string", "keyword", "a - b"], fg(RED));
        assert_eq!(r.selectors.len(), 3);
        let t = TokenTheme::new(vec![r]);
        assert!(t.resolve(&["string"]).foreground.is_some());
        assert!(t.resolve(&["a"]).foreground.is_none());
    }

    #[test]
    fn semantic_rules_and_fallbacks() {
        let tokens = TokenTheme::new(vec![
            TokenRule::new("entity.name.function", fg(RED)),
            TokenRule::new("variable.other.constant", fg(GREEN)),
        ]);
        let sem = SemanticTheme {
            enabled: true,
            rules: vec![
                SemanticRule::new("function.declaration", fg(BLUE)),
                SemanticRule::new(
                    "*.mutable",
                    TokenStyle::default().with_font(FontStyle::parse("underline")),
                ),
                SemanticRule::new("parameter:rust", fg(GREEN)),
            ],
        };
        let r = |t: &str, m: &[&str], l: &str| sem.resolve(&tokens, t, m, l, "source.rust");
        assert_eq!(
            r("function", &["declaration"], "rust").unwrap().foreground,
            Some(BLUE)
        );
        assert_eq!(
            r("function", &[], "rust").unwrap().foreground,
            Some(RED),
            "fallback scope"
        );
        assert!(
            r("variable", &["mutable"], "rust")
                .unwrap()
                .font_style
                .unwrap()
                .underline
        );
        assert_eq!(
            r("variable", &["readonly"], "rust").unwrap().foreground,
            Some(GREEN)
        );
        assert_eq!(r("parameter", &[], "rust").unwrap().foreground, Some(GREEN));
        assert_eq!(r("parameter", &[], "go"), None, "language-specific rule");
        let off = SemanticTheme {
            enabled: false,
            ..sem.clone()
        };
        assert_eq!(
            off.resolve(&tokens, "function", &[], "rust", "source.rust"),
            None
        );
    }
}
