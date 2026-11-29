//! Toolkit-level input events, independent of winit (the event loop
//! converts). Positions are logical pixels in window coordinates.

use crate::geom::Point;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Super / Command / Windows key.
    pub meta: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
        meta: false,
    };
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    pub const CTRL: Modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };

    /// The platform's primary shortcut modifier (Ctrl; Cmd on macOS).
    pub fn primary(&self) -> bool {
        if cfg!(target_os = "macos") {
            self.meta
        } else {
            self.ctrl
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
    Other(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamedKey {
    Enter,
    Tab,
    Escape,
    Backspace,
    Delete,
    Space,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    /// F1–F24.
    F(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Named(NamedKey),
    /// A character key (already layout-mapped), e.g. "a" or "A".
    Character(String),
    Unidentified,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    /// Text the key produces, if any (absent for most shortcuts).
    pub text: Option<String>,
    pub modifiers: Modifiers,
    pub repeat: bool,
    /// The physical key as the character it has on a US layout (`'a'`,
    /// `'1'`, `'/'`, `` '`' ``), for printable keys. Keybindings match it
    /// (VS Code's `keyboard.dispatch: code`), so `ctrl+shift+/` works
    /// although the logical key is `?`.
    pub physical: Option<char>,
}

impl KeyEvent {
    pub fn named(key: NamedKey, modifiers: Modifiers) -> Self {
        Self {
            key: Key::Named(key),
            text: None,
            modifiers,
            repeat: false,
            physical: None,
        }
    }

    /// A character key; `physical` is guessed from `s` (its lowercase form
    /// if it is a single ASCII character).
    pub fn character(s: &str, modifiers: Modifiers) -> Self {
        let mut chars = s.chars();
        let physical = match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_graphic() => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        Self {
            key: Key::Character(s.to_owned()),
            text: (!modifiers.ctrl && !modifiers.meta).then(|| s.to_owned()),
            modifiers,
            repeat: false,
            physical,
        }
    }

    pub fn is(&self, key: NamedKey) -> bool {
        self.key == Key::Named(key)
    }

    /// True for a character key matching `c` case-insensitively.
    pub fn is_char(&self, c: &str) -> bool {
        matches!(&self.key, Key::Character(s) if s.eq_ignore_ascii_case(c))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    Enabled,
    /// Composition text and the cursor range in it (byte offsets).
    Preedit(String, Option<(usize, usize)>),
    Commit(String),
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollPhase {
    /// Discrete wheel notches (converted to pixels already).
    Wheel,
    /// Touchpad: fingers down and moving.
    Moved,
    /// Touchpad: fingers lifted; momentum may follow.
    Ended,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    PointerMove {
        pos: Point,
        modifiers: Modifiers,
    },
    PointerDown {
        pos: Point,
        button: PointerButton,
        modifiers: Modifiers,
        /// 1 for a single click, 2 for a double click, …
        clicks: u8,
    },
    PointerUp {
        pos: Point,
        button: PointerButton,
        modifiers: Modifiers,
    },
    /// The pointer entered this widget or one of its descendants.
    PointerEnter,
    /// The pointer left this widget and all of its descendants.
    PointerLeave,
    /// Scroll by `(dx, dy)` logical pixels (positive y scrolls content up,
    /// i.e. reveals what is below).
    Wheel {
        pos: Point,
        dx: f32,
        dy: f32,
        phase: ScrollPhase,
        modifiers: Modifiers,
    },
    Key(KeyEvent),
    Ime(ImeEvent),
    FocusGained,
    FocusLost,
    /// Sent to widgets that called `request_anim_frame`.
    AnimFrame {
        now: Instant,
    },
    /// An assistive technology asked for an action on this widget
    /// (`item` is set for virtual children such as list rows).
    A11yAction {
        action: accesskit::Action,
        item: Option<u32>,
        /// Extra data (e.g. the target of `SetTextSelection`).
        data: Option<accesskit::ActionData>,
    },
    /// A command sent by the application (keybindings, the command
    /// palette), e.g. `cursorDown`. `arg` carries a plain-text argument
    /// (the text of `type`). Bubbles like a key event.
    Command {
        id: String,
        arg: Option<String>,
    },
    /// A timer requested with `EventCx::request_timer` fired.
    Timer,
}

impl Event {
    pub fn pos(&self) -> Option<Point> {
        match self {
            Event::PointerMove { pos, .. }
            | Event::PointerDown { pos, .. }
            | Event::PointerUp { pos, .. }
            | Event::Wheel { pos, .. } => Some(*pos),
            _ => None,
        }
    }
}
