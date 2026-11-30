//! "Verdigris": Patina's own default themes. Original palette (see
//! `docs/design-notes.md`); contrast is checked by the tests in `lib.rs`.

use crate::tokens::{FontStyle, SemanticTheme, TokenRule, TokenStyle, TokenTheme};
use crate::{
    Color, Colors, Motion, Radii, Spacing, SyntaxTheme, TerminalColors, Theme, ThemeKind,
    TypeScale, TypeStep,
};
use std::sync::Arc;

const fn c(hex: u32) -> Color {
    Color::hex(hex)
}

fn spacing() -> Spacing {
    // A 2-px base with a slightly tighter middle than the usual 4/8 grid:
    // dense enough for workbench chrome, airy enough for dialogs.
    Spacing {
        xxs: 2.0,
        xs: 4.0,
        sm: 6.0,
        md: 8.0,
        lg: 12.0,
        xl: 16.0,
        xxl: 24.0,
    }
}

fn radii() -> Radii {
    Radii {
        sm: 3.0,
        md: 5.0,
        lg: 9.0,
    }
}

fn type_scale() -> TypeScale {
    let step = |size: f32, line_height: f32, weight: u16| TypeStep {
        size,
        line_height,
        weight,
    };
    TypeScale {
        caption: step(11.0, 16.0, 500),
        body: step(13.0, 18.0, 400),
        body_strong: step(13.0, 18.0, 600),
        title: step(15.0, 20.0, 600),
        heading: step(22.0, 28.0, 600),
        code: step(14.0, 20.0, 400),
    }
}

fn motion() -> Motion {
    Motion {
        fast_ms: 90,
        normal_ms: 160,
        reduced: false,
    }
}

/// Syntax colors of one variant, by role.
struct Syntax {
    comment: Color,
    keyword: Color,
    string: Color,
    escape: Color,
    number: Color,
    function: Color,
    ty: Color,
    parameter: Color,
    property: Color,
    operator: Color,
    punctuation: Color,
    attribute: Color,
    namespace: Color,
    label: Color,
}

/// Token rules shared by both variants: TextMate scopes (what imported
/// VS Code themes use too), so tree-sitter captures and, later, TextMate
/// grammars resolve the same way.
fn syntax(s: Syntax) -> Arc<SyntaxTheme> {
    let fg = TokenStyle::fg;
    let italic = FontStyle {
        italic: true,
        ..FontStyle::NONE
    };
    let bold = FontStyle {
        bold: true,
        ..FontStyle::NONE
    };
    let font = |f: FontStyle| TokenStyle {
        foreground: None,
        font_style: Some(f),
    };
    let r = TokenRule::new;
    let rules = vec![
        r(
            "comment, punctuation.definition.comment",
            fg(s.comment).with_font(italic),
        ),
        r("keyword, storage, keyword.control", fg(s.keyword)),
        r("keyword.operator, punctuation.operator", fg(s.operator)),
        r("keyword.operator.word, keyword.operator.new", fg(s.keyword)),
        r("string, markup.inline.raw", fg(s.string)),
        r(
            "constant.character.escape, string.regexp, constant.regexp",
            fg(s.escape),
        ),
        r(
            "constant.numeric, constant.language, variable.other.constant,              variable.other.enummember",
            fg(s.number),
        ),
        r(
            "entity.name.function, support.function, meta.function-call",
            fg(s.function),
        ),
        r(
            "entity.name.type, support.type, support.class, entity.name.class",
            fg(s.ty),
        ),
        r("variable.parameter", fg(s.parameter)),
        r("variable.language", fg(s.keyword).with_font(italic)),
        r(
            "variable.other.property, support.type.property-name, meta.object-literal.key",
            fg(s.property),
        ),
        r("punctuation", fg(s.punctuation)),
        r(
            "punctuation.definition.string, punctuation.definition.template-expression,              punctuation.special",
            fg(s.escape),
        ),
        r(
            "entity.other.attribute-name, entity.name.function.macro,              entity.name.function.preprocessor, entity.name.decorator, meta.attribute",
            fg(s.attribute),
        ),
        r("entity.name.tag", fg(s.keyword)),
        r("entity.name.namespace, entity.name.module", fg(s.namespace)),
        r("entity.name.label", fg(s.label)),
        r(
            "markup.heading, entity.name.section",
            fg(s.function).with_font(bold),
        ),
        r("markup.bold", font(bold)),
        r("markup.italic", font(italic)),
        r("markup.underline.link, string.other.link", fg(s.ty)),
        r("markup.quote", fg(s.comment).with_font(italic)),
        r("markup.list, punctuation.definition", fg(s.punctuation)),
        r("invalid", fg(s.number)),
    ];
    Arc::new(SyntaxTheme {
        tokens: TokenTheme::new(rules),
        semantic: SemanticTheme {
            enabled: true,
            rules: Vec::new(),
        },
    })
}

pub fn dark() -> Theme {
    let text = c(0xD9D3C4); // parchment
    Theme {
        name: "Verdigris Dark".into(),
        kind: ThemeKind::Dark,
        colors: Colors {
            window_bg: c(0x111413),
            surface: c(0x151817),
            surface_raised: c(0x1F2422),
            status_bar: c(0x0F1211),
            editor_bg: c(0x171A19),
            gutter_bg: c(0x131615),
            current_line: c(0x1E2321),
            line_number: c(0x75837D),
            line_number_active: c(0xA8B5AE),
            border: c(0x2C3330),
            text,
            text_muted: c(0x9BA49F),
            text_disabled: c(0x5F6964),
            text_on_accent: c(0x0C1A15),
            accent: c(0x5FC4A8), // verdigris
            accent_hover: c(0x76D0B6),
            accent_pressed: c(0x4DAE93),
            focus_ring: c(0xD39A5E), // copper
            selection: c(0x2B4B43),
            selection_inactive: c(0x243A34),
            // Amber, apart from the verdigris selection.
            find_match: c(0x3D3420),
            find_match_current: c(0x6B5419),
            input_bg: c(0x0F1211),
            input_border: c(0x5E6A65),
            button_bg: c(0x28302D),
            button_bg_hover: c(0x313A37),
            button_bg_pressed: c(0x232A28),
            list_hover: c(0x1C2220),
            list_active: c(0x24403A),
            caret: c(0x5FC4A8),
            preedit_underline: c(0xC98A4B),
            scrollbar_thumb: text.with_alpha(0x2E),
            scrollbar_thumb_hover: text.with_alpha(0x4C),
            error: c(0xE77A68),
            warning: c(0xDDAA4A),
            info: c(0x78AEE0),
            success: c(0x86C47F),
        },
        syntax: syntax(Syntax {
            comment: c(0x8A968F),
            keyword: c(0xD9A06A),   // copper
            string: c(0xA9C98C),    // lichen
            escape: c(0xE2C46E),    // brass
            number: c(0xE79A8A),    // rose clay
            function: c(0x6FCDB2),  // verdigris
            ty: c(0x86BEDB),        // patina blue
            parameter: c(0xE0CFA6), // sand
            property: c(0xB9D2C7),  // pale mint
            operator: c(0xAAB8B1),
            punctuation: c(0x949F99),
            attribute: c(0xBFA6DA), // lavender
            namespace: c(0x9DC7B7),
            label: c(0xD4B06E),
        }),
        spacing: spacing(),
        radii: radii(),
        type_scale: type_scale(),
        motion: motion(),
        terminal: TerminalColors {
            background: c(0x151817),
            foreground: text,
            ansi: [
                c(0x2A302D), // black
                c(0xE47F6C), // red (rose clay)
                c(0x93C483), // green (lichen)
                c(0xDDB45A), // yellow (brass)
                c(0x7FB2E2), // blue (patina blue)
                c(0xC6A0DC), // magenta (lavender)
                c(0x5FC4A8), // cyan (verdigris)
                c(0xC9C3B4), // white
                c(0x7A8781), // bright black
                c(0xF09A89),
                c(0xAED79F),
                c(0xEBCB7E),
                c(0xA1C8EC),
                c(0xD9BBE8),
                c(0x88D9C2),
                c(0xEFEADF),
            ],
            selection: c(0x2B4B43),
            cursor: c(0x5FC4A8),
        },
    }
}

pub fn light() -> Theme {
    let text = c(0x232D29);
    Theme {
        name: "Verdigris Light".into(),
        kind: ThemeKind::Light,
        colors: Colors {
            window_bg: c(0xE9E4D8),
            surface: c(0xF1EDE4),
            surface_raised: c(0xFFFFFF),
            status_bar: c(0xE2DCCE),
            editor_bg: c(0xFAF7F0),
            gutter_bg: c(0xF3EFE6),
            current_line: c(0xF0EBDF),
            line_number: c(0x666D68),
            line_number_active: c(0x2F3A35),
            border: c(0xD5CEBF),
            text,
            text_muted: c(0x505B56),
            text_disabled: c(0xA29B8E),
            text_on_accent: c(0xFFFFFF),
            accent: c(0x1D7562), // deep verdigris
            accent_hover: c(0x1A6957),
            accent_pressed: c(0x165B4B),
            focus_ring: c(0xA85F22), // copper
            selection: c(0xBEE0D5),
            selection_inactive: c(0xDDE6E1),
            find_match: c(0xF5E3B3),
            find_match_current: c(0xE9C46A),
            input_bg: c(0xFFFFFF),
            input_border: c(0x8A8577),
            // One step darker than the status bar so buttons read there too.
            button_bg: c(0xD8D1C1),
            button_bg_hover: c(0xCEC6B4),
            button_bg_pressed: c(0xC4BBA8),
            list_hover: c(0xE8E3D8),
            list_active: c(0xCDE5DC),
            caret: c(0x1D7562),
            preedit_underline: c(0xA85F22),
            scrollbar_thumb: text.with_alpha(0x33),
            scrollbar_thumb_hover: text.with_alpha(0x59),
            error: c(0xA8392A),
            warning: c(0x875E00),
            info: c(0x2B6196),
            success: c(0x386F33),
        },
        syntax: syntax(Syntax {
            comment: c(0x636D68),
            keyword: c(0x95501A),   // copper
            string: c(0x4A6828),    // lichen
            escape: c(0x765900),    // brass
            number: c(0xA23D30),    // rose clay
            function: c(0x12685A),  // verdigris
            ty: c(0x1D5C84),        // patina blue
            parameter: c(0x6A5525), // sand
            property: c(0x3D5A4F),  // pale mint
            operator: c(0x4F5A55),
            punctuation: c(0x5A6560),
            attribute: c(0x6C4A92), // lavender
            namespace: c(0x356255),
            label: c(0x765900),
        }),
        spacing: spacing(),
        radii: radii(),
        type_scale: type_scale(),
        motion: motion(),
        terminal: TerminalColors {
            background: c(0xF1EDE4),
            foreground: text,
            ansi: [
                c(0x232D29), // black
                c(0xA8392A), // red
                c(0x386F33), // green
                c(0x7D5700), // yellow
                c(0x2B6196), // blue
                c(0x7A4A9C), // magenta
                c(0x136A59), // cyan
                c(0xB8B1A3), // white
                c(0x737B76), // bright black
                c(0xB43F2F),
                c(0x3A7234),
                c(0x8A6000),
                c(0x2F69A3),
                c(0x8550AA),
                c(0x167362),
                c(0xD8D1C1),
            ],
            selection: c(0xBEE0D5),
            cursor: c(0x1D7562),
        },
    }
}
