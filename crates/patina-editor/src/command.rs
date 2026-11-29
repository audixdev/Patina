//! Editor commands and the built-in default keymap.
//!
//! Every command carries its VS Code command ID, so the M5 command registry
//! and keybinding engine (with `when` clauses) can take over the bindings;
//! until then [`default_binding`] maps keys with VS Code's Linux defaults.

use patina_text::Motion;
use patina_ui::event::{Key, KeyEvent, NamedKey};

/// A caret movement in rows or text; `Up`/`Down` follow display rows when
/// soft wrap is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    LineStart,
    LineEnd,
    PageUp,
    PageDown,
    BufferStart,
    BufferEnd,
}

impl Move {
    /// The text-model motion (vertical ones need the page size).
    pub fn motion(self, page: usize) -> Motion {
        match self {
            Move::Left => Motion::Left,
            Move::Right => Motion::Right,
            Move::WordLeft => Motion::WordLeft,
            Move::WordRight => Motion::WordRight,
            Move::Up => Motion::Up,
            Move::Down => Motion::Down,
            Move::LineStart => Motion::LineStart,
            Move::LineEnd => Motion::LineEnd,
            Move::PageUp => Motion::PageUp(page),
            Move::PageDown => Motion::PageDown(page),
            Move::BufferStart => Motion::BufferStart,
            Move::BufferEnd => Motion::BufferEnd,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Move every caret; `select` extends the selections.
    Move(Move, bool),
    /// Scroll by one line without moving the caret.
    ScrollLine {
        down: bool,
    },
    AddCaret {
        down: bool,
    },
    SelectAll,
    /// Select the caret lines; repeated, extend by a line.
    ExpandLineSelection,
    /// Escape: several selections → the primary; a selection → a caret.
    Collapse,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Type(String),
    Newline,
    Tab,
    Outdent,
    Indent,
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    DeleteLines,
    MoveLines {
        down: bool,
    },
    CopyLines {
        down: bool,
    },
    InsertLineBelow,
    InsertLineAbove,
    ToggleLineComment,
    ToggleWordWrap,
    /// Ctrl+D: select the word, then add the next occurrence.
    AddNextOccurrence,
    /// Ctrl+K Ctrl+D: move the primary selection to the next occurrence.
    MoveToNextOccurrence,
    /// Ctrl+Shift+L: select every occurrence.
    SelectAllOccurrences,
}

impl Command {
    /// The VS Code command ID.
    pub fn id(&self) -> &'static str {
        use Command::*;
        match self {
            Move(m, sel) => {
                let (plain, select) = match m {
                    self::Move::Left => ("cursorLeft", "cursorLeftSelect"),
                    self::Move::Right => ("cursorRight", "cursorRightSelect"),
                    self::Move::WordLeft => ("cursorWordLeft", "cursorWordLeftSelect"),
                    self::Move::WordRight => ("cursorWordEndRight", "cursorWordEndRightSelect"),
                    self::Move::Up => ("cursorUp", "cursorUpSelect"),
                    self::Move::Down => ("cursorDown", "cursorDownSelect"),
                    self::Move::LineStart => ("cursorHome", "cursorHomeSelect"),
                    self::Move::LineEnd => ("cursorEnd", "cursorEndSelect"),
                    self::Move::PageUp => ("cursorPageUp", "cursorPageUpSelect"),
                    self::Move::PageDown => ("cursorPageDown", "cursorPageDownSelect"),
                    self::Move::BufferStart => ("cursorTop", "cursorTopSelect"),
                    self::Move::BufferEnd => ("cursorBottom", "cursorBottomSelect"),
                };
                if *sel { select } else { plain }
            }
            ScrollLine { down: true } => "scrollLineDown",
            ScrollLine { down: false } => "scrollLineUp",
            AddCaret { down: true } => "editor.action.insertCursorBelow",
            AddCaret { down: false } => "editor.action.insertCursorAbove",
            SelectAll => "editor.action.selectAll",
            ExpandLineSelection => "expandLineSelection",
            Collapse => "removeSecondaryCursors",
            Undo => "undo",
            Redo => "redo",
            Cut => "editor.action.clipboardCutAction",
            Copy => "editor.action.clipboardCopyAction",
            Paste => "editor.action.clipboardPasteAction",
            Type(_) => "type",
            Newline => "type",
            Tab => "tab",
            Outdent => "outdent",
            Indent => "editor.action.indentLines",
            Backspace => "deleteLeft",
            Delete => "deleteRight",
            DeleteWordLeft => "deleteWordLeft",
            DeleteWordRight => "deleteWordRight",
            DeleteLines => "editor.action.deleteLines",
            MoveLines { down: true } => "editor.action.moveLinesDownAction",
            MoveLines { down: false } => "editor.action.moveLinesUpAction",
            CopyLines { down: true } => "editor.action.copyLinesDownAction",
            CopyLines { down: false } => "editor.action.copyLinesUpAction",
            InsertLineBelow => "editor.action.insertLineAfter",
            InsertLineAbove => "editor.action.insertLineBefore",
            ToggleLineComment => "editor.action.commentLine",
            ToggleWordWrap => "editor.action.toggleWordWrap",
            AddNextOccurrence => "editor.action.addSelectionToNextFindMatch",
            MoveToNextOccurrence => "editor.action.moveSelectionToNextFindMatch",
            SelectAllOccurrences => "editor.action.selectHighlights",
        }
    }

    /// Every command (with its VS Code ID) that a keybinding or the
    /// command palette can run; `Type` is excluded (it needs text).
    pub fn all() -> Vec<Command> {
        use Command::*;
        let mut v = Vec::new();
        for m in [
            self::Move::Left,
            self::Move::Right,
            self::Move::WordLeft,
            self::Move::WordRight,
            self::Move::Up,
            self::Move::Down,
            self::Move::LineStart,
            self::Move::LineEnd,
            self::Move::PageUp,
            self::Move::PageDown,
            self::Move::BufferStart,
            self::Move::BufferEnd,
        ] {
            v.push(Move(m, false));
            v.push(Move(m, true));
        }
        v.extend([
            ScrollLine { down: true },
            ScrollLine { down: false },
            AddCaret { down: true },
            AddCaret { down: false },
            SelectAll,
            ExpandLineSelection,
            Collapse,
            Undo,
            Redo,
            Cut,
            Copy,
            Paste,
            Tab,
            Outdent,
            Indent,
            Backspace,
            Delete,
            DeleteWordLeft,
            DeleteWordRight,
            DeleteLines,
            MoveLines { down: true },
            MoveLines { down: false },
            CopyLines { down: true },
            CopyLines { down: false },
            InsertLineBelow,
            InsertLineAbove,
            ToggleLineComment,
            ToggleWordWrap,
            AddNextOccurrence,
            MoveToNextOccurrence,
            SelectAllOccurrences,
        ]);
        v
    }

    /// The command for a VS Code command ID. `type` takes its text from
    /// `arg` (a newline types Enter).
    pub fn from_id(id: &str, arg: Option<&str>) -> Option<Command> {
        if id == "type" {
            return match arg? {
                "\n" => Some(Command::Newline),
                t if !t.is_empty() => Some(Command::Type(t.to_owned())),
                _ => None,
            };
        }
        // VS Code IDs that run the same command here.
        let id = match id {
            "editor.action.outdentLines" => "outdent",
            "cancelSelection" => "removeSecondaryCursors",
            "cursorWordRight" => "cursorWordEndRight",
            "cursorWordRightSelect" => "cursorWordEndRightSelect",
            "editor.action.selectAllMatches" => "editor.action.selectHighlights",
            "editor.action.clipboardCopyWithSyntaxHighlightingAction" => {
                "editor.action.clipboardCopyAction"
            }
            id => id,
        };
        Command::all().into_iter().find(|c| c.id() == id)
    }

    /// A short title for the command palette.
    pub fn title(&self) -> &'static str {
        use Command::*;
        match self {
            Move(..) | ScrollLine { .. } | Type(_) | Newline | Backspace | Delete => "",
            AddCaret { down: true } => "Add Cursor Below",
            AddCaret { down: false } => "Add Cursor Above",
            SelectAll => "Select All",
            ExpandLineSelection => "Expand Line Selection",
            Collapse => "Remove Secondary Cursors",
            Undo => "Undo",
            Redo => "Redo",
            Cut => "Cut",
            Copy => "Copy",
            Paste => "Paste",
            Tab => "",
            Outdent => "Outdent Line",
            Indent => "Indent Line",
            DeleteWordLeft | DeleteWordRight => "",
            DeleteLines => "Delete Line",
            MoveLines { down: true } => "Move Line Down",
            MoveLines { down: false } => "Move Line Up",
            CopyLines { down: true } => "Copy Line Down",
            CopyLines { down: false } => "Copy Line Up",
            InsertLineBelow => "Insert Line Below",
            InsertLineAbove => "Insert Line Above",
            ToggleLineComment => "Toggle Line Comment",
            ToggleWordWrap => "Toggle Word Wrap",
            AddNextOccurrence => "Add Selection to Next Find Match",
            MoveToNextOccurrence => "Move Last Selection to Next Find Match",
            SelectAllOccurrences => "Select All Occurrences of Find Match",
        }
    }

    /// Whether the command can change the text.
    pub fn edits(&self) -> bool {
        use Command::*;
        !matches!(
            self,
            Move(..)
                | ScrollLine { .. }
                | AddCaret { .. }
                | SelectAll
                | ExpandLineSelection
                | Collapse
                | Copy
                | ToggleWordWrap
                | AddNextOccurrence
                | MoveToNextOccurrence
                | SelectAllOccurrences
        )
    }
}

/// VS Code's default Linux binding for a key, if any. Character keys are
/// matched case-insensitively (Shift is a separate modifier).
pub fn default_binding(k: &KeyEvent) -> Option<Command> {
    use Command as C;
    let m = k.modifiers;
    let (ctrl, shift, alt) = (m.primary(), m.shift, m.alt);
    match &k.key {
        Key::Named(n) => {
            let mv = |mv: Move| Some(C::Move(mv, shift));
            match (n, ctrl, alt) {
                (NamedKey::ArrowLeft, false, false) => mv(Move::Left),
                (NamedKey::ArrowRight, false, false) => mv(Move::Right),
                (NamedKey::ArrowLeft, true, false) => mv(Move::WordLeft),
                (NamedKey::ArrowRight, true, false) => mv(Move::WordRight),
                (NamedKey::ArrowUp, false, false) => mv(Move::Up),
                (NamedKey::ArrowDown, false, false) => mv(Move::Down),
                (NamedKey::ArrowUp, true, false) if !shift => Some(C::ScrollLine { down: false }),
                (NamedKey::ArrowDown, true, false) if !shift => Some(C::ScrollLine { down: true }),
                // Linux: Shift+Alt adds carets, Ctrl+Shift+Alt copies lines.
                (NamedKey::ArrowUp, false, true) if shift => Some(C::AddCaret { down: false }),
                (NamedKey::ArrowDown, false, true) if shift => Some(C::AddCaret { down: true }),
                (NamedKey::ArrowUp, true, true) if shift => Some(C::CopyLines { down: false }),
                (NamedKey::ArrowDown, true, true) if shift => Some(C::CopyLines { down: true }),
                (NamedKey::ArrowUp, false, true) => Some(C::MoveLines { down: false }),
                (NamedKey::ArrowDown, false, true) => Some(C::MoveLines { down: true }),
                (NamedKey::Home, false, false) => mv(Move::LineStart),
                (NamedKey::End, false, false) => mv(Move::LineEnd),
                (NamedKey::Home, true, false) => mv(Move::BufferStart),
                (NamedKey::End, true, false) => mv(Move::BufferEnd),
                (NamedKey::PageUp, false, false) => mv(Move::PageUp),
                (NamedKey::PageDown, false, false) => mv(Move::PageDown),
                (NamedKey::Backspace, false, false) => Some(C::Backspace),
                (NamedKey::Backspace, true, false) => Some(C::DeleteWordLeft),
                (NamedKey::Delete, false, false) if shift => Some(C::Cut),
                (NamedKey::Delete, false, false) => Some(C::Delete),
                (NamedKey::Delete, true, false) => Some(C::DeleteWordRight),
                (NamedKey::Insert, true, false) if !shift => Some(C::Copy),
                (NamedKey::Insert, false, false) if shift => Some(C::Paste),
                (NamedKey::Enter, false, false) => Some(C::Newline),
                (NamedKey::Enter, true, false) if shift => Some(C::InsertLineAbove),
                (NamedKey::Enter, true, false) => Some(C::InsertLineBelow),
                (NamedKey::Tab, false, false) if shift => Some(C::Outdent),
                (NamedKey::Tab, false, false) => Some(C::Tab),
                (NamedKey::Escape, false, false) if !shift => Some(C::Collapse),
                (NamedKey::Space, false, false) => Some(C::Type(" ".into())),
                _ => None,
            }
        }
        Key::Character(c) if ctrl && !alt => {
            let c = c.to_lowercase();
            match (c.as_str(), shift) {
                ("a", false) => Some(C::SelectAll),
                ("z", false) => Some(C::Undo),
                ("z", true) | ("y", false) => Some(C::Redo),
                ("x", false) => Some(C::Cut),
                ("c", false) => Some(C::Copy),
                ("v", false) => Some(C::Paste),
                ("k", true) => Some(C::DeleteLines),
                ("l", false) => Some(C::ExpandLineSelection),
                ("]", false) => Some(C::Indent),
                ("[", false) => Some(C::Outdent),
                ("/", false) => Some(C::ToggleLineComment),
                _ => None,
            }
        }
        Key::Character(c) if alt && !ctrl && !shift && c.eq_ignore_ascii_case("z") => {
            Some(C::ToggleWordWrap)
        }
        _ => match &k.text {
            Some(t) if !t.is_empty() && !t.chars().any(char::is_control) && !ctrl => {
                Some(C::Type(t.clone()))
            }
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_ui::event::Modifiers;

    fn mods(ctrl: bool, shift: bool, alt: bool) -> Modifiers {
        Modifiers {
            ctrl,
            shift,
            alt,
            meta: false,
        }
    }

    #[test]
    fn linux_defaults() {
        let k = |n, m| default_binding(&KeyEvent::named(n, m));
        assert_eq!(
            k(NamedKey::ArrowLeft, mods(true, true, false)),
            Some(Command::Move(Move::WordLeft, true))
        );
        assert_eq!(
            k(NamedKey::ArrowDown, mods(false, true, true)),
            Some(Command::AddCaret { down: true })
        );
        assert_eq!(
            k(NamedKey::ArrowDown, mods(true, true, true)),
            Some(Command::CopyLines { down: true })
        );
        assert_eq!(
            k(NamedKey::ArrowUp, mods(false, false, true)),
            Some(Command::MoveLines { down: false })
        );
        assert_eq!(
            k(NamedKey::Delete, mods(false, true, false)),
            Some(Command::Cut)
        );
        let ch = |c: &str, m| default_binding(&KeyEvent::character(c, m));
        assert_eq!(ch("Z", mods(true, true, false)), Some(Command::Redo));
        assert_eq!(ch("K", mods(true, true, false)), Some(Command::DeleteLines));
        assert_eq!(
            ch("z", mods(false, false, true)),
            Some(Command::ToggleWordWrap)
        );
        assert_eq!(
            ch("q", mods(true, false, false)),
            None,
            "unbound shortcuts bubble"
        );
        assert_eq!(ch("é", Modifiers::NONE), Some(Command::Type("é".into())));
    }

    #[test]
    fn ids_round_trip() {
        for c in Command::all() {
            assert_eq!(
                Command::from_id(c.id(), None),
                Some(c.clone()),
                "{}",
                c.id()
            );
        }
        assert_eq!(
            Command::from_id("type", Some("ab")),
            Some(Command::Type("ab".into()))
        );
        assert_eq!(Command::from_id("type", Some("\n")), Some(Command::Newline));
        assert_eq!(Command::from_id("nope", None), None);
    }

    #[test]
    fn ids_are_vscode_ids() {
        assert_eq!(Command::Move(Move::Down, true).id(), "cursorDownSelect");
        assert_eq!(Command::Paste.id(), "editor.action.clipboardPasteAction");
        assert!(!Command::Copy.edits());
        assert!(Command::Cut.edits());
    }
}
