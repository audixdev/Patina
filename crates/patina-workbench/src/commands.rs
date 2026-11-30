//! The command registry: every command the palette and keybindings can
//! run, by VS Code-compatible ID, with a title and category for the
//! palette, plus the recently-used list.
//!
//! Commands are data here; the shell executes them by ID (workbench
//! commands itself, editor commands by sending `Event::Command` to the
//! focused editor). Extensions register more in Phase 2.

use crate::fuzzy::{Match, fuzzy_match};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    pub id: String,
    pub title: String,
    /// Shown before the title: `View: Toggle Side Bar Visibility`.
    pub category: Option<String>,
}

impl CommandInfo {
    /// The palette label (`Category: Title`).
    pub fn label(&self) -> String {
        match &self.category {
            Some(c) => format!("{c}: {}", self.title),
            None => self.title.clone(),
        }
    }
}

/// Recently used commands, most recent first.
const MAX_RECENT: usize = 50;

#[derive(Clone, Debug, Default)]
pub struct Registry {
    commands: Vec<CommandInfo>,
    index: HashMap<String, usize>,
    recent: Vec<String>,
}

/// One palette row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: String,
    pub label: String,
    pub positions: Vec<usize>,
    pub recent: bool,
}

impl Registry {
    pub fn new() -> Self {
        let mut r = Registry::default();
        for &(id, cat, title) in WORKBENCH {
            r.register(id, (!cat.is_empty()).then_some(cat), title);
        }
        for c in patina_editor::Command::all() {
            let t = c.title();
            if !t.is_empty() {
                r.register(c.id(), None, t);
            }
        }
        r
    }

    /// Adds or replaces a command.
    pub fn register(&mut self, id: &str, category: Option<&str>, title: &str) {
        let info = CommandInfo {
            id: id.to_owned(),
            title: title.to_owned(),
            category: category.map(str::to_owned),
        };
        match self.index.get(id) {
            Some(&i) => self.commands[i] = info,
            None => {
                self.index.insert(id.to_owned(), self.commands.len());
                self.commands.push(info);
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&CommandInfo> {
        self.index.get(id).map(|&i| &self.commands[i])
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn recent(&self) -> &[String] {
        &self.recent
    }

    pub fn set_recent(&mut self, recent: Vec<String>) {
        self.recent = recent;
        self.recent.truncate(MAX_RECENT);
    }

    /// Records that `id` ran from the palette.
    pub fn used(&mut self, id: &str) {
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_owned());
        self.recent.truncate(MAX_RECENT);
    }

    /// Palette rows for `query`: with an empty query, recently used first,
    /// then the rest alphabetically; otherwise by fuzzy score (recently
    /// used break ties).
    pub fn search(&self, query: &str) -> Vec<PaletteItem> {
        let rank = |id: &str| self.recent.iter().position(|r| r == id);
        let mut rows: Vec<(Match, Option<usize>, String, &CommandInfo)> = self
            .commands
            .iter()
            .filter_map(|c| {
                let label = c.label();
                // Match the label, or the ID (`editor.action.commentLine`).
                let m = fuzzy_match(query, &label).or_else(|| {
                    fuzzy_match(query, &c.id).map(|m| Match {
                        score: m.score / 2,
                        positions: Vec::new(),
                    })
                })?;
                Some((m, rank(&c.id), label, c))
            })
            .collect();
        if query.trim().is_empty() {
            rows.sort_by(|a, b| match (a.1, b.1) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.2.to_lowercase().cmp(&b.2.to_lowercase()),
            });
        } else {
            rows.sort_by(|a, b| {
                b.0.score
                    .cmp(&a.0.score)
                    .then_with(|| a.1.unwrap_or(usize::MAX).cmp(&b.1.unwrap_or(usize::MAX)))
                    .then_with(|| a.2.len().cmp(&b.2.len()))
            });
        }
        rows.into_iter()
            .map(|(m, r, label, c)| PaletteItem {
                id: c.id.clone(),
                label,
                positions: m.positions,
                recent: r.is_some(),
            })
            .collect()
    }
}

/// Workbench commands: `(id, category, title)`.
const WORKBENCH: &[(&str, &str, &str)] = &[
    ("workbench.action.showCommands", "", "Show All Commands"),
    (
        "workbench.action.toggleSidebarVisibility",
        "View",
        "Toggle Primary Side Bar Visibility",
    ),
    (
        "workbench.action.togglePanel",
        "View",
        "Toggle Panel Visibility",
    ),
    (
        "workbench.action.toggleStatusbarVisibility",
        "View",
        "Toggle Status Bar Visibility",
    ),
    (
        "workbench.action.toggleActivityBarVisibility",
        "View",
        "Toggle Activity Bar Visibility",
    ),
    ("workbench.view.explorer", "View", "Show Explorer"),
    ("workbench.view.search", "View", "Show Search"),
    ("workbench.view.scm", "View", "Show Source Control"),
    ("workbench.view.extensions", "View", "Show Extensions"),
    ("workbench.actions.view.problems", "View", "Show Problems"),
    (
        "workbench.action.output.toggleOutput",
        "View",
        "Toggle Output",
    ),
    (
        "workbench.action.focusSideBar",
        "View",
        "Focus into Primary Side Bar",
    ),
    ("workbench.action.splitEditor", "View", "Split Editor"),
    (
        "workbench.action.splitEditorDown",
        "View",
        "Split Editor Down",
    ),
    (
        "workbench.action.focusFirstEditorGroup",
        "View",
        "Focus First Editor Group",
    ),
    (
        "workbench.action.focusSecondEditorGroup",
        "View",
        "Focus Second Editor Group",
    ),
    (
        "workbench.action.focusThirdEditorGroup",
        "View",
        "Focus Third Editor Group",
    ),
    (
        "workbench.action.focusLeftGroup",
        "View",
        "Focus Editor Group on the Left",
    ),
    (
        "workbench.action.focusRightGroup",
        "View",
        "Focus Editor Group on the Right",
    ),
    ("workbench.action.closeActiveEditor", "View", "Close Editor"),
    (
        "workbench.action.closeEditorsInGroup",
        "View",
        "Close All Editors in Group",
    ),
    (
        "workbench.action.closeAllEditors",
        "View",
        "Close All Editors",
    ),
    (
        "workbench.action.closeEditorsInOtherGroups",
        "View",
        "Close Editors in Other Groups",
    ),
    ("workbench.action.nextEditor", "View", "Open Next Editor"),
    (
        "workbench.action.previousEditor",
        "View",
        "Open Previous Editor",
    ),
    (
        "workbench.action.moveEditorLeftInGroup",
        "View",
        "Move Editor Left",
    ),
    (
        "workbench.action.moveEditorRightInGroup",
        "View",
        "Move Editor Right",
    ),
    (
        "workbench.action.moveEditorToNextGroup",
        "View",
        "Move Editor into Next Group",
    ),
    (
        "workbench.action.moveEditorToPreviousGroup",
        "View",
        "Move Editor into Previous Group",
    ),
    (
        "workbench.action.evenEditorWidths",
        "View",
        "Reset Editor Group Sizes",
    ),
    (
        "workbench.action.files.newUntitledFile",
        "File",
        "New Untitled Text File",
    ),
    ("workbench.action.files.save", "File", "Save"),
    ("workbench.action.files.saveAll", "File", "Save All"),
    ("workbench.action.files.revert", "File", "Revert File"),
    (
        "workbench.action.openSettingsJson",
        "Preferences",
        "Open User Settings (JSON)",
    ),
    (
        "workbench.action.openWorkspaceSettingsFile",
        "Preferences",
        "Open Workspace Settings (JSON)",
    ),
    (
        "workbench.action.openGlobalKeybindingsFile",
        "Preferences",
        "Open Keyboard Shortcuts (JSON)",
    ),
    (
        "workbench.action.openDefaultKeybindingsFile",
        "Preferences",
        "Open Default Keyboard Shortcuts (JSON)",
    ),
    ("workbench.action.selectTheme", "Preferences", "Color Theme"),
    (
        "patina.importColorThemes",
        "Preferences",
        "Import Color Themes from VS Code",
    ),
    (
        "workbench.action.editor.changeLanguageMode",
        "",
        "Change Language Mode",
    ),
    ("editor.action.triggerSuggest", "", "Trigger Suggest"),
    ("editor.action.showHover", "", "Show or Focus Hover"),
    ("editor.action.revealDefinition", "", "Go to Definition"),
    (
        "editor.action.marker.nextInFiles",
        "",
        "Go to Next Problem in Files (Error, Warning, Info)",
    ),
    (
        "editor.action.marker.prevInFiles",
        "",
        "Go to Previous Problem in Files (Error, Warning, Info)",
    ),
    (
        "editor.action.marker.next",
        "",
        "Go to Next Problem (Error, Warning, Info)",
    ),
    (
        "editor.action.marker.prev",
        "",
        "Go to Previous Problem (Error, Warning, Info)",
    ),
    (
        "workbench.action.gotoSymbol",
        "",
        "Go to Symbol in Editor...",
    ),
    ("patina.lsp.restart", "Language Servers", "Restart"),
    ("patina.lsp.showOutput", "Language Servers", "Show Output"),
    ("patina.update.check", "Patina", "Check for Updates"),
    (
        "patina.update.openReleasePage",
        "Patina",
        "Open Release Page",
    ),
    (
        "workbench.action.toggleLightDarkThemes",
        "Preferences",
        "Toggle between Light/Dark Themes",
    ),
    (
        "patina.importVSCodeSettings",
        "Preferences",
        "Import VS Code Settings and Keybindings",
    ),
    (
        "workbench.action.reloadSettings",
        "Preferences",
        "Reload Settings and Keybindings",
    ),
    ("workbench.action.quit", "File", "Quit"),
    ("workbench.action.quickOpen", "", "Go to File..."),
    ("workbench.action.gotoLine", "", "Go to Line/Column..."),
    ("actions.find", "", "Find"),
    ("editor.action.startFindReplaceAction", "", "Replace"),
    ("editor.actions.findWithArgs", "", "Find with Arguments"),
    ("editor.action.nextMatchFindAction", "", "Find Next"),
    ("editor.action.previousMatchFindAction", "", "Find Previous"),
    (
        "editor.action.selectAllMatches",
        "",
        "Select All Occurrences of Find Match",
    ),
    ("closeFindWidget", "", "Close Find"),
    ("toggleFindCaseSensitive", "Find", "Toggle Match Case"),
    ("toggleFindWholeWord", "Find", "Toggle Match Whole Word"),
    ("toggleFindRegex", "Find", "Toggle Use Regular Expression"),
    ("editor.action.replaceOne", "", "Replace"),
    ("editor.action.replaceAll", "", "Replace All"),
    ("workbench.action.findInFiles", "Search", "Find in Files"),
    (
        "workbench.action.replaceInFiles",
        "Search",
        "Replace in Files",
    ),
    (
        "search.action.clearSearchResults",
        "Search",
        "Clear Search Results",
    ),
    ("search.action.refreshSearchResults", "Search", "Refresh"),
    (
        "search.action.collapseSearchResults",
        "Search",
        "Collapse All",
    ),
    ("explorer.newFile", "File", "New File..."),
    ("explorer.newFolder", "File", "New Folder..."),
    ("renameFile", "File", "Rename..."),
    ("moveFileToTrash", "File", "Move to Trash"),
    ("deleteFile", "File", "Delete Permanently"),
    ("copyFilePath", "File", "Copy Path of Active File"),
    (
        "copyRelativeFilePath",
        "File",
        "Copy Relative Path of Active File",
    ),
    (
        "workbench.files.action.refreshFilesExplorer",
        "File",
        "Refresh Explorer",
    ),
    (
        "workbench.files.action.showActiveFileInExplorer",
        "File",
        "Reveal Active File in Explorer View",
    ),
    (
        "workbench.action.terminal.toggleTerminal",
        "View",
        "Toggle Terminal",
    ),
    (
        "workbench.action.terminal.new",
        "Terminal",
        "Create New Terminal",
    ),
    (
        "workbench.action.terminal.focus",
        "Terminal",
        "Focus Terminal",
    ),
    (
        "workbench.action.terminal.kill",
        "Terminal",
        "Kill the Active Terminal Instance",
    ),
    (
        "workbench.action.terminal.killAll",
        "Terminal",
        "Kill All Terminals",
    ),
    (
        "workbench.action.terminal.focusNext",
        "Terminal",
        "Focus Next Terminal",
    ),
    (
        "workbench.action.terminal.focusPrevious",
        "Terminal",
        "Focus Previous Terminal",
    ),
    (
        "workbench.action.terminal.copySelection",
        "Terminal",
        "Copy Selection",
    ),
    (
        "workbench.action.terminal.paste",
        "Terminal",
        "Paste into Active Terminal",
    ),
    (
        "workbench.action.terminal.selectAll",
        "Terminal",
        "Select All",
    ),
    ("workbench.action.terminal.clear", "Terminal", "Clear"),
    (
        "workbench.action.terminal.scrollUp",
        "Terminal",
        "Scroll Up (Line)",
    ),
    (
        "workbench.action.terminal.scrollDown",
        "Terminal",
        "Scroll Down (Line)",
    ),
    (
        "workbench.action.terminal.scrollUpPage",
        "Terminal",
        "Scroll Up (Page)",
    ),
    (
        "workbench.action.terminal.scrollDownPage",
        "Terminal",
        "Scroll Down (Page)",
    ),
    (
        "workbench.action.terminal.scrollToTop",
        "Terminal",
        "Scroll to Top",
    ),
    (
        "workbench.action.terminal.scrollToBottom",
        "Terminal",
        "Scroll to Bottom",
    ),
    (
        "workbench.action.terminal.runSelectedText",
        "Terminal",
        "Run Selected Text In Active Terminal",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_workbench_and_editor_commands() {
        let r = Registry::new();
        assert!(r.get("workbench.action.showCommands").is_some());
        assert_eq!(
            r.get("editor.action.commentLine").map(|c| c.label()),
            Some("Toggle Line Comment".into())
        );
        // Plain cursor moves have no title and are not in the palette.
        assert!(r.get("cursorDown").is_none());
    }

    #[test]
    fn search_ranks_and_remembers() {
        let mut r = Registry::new();
        let rows = r.search("toggle side bar");
        assert_eq!(rows[0].id, "workbench.action.toggleSidebarVisibility");
        let rows = r.search("tsb");
        // "Terminal: Scroll to Bottom" and "Toggle Status Bar" are acronym
        // matches too.
        assert!(
            rows[..3]
                .iter()
                .any(|i| i.id == "workbench.action.toggleSidebarVisibility")
        );
        let empty = r.search("");
        assert_eq!(empty.len(), r.len());
        r.used("workbench.action.files.save");
        r.used("workbench.action.splitEditor");
        let empty = r.search("");
        assert_eq!(empty[0].id, "workbench.action.splitEditor");
        assert_eq!(empty[1].id, "workbench.action.files.save");
        assert!(empty[0].recent);
        // Matching by ID works too.
        assert!(
            r.search("commentLine")
                .iter()
                .any(|i| i.id == "editor.action.commentLine")
        );
    }
}
