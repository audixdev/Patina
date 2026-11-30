//! Import of VS Code color themes (JSON, with comments and trailing
//! commas): `colors`, `tokenColors`, `semanticHighlighting`,
//! `semanticTokenColors` and `include` (a parent theme file).
//!
//! `colors` are mapped onto Patina's [`Colors`] tokens. Each Patina token
//! takes the first VS Code key present in its list in [`COLOR_KEYS`];
//! tokens with none of their keys keep the value of the Verdigris theme of
//! the same kind (dark or light), so a sparse theme still looks
//! coherent. Translucent backgrounds are flattened onto the surface they
//! are drawn on (editor or side bar), because Patina draws some of them
//! in a different order than VS Code. Keys Patina has no use for are
//! ignored. `tokenColors` given as a path to a `.tmTheme` file are not
//! supported (a warning).

use crate::tokens::{FontStyle, SemanticRule, SemanticTheme, TokenRule, TokenStyle, TokenTheme};
use crate::{Color, Colors, SyntaxTheme, Theme, ThemeKind};
use serde_json::{Map, Value};
use std::sync::Arc;

/// A parsed theme and what could not be imported.
#[derive(Debug)]
pub struct Imported {
    pub theme: Theme,
    pub warnings: Vec<String>,
}

/// The kind a VS Code `uiTheme` (in an extension's `package.json`) or a
/// theme's `type` names.
pub fn kind_of(ui_theme: &str) -> Option<ThemeKind> {
    match ui_theme {
        "vs-dark" | "dark" | "hc-black" | "hc" | "hcDark" => Some(ThemeKind::Dark),
        "vs" | "light" | "hc-light" | "hcLight" => Some(ThemeKind::Light),
        _ => None,
    }
}

/// Parses `#RGB`, `#RGBA`, `#RRGGBB` and `#RRGGBBAA`.
pub fn parse_color(s: &str) -> Option<Color> {
    let h = s.trim().strip_prefix('#')?;
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = |i: usize, w: usize| u8::from_str_radix(&h[i..i + w], 16).ok();
    let short = |i: usize| n(i, 1).map(|v| v * 17);
    Some(match h.len() {
        3 => Color::rgba(short(0)?, short(1)?, short(2)?, 255),
        4 => Color::rgba(short(0)?, short(1)?, short(2)?, short(3)?),
        6 => Color::rgba(n(0, 2)?, n(2, 2)?, n(4, 2)?, 255),
        8 => Color::rgba(n(0, 2)?, n(2, 2)?, n(4, 2)?, n(6, 2)?),
        _ => return None,
    })
}

/// `top` composited over the opaque `bottom`.
fn over(top: Color, bottom: Color) -> Color {
    let a = top.a as u32;
    let mix = |t: u8, b: u8| ((t as u32 * a + b as u32 * (255 - a) + 127) / 255) as u8;
    Color::rgba(
        mix(top.r, bottom.r),
        mix(top.g, bottom.g),
        mix(top.b, bottom.b),
        255,
    )
}

/// Where a token is drawn, for flattening translucent colors.
#[derive(Clone, Copy)]
enum On {
    /// Kept as is (may be translucent, e.g. scrollbar thumbs).
    Keep,
    Editor,
    Surface,
    /// Composited over the theme's window background.
    Window,
}

/// Patina token ← VS Code keys, first present wins. Also the
/// documentation of the mapping (`docs/design-notes.md` links here).
pub const COLOR_KEYS: &[(&str, &[&str])] = &[
    (
        "window_bg",
        &[
            "titleBar.activeBackground",
            "activityBar.background",
            "sideBar.background",
            "editor.background",
        ],
    ),
    (
        "surface",
        &[
            "sideBar.background",
            "panel.background",
            "editor.background",
        ],
    ),
    (
        "surface_raised",
        &[
            "editorWidget.background",
            "menu.background",
            "quickInput.background",
            "editorHoverWidget.background",
        ],
    ),
    (
        "status_bar",
        &["statusBar.background", "statusBar.noFolderBackground"],
    ),
    ("editor_bg", &["editor.background"]),
    (
        "gutter_bg",
        &["editorGutter.background", "editor.background"],
    ),
    ("current_line", &["editor.lineHighlightBackground"]),
    ("line_number", &["editorLineNumber.foreground"]),
    (
        "line_number_active",
        &["editorLineNumber.activeForeground", "editor.foreground"],
    ),
    (
        "border",
        &[
            "panel.border",
            "sideBar.border",
            "editorGroup.border",
            "contrastBorder",
        ],
    ),
    ("text", &["editor.foreground", "foreground"]),
    (
        "text_muted",
        &["descriptionForeground", "editorLineNumber.foreground"],
    ),
    (
        "text_disabled",
        &["disabledForeground", "editorLineNumber.foreground"],
    ),
    ("text_on_accent", &["button.foreground"]),
    (
        "accent",
        &[
            "button.background",
            "focusBorder",
            "activityBarBadge.background",
        ],
    ),
    (
        "accent_hover",
        &["button.hoverBackground", "button.background"],
    ),
    ("accent_pressed", &["button.background"]),
    ("focus_ring", &["focusBorder"]),
    ("selection", &["editor.selectionBackground"]),
    (
        "selection_inactive",
        &[
            "editor.inactiveSelectionBackground",
            "editor.selectionBackground",
        ],
    ),
    ("find_match", &["editor.findMatchHighlightBackground"]),
    ("find_match_current", &["editor.findMatchBackground"]),
    ("input_bg", &["input.background"]),
    (
        "input_border",
        &["input.border", "dropdown.border", "contrastBorder"],
    ),
    (
        "button_bg",
        &["button.secondaryBackground", "dropdown.background"],
    ),
    (
        "button_bg_hover",
        &[
            "button.secondaryHoverBackground",
            "button.secondaryBackground",
        ],
    ),
    ("button_bg_pressed", &["button.secondaryBackground"]),
    ("list_hover", &["list.hoverBackground"]),
    (
        "list_active",
        &[
            "list.activeSelectionBackground",
            "list.inactiveSelectionBackground",
        ],
    ),
    ("caret", &["editorCursor.foreground"]),
    (
        "preedit_underline",
        &["focusBorder", "editorCursor.foreground"],
    ),
    ("scrollbar_thumb", &["scrollbarSlider.background"]),
    (
        "scrollbar_thumb_hover",
        &["scrollbarSlider.hoverBackground"],
    ),
    ("error", &["editorError.foreground", "errorForeground"]),
    (
        "warning",
        &["editorWarning.foreground", "list.warningForeground"],
    ),
    ("info", &["editorInfo.foreground"]),
    (
        "success",
        &[
            "terminal.ansiGreen",
            "gitDecoration.addedResourceForeground",
        ],
    ),
];

fn slot<'a>(c: &'a mut Colors, name: &str) -> Option<(&'a mut Color, On)> {
    use On::*;
    Some(match name {
        "window_bg" => (&mut c.window_bg, Window),
        "surface" => (&mut c.surface, Window),
        "surface_raised" => (&mut c.surface_raised, Window),
        "status_bar" => (&mut c.status_bar, Window),
        "editor_bg" => (&mut c.editor_bg, Window),
        "gutter_bg" => (&mut c.gutter_bg, Editor),
        "current_line" => (&mut c.current_line, Editor),
        "line_number" => (&mut c.line_number, Editor),
        "line_number_active" => (&mut c.line_number_active, Editor),
        "border" => (&mut c.border, Surface),
        "text" => (&mut c.text, Editor),
        "text_muted" => (&mut c.text_muted, Surface),
        "text_disabled" => (&mut c.text_disabled, Surface),
        "text_on_accent" => (&mut c.text_on_accent, Keep),
        "accent" => (&mut c.accent, Surface),
        "accent_hover" => (&mut c.accent_hover, Surface),
        "accent_pressed" => (&mut c.accent_pressed, Surface),
        "focus_ring" => (&mut c.focus_ring, Surface),
        "selection" => (&mut c.selection, Editor),
        "selection_inactive" => (&mut c.selection_inactive, Editor),
        "find_match" => (&mut c.find_match, Editor),
        "find_match_current" => (&mut c.find_match_current, Editor),
        "input_bg" => (&mut c.input_bg, Surface),
        "input_border" => (&mut c.input_border, Surface),
        "button_bg" => (&mut c.button_bg, Surface),
        "button_bg_hover" => (&mut c.button_bg_hover, Surface),
        "button_bg_pressed" => (&mut c.button_bg_pressed, Surface),
        "list_hover" => (&mut c.list_hover, Surface),
        "list_active" => (&mut c.list_active, Surface),
        "caret" => (&mut c.caret, Editor),
        "preedit_underline" => (&mut c.preedit_underline, Editor),
        "scrollbar_thumb" => (&mut c.scrollbar_thumb, Keep),
        "scrollbar_thumb_hover" => (&mut c.scrollbar_thumb_hover, Keep),
        "error" => (&mut c.error, Editor),
        "warning" => (&mut c.warning, Editor),
        "info" => (&mut c.info, Editor),
        "success" => (&mut c.success, Editor),
        _ => return None,
    })
}

/// A theme file merged with the files it includes (parents first).
#[derive(Default)]
struct Raw {
    name: Option<String>,
    kind: Option<ThemeKind>,
    colors: Map<String, Value>,
    token_colors: Vec<Value>,
    semantic: Option<bool>,
    semantic_colors: Map<String, Value>,
}

fn load_raw(
    text: &str,
    include: &mut dyn FnMut(&str) -> Result<String, String>,
    depth: usize,
    warnings: &mut Vec<String>,
) -> Result<Raw, String> {
    let v =
        jsonc_parser::parse_to_serde_value(text, &Default::default()).map_err(|e| e.to_string())?;
    let Value::Object(mut m) = v else {
        return Err("a color theme must be a JSON object".into());
    };
    let mut raw = match m.remove("include") {
        Some(Value::String(p)) if depth < 8 => {
            let parent = include(&p).map_err(|e| format!("include {p}: {e}"))?;
            load_raw(&parent, include, depth + 1, warnings)?
        }
        Some(_) => {
            warnings.push("`include` nested too deeply or not a path; ignored".into());
            Raw::default()
        }
        None => Raw::default(),
    };
    if let Some(Value::String(n)) = m.remove("name") {
        raw.name = Some(n);
    }
    if let Some(Value::String(t)) = m.get("type") {
        raw.kind = kind_of(t).or(raw.kind);
    }
    if let Some(Value::Object(c)) = m.remove("colors") {
        raw.colors.extend(c);
    }
    match m.remove("tokenColors") {
        Some(Value::Array(a)) => raw.token_colors.extend(a),
        Some(Value::String(p)) => warnings.push(format!(
            "tokenColors from {p} (a .tmTheme file) are not supported"
        )),
        _ => {}
    }
    if let Some(Value::Bool(b)) = m.remove("semanticHighlighting") {
        raw.semantic = Some(b);
    }
    if let Some(Value::Object(c)) = m.remove("semanticTokenColors") {
        raw.semantic_colors.extend(c);
    }
    Ok(raw)
}

fn token_style(settings: &Value) -> TokenStyle {
    let mut style = TokenStyle::default();
    match settings {
        Value::String(c) => style.foreground = parse_color(c),
        Value::Object(o) => {
            style.foreground = o
                .get("foreground")
                .and_then(Value::as_str)
                .and_then(parse_color);
            if let Some(f) = o.get("fontStyle").and_then(Value::as_str) {
                style.font_style = Some(FontStyle::parse(f));
            }
            // Semantic token colors may use booleans instead.
            let flag = |k: &str| o.get(k).and_then(Value::as_bool);
            if ["bold", "italic", "underline", "strikethrough"]
                .iter()
                .any(|k| flag(k).is_some())
            {
                let mut f = style.font_style.unwrap_or_default();
                f.bold = flag("bold").unwrap_or(f.bold);
                f.italic = flag("italic").unwrap_or(f.italic);
                f.underline = flag("underline").unwrap_or(f.underline);
                f.strikethrough = flag("strikethrough").unwrap_or(f.strikethrough);
                style.font_style = Some(f);
            }
        }
        _ => {}
    }
    style
}

/// Parses a VS Code color theme. `label` (from the extension's
/// `package.json`) wins over the file's `name`; `kind_hint` (from its
/// `uiTheme`) over the file's `type`. `include` reads an included file by
/// its path as written (relative to the including file).
pub fn parse(
    text: &str,
    label: Option<&str>,
    kind_hint: Option<ThemeKind>,
    include: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Result<Imported, String> {
    let mut warnings = Vec::new();
    let raw = load_raw(text, include, 0, &mut warnings)?;
    // Global settings (a tokenColors rule without a scope) set the editor
    // colors in old themes.
    let mut colors_in = raw.colors.clone();
    for r in &raw.token_colors {
        if r.get("scope").is_none()
            && let Some(Value::Object(s)) = r.get("settings")
        {
            for (from, to) in [
                ("foreground", "editor.foreground"),
                ("background", "editor.background"),
            ] {
                if let Some(v) = s.get(from) {
                    colors_in.entry(to.to_owned()).or_insert(v.clone());
                }
            }
        }
    }
    let get = |k: &str| {
        colors_in
            .get(k)
            .and_then(Value::as_str)
            .and_then(parse_color)
    };

    let kind = kind_hint
        .or(raw.kind)
        .unwrap_or_else(|| match get("editor.background") {
            Some(bg) if bg.relative_luminance() > 0.4 => ThemeKind::Light,
            _ => ThemeKind::Dark,
        });
    let mut theme = match kind {
        ThemeKind::Dark => Theme::verdigris_dark(),
        ThemeKind::Light => Theme::verdigris_light(),
    };
    theme.name = label
        .map(str::to_owned)
        .or(raw.name.clone())
        .unwrap_or_else(|| "Imported Theme".into());

    // Backgrounds first (others flatten onto them), then the rest.
    let mut c = theme.colors.clone();
    let order = ["window_bg", "editor_bg", "surface"];
    let names = order.iter().copied().chain(
        COLOR_KEYS
            .iter()
            .map(|(n, _)| *n)
            .filter(|n| !order.contains(n)),
    );
    for name in names {
        let keys = COLOR_KEYS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|e| e.1)
            .unwrap_or(&[]);
        let Some(v) = keys.iter().find_map(|k| get(k)) else {
            continue;
        };
        let (window, editor, surface) = (c.window_bg, c.editor_bg, c.surface);
        let Some((dst, on)) = slot(&mut c, name) else {
            continue;
        };
        *dst = match on {
            _ if v.a == 255 => v,
            On::Keep => v,
            On::Editor => over(v, editor),
            On::Surface => over(v, surface),
            On::Window => over(v, window),
        };
    }
    // Hover/pressed variants that the theme left out follow its accent.
    if get("button.hoverBackground").is_none() && get("button.background").is_some() {
        c.accent_hover = c.accent;
    }
    // Terminal: on the panel background unless the theme sets its own.
    let mut t = theme.terminal.clone();
    t.background = get("terminal.background")
        .or(get("panel.background"))
        .map(|v| over(v, c.surface))
        .unwrap_or(c.surface);
    t.foreground = get("terminal.foreground")
        .map(|v| over(v, t.background))
        .unwrap_or(c.text);
    const ANSI: [&str; 16] = [
        "Black",
        "Red",
        "Green",
        "Yellow",
        "Blue",
        "Magenta",
        "Cyan",
        "White",
        "BrightBlack",
        "BrightRed",
        "BrightGreen",
        "BrightYellow",
        "BrightBlue",
        "BrightMagenta",
        "BrightCyan",
        "BrightWhite",
    ];
    for (i, name) in ANSI.iter().enumerate() {
        if let Some(v) = get(&format!("terminal.ansi{name}")) {
            t.ansi[i] = over(v, t.background);
        }
    }
    t.selection = get("terminal.selectionBackground")
        .map(|v| over(v, t.background))
        .unwrap_or(c.selection);
    t.cursor = get("terminalCursor.foreground").map_or(c.caret, |v| over(v, t.background));
    theme.terminal = t;
    theme.colors = c;

    let mut rules = Vec::new();
    for r in &raw.token_colors {
        let Some(settings) = r.get("settings") else {
            continue;
        };
        let style = token_style(settings);
        match r.get("scope") {
            Some(Value::String(s)) => rules.push(TokenRule::new(s, style)),
            Some(Value::Array(a)) => rules.push(TokenRule::from_list(
                a.iter().filter_map(Value::as_str),
                style,
            )),
            _ => {}
        }
    }
    let semantic_rules = raw
        .semantic_colors
        .iter()
        .map(|(sel, v)| SemanticRule::new(sel, token_style(v)))
        .collect();
    theme.syntax = Arc::new(SyntaxTheme {
        tokens: TokenTheme::new(rules),
        semantic: SemanticTheme {
            enabled: raw.semantic.unwrap_or(false),
            rules: semantic_rules,
        },
    });
    Ok(Imported { theme, warnings })
}

/// The theme with its `include`s merged in, as one standalone JSON file
/// (what `Preferences: Import Color Themes` writes). `label` and
/// `kind_hint` as for [`parse`].
pub fn flatten(
    text: &str,
    label: Option<&str>,
    kind_hint: Option<ThemeKind>,
    include: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Result<String, String> {
    let mut warnings = Vec::new();
    let raw = load_raw(text, include, 0, &mut warnings)?;
    let mut m = Map::new();
    let name = label
        .map(str::to_owned)
        .or(raw.name)
        .unwrap_or_else(|| "Imported Theme".into());
    m.insert("name".into(), Value::String(name));
    if let Some(k) = kind_hint.or(raw.kind) {
        let t = match k {
            ThemeKind::Dark => "dark",
            ThemeKind::Light => "light",
        };
        m.insert("type".into(), Value::String(t.into()));
    }
    m.insert("colors".into(), Value::Object(raw.colors));
    m.insert("tokenColors".into(), Value::Array(raw.token_colors));
    if let Some(b) = raw.semantic {
        m.insert("semanticHighlighting".into(), Value::Bool(b));
    }
    m.insert(
        "semanticTokenColors".into(),
        Value::Object(raw.semantic_colors),
    );
    serde_json::to_string_pretty(&Value::Object(m)).map_err(|e| e.to_string())
}

/// Only the theme's `name` (cheap listing; no colors parsed).
pub fn name_of(text: &str) -> Option<String> {
    let v: Value = jsonc_parser::parse_to_serde_value(text, &Default::default()).ok()?;
    v.get("name")?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_include(p: &str) -> Result<String, String> {
        Err(format!("unexpected include {p}"))
    }

    #[test]
    fn colors_parse() {
        assert_eq!(parse_color("#fff"), Some(Color::hex(0xffffff)));
        assert_eq!(
            parse_color("#12345680"),
            Some(Color::rgba(0x12, 0x34, 0x56, 0x80))
        );
        assert_eq!(
            parse_color("#1234"),
            Some(Color::rgba(0x11, 0x22, 0x33, 0x44))
        );
        assert_eq!(parse_color("red"), None);
        assert_eq!(parse_color("#12345"), None);
    }

    #[test]
    fn imports_colors_tokens_and_semantic_rules() {
        let text = r##"{
            // comments and trailing commas are fine
            "name": "Ocean",
            "type": "dark",
            "colors": {
                "editor.background": "#101820",
                "editor.foreground": "#d0d8e0",
                "editor.selectionBackground": "#ffffff40",
                "statusBar.background": "#203040",
            },
            "tokenColors": [
                { "scope": "comment", "settings": { "foreground": "#708090", "fontStyle": "italic" } },
                { "scope": ["keyword", "storage.type"], "settings": { "foreground": "#ff8000" } },
            ],
            "semanticHighlighting": true,
            "semanticTokenColors": {
                "function.declaration": { "foreground": "#00ff00", "bold": true },
                "variable.readonly": "#ffff00",
            },
        }"##;
        let Imported { theme, warnings } = parse(text, None, None, &mut no_include).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(theme.name, "Ocean");
        assert_eq!(theme.kind, ThemeKind::Dark);
        let c = &theme.colors;
        assert_eq!(c.editor_bg, Color::hex(0x101820));
        assert_eq!(c.text, Color::hex(0xd0d8e0));
        assert_eq!(c.status_bar, Color::hex(0x203040));
        // 25% white over the editor background, flattened.
        assert_eq!(c.selection.a, 255);
        assert!(
            c.selection.r > 0x40 && c.selection.r < 0x60,
            "{:?}",
            c.selection
        );
        // Unmapped keys keep Verdigris Dark.
        assert_eq!(c.caret, Theme::verdigris_dark().colors.caret);
        let tokens = &theme.syntax.tokens;
        let s = tokens.resolve(&["source.rust", "comment.line"]);
        assert_eq!(s.foreground, Some(Color::hex(0x708090)));
        assert!(s.font_style.unwrap().italic);
        assert_eq!(
            tokens
                .resolve(&["source.rust", "storage.type.rust"])
                .foreground,
            Some(Color::hex(0xff8000))
        );
        let sem = &theme.syntax.semantic;
        assert!(sem.enabled);
        let f = sem
            .resolve(tokens, "function", &["declaration"], "rust", "source.rust")
            .unwrap();
        assert_eq!(f.foreground, Some(Color::hex(0x00ff00)));
        assert!(f.font_style.unwrap().bold);
    }

    #[test]
    fn imports_terminal_colors() {
        let text = r##"{
            "type": "dark",
            "colors": {
                "panel.background": "#102030",
                "terminal.foreground": "#e0e0e0",
                "terminal.ansiRed": "#ff0000",
                "terminal.ansiBrightCyan": "#00ffff",
                "terminal.selectionBackground": "#ffffff00",
            }
        }"##;
        let theme = parse(text, None, None, &mut |_| Err("none".into()))
            .unwrap()
            .theme;
        let t = &theme.terminal;
        let base = Theme::verdigris_dark().terminal;
        assert_eq!(t.background, Color::hex(0x102030));
        assert_eq!(t.foreground, Color::hex(0xe0e0e0));
        assert_eq!(t.ansi[1], Color::hex(0xff0000));
        assert_eq!(t.ansi[14], Color::hex(0x00ffff));
        // Unset colors keep Verdigris; a transparent selection flattens
        // onto the background.
        assert_eq!(t.ansi[2], base.ansi[2]);
        assert_eq!(t.selection, Color::hex(0x102030));
    }

    #[test]
    fn includes_merge_parent_first_and_label_wins() {
        let parent = r##"{ "name": "Base", "type": "light",
            "colors": { "editor.background": "#ffffff", "editor.foreground": "#000000" },
            "tokenColors": [{ "scope": "string", "settings": { "foreground": "#aa0000" } }] }"##;
        let child = r##"{ "include": "./base.json", "name": "Child",
            "colors": { "editor.foreground": "#111111" },
            "tokenColors": [{ "scope": "string", "settings": { "foreground": "#00aa00" } }] }"##;
        let mut inc = |p: &str| {
            assert_eq!(p, "./base.json");
            Ok(parent.to_owned())
        };
        let t = parse(child, Some("Child Label"), None, &mut inc)
            .unwrap()
            .theme;
        assert_eq!(t.name, "Child Label");
        assert_eq!(t.kind, ThemeKind::Light);
        assert_eq!(t.colors.editor_bg, Color::hex(0xffffff));
        assert_eq!(t.colors.text, Color::hex(0x111111));
        // Child rules come later, so they win.
        assert_eq!(
            t.syntax.tokens.resolve(&["source.x", "string"]).foreground,
            Some(Color::hex(0x00aa00))
        );
    }

    #[test]
    fn global_settings_and_kind_guess() {
        let text = r##"{ "tokenColors": [
            { "settings": { "background": "#fafafa", "foreground": "#333333" } },
            { "scope": "keyword", "settings": { "foreground": "#0000ff" } } ] }"##;
        let t = parse(text, None, None, &mut no_include).unwrap().theme;
        assert_eq!(t.kind, ThemeKind::Light, "guessed from the background");
        assert_eq!(t.colors.editor_bg, Color::hex(0xfafafa));
        assert_eq!(t.colors.text, Color::hex(0x333333));
        assert!(!t.syntax.semantic.enabled, "off unless the theme opts in");
    }

    #[test]
    fn flatten_round_trips() {
        let parent = r##"{ "colors": { "editor.background": "#ffffff" },
            "tokenColors": [{ "scope": "string", "settings": { "foreground": "#aa0000" } }] }"##;
        let child = r##"{ "include": "p.json", "tokenColors": [{ "scope": "keyword", "settings": { "foreground": "#0000aa" } }] }"##;
        let mut inc = |_: &str| Ok(parent.to_owned());
        let flat = flatten(child, Some("Flat"), Some(ThemeKind::Light), &mut inc).unwrap();
        assert!(!flat.contains("include"));
        assert_eq!(name_of(&flat).as_deref(), Some("Flat"));
        let t = parse(&flat, None, None, &mut no_include).unwrap().theme;
        assert_eq!(t.kind, ThemeKind::Light);
        assert_eq!(t.colors.editor_bg, Color::hex(0xffffff));
        let r = |s: &str| t.syntax.tokens.resolve(&["source.x", s]).foreground;
        assert_eq!(r("string"), Some(Color::hex(0xaa0000)));
        assert_eq!(r("keyword"), Some(Color::hex(0x0000aa)));
    }

    #[test]
    fn unsupported_parts_warn() {
        let text = r#"{ "name": "Old", "tokenColors": "./old.tmTheme" }"#;
        let r = parse(text, None, Some(ThemeKind::Dark), &mut no_include).unwrap();
        assert_eq!(r.warnings.len(), 1);
        assert!(parse("[1, 2]", None, None, &mut no_include).is_err());
        assert!(parse("{ nope", None, None, &mut no_include).is_err());
    }
}
