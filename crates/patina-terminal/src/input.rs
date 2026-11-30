//! Keys to the bytes a terminal application expects (xterm conventions).
//!
//! Only the encodings every shell and TUI understands: C0 controls for
//! Ctrl+letter, `ESC` prefixes for Alt, CSI/SS3 sequences with the xterm
//! modifier parameter for navigation and function keys. The kitty keyboard
//! protocol is not implemented.

use patina_ui::event::{Key, KeyEvent, Modifiers, NamedKey};

/// Terminal modes that change key encodings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyModes {
    /// DECCKM: arrows (and Home/End) send `ESC O x` instead of `ESC [ x`.
    pub app_cursor: bool,
}

/// xterm's modifier parameter: 1 + Shift + 2·Alt + 4·Ctrl (+ 8·Meta).
fn modifier_param(m: Modifiers) -> u8 {
    1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8 + 8 * m.meta as u8
}

fn any(m: Modifiers) -> bool {
    m.shift || m.alt || m.ctrl || m.meta
}

/// The bytes for `key`, or `None` when the key produces nothing (a lone
/// modifier, Super shortcuts, unknown keys).
pub fn encode_key(key: &KeyEvent, modes: KeyModes) -> Option<Vec<u8>> {
    let m = key.modifiers;
    match &key.key {
        Key::Named(named) => encode_named(*named, m, modes),
        Key::Character(s) => encode_char(s, key.text.as_deref(), key.physical, m),
        Key::Unidentified => key
            .text
            .as_ref()
            .filter(|t| !t.is_empty())
            .map(|t| t.as_bytes().to_vec()),
    }
}

fn alt_prefixed(alt: bool, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 1);
    if alt {
        out.push(0x1b);
    }
    out.extend_from_slice(bytes);
    out
}

fn encode_named(key: NamedKey, m: Modifiers, modes: KeyModes) -> Option<Vec<u8>> {
    let csi_letter = |letter: char| -> Vec<u8> {
        if any(m) {
            format!("\x1b[1;{}{letter}", modifier_param(m)).into_bytes()
        } else if modes.app_cursor {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if any(m) {
            format!("\x1b[{n};{}~", modifier_param(m)).into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    Some(match key {
        NamedKey::Enter => alt_prefixed(m.alt, b"\r"),
        NamedKey::Tab if m.shift => b"\x1b[Z".to_vec(),
        NamedKey::Tab => alt_prefixed(m.alt, b"\t"),
        NamedKey::Escape => alt_prefixed(m.alt, b"\x1b"),
        NamedKey::Backspace if m.ctrl => alt_prefixed(m.alt, b"\x08"),
        NamedKey::Backspace => alt_prefixed(m.alt, b"\x7f"),
        NamedKey::Space if m.ctrl => alt_prefixed(m.alt, b"\0"),
        NamedKey::Space => alt_prefixed(m.alt, b" "),
        NamedKey::ArrowUp => csi_letter('A'),
        NamedKey::ArrowDown => csi_letter('B'),
        NamedKey::ArrowRight => csi_letter('C'),
        NamedKey::ArrowLeft => csi_letter('D'),
        NamedKey::Home => csi_letter('H'),
        NamedKey::End => csi_letter('F'),
        NamedKey::Insert => tilde(2),
        NamedKey::Delete => tilde(3),
        NamedKey::PageUp => tilde(5),
        NamedKey::PageDown => tilde(6),
        NamedKey::F(n @ 1..=4) => {
            let letter = (b'P' + n - 1) as char;
            if any(m) {
                format!("\x1b[1;{}{letter}", modifier_param(m)).into_bytes()
            } else {
                format!("\x1bO{letter}").into_bytes()
            }
        }
        NamedKey::F(n) => {
            let code = match n {
                5 => 15,
                6 => 17,
                7 => 18,
                8 => 19,
                9 => 20,
                10 => 21,
                11 => 23,
                12 => 24,
                13 => 25,
                14 => 26,
                15 => 28,
                16 => 29,
                17 => 31,
                18 => 32,
                19 => 33,
                20 => 34,
                _ => return None,
            };
            tilde(code)
        }
    })
}

/// The C0 control for Ctrl+`c`, if there is one.
fn ctrl_byte(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        'A'..='Z' => c as u8 - b'A' + 1,
        '@' | ' ' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' | '~' => 0x1e,
        '_' | '7' | '/' | '-' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

fn encode_char(
    s: &str,
    text: Option<&str>,
    physical: Option<char>,
    m: Modifiers,
) -> Option<Vec<u8>> {
    if m.meta {
        // Super shortcuts belong to the desktop / the workbench.
        return None;
    }
    if m.ctrl {
        let mut chars = s.chars();
        let c = match (chars.next(), chars.next()) {
            (Some(c), None) => c,
            _ => return None,
        };
        // Non-Latin layouts: fall back to the key's US-layout character.
        let byte = ctrl_byte(c).or_else(|| physical.and_then(ctrl_byte))?;
        return Some(alt_prefixed(m.alt, &[byte]));
    }
    let t = text.unwrap_or(s);
    if t.is_empty() {
        return None;
    }
    Some(alt_prefixed(m.alt, t.as_bytes()))
}

/// Text for a paste: line breaks as carriage returns, wrapped in
/// bracketed-paste markers when the application asked for them. Escape
/// characters are removed inside brackets so pasted text cannot end the
/// paste early.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        let body: String = normalized.chars().filter(|&c| c != '\x1b').collect();
        let mut out = b"\x1b[200~".to_vec();
        out.extend_from_slice(body.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        normalized.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(k: NamedKey, m: Modifiers) -> Vec<u8> {
        encode_key(&KeyEvent::named(k, m), KeyModes::default()).unwrap()
    }

    fn chr(s: &str, m: Modifiers) -> Option<Vec<u8>> {
        encode_key(&KeyEvent::character(s, m), KeyModes::default())
    }

    const ALT: Modifiers = Modifiers {
        alt: true,
        ..Modifiers::NONE
    };

    #[test]
    fn plain_text_and_controls() {
        assert_eq!(chr("a", Modifiers::NONE).unwrap(), b"a");
        assert_eq!(chr("é", Modifiers::NONE).unwrap(), "é".as_bytes());
        assert_eq!(chr("c", Modifiers::CTRL).unwrap(), [3]);
        assert_eq!(chr("C", Modifiers::CTRL).unwrap(), [3]);
        assert_eq!(chr("[", Modifiers::CTRL).unwrap(), [0x1b]);
        assert_eq!(chr("x", ALT).unwrap(), b"\x1bx");
        assert_eq!(named(NamedKey::Enter, Modifiers::NONE), b"\r");
        assert_eq!(named(NamedKey::Backspace, Modifiers::NONE), b"\x7f");
        assert_eq!(named(NamedKey::Backspace, Modifiers::CTRL), b"\x08");
        assert_eq!(named(NamedKey::Tab, Modifiers::SHIFT), b"\x1b[Z");
        assert_eq!(named(NamedKey::Space, Modifiers::CTRL), b"\0");
    }

    #[test]
    fn ctrl_on_other_layouts_uses_the_physical_key() {
        let mut k = KeyEvent::character("с", Modifiers::CTRL); // Cyrillic es
        k.physical = Some('c');
        assert_eq!(encode_key(&k, KeyModes::default()).unwrap(), [3]);
    }

    #[test]
    fn cursor_keys_follow_decckm_and_modifiers() {
        assert_eq!(named(NamedKey::ArrowUp, Modifiers::NONE), b"\x1b[A");
        let app = KeyModes { app_cursor: true };
        let k = KeyEvent::named(NamedKey::ArrowUp, Modifiers::NONE);
        assert_eq!(encode_key(&k, app).unwrap(), b"\x1bOA");
        assert_eq!(named(NamedKey::ArrowLeft, Modifiers::CTRL), b"\x1b[1;5D");
        assert_eq!(named(NamedKey::Home, Modifiers::SHIFT), b"\x1b[1;2H");
        assert_eq!(named(NamedKey::Delete, Modifiers::NONE), b"\x1b[3~");
        assert_eq!(named(NamedKey::PageUp, Modifiers::CTRL), b"\x1b[5;5~");
        assert_eq!(named(NamedKey::F(1), Modifiers::NONE), b"\x1bOP");
        assert_eq!(named(NamedKey::F(5), Modifiers::NONE), b"\x1b[15~");
        assert_eq!(named(NamedKey::F(12), Modifiers::SHIFT), b"\x1b[24;2~");
    }

    #[test]
    fn super_shortcuts_send_nothing() {
        let m = Modifiers {
            meta: true,
            ..Modifiers::NONE
        };
        assert_eq!(chr("v", m), None);
    }

    #[test]
    fn paste_normalizes_and_brackets() {
        assert_eq!(paste_bytes("a\nb\r\nc", false), b"a\rb\rc");
        assert_eq!(
            paste_bytes("x\x1b[201~y", true),
            b"\x1b[200~x[201~y\x1b[201~"
        );
    }
}
