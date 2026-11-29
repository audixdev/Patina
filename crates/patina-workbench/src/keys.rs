//! Key presses and chords in VS Code's keybinding notation
//! (`ctrl+shift+p`, `ctrl+k ctrl+s`), parsed, normalised and displayed.

use patina_ui::event::{Key, KeyEvent, NamedKey};
use std::fmt;

/// One key press with modifiers. `key` is a normalised VS Code key name:
/// lowercase letters and digits, punctuation as the US-layout character
/// (`/`, `` ` ``, `[`), and names such as `enter`, `escape`, `pagedown`,
/// `up`, `f5`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyPress {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub key: String,
}

/// A sequence of one or more presses (`ctrl+k ctrl+w`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Chord(pub Vec<KeyPress>);

const NAMED: &[(&str, NamedKey)] = &[
    ("enter", NamedKey::Enter),
    ("tab", NamedKey::Tab),
    ("escape", NamedKey::Escape),
    ("backspace", NamedKey::Backspace),
    ("delete", NamedKey::Delete),
    ("space", NamedKey::Space),
    ("left", NamedKey::ArrowLeft),
    ("right", NamedKey::ArrowRight),
    ("up", NamedKey::ArrowUp),
    ("down", NamedKey::ArrowDown),
    ("home", NamedKey::Home),
    ("end", NamedKey::End),
    ("pageup", NamedKey::PageUp),
    ("pagedown", NamedKey::PageDown),
    ("insert", NamedKey::Insert),
];

/// Aliases VS Code accepts in keybindings.json.
fn alias(k: &str) -> &str {
    match k {
        "esc" => "escape",
        "return" => "enter",
        "del" => "delete",
        "ins" => "insert",
        "uparrow" => "up",
        "downarrow" => "down",
        "leftarrow" => "left",
        "rightarrow" => "right",
        "oem_1" => ";",
        "oem_plus" => "=",
        "oem_comma" => ",",
        "oem_minus" => "-",
        "oem_period" => ".",
        "oem_2" => "/",
        "oem_3" => "`",
        "oem_4" => "[",
        "oem_5" => "\\",
        "oem_6" => "]",
        "oem_7" => "'",
        "numpad_add" => "+",
        "numpad_subtract" => "-",
        "numpad_multiply" => "*",
        "numpad_divide" => "/",
        "numpad_decimal" => ".",
        k => k,
    }
}

impl KeyPress {
    /// Parses `ctrl+shift+p`. Modifier names: `ctrl`, `shift`, `alt`,
    /// `meta` (also `cmd`, `win`, `super`). Case-insensitive.
    pub fn parse(s: &str) -> Result<KeyPress, String> {
        let s = s.trim().to_ascii_lowercase();
        if s.is_empty() {
            return Err("empty key".into());
        }
        let mut kp = KeyPress {
            ctrl: false,
            shift: false,
            alt: false,
            meta: false,
            key: String::new(),
        };
        // `ctrl++` (plus key) and `ctrl+-`: split on '+' but keep a trailing
        // '+' as the key.
        let mut parts: Vec<&str> = s.split('+').collect();
        if s.ends_with("++") || s == "+" {
            parts.retain(|p| !p.is_empty());
            parts.push("+");
        }
        let (key, mods) = parts.split_last().ok_or("empty key")?;
        for m in mods {
            match *m {
                "ctrl" | "control" => kp.ctrl = true,
                "shift" => kp.shift = true,
                "alt" | "option" => kp.alt = true,
                "meta" | "cmd" | "win" | "super" => kp.meta = true,
                "" => return Err(format!("bad key `{s}`")),
                other => return Err(format!("unknown modifier `{other}` in `{s}`")),
            }
        }
        let key = alias(key);
        let ok = NAMED.iter().any(|(n, _)| *n == key)
            || is_function_key(key)
            || (key.chars().count() == 1 && !key.starts_with(char::is_whitespace));
        if !ok {
            return Err(format!("unknown key `{key}` in `{s}`"));
        }
        kp.key = key.to_owned();
        Ok(kp)
    }

    /// The press for a key event, if it can be bound (not a bare modifier).
    pub fn from_event(k: &KeyEvent) -> Option<KeyPress> {
        let key = match &k.key {
            Key::Named(NamedKey::F(n)) => format!("f{n}"),
            Key::Named(n) => NAMED.iter().find(|(_, v)| v == n)?.0.to_owned(),
            Key::Character(c) => match k.physical {
                Some(p) => p.to_string(),
                None => c.to_lowercase(),
            },
            Key::Unidentified => return None,
        };
        let m = k.modifiers;
        Some(KeyPress {
            ctrl: m.ctrl,
            shift: m.shift,
            alt: m.alt,
            meta: m.meta,
            key,
        })
    }

    /// Whether this press only types text (no Ctrl/Alt/Meta, a character
    /// key), so an unbound one should reach the focused widget.
    pub fn is_typing(&self) -> bool {
        !self.ctrl && !self.alt && !self.meta && self.key.chars().count() == 1
    }
}

fn is_function_key(k: &str) -> bool {
    k.strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
}

impl fmt::Display for KeyPress {
    /// User-facing label, e.g. `Ctrl+Shift+P`, `Alt+Up`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.meta {
            f.write_str("Super+")?;
        }
        let k = self.key.as_str();
        let label = match k {
            "pageup" => "PageUp".to_owned(),
            "pagedown" => "PageDown".to_owned(),
            "escape" => "Escape".to_owned(),
            _ if k.chars().count() == 1 => k.to_uppercase(),
            _ => {
                let mut c = k.chars();
                match c.next() {
                    Some(first) => first.to_uppercase().chain(c).collect(),
                    None => String::new(),
                }
            }
        };
        f.write_str(&label)
    }
}

impl Chord {
    /// Parses `ctrl+k ctrl+s` (presses separated by spaces).
    pub fn parse(s: &str) -> Result<Chord, String> {
        let presses: Result<Vec<_>, _> = s.split_whitespace().map(KeyPress::parse).collect();
        let presses = presses?;
        if presses.is_empty() {
            return Err("empty keybinding".into());
        }
        Ok(Chord(presses))
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, p) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{p}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_ui::event::Modifiers;

    #[test]
    fn parse_and_display() {
        let k = KeyPress::parse("Ctrl+Shift+P").unwrap();
        assert!(k.ctrl && k.shift && !k.alt);
        assert_eq!(k.key, "p");
        assert_eq!(k.to_string(), "Ctrl+Shift+P");
        assert_eq!(
            KeyPress::parse("alt+UpArrow").unwrap().to_string(),
            "Alt+Up"
        );
        assert_eq!(KeyPress::parse("ctrl+oem_2").unwrap().key, "/");
        assert_eq!(KeyPress::parse("ctrl++").unwrap().key, "+");
        assert_eq!(KeyPress::parse("ctrl+-").unwrap().key, "-");
        assert_eq!(KeyPress::parse("f12").unwrap().to_string(), "F12");
        assert!(KeyPress::parse("hyper+x").is_err());
        assert!(KeyPress::parse("ctrl+banana").is_err());
        let c = Chord::parse("ctrl+k  ctrl+w").unwrap();
        assert_eq!(c.0.len(), 2);
        assert_eq!(c.to_string(), "Ctrl+K Ctrl+W");
    }

    #[test]
    fn from_events_uses_the_physical_key() {
        let mut e = KeyEvent::character(
            "?",
            Modifiers {
                shift: true,
                ctrl: true,
                ..Modifiers::NONE
            },
        );
        e.physical = Some('/');
        let p = KeyPress::from_event(&e).unwrap();
        assert_eq!(p, KeyPress::parse("ctrl+shift+/").unwrap());
        let e = KeyEvent::named(NamedKey::F(5), Modifiers::NONE);
        assert_eq!(KeyPress::from_event(&e).unwrap().key, "f5");
        let e = KeyEvent::named(NamedKey::ArrowDown, Modifiers::NONE);
        assert_eq!(KeyPress::from_event(&e).unwrap().key, "down");
        // Without a physical key, the logical character is used.
        let mut e = KeyEvent::character("Ä", Modifiers::NONE);
        e.physical = None;
        assert_eq!(KeyPress::from_event(&e).unwrap().key, "ä");
        assert!(KeyPress::parse("a").unwrap().is_typing());
        assert!(!KeyPress::parse("ctrl+a").unwrap().is_typing());
    }
}
