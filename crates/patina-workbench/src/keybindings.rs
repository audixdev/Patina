//! The keybinding engine: VS Code's resolution rules over the default
//! Linux keymap plus the user's `keybindings.json`.
//!
//! - Later rules win: user rules come after the defaults, and among rules
//!   for the same first key press the last one whose `when` holds is used.
//! - A rule whose command starts with `-` removes earlier rules for that
//!   command (and key and `when`, if given), as in VS Code.
//! - If the winning rule is a chord (`ctrl+k ctrl+s`), the engine waits
//!   for the next press; any other next press ends the chord.

use crate::keys::{Chord, KeyPress};
use crate::when::{Context, Expr};
use serde_json::Value as Json;

#[derive(Clone, Debug, PartialEq)]
pub struct Keybinding {
    pub chord: Chord,
    pub command: String,
    pub args: Option<Json>,
    pub when: Expr,
    /// The `when` source text, for display and removal matching.
    pub when_src: String,
    pub user: bool,
}

/// What a key press resolved to.
#[derive(Clone, Debug, PartialEq)]
pub enum Resolution {
    /// No rule: let the key reach the focused widget.
    NoMatch,
    /// The first press of a chord; waiting for the next.
    Pending(KeyPress),
    /// A chord was started but the second press matches nothing.
    ChordFailed(Chord),
    Command {
        command: String,
        args: Option<Json>,
    },
}

#[derive(Clone, Debug, Default)]
pub struct Keymap {
    rules: Vec<Keybinding>,
    pending: Option<KeyPress>,
}

/// A rule from `keybindings.json` (after JSONC parsing).
#[derive(Clone, Debug, serde::Deserialize)]
pub struct RawRule {
    #[serde(default)]
    pub key: String,
    pub command: String,
    #[serde(default)]
    pub when: Option<String>,
    #[serde(default)]
    pub args: Option<Json>,
}

impl Keymap {
    /// The built-in Linux defaults.
    pub fn defaults() -> Self {
        let mut k = Keymap::default();
        for &(key, command, when) in DEFAULTS {
            k.push(key, command, None, when, false)
                .unwrap_or_else(|e| panic!("bad default keybinding {key}: {e}"));
        }
        k
    }

    fn push(
        &mut self,
        key: &str,
        command: &str,
        args: Option<Json>,
        when: &str,
        user: bool,
    ) -> Result<(), String> {
        let chord = Chord::parse(key)?;
        let expr = Expr::parse(when)?;
        self.rules.push(Keybinding {
            chord,
            command: command.to_owned(),
            args,
            when: expr,
            when_src: when.to_owned(),
            user,
        });
        Ok(())
    }

    /// Applies user rules (from `keybindings.json`). Returns one message
    /// per rule that could not be used.
    pub fn apply_user(&mut self, rules: &[RawRule]) -> Vec<String> {
        let mut errors = Vec::new();
        for r in rules {
            let when = r.when.clone().unwrap_or_default();
            if let Some(cmd) = r.command.strip_prefix('-') {
                let chord = if r.key.trim().is_empty() {
                    None
                } else {
                    match Chord::parse(&r.key) {
                        Ok(c) => Some(c),
                        Err(e) => {
                            errors.push(e);
                            continue;
                        }
                    }
                };
                self.rules.retain(|b| {
                    !(b.command == cmd
                        && chord.as_ref().is_none_or(|c| *c == b.chord)
                        && (r.when.is_none() || b.when_src.trim() == when.trim()))
                });
                continue;
            }
            if let Err(e) = self.push(&r.key, &r.command, r.args.clone(), &when, true) {
                errors.push(format!("{}: {e}", r.command));
            }
        }
        errors
    }

    /// Parses `keybindings.json` text (JSONC: comments, trailing commas).
    pub fn parse_user(text: &str) -> Result<Vec<RawRule>, String> {
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let v: Json = jsonc_parser::parse_to_serde_value(text, &Default::default())
            .map_err(|e| e.to_string())?;
        match v {
            Json::Null => Ok(Vec::new()),
            Json::Array(items) => {
                let mut out = Vec::new();
                for it in items {
                    if let Ok(r) = serde_json::from_value::<RawRule>(it) {
                        out.push(r);
                    }
                }
                Ok(out)
            }
            _ => Err("keybindings.json must be an array".into()),
        }
    }

    pub fn rules(&self) -> &[Keybinding] {
        &self.rules
    }

    pub fn pending(&self) -> Option<&KeyPress> {
        self.pending.as_ref()
    }

    pub fn cancel_chord(&mut self) {
        self.pending = None;
    }

    /// Resolves one key press in context `cx`.
    pub fn resolve(&mut self, press: &KeyPress, cx: &Context) -> Resolution {
        if let Some(first) = self.pending.take() {
            let hit = self.rules.iter().rev().find(|b| {
                b.chord.0.len() == 2
                    && b.chord.0[0] == first
                    && b.chord.0[1] == *press
                    && b.when.eval(cx)
            });
            return match hit {
                Some(b) => Resolution::Command {
                    command: b.command.clone(),
                    args: b.args.clone(),
                },
                None => Resolution::ChordFailed(Chord(vec![first, press.clone()])),
            };
        }
        let hit = self
            .rules
            .iter()
            .rev()
            .find(|b| b.chord.0[0] == *press && b.when.eval(cx));
        match hit {
            None => Resolution::NoMatch,
            Some(b) if b.chord.0.len() > 1 => {
                self.pending = Some(press.clone());
                Resolution::Pending(press.clone())
            }
            Some(b) => Resolution::Command {
                command: b.command.clone(),
                args: b.args.clone(),
            },
        }
    }

    /// The key a command is bound to, for menus and the palette (the last
    /// rule, i.e. the one that wins; user rules first).
    pub fn binding_for(&self, command: &str) -> Option<&Chord> {
        self.rules
            .iter()
            .rev()
            .find(|b| b.command == command && b.args.is_none())
            .map(|b| &b.chord)
    }
}

const ED: &str = "editorTextFocus";
const ED_RW: &str = "editorTextFocus && !editorReadonly";

/// VS Code's default Linux keybindings for the commands Patina has.
/// `(key, command, when)`.
const DEFAULTS: &[(&str, &str, &str)] = &[
    // --- workbench
    ("ctrl+shift+p", "workbench.action.showCommands", ""),
    ("f1", "workbench.action.showCommands", ""),
    ("ctrl+b", "workbench.action.toggleSidebarVisibility", ""),
    ("ctrl+j", "workbench.action.togglePanel", ""),
    ("ctrl+shift+e", "workbench.view.explorer", ""),
    ("ctrl+shift+f", "workbench.action.findInFiles", ""),
    ("ctrl+shift+h", "workbench.action.replaceInFiles", ""),
    ("ctrl+p", "workbench.action.quickOpen", ""),
    ("ctrl+e", "workbench.action.quickOpen", ""),
    ("ctrl+g", "workbench.action.gotoLine", ""),
    // --- find widget (VS Code's `editorFocus` includes the find widget)
    ("ctrl+f", "actions.find", "editorFocus || editorIsOpen"),
    (
        "ctrl+h",
        "editor.action.startFindReplaceAction",
        "editorFocus || editorIsOpen",
    ),
    ("f3", "editor.action.nextMatchFindAction", "editorFocus"),
    (
        "shift+f3",
        "editor.action.previousMatchFindAction",
        "editorFocus",
    ),
    (
        "enter",
        "editor.action.nextMatchFindAction",
        "findInputFocussed",
    ),
    (
        "shift+enter",
        "editor.action.previousMatchFindAction",
        "findInputFocussed",
    ),
    (
        "alt+enter",
        "editor.action.selectAllMatches",
        "editorFocus && findWidgetVisible",
    ),
    ("alt+c", "toggleFindCaseSensitive", "editorFocus"),
    ("alt+w", "toggleFindWholeWord", "editorFocus"),
    ("alt+r", "toggleFindRegex", "editorFocus"),
    ("enter", "editor.action.replaceOne", "replaceInputFocussed"),
    (
        "ctrl+shift+1",
        "editor.action.replaceOne",
        "editorFocus && findWidgetVisible",
    ),
    (
        "ctrl+alt+enter",
        "editor.action.replaceAll",
        "editorFocus && findWidgetVisible",
    ),
    (
        "ctrl+d",
        "editor.action.addSelectionToNextFindMatch",
        "editorFocus",
    ),
    (
        "ctrl+k ctrl+d",
        "editor.action.moveSelectionToNextFindMatch",
        "editorFocus",
    ),
    (
        "ctrl+shift+l",
        "editor.action.selectHighlights",
        "editorFocus",
    ),
    // --- explorer
    ("f2", "renameFile", "filesExplorerFocus && !inputFocus"),
    (
        "delete",
        "moveFileToTrash",
        "filesExplorerFocus && !inputFocus",
    ),
    (
        "shift+delete",
        "deleteFile",
        "filesExplorerFocus && !inputFocus",
    ),
    ("ctrl+k ctrl+alt+c", "copyRelativeFilePath", "!editorFocus"),
    ("ctrl+alt+c", "copyFilePath", "!editorFocus"),
    ("ctrl+shift+g", "workbench.view.scm", ""),
    ("ctrl+shift+x", "workbench.view.extensions", ""),
    ("ctrl+shift+m", "workbench.actions.view.problems", ""),
    ("ctrl+shift+u", "workbench.action.output.toggleOutput", ""),
    ("ctrl+\\", "workbench.action.splitEditor", ""),
    ("ctrl+1", "workbench.action.focusFirstEditorGroup", ""),
    ("ctrl+2", "workbench.action.focusSecondEditorGroup", ""),
    ("ctrl+3", "workbench.action.focusThirdEditorGroup", ""),
    ("ctrl+k ctrl+left", "workbench.action.focusLeftGroup", ""),
    ("ctrl+k ctrl+right", "workbench.action.focusRightGroup", ""),
    ("ctrl+0", "workbench.action.focusSideBar", ""),
    ("ctrl+w", "workbench.action.closeActiveEditor", ""),
    ("ctrl+f4", "workbench.action.closeActiveEditor", ""),
    ("ctrl+k w", "workbench.action.closeEditorsInGroup", ""),
    ("ctrl+k ctrl+w", "workbench.action.closeAllEditors", ""),
    ("ctrl+pagedown", "workbench.action.nextEditor", ""),
    ("ctrl+pageup", "workbench.action.previousEditor", ""),
    (
        "ctrl+shift+pageup",
        "workbench.action.moveEditorLeftInGroup",
        "",
    ),
    (
        "ctrl+shift+pagedown",
        "workbench.action.moveEditorRightInGroup",
        "",
    ),
    ("ctrl+n", "workbench.action.files.newUntitledFile", ""),
    ("ctrl+s", "workbench.action.files.save", ""),
    ("ctrl+k s", "workbench.action.files.saveAll", ""),
    ("ctrl+,", "workbench.action.openSettingsJson", ""),
    (
        "ctrl+k ctrl+s",
        "workbench.action.openGlobalKeybindingsFile",
        "",
    ),
    ("ctrl+k ctrl+t", "workbench.action.selectTheme", ""),
    (
        "ctrl+k m",
        "workbench.action.editor.changeLanguageMode",
        "editorIsOpen",
    ),
    ("ctrl+q", "workbench.action.quit", ""),
    ("escape", "workbench.action.closeQuickOpen", "inQuickOpen"),
    (
        "down",
        "workbench.action.quickOpenSelectNext",
        "inQuickOpen",
    ),
    (
        "up",
        "workbench.action.quickOpenSelectPrevious",
        "inQuickOpen",
    ),
    (
        "pagedown",
        "workbench.action.quickOpenPageNext",
        "inQuickOpen",
    ),
    (
        "pageup",
        "workbench.action.quickOpenPagePrevious",
        "inQuickOpen",
    ),
    (
        "enter",
        "workbench.action.acceptSelectedQuickOpenItem",
        "inQuickOpen",
    ),
    // --- editor: cursor movement
    ("left", "cursorLeft", ED),
    ("shift+left", "cursorLeftSelect", ED),
    ("right", "cursorRight", ED),
    ("shift+right", "cursorRightSelect", ED),
    ("ctrl+left", "cursorWordLeft", ED),
    ("ctrl+shift+left", "cursorWordLeftSelect", ED),
    ("ctrl+right", "cursorWordEndRight", ED),
    ("ctrl+shift+right", "cursorWordEndRightSelect", ED),
    ("up", "cursorUp", ED),
    ("shift+up", "cursorUpSelect", ED),
    ("down", "cursorDown", ED),
    ("shift+down", "cursorDownSelect", ED),
    ("home", "cursorHome", ED),
    ("shift+home", "cursorHomeSelect", ED),
    ("end", "cursorEnd", ED),
    ("shift+end", "cursorEndSelect", ED),
    ("ctrl+home", "cursorTop", ED),
    ("ctrl+shift+home", "cursorTopSelect", ED),
    ("ctrl+end", "cursorBottom", ED),
    ("ctrl+shift+end", "cursorBottomSelect", ED),
    ("pageup", "cursorPageUp", ED),
    ("shift+pageup", "cursorPageUpSelect", ED),
    ("pagedown", "cursorPageDown", ED),
    ("shift+pagedown", "cursorPageDownSelect", ED),
    ("ctrl+up", "scrollLineUp", ED),
    ("ctrl+down", "scrollLineDown", ED),
    ("shift+alt+up", "editor.action.insertCursorAbove", ED),
    ("shift+alt+down", "editor.action.insertCursorBelow", ED),
    ("ctrl+a", "editor.action.selectAll", ED),
    ("ctrl+l", "expandLineSelection", ED),
    (
        "escape",
        "removeSecondaryCursors",
        "editorTextFocus && (editorHasMultipleSelections || editorHasSelection)",
    ),
    // After removeSecondaryCursors, so it wins (VS Code: contribution weight).
    (
        "escape",
        "closeFindWidget",
        "editorFocus && findWidgetVisible",
    ),
    // --- editor: editing
    ("ctrl+z", "undo", ED_RW),
    ("ctrl+shift+z", "redo", ED_RW),
    ("ctrl+y", "redo", ED_RW),
    ("ctrl+x", "editor.action.clipboardCutAction", ED_RW),
    ("shift+delete", "editor.action.clipboardCutAction", ED_RW),
    ("ctrl+c", "editor.action.clipboardCopyAction", ED),
    ("ctrl+insert", "editor.action.clipboardCopyAction", ED),
    ("ctrl+v", "editor.action.clipboardPasteAction", ED_RW),
    ("shift+insert", "editor.action.clipboardPasteAction", ED_RW),
    (
        "tab",
        "tab",
        "editorTextFocus && !editorReadonly && !editorTabMovesFocus",
    ),
    (
        "shift+tab",
        "outdent",
        "editorTextFocus && !editorReadonly && !editorTabMovesFocus",
    ),
    ("ctrl+]", "editor.action.indentLines", ED_RW),
    ("ctrl+[", "editor.action.outdentLines", ED_RW),
    ("backspace", "deleteLeft", ED_RW),
    ("shift+backspace", "deleteLeft", ED_RW),
    ("delete", "deleteRight", ED_RW),
    ("ctrl+backspace", "deleteWordLeft", ED_RW),
    ("ctrl+delete", "deleteWordRight", ED_RW),
    ("ctrl+shift+k", "editor.action.deleteLines", ED_RW),
    ("alt+up", "editor.action.moveLinesUpAction", ED_RW),
    ("alt+down", "editor.action.moveLinesDownAction", ED_RW),
    (
        "ctrl+shift+alt+up",
        "editor.action.copyLinesUpAction",
        ED_RW,
    ),
    (
        "ctrl+shift+alt+down",
        "editor.action.copyLinesDownAction",
        ED_RW,
    ),
    ("ctrl+enter", "editor.action.insertLineAfter", ED_RW),
    ("ctrl+shift+enter", "editor.action.insertLineBefore", ED_RW),
    ("ctrl+/", "editor.action.commentLine", ED_RW),
    ("alt+z", "editor.action.toggleWordWrap", ""),
    // Last, so they win over the plain editor keys (Tab, Escape, arrows).
    // --- language features (M8)
    ("ctrl+space", "editor.action.triggerSuggest", ED_RW),
    ("ctrl+i", "editor.action.triggerSuggest", ED_RW),
    (
        "down",
        "selectNextSuggestion",
        "suggestWidgetVisible && textInputFocus",
    ),
    (
        "up",
        "selectPrevSuggestion",
        "suggestWidgetVisible && textInputFocus",
    ),
    (
        "pagedown",
        "selectNextPageSuggestion",
        "suggestWidgetVisible && textInputFocus",
    ),
    (
        "pageup",
        "selectPrevPageSuggestion",
        "suggestWidgetVisible && textInputFocus",
    ),
    (
        "enter",
        "acceptSelectedSuggestion",
        "suggestWidgetVisible && textInputFocus && config.editor.acceptSuggestionOnEnter != off",
    ),
    (
        "tab",
        "jumpToNextSnippetPlaceholder",
        "editorTextFocus && inSnippetMode",
    ),
    (
        "tab",
        "acceptSelectedSuggestion",
        "suggestWidgetVisible && textInputFocus",
    ),
    ("escape", "leaveSnippet", "editorTextFocus && inSnippetMode"),
    ("escape", "editor.action.hideHover", "editorHoverVisible"),
    (
        "escape",
        "hideSuggestWidget",
        "suggestWidgetVisible && textInputFocus",
    ),
    ("ctrl+k ctrl+i", "editor.action.showHover", ED),
    ("f12", "editor.action.revealDefinition", "editorTextFocus"),
    ("f8", "editor.action.marker.nextInFiles", "editorFocus"),
    (
        "shift+f8",
        "editor.action.marker.prevInFiles",
        "editorFocus",
    ),
    ("alt+f8", "editor.action.marker.next", "editorFocus"),
    ("shift+alt+f8", "editor.action.marker.prev", "editorFocus"),
    (
        "ctrl+shift+o",
        "workbench.action.gotoSymbol",
        "editorIsOpen",
    ),
    // --- terminal
    ("ctrl+`", "workbench.action.terminal.toggleTerminal", ""),
    ("ctrl+shift+`", "workbench.action.terminal.new", ""),
    (
        "ctrl+shift+c",
        "workbench.action.terminal.copySelection",
        "terminalFocus && terminalTextSelected",
    ),
    (
        "ctrl+shift+v",
        "workbench.action.terminal.paste",
        "terminalFocus",
    ),
    (
        "ctrl+shift+up",
        "workbench.action.terminal.scrollUp",
        "terminalFocus",
    ),
    (
        "ctrl+shift+down",
        "workbench.action.terminal.scrollDown",
        "terminalFocus",
    ),
    (
        "shift+pageup",
        "workbench.action.terminal.scrollUpPage",
        "terminalFocus",
    ),
    (
        "shift+pagedown",
        "workbench.action.terminal.scrollDownPage",
        "terminalFocus",
    ),
    (
        "ctrl+home",
        "workbench.action.terminal.scrollToTop",
        "terminalFocus",
    ),
    (
        "ctrl+end",
        "workbench.action.terminal.scrollToBottom",
        "terminalFocus",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn kp(s: &str) -> KeyPress {
        KeyPress::parse(s).unwrap()
    }

    fn cmd(s: &str) -> Resolution {
        Resolution::Command {
            command: s.into(),
            args: None,
        }
    }

    fn editor_cx() -> Context {
        let mut c = Context::new();
        c.set("editorTextFocus", true);
        c
    }

    #[test]
    fn defaults_parse_and_resolve() {
        let mut k = Keymap::defaults();
        let cx = editor_cx();
        assert_eq!(
            k.resolve(&kp("ctrl+shift+p"), &cx),
            cmd("workbench.action.showCommands")
        );
        assert_eq!(
            k.resolve(&kp("shift+alt+down"), &cx),
            cmd("editor.action.insertCursorBelow")
        );
        assert_eq!(k.resolve(&kp("a"), &cx), Resolution::NoMatch);
        // Outside the editor, editor keys are not bound.
        assert_eq!(
            k.resolve(&kp("ctrl+a"), &Context::new()),
            Resolution::NoMatch
        );
        // Escape: only with a selection.
        assert_eq!(k.resolve(&kp("escape"), &cx), Resolution::NoMatch);
        let mut sel = editor_cx();
        sel.set("editorHasSelection", true);
        assert_eq!(
            k.resolve(&kp("escape"), &sel),
            cmd("removeSecondaryCursors")
        );
        // In the palette, Down moves the selection, not the caret.
        let mut q = editor_cx();
        q.set("inQuickOpen", true);
        q.set("editorTextFocus", false);
        assert_eq!(
            k.resolve(&kp("down"), &q),
            cmd("workbench.action.quickOpenSelectNext")
        );
    }

    #[test]
    fn chords() {
        let mut k = Keymap::defaults();
        let cx = editor_cx();
        assert_eq!(
            k.resolve(&kp("ctrl+k"), &cx),
            Resolution::Pending(kp("ctrl+k"))
        );
        assert_eq!(
            k.resolve(&kp("ctrl+s"), &cx),
            cmd("workbench.action.openGlobalKeybindingsFile")
        );
        assert_eq!(
            k.resolve(&kp("ctrl+k"), &cx),
            Resolution::Pending(kp("ctrl+k"))
        );
        assert_eq!(
            k.resolve(&kp("w"), &cx),
            cmd("workbench.action.closeEditorsInGroup")
        );
        assert_eq!(
            k.resolve(&kp("ctrl+k"), &cx),
            Resolution::Pending(kp("ctrl+k"))
        );
        assert!(matches!(
            k.resolve(&kp("q"), &cx),
            Resolution::ChordFailed(_)
        ));
        // The chord is over.
        assert_eq!(
            k.resolve(&kp("ctrl+s"), &cx),
            cmd("workbench.action.files.save")
        );
    }

    #[test]
    fn user_rules_override_and_remove() {
        let mut k = Keymap::defaults();
        let rules = Keymap::parse_user(
            r#"// comment
            [
              { "key": "ctrl+shift+p", "command": "workbench.action.quickOpen" },
              { "key": "ctrl+a", "command": "-editor.action.selectAll" },
              { "key": "ctrl+e", "command": "type", "args": { "text": "é" }, "when": "editorTextFocus" },
              { "key": "ctrl+nonsense", "command": "x" },
              { "key": "ctrl+u", "command": "y", "when": "a &&" },
            ]"#,
        )
        .unwrap();
        let errors = k.apply_user(&rules);
        assert_eq!(errors.len(), 2, "{errors:?}");
        let cx = editor_cx();
        assert_eq!(
            k.resolve(&kp("ctrl+shift+p"), &cx),
            cmd("workbench.action.quickOpen")
        );
        // F1 still opens the command palette; the hint shows the winner.
        assert_eq!(
            k.resolve(&kp("f1"), &cx),
            cmd("workbench.action.showCommands")
        );
        assert_eq!(
            k.binding_for("workbench.action.showCommands")
                .unwrap()
                .to_string(),
            "F1"
        );
        assert_eq!(k.resolve(&kp("ctrl+a"), &cx), Resolution::NoMatch);
        assert_eq!(
            k.resolve(&kp("ctrl+e"), &cx),
            Resolution::Command {
                command: "type".into(),
                args: Some(serde_json::json!({ "text": "é" })),
            }
        );
        assert!(Keymap::parse_user("{}").is_err());
        assert!(Keymap::parse_user("").unwrap().is_empty());
    }
}
