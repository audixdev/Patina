//! The integrated terminal in the workbench (M9): terminals in the panel's
//! Terminal view, their tab bar, the `workbench.action.terminal.*`
//! commands, which keybindings reach the shell, and links in the output.
//!
//! A shell starts when the Terminal view is first shown (or with New
//! Terminal), in the workspace folder. Output wakes the UI through
//! [`ShellMsg::Terminal`]; the view repaints from the shared grid. When a
//! shell exits with code 0 its terminal closes; otherwise it stays with a
//! note until a key is pressed.

use super::{Shell, ShellMsg, grow, zero_min};
use patina_lsp::lsp_types;
use patina_terminal::links::LinkTarget;
use patina_terminal::{GridSize, Notify, Session, SpawnOptions, TermEvent, TerminalView};
use patina_ui::event::Event;
use patina_ui::widgets::{Container, Label, Tab, TabBar};
use patina_ui::{Action, ActionKind, ClipboardKind, Ui, WidgetId};
use serde_json::Value as Json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) const VIEW_ID: &str = "terminal";
/// VS Code's default scrollback.
const DEFAULT_SCROLLBACK: usize = 1000;
const MAX_SCROLLBACK: usize = 100_000;

/// Workbench commands that still run while a terminal has focus (every
/// other keybinding goes to the shell). Adjusted by
/// `terminal.integrated.commandsToSkipShell` (`-id` removes one).
const SKIP_SHELL: &[&str] = &[
    "workbench.action.showCommands",
    "workbench.action.quickOpen",
    "workbench.action.togglePanel",
    "workbench.action.closePanel",
    "workbench.action.toggleSidebarVisibility",
    "workbench.view.explorer",
    "workbench.view.search",
    "workbench.action.findInFiles",
    "workbench.action.replaceInFiles",
    "workbench.action.focusFirstEditorGroup",
    "workbench.action.focusSecondEditorGroup",
    "workbench.action.focusThirdEditorGroup",
    "workbench.action.focusActiveEditorGroup",
    "workbench.actions.view.problems",
    "workbench.action.output.toggleOutput",
    "workbench.action.openSettings",
    "workbench.action.openSettingsJson",
    "workbench.action.quit",
];

/// Commands carried out by the terminal view itself.
const VIEW_COMMANDS: &[&str] = &[
    "workbench.action.terminal.copySelection",
    "workbench.action.terminal.paste",
    "workbench.action.terminal.selectAll",
    "workbench.action.terminal.clear",
    "workbench.action.terminal.scrollUp",
    "workbench.action.terminal.scrollDown",
    "workbench.action.terminal.scrollUpPage",
    "workbench.action.terminal.scrollDownPage",
    "workbench.action.terminal.scrollToTop",
    "workbench.action.terminal.scrollToBottom",
];

pub(super) struct Term {
    /// Ours, stable for the terminal's life (messages carry it).
    pub key: u64,
    pub view: WidgetId,
    /// The shell's name (`bash`), the tab label until a title is set.
    pub name: String,
    /// The title the application set (OSC 0/2).
    pub title: Option<String>,
}

impl Term {
    fn label(&self) -> String {
        self.title.clone().unwrap_or_else(|| self.name.clone())
    }
}

#[derive(Default)]
pub(super) struct TermIds {
    /// The Terminal panel view.
    pub root: Option<WidgetId>,
    pub empty: Option<WidgetId>,
    pub tabs: Option<WidgetId>,
    pub host: Option<WidgetId>,
}

#[derive(Default)]
pub(super) struct TermState {
    pub terms: Vec<Term>,
    pub active: Option<usize>,
    next_key: u64,
    pub ids: TermIds,
}

/// A `string | string[]` setting's first entry that exists on disk (or
/// is found on `PATH`).
fn resolve_program(v: &Json) -> Option<String> {
    let candidates: Vec<&str> = match v {
        Json::String(s) => vec![s.as_str()],
        Json::Array(a) => a.iter().filter_map(Json::as_str).collect(),
        _ => return None,
    };
    candidates.into_iter().find_map(|c| {
        let p = Path::new(c);
        if p.is_absolute() {
            return p.is_file().then(|| c.to_owned());
        }
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|d| d.join(c))
            .find(|f| f.is_file())
            .map(|f| f.to_string_lossy().into_owned())
    })
}

fn platform_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "osx"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

impl Shell {
    // ----- widgets ---------------------------------------------------------------

    /// Fills the Terminal panel view (`v`, a column).
    pub(super) fn build_terminal_view(&mut self, ui: &mut Ui, v: WidgetId, empty: WidgetId) {
        self.term.ids.root = Some(v);
        self.term.ids.empty = Some(empty);
        let mut tabs = TabBar::new("Terminals");
        tabs.closable = true;
        let t = ui.add_to(v, tabs);
        ui.set_hidden(t, true);
        self.term.ids.tabs = Some(t);
        let host = ui.add_to(
            v,
            Container::column()
                .semantics(patina_ui::accesskit::Role::Group, "Terminals")
                .with_style(|st| {
                    grow(st);
                    st.min_size = zero_min();
                }),
        );
        self.term.ids.host = Some(host);
    }

    fn refresh_terminal_tabs(&mut self, ui: &mut Ui) {
        let n = self.term.terms.len();
        if let Some(t) = self.term.ids.tabs {
            let tabs = self
                .term
                .terms
                .iter()
                .map(|t| Tab::new(t.label()))
                .collect();
            let active = self.term.active;
            ui.update::<TabBar, _>(t, |b| b.set_tabs(tabs, active));
            ui.set_hidden(t, n == 0);
            ui.request_layout(t);
        }
        if let Some(e) = self.term.ids.empty {
            ui.set_hidden(e, n > 0);
        }
        for (i, t) in self.term.terms.iter().enumerate() {
            ui.set_hidden(t.view, Some(i) != self.term.active);
        }
    }

    // ----- lifecycle -------------------------------------------------------------

    fn terminal_options(&self) -> SpawnOptions {
        let plat = platform_key();
        let s = &self.settings;
        // Profiles: `terminal.integrated.profiles.<os>` and the default one.
        let mut shell = None;
        if let Some(name) = s
            .get(&format!("terminal.integrated.defaultProfile.{plat}"))
            .and_then(Json::as_str)
            && let Some(profile) = s
                .get(&format!("terminal.integrated.profiles.{plat}"))
                .and_then(|p| p.get(name))
            && let Some(program) = profile.get("path").and_then(resolve_program)
        {
            let args = profile
                .get("args")
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Json::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            shell = Some((program, args));
        }
        let mut env = HashMap::new();
        if let Some(Json::Object(m)) = s.get(&format!("terminal.integrated.env.{plat}")) {
            for (k, v) in m {
                if let Some(v) = v.as_str() {
                    env.insert(k.clone(), v.to_owned());
                }
            }
        }
        let folder = self.config.folder.clone();
        let cwd = match s.get("terminal.integrated.cwd").and_then(Json::as_str) {
            Some(c) if !c.is_empty() => {
                let p = expand_home(c);
                Some(match &folder {
                    Some(f) if p.is_relative() => f.join(p),
                    _ => p,
                })
            }
            _ => folder,
        }
        .filter(|p| p.is_dir());
        let scrollback = s
            .get("terminal.integrated.scrollback")
            .and_then(Json::as_u64)
            .map_or(DEFAULT_SCROLLBACK, |n| (n as usize).min(MAX_SCROLLBACK));
        SpawnOptions {
            shell,
            cwd,
            env,
            scrollback,
        }
    }

    fn terminal_font_size(&self) -> Option<f32> {
        self.settings
            .get("terminal.integrated.fontSize")
            .and_then(Json::as_f64)
            .map(|f| f as f32)
    }

    /// Starts a shell in a new terminal and makes it the active one.
    pub(super) fn new_terminal(&mut self, ui: &mut Ui) -> Option<WidgetId> {
        let host = self.term.ids.host?;
        let opts = self.terminal_options();
        self.term.next_key += 1;
        let key = self.term.next_key;
        let notify: Notify = match &self.proxy {
            Some(p) => {
                let p = p.clone();
                Arc::new(move |event| {
                    p(ShellMsg::Terminal { key, event });
                })
            }
            None => Arc::new(|_| {}),
        };
        // A first guess; the view resizes to its real size when painted.
        let size = GridSize {
            cols: 80,
            rows: 24,
            cell_w: 8,
            cell_h: 16,
        };
        let t0 = std::time::Instant::now();
        let spawned = Session::spawn(&opts, size, notify);
        tracing::info!(
            spawn_ms = t0.elapsed().as_secs_f64() * 1e3,
            "terminal started"
        );
        let session = match spawned {
            Ok(s) => s,
            Err(e) => {
                self.set_message(ui, format!("The terminal could not start: {e}"));
                return None;
            }
        };
        let name = match &opts.shell {
            Some((program, _)) => program.clone(),
            None => std::env::var("SHELL").unwrap_or_else(|_| "sh".into()),
        };
        let name = Path::new(&name)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(name);
        let mut view = TerminalView::new(session, format!("Terminal {key}, {name}"));
        view.set_font_size(self.terminal_font_size());
        let view = ui.add_to(host, view);
        self.term.terms.push(Term {
            key,
            view,
            name,
            title: None,
        });
        self.term.active = Some(self.term.terms.len() - 1);
        self.refresh_terminal_tabs(ui);
        Some(view)
    }

    fn kill_terminal(&mut self, ui: &mut Ui, i: usize) {
        if i >= self.term.terms.len() {
            return;
        }
        let t = self.term.terms.remove(i);
        let had_focus = ui
            .focused()
            .is_some_and(|f| f == t.view || ui.ancestors(f).any(|a| a == t.view));
        // Dropping the view drops the session: SIGHUP on its own thread.
        ui.remove(t.view);
        let n = self.term.terms.len();
        self.term.active = match self.term.active {
            _ if n == 0 => None,
            Some(a) if a > i => Some(a - 1),
            Some(a) => Some(a.min(n - 1)),
            None => Some(0),
        };
        self.refresh_terminal_tabs(ui);
        if had_focus {
            match self.active_terminal_view() {
                Some(v) => ui.focus_later(Some(v)),
                None => self.focus_editor(ui),
            }
        }
        if n == 0 && self.layout.panel_view == VIEW_ID && self.layout.panel_visible {
            self.set_panel(ui, false);
        }
    }

    pub(super) fn active_terminal_view(&self) -> Option<WidgetId> {
        self.term.active.map(|a| self.term.terms[a].view)
    }

    fn set_active_terminal(&mut self, ui: &mut Ui, i: usize, focus: bool) {
        if i >= self.term.terms.len() {
            return;
        }
        self.term.active = Some(i);
        self.refresh_terminal_tabs(ui);
        if focus {
            ui.focus_later(Some(self.term.terms[i].view));
        }
    }

    /// The Terminal view was shown: make sure there is a terminal.
    pub(super) fn terminal_view_shown(&mut self, ui: &mut Ui) {
        if self.term.terms.is_empty() {
            self.new_terminal(ui);
        }
    }

    /// Shows the panel's Terminal view and focuses the active terminal.
    fn focus_terminal(&mut self, ui: &mut Ui) {
        self.show_panel_view(ui, VIEW_ID, false);
        if let Some(v) = self.active_terminal_view() {
            ui.focus_later(Some(v));
        }
    }

    pub(super) fn terminal_focused(&self, ui: &Ui) -> Option<WidgetId> {
        let f = ui.focused()?;
        self.term.terms.iter().find(|t| t.view == f).map(|t| t.view)
    }

    pub(super) fn terminal_shutdown(&mut self, ui: &mut Ui) {
        for t in std::mem::take(&mut self.term.terms) {
            ui.remove(t.view);
        }
        self.term.active = None;
    }

    // ----- keys and commands -----------------------------------------------------

    /// Whether a keybinding's command runs while a terminal has focus
    /// (otherwise the key goes to the shell).
    pub(super) fn terminal_skips_shell(&self, command: &str) -> bool {
        if self
            .settings
            .get("terminal.integrated.sendKeybindingsToShell")
            .and_then(Json::as_bool)
            .unwrap_or(false)
        {
            return command.starts_with("workbench.action.terminal.");
        }
        if let Some(Json::Array(list)) =
            self.settings.get("terminal.integrated.commandsToSkipShell")
        {
            for v in list.iter().filter_map(Json::as_str) {
                if v.strip_prefix('-') == Some(command) {
                    return false;
                }
                if v == command {
                    return true;
                }
            }
        }
        command.starts_with("workbench.action.terminal.") || SKIP_SHELL.contains(&command)
    }

    /// Chords (`ctrl+k …`) start in a terminal only when
    /// `terminal.integrated.allowChords` is on (default off, so Ctrl+K
    /// reaches the shell).
    pub(super) fn terminal_allows_chords(&self) -> bool {
        self.settings
            .get("terminal.integrated.allowChords")
            .and_then(Json::as_bool)
            .unwrap_or(false)
    }

    /// Runs a `workbench.action.terminal.*` command; false if unknown.
    pub(super) fn terminal_command(&mut self, ui: &mut Ui, id: &str, args: Option<&Json>) -> bool {
        match id {
            "workbench.action.terminal.toggleTerminal" => {
                if self.layout.panel_visible && self.layout.panel_view == VIEW_ID {
                    self.set_panel(ui, false);
                } else {
                    self.focus_terminal(ui);
                }
            }
            "workbench.action.terminal.focus" => self.focus_terminal(ui),
            "workbench.action.terminal.new" => {
                let shown = self.layout.panel_visible && self.layout.panel_view == VIEW_ID;
                if shown || !self.term.terms.is_empty() {
                    self.new_terminal(ui);
                }
                self.focus_terminal(ui);
            }
            "workbench.action.terminal.kill" => {
                if let Some(a) = self.term.active {
                    self.kill_terminal(ui, a);
                }
            }
            "workbench.action.terminal.killAll" => {
                while !self.term.terms.is_empty() {
                    self.kill_terminal(ui, 0);
                }
            }
            "workbench.action.terminal.focusNext" | "workbench.action.terminal.focusPrevious" => {
                let n = self.term.terms.len();
                if let Some(a) = self.term.active
                    && n > 0
                {
                    let next = if id.ends_with("Next") {
                        (a + 1) % n
                    } else {
                        (a + n - 1) % n
                    };
                    self.show_panel_view(ui, VIEW_ID, false);
                    self.set_active_terminal(ui, next, true);
                }
            }
            "workbench.action.terminal.sendSequence" => {
                let text = args
                    .and_then(|a| a.get("text"))
                    .and_then(Json::as_str)
                    .map(str::to_owned);
                if let (Some(text), Some(v)) = (text, self.active_terminal_view()) {
                    ui.update::<TerminalView, _>(v, |t| t.session().write(text.into_bytes()));
                }
            }
            "workbench.action.terminal.runSelectedText" => {
                let text = self.active_view().and_then(|v| {
                    let ev = ui.widget::<patina_editor::EditorView>(v)?;
                    let ed = ev.editor();
                    let rope = ed.buffer().rope();
                    let s = ed.primary();
                    let (a, b) = (s.start(), s.end());
                    if a == b {
                        let line = rope.char_to_line(s.head);
                        Some(rope.line(line).to_string())
                    } else {
                        Some(rope.slice(a..b).to_string())
                    }
                });
                let Some(text) = text else { return true };
                self.show_panel_view(ui, VIEW_ID, false);
                if let Some(v) = self.active_terminal_view() {
                    let mut text = text.trim_end_matches(['\n', '\r']).replace('\n', "\r");
                    text.push('\r');
                    ui.update::<TerminalView, _>(v, |t| t.session().write(text.into_bytes()));
                }
            }
            _ if VIEW_COMMANDS.contains(&id) => {
                if let Some(v) = self.active_terminal_view() {
                    ui.post(
                        v,
                        Event::Command {
                            id: id.to_owned(),
                            arg: None,
                        },
                    );
                }
            }
            _ => return false,
        }
        true
    }

    // ----- events ----------------------------------------------------------------

    pub(super) fn terminal_event(&mut self, ui: &mut Ui, key: u64, event: TermEvent) {
        let Some(i) = self.term.terms.iter().position(|t| t.key == key) else {
            return;
        };
        let view = self.term.terms[i].view;
        match event {
            TermEvent::Wakeup => {
                ui.update_paint::<TerminalView, _>(view, |_| {});
            }
            TermEvent::Title(t) => {
                self.term.terms[i].title = t.filter(|t| !t.trim().is_empty());
                self.refresh_terminal_tabs(ui);
            }
            TermEvent::Bell => {}
            TermEvent::Copy(text) => ui.clipboard().set(ClipboardKind::Clipboard, text),
            TermEvent::Exited(code) => match code {
                Some(c) if c != 0 => {
                    ui.update_paint::<TerminalView, _>(view, |v| {
                        v.set_exit_note(format!(
                            "The terminal process exited with code {c}. Press any key to close it."
                        ))
                    });
                }
                _ => self.kill_terminal(ui, i),
            },
        }
    }

    /// Actions from the terminal tab bar and views; true if handled.
    pub(super) fn terminal_action(&mut self, ui: &mut Ui, action: &Action) -> bool {
        let src = action.source;
        if Some(src) == self.term.ids.tabs {
            match action.kind {
                ActionKind::TabSelected(i) => self.set_active_terminal(ui, i, true),
                ActionKind::TabClosed(i) => self.kill_terminal(ui, i),
                _ => {}
            }
            return true;
        }
        let Some(i) = self.term.terms.iter().position(|t| t.view == src) else {
            return false;
        };
        match action.kind {
            ActionKind::Dismissed => self.kill_terminal(ui, i),
            ActionKind::Activated(_) => {
                let link = ui.update::<TerminalView, _>(src, |v| {
                    let cwd = v
                        .session()
                        .current_cwd()
                        .or_else(|| v.session().initial_cwd().cloned());
                    v.take_link().map(|l| (l, cwd))
                });
                if let Some(Some((link, cwd))) = link {
                    self.open_terminal_link(ui, link, cwd);
                }
            }
            _ => {}
        }
        true
    }

    fn open_terminal_link(&mut self, ui: &mut Ui, link: LinkTarget, cwd: Option<PathBuf>) {
        match link {
            LinkTarget::Url(url) => {
                if let Err(e) = open_url(&url) {
                    self.set_message(ui, format!("Could not open {url}: {e}"));
                }
            }
            LinkTarget::File { path, line, column } => {
                let mut p = expand_home(&path);
                if p.is_relative() {
                    let base = cwd.or_else(|| self.config.folder.clone());
                    if let Some(b) = base {
                        p = b.join(p);
                    }
                }
                // Not found relative to the shell: try the workspace.
                if !p.is_file()
                    && let Some(f) = &self.config.folder
                    && Path::new(&path).is_relative()
                {
                    let alt = f.join(&path);
                    if alt.is_file() {
                        p = alt;
                    }
                }
                if !p.is_file() {
                    self.set_message(ui, format!("File not found: {path}"));
                    return;
                }
                let p = std::fs::canonicalize(&p).unwrap_or(p);
                let line = line.unwrap_or(1).saturating_sub(1);
                let col = column.unwrap_or(1).saturating_sub(1);
                let pos = lsp_types::Position::new(line, col);
                let loc = patina_lsp::Location {
                    path: p,
                    range: lsp_types::Range::new(pos, pos),
                    encoding: patina_lsp::Encoding::Utf32,
                };
                self.lsp_reveal(ui, loc, 0);
            }
        }
    }
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(rest))
            .unwrap_or_else(|| PathBuf::from(p)),
        None => PathBuf::from(p),
    }
}

/// Opens a URL with the desktop's handler (user-initiated: a Ctrl+click
/// on a terminal link, or a click on the update notice).
pub(super) fn open_url(url: &str) -> std::io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // Reap it off the UI thread.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Labels for an empty Terminal view.
pub(super) fn empty_label() -> Label {
    Label::new("No terminal is open. Run “Terminal: Create New Terminal” (Ctrl+Shift+`).")
        .muted()
        .wrap()
}
