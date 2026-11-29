//! "Verdigris": Patina's own default themes. Original palette (see
//! `docs/design-notes.md`); contrast is checked by the tests in `lib.rs`.

use crate::{Color, Colors, Motion, Radii, Spacing, Theme, ThemeKind, TypeScale, TypeStep};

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

pub fn dark() -> Theme {
    let text = c(0xD9D3C4); // parchment
    Theme {
        name: "Verdigris Dark",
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
        spacing: spacing(),
        radii: radii(),
        type_scale: type_scale(),
        motion: motion(),
    }
}

pub fn light() -> Theme {
    let text = c(0x232D29);
    Theme {
        name: "Verdigris Light",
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
        spacing: spacing(),
        radii: radii(),
        type_scale: type_scale(),
        motion: motion(),
    }
}
