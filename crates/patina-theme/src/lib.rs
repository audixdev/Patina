//! Theme tokens (colors, spacing, radii, type scale, motion), Patina's own
//! default themes, and VS Code color theme import. Milestones M3 and M7 in
//! `docs/roadmap.md`.
//!
//! The default themes are "Verdigris dark" and "Verdigris light": an
//! original palette of oxidised-copper accents on warm, slightly green
//! neutrals (see `docs/design-notes.md`). They are not derived from any VS
//! Code theme.

mod color;
pub mod tokens;
mod verdigris;
pub mod vscode;

pub use color::{Color, contrast_ratio};
use std::sync::Arc;
pub use tokens::{FontStyle, SemanticTheme, TokenStyle, TokenTheme};

/// Syntax colors: TextMate scope rules and semantic token rules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyntaxTheme {
    pub tokens: TokenTheme,
    pub semantic: SemanticTheme,
}

/// Whether a theme is dark or light (extensions see this as the theme kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKind {
    Dark,
    Light,
}

/// Semantic color tokens. Widgets use these, never raw hex values.
#[derive(Clone, Debug, PartialEq)]
pub struct Colors {
    /// Window chrome behind everything (title area, activity bar).
    pub window_bg: Color,
    /// Side bar and panel surfaces.
    pub surface: Color,
    /// Popups, menus and tooltips.
    pub surface_raised: Color,
    /// Status bar.
    pub status_bar: Color,
    pub editor_bg: Color,
    pub gutter_bg: Color,
    pub current_line: Color,
    /// Line numbers in the gutter, and the caret lines' numbers.
    pub line_number: Color,
    pub line_number_active: Color,
    /// Hairline separators between regions.
    pub border: Color,
    /// Text.
    pub text: Color,
    /// Secondary text (captions, descriptions). AA on every surface.
    pub text_muted: Color,
    /// Disabled text. Intentionally below AA (WCAG exempts inactive UI).
    pub text_disabled: Color,
    /// Text on `accent` backgrounds.
    pub text_on_accent: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    /// Keyboard focus ring. At least 3:1 against the surfaces it sits on.
    pub focus_ring: Color,
    pub selection: Color,
    /// Selection in an unfocused editor.
    pub selection_inactive: Color,
    /// Find matches in the editor, and the current one.
    pub find_match: Color,
    pub find_match_current: Color,
    pub input_bg: Color,
    /// Border of inputs. At least 3:1 against `input_bg` (WCAG 1.4.11).
    pub input_border: Color,
    pub button_bg: Color,
    pub button_bg_hover: Color,
    pub button_bg_pressed: Color,
    pub list_hover: Color,
    pub list_active: Color,
    pub caret: Color,
    pub preedit_underline: Color,
    pub scrollbar_thumb: Color,
    pub scrollbar_thumb_hover: Color,
    pub error: Color,
    pub warning: Color,
    pub info: Color,
    pub success: Color,
}

/// Spacing scale in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub xxs: f32,
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
}

/// Corner radii in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
}

/// Font family role. The renderer maps these to system fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontRole {
    /// The system UI font (sans-serif).
    Ui,
    /// The system monospace font (editor, terminal).
    Mono,
}

/// One step of the type scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeStep {
    pub size: f32,
    pub line_height: f32,
    pub weight: u16,
}

/// Type scale in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    pub caption: TypeStep,
    pub body: TypeStep,
    pub body_strong: TypeStep,
    pub title: TypeStep,
    pub heading: TypeStep,
    pub code: TypeStep,
}

/// Motion tokens. `reduced` disables non-essential animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// Hover and press feedback.
    pub fast_ms: u32,
    /// Panel and popup transitions, smooth scrolling.
    pub normal_ms: u32,
    pub reduced: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub kind: ThemeKind,
    pub colors: Colors,
    /// Shared: themes are cloned often, the rules never change.
    pub syntax: Arc<SyntaxTheme>,
    pub spacing: Spacing,
    pub radii: Radii,
    pub type_scale: TypeScale,
    pub motion: Motion,
    pub terminal: TerminalColors,
}

/// Integrated terminal colors: the 16 ANSI colors (black, red, green,
/// yellow, blue, magenta, cyan, white, then their bright variants) and the
/// default foreground and background.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalColors {
    pub background: Color,
    pub foreground: Color,
    pub ansi: [Color; 16],
    /// Selected cells (behind the text).
    pub selection: Color,
    pub cursor: Color,
}

impl Theme {
    pub fn verdigris_dark() -> Self {
        verdigris::dark()
    }

    pub fn verdigris_light() -> Self {
        verdigris::light()
    }

    /// The other Verdigris variant (dark ↔ light).
    pub fn toggled(&self) -> Self {
        match self.kind {
            ThemeKind::Dark => Self::verdigris_light(),
            ThemeKind::Light => Self::verdigris_dark(),
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::verdigris_dark()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AA_TEXT: f64 = 4.5;
    const AA_NON_TEXT: f64 = 3.0;

    fn check(theme: &Theme) {
        let c = &theme.colors;
        let text_bgs = [
            ("window_bg", c.window_bg),
            ("surface", c.surface),
            ("surface_raised", c.surface_raised),
            ("status_bar", c.status_bar),
            ("editor_bg", c.editor_bg),
            ("input_bg", c.input_bg),
            ("button_bg", c.button_bg),
            ("list_hover", c.list_hover),
        ];
        for (name, bg) in text_bgs {
            let t = contrast_ratio(c.text, bg);
            assert!(t >= AA_TEXT, "{}: text on {name} = {t:.2}", theme.name);
            let m = contrast_ratio(c.text_muted, bg);
            assert!(
                m >= AA_TEXT,
                "{}: muted text on {name} = {m:.2}",
                theme.name
            );
        }
        for (name, bg) in [
            ("list_active", c.list_active),
            ("selection", c.selection),
            ("button_bg_hover", c.button_bg_hover),
            ("button_bg_pressed", c.button_bg_pressed),
            ("current_line", c.current_line),
            ("selection_inactive", c.selection_inactive),
            ("find_match", c.find_match),
            ("find_match_current", c.find_match_current),
        ] {
            let t = contrast_ratio(c.text, bg);
            assert!(t >= AA_TEXT, "{}: text on {name} = {t:.2}", theme.name);
        }
        for accent in [c.accent, c.accent_hover, c.accent_pressed] {
            let r = contrast_ratio(c.text_on_accent, accent);
            assert!(r >= AA_TEXT, "{}: text on accent = {r:.2}", theme.name);
        }
        for (name, bg) in [
            ("surface", c.surface),
            ("editor_bg", c.editor_bg),
            ("input_bg", c.input_bg),
        ] {
            let f = contrast_ratio(c.focus_ring, bg);
            assert!(
                f >= AA_NON_TEXT,
                "{}: focus ring on {name} = {f:.2}",
                theme.name
            );
            let a = contrast_ratio(c.caret, bg);
            assert!(a >= AA_NON_TEXT, "{}: caret on {name} = {a:.2}", theme.name);
        }
        // Every syntax color is AA text on the editor and the current
        // line, and at least 3:1 on the selection (selected text is
        // transient; VS Code's own themes go lower).
        for fg in theme.syntax.tokens.foregrounds() {
            for (name, bg, min) in [
                ("editor_bg", c.editor_bg, AA_TEXT),
                ("current_line", c.current_line, AA_TEXT),
                ("selection", c.selection, AA_NON_TEXT),
            ] {
                let r = contrast_ratio(fg, bg);
                assert!(r >= min, "{}: syntax {fg:?} on {name} = {r:.2}", theme.name);
            }
        }
        for (name, fg) in [
            ("line_number", c.line_number),
            ("line_number_active", c.line_number_active),
        ] {
            let r = contrast_ratio(fg, c.gutter_bg);
            assert!(r >= AA_TEXT, "{}: {name} on gutter = {r:.2}", theme.name);
        }
        let b = contrast_ratio(c.input_border, c.input_bg);
        assert!(b >= AA_NON_TEXT, "{}: input border = {b:.2}", theme.name);
        // Terminal: the six hues and their bright variants are AA text on
        // the terminal background; bright black (dim text, suggestions)
        // is at least 3:1.
        let term = &theme.terminal;
        let t = contrast_ratio(term.foreground, term.background);
        assert!(t >= AA_TEXT, "{}: terminal text = {t:.2}", theme.name);
        for i in (1..=6).chain(9..=14) {
            let r = contrast_ratio(term.ansi[i], term.background);
            assert!(r >= AA_TEXT, "{}: terminal ansi {i} = {r:.2}", theme.name);
        }
        let r = contrast_ratio(term.ansi[8], term.background);
        assert!(r >= AA_NON_TEXT, "{}: terminal ansi 8 = {r:.2}", theme.name);
        let r = contrast_ratio(term.foreground, term.selection);
        assert!(r >= AA_TEXT, "{}: terminal selection = {r:.2}", theme.name);
        for (name, s) in [
            ("error", c.error),
            ("warning", c.warning),
            ("info", c.info),
            ("success", c.success),
        ] {
            for bg in [c.editor_bg, c.surface] {
                let r = contrast_ratio(s, bg);
                assert!(r >= AA_TEXT, "{}: {name} = {r:.2}", theme.name);
            }
        }
    }

    #[test]
    fn verdigris_dark_meets_wcag_aa() {
        let t = Theme::verdigris_dark();
        assert_eq!(t.kind, ThemeKind::Dark);
        check(&t);
    }

    #[test]
    fn verdigris_light_meets_wcag_aa() {
        let t = Theme::verdigris_light();
        assert_eq!(t.kind, ThemeKind::Light);
        check(&t);
    }

    #[test]
    fn toggle_switches_kind() {
        let d = Theme::verdigris_dark();
        assert_eq!(d.toggled().kind, ThemeKind::Light);
        assert_eq!(d.toggled().toggled(), d);
    }

    #[test]
    fn scales_are_monotonic() {
        for t in [Theme::verdigris_dark(), Theme::verdigris_light()] {
            let s = t.spacing;
            let v = [s.xxs, s.xs, s.sm, s.md, s.lg, s.xl, s.xxl];
            assert!(v.windows(2).all(|w| w[0] < w[1]));
            let r = t.radii;
            assert!(r.sm < r.md && r.md < r.lg);
            let ts = t.type_scale;
            assert!(ts.caption.size < ts.body.size && ts.body.size < ts.title.size);
            assert!(ts.title.size < ts.heading.size);
            for step in [
                ts.caption,
                ts.body,
                ts.body_strong,
                ts.title,
                ts.heading,
                ts.code,
            ] {
                assert!(step.line_height >= step.size * 1.2);
            }
        }
    }
}
