//! Language servers in the workbench (M8): which documents are open in
//! which server, diagnostics (squiggles, the Problems panel, the status
//! bar), completion, hover, go to definition, document symbols, and the
//! Output panel.
//!
//! Servers start lazily, the first time a document of their language
//! opens, one per (server, project root). Nothing here waits for a
//! server: requests go out through [`patina_lsp::Client`] and answers come
//! back as [`ShellMsg::Lsp`]. Stale answers (the document or caret moved
//! on) are dropped by request id.
//!
//! Split editors copy documents, so a path can be open in several views;
//! the first one is synced (the "owner"), the others show its
//! diagnostics.

use super::{Doc, PaletteMode, Row, Shell, ShellMsg};
use patina_editor::{EditorView, Marker, Severity as MarkerSeverity};
use patina_lsp::lsp_types;
use patina_lsp::{
    Capabilities, Client, Completion, CompletionTrigger, Diagnostic, Encoding, Event, Lines, Reply,
    Request, ServerConfig, ServerEvent, ServerKey, Severity,
};
use patina_text::{Change, Selection, Selections, TextEdits};
use patina_ui::geom::Point;
use patina_ui::widgets::{Anchor, ListModel, TreeModel, VirtualList};
use patina_ui::{Action, ActionKind, Ui, WidgetId};
use serde_json::Value as Json;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Lines kept in the Output panel.
const MAX_OUTPUT_LINES: usize = 5000;
/// A server that crashes this often within `CRASH_WINDOW` is not restarted.
const MAX_CRASHES: usize = 5;
const CRASH_WINDOW: Duration = Duration::from_secs(180);
/// Rows of the completion list shown at once.
const SUGGEST_ROWS: usize = 10;
/// The best this many matches are listed (typing narrows the rest).
const MAX_SUGGEST_ROWS: usize = 500;

pub(super) struct Server {
    pub key: ServerKey,
    pub name: String,
    pub root: PathBuf,
    pub client: Option<Client>,
    pub caps: Option<Capabilities>,
    /// "Indexing 40%" while the server reports progress.
    pub progress: BTreeMap<String, String>,
}

/// A path open in servers.
struct Synced {
    doc: u64,
    view: WidgetId,
    language: &'static str,
    version: i32,
    servers: Vec<ServerKey>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ReqKind {
    Completion,
    Resolve,
    Hover,
    Definition,
    Symbols,
}

struct PendingReq {
    kind: ReqKind,
    view: WidgetId,
    /// The editor revision when sent (hovers and definitions are dropped
    /// when the text changed since).
    revision: u64,
}

/// An open completion list.
pub(super) struct Suggest {
    view: WidgetId,
    server: ServerKey,
    /// Char index where the typed word starts.
    word_start: usize,
    /// Byte offset of the caret when the list was requested.
    req_caret_byte: usize,
    pub items: Vec<Completion>,
    incomplete: bool,
    /// Indices into `items` matching what was typed, best first, with the
    /// matched label positions.
    pub shown: Vec<(usize, Vec<usize>)>,
    selected: usize,
    /// Item indices already resolved.
    resolved: HashSet<usize>,
    /// The resolve request for the selected item.
    resolving: Option<(u64, usize)>,
    /// Popup x (window coordinates), fixed while the list is open.
    x: f32,
}

/// Tab stops of an inserted snippet, as byte ranges kept by the view.
struct SnippetSession {
    view: WidgetId,
    /// For each remaining stop: its ranges (bytes in the current text).
    stops: Vec<Vec<std::ops::Range<usize>>>,
    revision: u64,
}

#[derive(Default)]
pub(super) struct LspState {
    pub servers: Vec<Server>,
    configs: Vec<ServerConfig>,
    next_key: ServerKey,
    next_req: u64,
    synced: HashMap<PathBuf, Synced>,
    pending: HashMap<u64, PendingReq>,
    /// Latest diagnostics per path and server.
    diagnostics: BTreeMap<PathBuf, Vec<(ServerKey, Encoding, Vec<Diagnostic>)>>,
    /// Problems panel rows (rebuilt on change).
    problem_rows: Vec<ProblemRow>,
    pub output: Vec<String>,
    /// Servers we already said are missing.
    missing: HashSet<String>,
    crashes: HashMap<String, Vec<Instant>>,
    pub suggest: Option<Suggest>,
    snippet: Option<SnippetSession>,
    /// The request id of the latest hover, and where it was asked.
    hover_req: Option<u64>,
    /// The view a hover popup is shown for.
    hover_shown: Option<WidgetId>,
    /// The hover being asked for: view, point, line height, diagnostics
    /// there, char position.
    hover_at: Option<(WidgetId, Point, f32, Vec<String>, usize)>,
    /// Select this LSP range once the document has loaded.
    reveal_on_load: Option<(u64, lsp_types::Range, Encoding)>,
    /// Document symbols for the palette (Go to Symbol): (doc, symbols).
    pub symbols: Option<(u64, Vec<patina_lsp::Symbol>)>,
    symbols_req: Option<u64>,
    /// Widgets.
    pub ids: LspIds,
    /// The user settings as one flat object (for `workspace/configuration`).
    user: Arc<Json>,
    /// Typing that happened last (to tell typing from other edits).
    last_text: Option<(WidgetId, u64, usize)>,
    /// Problems summary for the status bar ("2 errors, 1 warning").
    pub summary: String,
}

#[derive(Default)]
pub(super) struct LspIds {
    pub problems_tree: Option<WidgetId>,
    pub problems_empty: Option<WidgetId>,
    pub output_list: Option<WidgetId>,
    pub suggest_popup: Option<WidgetId>,
    pub suggest_list: Option<WidgetId>,
    pub suggest_doc: Option<WidgetId>,
    pub hover_popup: Option<WidgetId>,
    pub hover_label: Option<WidgetId>,
}

#[derive(Clone, Debug)]
struct ProblemRow {
    path: PathBuf,
    /// `None` for the file row.
    diag: Option<(lsp_types::Range, Encoding)>,
    label: String,
    detail: String,
    depth: usize,
}

struct ProblemModel(Vec<ProblemRow>);

pub(super) fn problems_model() -> impl TreeModel {
    ProblemModel(Vec::new())
}

impl TreeModel for ProblemModel {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn label(&self, row: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.0[row].label)
    }
    fn depth(&self, row: usize) -> usize {
        self.0[row].depth
    }
    fn expandable(&self, row: usize) -> bool {
        self.0[row].depth == 0
    }
    fn expanded(&self, _row: usize) -> bool {
        true
    }
    fn detail(&self, row: usize) -> Option<Cow<'_, str>> {
        let d = &self.0[row].detail;
        (!d.is_empty()).then_some(Cow::Borrowed(d.as_str()))
    }
}

pub(super) struct Lines2(pub Vec<String>);

impl ListModel for Lines2 {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn label(&self, i: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.0[i])
    }
}

struct SuggestRows(Vec<(String, String, Vec<usize>)>);

impl ListModel for SuggestRows {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn label(&self, i: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.0[i].0)
    }
    fn detail(&self, i: usize) -> Option<Cow<'_, str>> {
        let d = &self.0[i].1;
        (!d.is_empty()).then_some(Cow::Borrowed(d.as_str()))
    }
    fn highlights(&self, i: usize) -> &[usize] {
        &self.0[i].2
    }
}

fn severity_word(s: &Severity) -> &'static str {
    match s {
        Severity::Error => "Error",
        Severity::Warning => "Warning",
        Severity::Information => "Info",
        Severity::Hint => "Hint",
    }
}

fn marker_severity(s: &Severity) -> MarkerSeverity {
    match s {
        Severity::Error => MarkerSeverity::Error,
        Severity::Warning => MarkerSeverity::Warning,
        Severity::Information => MarkerSeverity::Info,
        Severity::Hint => MarkerSeverity::Hint,
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn kind_name(k: Option<lsp_types::CompletionItemKind>) -> &'static str {
    use lsp_types::CompletionItemKind as K;
    match k {
        Some(K::METHOD) => "method",
        Some(K::FUNCTION) => "function",
        Some(K::CONSTRUCTOR) => "constructor",
        Some(K::FIELD) => "field",
        Some(K::VARIABLE) => "variable",
        Some(K::CLASS) => "class",
        Some(K::INTERFACE) => "interface",
        Some(K::MODULE) => "module",
        Some(K::PROPERTY) => "property",
        Some(K::ENUM) => "enum",
        Some(K::KEYWORD) => "keyword",
        Some(K::SNIPPET) => "snippet",
        Some(K::ENUM_MEMBER) => "variant",
        Some(K::CONSTANT) => "constant",
        Some(K::STRUCT) => "struct",
        Some(K::TYPE_PARAMETER) => "type parameter",
        _ => "",
    }
}

pub(super) fn symbol_kind_name(k: lsp_types::SymbolKind) -> &'static str {
    use lsp_types::SymbolKind as K;
    match k {
        K::FILE => "file",
        K::MODULE => "module",
        K::NAMESPACE => "namespace",
        K::CLASS => "class",
        K::METHOD => "method",
        K::PROPERTY => "property",
        K::FIELD => "field",
        K::CONSTRUCTOR => "constructor",
        K::ENUM => "enum",
        K::INTERFACE => "interface",
        K::FUNCTION => "function",
        K::VARIABLE => "variable",
        K::CONSTANT => "constant",
        K::STRUCT => "struct",
        K::ENUM_MEMBER => "variant",
        K::TYPE_PARAMETER => "type parameter",
        K::OBJECT => "object",
        _ => "symbol",
    }
}

impl LspState {
    pub(super) fn has_suggest(&self) -> bool {
        self.suggest.as_ref().is_some_and(|s| !s.shown.is_empty())
    }

    pub(super) fn in_snippet(&self) -> bool {
        self.snippet.is_some()
    }

    fn server(&self, key: ServerKey) -> Option<&Server> {
        self.servers.iter().find(|s| s.key == key)
    }

    fn server_mut(&mut self, key: ServerKey) -> Option<&mut Server> {
        self.servers.iter_mut().find(|s| s.key == key)
    }

    fn log(&mut self, line: impl Into<String>) {
        let line = line.into();
        for l in line.lines() {
            self.output.push(l.to_owned());
        }
        if self.output.len() > MAX_OUTPUT_LINES {
            let cut = self.output.len() - MAX_OUTPUT_LINES;
            self.output.drain(..cut);
        }
    }

    /// The first ready server for `path` with a capability.
    fn server_for(&self, path: &Path, cap: impl Fn(&Capabilities) -> bool) -> Option<ServerKey> {
        let s = self.synced.get(path)?;
        s.servers.iter().copied().find(|k| {
            self.server(*k)
                .and_then(|s| s.caps.as_ref())
                .is_some_and(&cap)
        })
    }
}

impl Shell {
    // ----- setup and settings -------------------------------------------------

    pub(super) fn lsp_apply_settings(&mut self) {
        let (configs, problems) =
            patina_lsp::config::servers(self.settings.get("patina.lsp.servers"));
        for p in problems {
            self.problems.push(p);
        }
        self.lsp.configs = configs;
        let user = Arc::new(Json::Object(self.settings.merged()));
        if *user != *self.lsp.user {
            self.lsp.user = user.clone();
            for s in &self.lsp.servers {
                if let Some(c) = &s.client {
                    c.set_settings(user.clone());
                }
            }
        }
    }

    fn lsp_enabled(&self) -> bool {
        !self.config.no_lsp
            && self
                .settings
                .get("patina.lsp.enabled")
                .and_then(Json::as_bool)
                .unwrap_or(true)
    }

    fn lsp_sink(&self) -> patina_lsp::Sink {
        match self.proxy.clone() {
            Some(p) => Arc::new(move |e| {
                p(ShellMsg::Lsp(Box::new(e)));
            }),
            None => Arc::new(|_| {}),
        }
    }

    /// The server for `cfg` in `root`, started if needed. `None` when it
    /// cannot run (missing, crashed too often).
    fn lsp_server(&mut self, ui: &mut Ui, cfg: &ServerConfig, root: &Path) -> Option<ServerKey> {
        if let Some(s) = self
            .lsp
            .servers
            .iter()
            .find(|s| s.name == cfg.name && s.root == root)
        {
            return s.client.as_ref().map(|_| s.key);
        }
        let program = cfg.command.first()?;
        let Some(found) = patina_lsp::config::find_program(program) else {
            if self.lsp.missing.insert(cfg.name.clone()) {
                let msg = format!(
                    "{program} was not found on PATH: install it, or set \"patina.lsp.servers\": {{\"{}\": {{\"command\": [\"/path/to/{program}\"]}}}} (or \"enabled\": false). Patina does not download language servers.",
                    cfg.name
                );
                self.lsp.log(msg.clone());
                self.set_message(
                    ui,
                    format!("Language server {program} not found (see Output)"),
                );
            }
            return None;
        };
        let key = self.lsp.next_key;
        self.lsp.next_key += 1;
        let mut cfg2 = cfg.clone();
        cfg2.command[0] = found.to_string_lossy().into_owned();
        self.lsp.log(format!(
            "Starting {} ({}) in {}",
            cfg.name,
            cfg2.command.join(" "),
            root.display()
        ));
        let sink = self.lsp_sink();
        let client = match Client::start(key, &cfg2, root, self.lsp.user.clone(), sink) {
            Ok(c) => Some(c),
            Err(e) => {
                let msg = format!("Cannot start {}: {e}", cfg.name);
                self.lsp.log(msg.clone());
                self.set_message(ui, msg);
                None
            }
        };
        let ok = client.is_some();
        self.lsp.servers.push(Server {
            key,
            name: cfg.name.clone(),
            root: root.to_path_buf(),
            client,
            caps: None,
            progress: BTreeMap::new(),
        });
        ok.then_some(key)
    }

    // ----- documents ----------------------------------------------------------

    /// Brings the set of synced documents up to date with the open ones
    /// (opens, closes, language changes, renames). Cheap; called after
    /// anything that changes documents.
    pub(super) fn lsp_reconcile(&mut self, ui: &mut Ui) {
        let enabled = self.lsp_enabled();
        // path -> (doc, view, language); the first copy owns the path.
        let mut want: HashMap<PathBuf, (u64, WidgetId, &'static str)> = HashMap::new();
        if enabled {
            for d in self.groups.iter().flat_map(|g| &g.docs) {
                let (Some(p), false) = (&d.path, d.loading) else {
                    continue;
                };
                let Some(v) = ui.widget::<EditorView>(d.view) else {
                    continue;
                };
                let lang = v.language().id;
                if lang == "plaintext" {
                    continue;
                }
                want.entry(p.clone()).or_insert((d.id, d.view, lang));
            }
        }
        // Close what is gone or changed.
        let stale: Vec<PathBuf> = self
            .lsp
            .synced
            .iter()
            .filter(|(p, s)| {
                want.get(*p)
                    .is_none_or(|w| w.0 != s.doc || w.2 != s.language || w.1 != s.view)
            })
            .map(|(p, _)| p.clone())
            .collect();
        for p in stale {
            if let Some(s) = self.lsp.synced.remove(&p) {
                for k in &s.servers {
                    if let Some(c) = self.lsp.server(*k).and_then(|s| s.client.as_ref()) {
                        c.close(p.clone());
                    }
                }
                if ui.widget::<EditorView>(s.view).is_some() {
                    ui.update_paint::<EditorView, _>(s.view, |v| v.track_edits(false));
                }
                if self.lsp.suggest.as_ref().is_some_and(|x| x.view == s.view) {
                    self.lsp_hide_suggest(ui);
                }
            }
        }
        // Open what is new.
        let folder = self.config.folder.clone();
        for (path, (doc, view, lang)) in want {
            if self.lsp.synced.contains_key(&path) {
                continue;
            }
            let cfgs: Vec<ServerConfig> = self
                .lsp
                .configs
                .iter()
                .filter(|c| c.enabled && c.languages.iter().any(|l| l == lang))
                .cloned()
                .collect();
            let mut servers = Vec::new();
            for cfg in &cfgs {
                let root =
                    patina_lsp::config::root_for(&path, folder.as_deref(), &cfg.root_markers);
                if let Some(k) = self.lsp_server(ui, cfg, &root) {
                    servers.push(k);
                }
            }
            if servers.is_empty() {
                continue;
            }
            let mut rope = None;
            ui.update_paint::<EditorView, _>(view, |v| {
                v.track_edits(true);
                v.take_sync_edits();
                rope = Some(v.editor().buffer().rope().clone());
            });
            let Some(rope) = rope else { continue };
            for k in &servers {
                if let Some(c) = self.lsp.server(*k).and_then(|s| s.client.as_ref()) {
                    c.open(path.clone(), lang, 1, rope.clone());
                }
            }
            self.lsp.synced.insert(
                path.clone(),
                Synced {
                    doc,
                    view,
                    language: lang,
                    version: 1,
                    servers,
                },
            );
            self.lsp_show_markers(ui, &path);
        }
    }

    /// Sends the view's edits since the last sync (cheap when there are
    /// none). Call before every request.
    pub(super) fn lsp_flush(&mut self, ui: &mut Ui, view: WidgetId) {
        let Some((path, s)) = self.lsp.synced.iter_mut().find(|(_, s)| s.view == view) else {
            return;
        };
        let mut out = None;
        ui.update_paint::<EditorView, _>(view, |v| {
            let edits = v.take_sync_edits();
            if edits != TextEdits::None {
                out = Some((edits, v.editor().buffer().rope().clone()));
            }
        });
        let Some((edits, rope)) = out else {
            return;
        };
        s.version += 1;
        let (version, path, servers) = (s.version, path.clone(), s.servers.clone());
        for k in servers {
            if let Some(c) = self.lsp.server(k).and_then(|s| s.client.as_ref()) {
                c.change(path.clone(), version, rope.clone(), edits.clone());
            }
        }
    }

    pub(super) fn lsp_flush_all(&mut self, ui: &mut Ui) {
        let views: Vec<WidgetId> = self.lsp.synced.values().map(|s| s.view).collect();
        for v in views {
            self.lsp_flush(ui, v);
        }
    }

    pub(super) fn lsp_saved(&mut self, path: &Path) {
        if let Some(s) = self.lsp.synced.get(path) {
            for k in &s.servers {
                if let Some(c) = self.lsp.server(*k).and_then(|s| s.client.as_ref()) {
                    c.save(path.to_path_buf());
                }
            }
        }
    }

    /// Text or caret changed in an editor.
    pub(super) fn lsp_after_change(&mut self, ui: &mut Ui, view: WidgetId, text_changed: bool) {
        self.lsp_flush(ui, view);
        if self.lsp.hover_shown.is_some() {
            self.lsp_hide_hover(ui);
        }
        let Some(v) = ui.widget::<EditorView>(view) else {
            return;
        };
        let rev = v.editor().revision();
        let sels = v.editor().selections();
        let caret = v.editor().primary().head;
        let single = sels.len() == 1 && sels.iter().all(|s| s.is_empty());
        // Without an earlier position for this view, assume typing.
        let prev = match self.lsp.last_text.replace((view, rev, caret)) {
            Some(p) if p.0 == view => Some(p),
            _ if caret > 0 => Some((view, rev, caret - 1)),
            _ => None,
        };
        if let Some(sn) = &self.lsp.snippet
            && (sn.view != view || !single && sels.len() == 1)
        {
            self.lsp.snippet = None;
        }
        if !single {
            self.lsp_hide_suggest(ui);
            return;
        }
        let b = v.editor().buffer().rope().clone();
        let before = (caret > 0).then(|| b.char(caret - 1));
        // Typed one char forward (not a paste, not a jump)?
        // Typed forward a little (not a paste, not a jump)? Events can
        // arrive in bursts, so allow a few chars.
        let typed_from = prev
            .filter(|&(pv, _, pc)| text_changed && pv == view && pc < caret && caret - pc <= 8)
            .map(|p| p.2);
        let typed = typed_from.is_some() && before.is_some();
        let deleted = text_changed && prev.is_some_and(|(pv, _, pc)| pv == view && pc == caret + 1);
        let Some(path) = self.doc_path_of_view(view) else {
            return;
        };
        if let Some(s) = &self.lsp.suggest {
            if s.view != view || caret < s.word_start || !(typed || deleted) && text_changed {
                self.lsp_hide_suggest(ui);
            } else if !text_changed {
                // Caret moved inside the word: keep, else close.
                let word_ok = (s.word_start..=caret).all(|i| i == caret || is_word_char(b.char(i)));
                if !word_ok {
                    self.lsp_hide_suggest(ui);
                }
                return;
            }
        }
        if !text_changed {
            return;
        }
        let Some(c) = before else {
            self.lsp_hide_suggest(ui);
            return;
        };
        let triggers = self
            .lsp
            .server_for(&path, |c| c.completion)
            .and_then(|k| self.lsp.server(k))
            .and_then(|s| s.caps.as_ref())
            .map(|c| c.completion_triggers.clone())
            .unwrap_or_default();
        let is_trigger = triggers.iter().any(|t| t.ends_with(c));
        if self.lsp.suggest.is_some() {
            if typed && !is_word_char(c) {
                self.lsp_hide_suggest(ui);
            } else {
                let incomplete = self.lsp.suggest.as_ref().is_some_and(|s| s.incomplete);
                if incomplete && typed {
                    self.lsp_request_completion(ui, view, CompletionTrigger::Incomplete);
                } else {
                    self.lsp_filter_suggest(ui);
                }
                return;
            }
        }
        if typed && is_trigger && self.settings_bool_or("editor.suggestOnTriggerCharacters", true) {
            self.lsp_request_completion(ui, view, CompletionTrigger::Character(c));
        } else if typed && is_word_char(c) && self.quick_suggestions() {
            // Once per word: the open list is filtered locally after that.
            let pending = self
                .lsp
                .pending
                .values()
                .any(|p| p.kind == ReqKind::Completion && p.view == view);
            if !pending {
                self.lsp_request_completion(ui, view, CompletionTrigger::Invoked);
            }
        }
    }

    fn settings_bool_or(&self, key: &str, default: bool) -> bool {
        self.settings
            .get(key)
            .and_then(Json::as_bool)
            .unwrap_or(default)
    }

    /// `editor.quickSuggestions` (bool, or VS Code's object; `other`).
    fn quick_suggestions(&self) -> bool {
        match self.settings.get("editor.quickSuggestions") {
            Some(Json::Bool(b)) => *b,
            Some(Json::Object(o)) => match o.get("other") {
                Some(Json::Bool(b)) => *b,
                Some(Json::String(s)) => s == "on",
                _ => true,
            },
            _ => true,
        }
    }

    fn doc_path_of_view(&self, view: WidgetId) -> Option<PathBuf> {
        self.lsp
            .synced
            .iter()
            .find(|(_, s)| s.view == view)
            .map(|(p, _)| p.clone())
    }

    fn new_req(&mut self, kind: ReqKind, view: WidgetId, revision: u64) -> u64 {
        self.lsp.next_req += 1;
        let id = self.lsp.next_req;
        self.lsp.pending.insert(
            id,
            PendingReq {
                kind,
                view,
                revision,
            },
        );
        id
    }

    /// (path, caret char, caret byte, revision) of the view, after a flush.
    fn caret_of(&mut self, ui: &mut Ui, view: WidgetId) -> Option<(PathBuf, usize, usize, u64)> {
        self.lsp_flush(ui, view);
        let path = self.doc_path_of_view(view)?;
        let v = ui.widget::<EditorView>(view)?;
        let caret = v.editor().primary().head;
        let byte = v.editor().buffer().rope().char_to_byte(caret);
        Some((path, caret, byte, v.editor().revision()))
    }

    fn send(&self, server: ServerKey, id: u64, req: Request) {
        if let Some(c) = self.lsp.server(server).and_then(|s| s.client.as_ref()) {
            c.request(id, req);
        }
    }

    fn cancel(&mut self, server: Option<ServerKey>, id: u64) {
        self.lsp.pending.remove(&id);
        if let Some(c) = server
            .and_then(|k| self.lsp.server(k))
            .and_then(|s| s.client.as_ref())
        {
            c.cancel(id);
        }
    }

    // ----- completion ---------------------------------------------------------

    pub(super) fn lsp_request_completion(
        &mut self,
        ui: &mut Ui,
        view: WidgetId,
        trigger: CompletionTrigger,
    ) {
        let Some((path, caret, byte, rev)) = self.caret_of(ui, view) else {
            if matches!(trigger, CompletionTrigger::Invoked) {
                self.set_message(ui, "No language server provides completions here");
            }
            return;
        };
        let Some(server) = self.lsp.server_for(&path, |c| c.completion) else {
            if matches!(trigger, CompletionTrigger::Invoked) {
                self.set_message(ui, "No language server provides completions here (yet)");
            }
            return;
        };
        // Cancel an older completion request still running.
        let old: Vec<u64> = self
            .lsp
            .pending
            .iter()
            .filter(|(_, p)| p.kind == ReqKind::Completion)
            .map(|(id, _)| *id)
            .collect();
        for id in old {
            self.cancel(Some(server), id);
        }
        let id = self.new_req(ReqKind::Completion, view, rev);
        let _ = caret;
        self.send(
            server,
            id,
            Request::Completion {
                path,
                byte,
                trigger,
            },
        );
    }

    fn lsp_completion_reply(
        &mut self,
        ui: &mut Ui,
        server: ServerKey,
        view: WidgetId,
        items: Vec<Completion>,
        incomplete: bool,
    ) {
        let Some(v) = ui.widget::<EditorView>(view) else {
            return;
        };
        if ui.focused() != Some(view) {
            return;
        }
        let b = v.editor().buffer().rope();
        let caret = v.editor().primary().head;
        let start = word_start(b, caret);
        let caret_byte = b.char_to_byte(caret);
        let lh = v.line_height();
        let cw = v.char_width();
        let x = v
            .caret_rect()
            .map(|r| r.x - (caret - start) as f32 * cw)
            .unwrap_or(0.0);
        let _ = lh;
        // A re-request for an incomplete list keeps the word start.
        let word_start = self
            .lsp
            .suggest
            .as_ref()
            .filter(|s| s.view == view)
            .map_or(start, |s| s.word_start.min(start));
        let req_caret_byte = self
            .lsp
            .suggest
            .as_ref()
            .filter(|s| s.view == view)
            .map_or(caret_byte, |s| s.req_caret_byte);
        let keep_x = self
            .lsp
            .suggest
            .as_ref()
            .filter(|s| s.view == view)
            .map(|s| s.x);
        // Items whose edits refer to the request time keep their ranges
        // relative to `req_caret_byte`; a fresh list starts here.
        let req_caret_byte = if keep_x.is_some() {
            req_caret_byte
        } else {
            caret_byte
        };
        self.lsp.suggest = Some(Suggest {
            view,
            server,
            word_start,
            req_caret_byte,
            items,
            incomplete,
            shown: Vec::new(),
            selected: 0,
            resolved: HashSet::new(),
            resolving: None,
            x: keep_x.unwrap_or(x),
        });
        if keep_x.is_none() {
            // The re-request after typing on an incomplete list measures
            // edits from the original caret, so this is a new list.
            if let Some(s) = self.lsp.suggest.as_mut() {
                s.req_caret_byte = caret_byte;
            }
        }
        self.lsp_filter_suggest(ui);
    }

    /// Filters the open list by the word typed so far and shows it.
    fn lsp_filter_suggest(&mut self, ui: &mut Ui) {
        let Some(s) = self.lsp.suggest.as_mut() else {
            return;
        };
        let Some(v) = ui.widget::<EditorView>(s.view) else {
            return;
        };
        let b = v.editor().buffer();
        let caret = v.editor().primary().head;
        if caret < s.word_start {
            self.lsp_hide_suggest(ui);
            return;
        }
        let typed: String = b.rope().slice(s.word_start..caret).to_string();
        let mut scorer = patina_workspace::fuzzy::Scorer::default();
        scorer.set_query(&typed);
        // Score once per item; match positions only for the rows kept.
        let mut shown: Vec<(i32, usize)> = Vec::new();
        for (i, it) in s.items.iter().enumerate() {
            if let Some(score) = scorer.score(&it.filter_text, None) {
                shown.push((score, i));
            }
        }
        let items = &s.items;
        let cmp = |a: &(i32, usize), b: &(i32, usize)| {
            b.0.cmp(&a.0)
                .then_with(|| items[a.1].sort_text.cmp(&items[b.1].sort_text))
                .then_with(|| items[a.1].label.cmp(&items[b.1].label))
        };
        if shown.len() > MAX_SUGGEST_ROWS {
            shown.select_nth_unstable_by(MAX_SUGGEST_ROWS - 1, cmp);
            shown.truncate(MAX_SUGGEST_ROWS);
        }
        shown.sort_by(cmp);
        let shown: Vec<(i32, usize, Vec<usize>)> = shown
            .into_iter()
            .map(|(sc, i)| {
                let mut pos = Vec::new();
                scorer.score(&items[i].label, Some(&mut pos));
                (sc, i, pos)
            })
            .collect();
        // A lone exact match of what was typed is not worth a list.
        let exact_only = shown.len() == 1 && items[shown[0].1].label == typed && !typed.is_empty();
        s.shown = shown.into_iter().map(|(_, i, p)| (i, p)).collect();
        s.selected = s
            .shown
            .iter()
            .position(|(i, _)| items[*i].preselect)
            .filter(|_| typed.is_empty())
            .unwrap_or(0);
        if s.shown.is_empty() || exact_only {
            self.lsp_hide_suggest_popup(ui);
            if s_is_complete_and_empty(&self.lsp) {
                self.lsp.suggest = None;
            }
            return;
        }
        self.lsp_show_suggest(ui);
    }

    fn lsp_show_suggest(&mut self, ui: &mut Ui) {
        let (Some(popup), Some(list)) = (self.lsp.ids.suggest_popup, self.lsp.ids.suggest_list)
        else {
            return;
        };
        let Some(s) = &self.lsp.suggest else { return };
        let Some(v) = ui.widget::<EditorView>(s.view) else {
            return;
        };
        // Not painted yet (tests): place it at the top left.
        let caret =
            v.caret_rect()
                .unwrap_or(patina_ui::geom::Rect::new(s.x, 0.0, 1.0, v.line_height()));
        let rows: Vec<(String, String, Vec<usize>)> = s
            .shown
            .iter()
            .map(|(i, pos)| {
                let it = &s.items[*i];
                let mut detail = it
                    .label_detail
                    .clone()
                    .or_else(|| it.detail.clone())
                    .unwrap_or_default();
                if detail.is_empty() {
                    detail = kind_name(it.kind).to_owned();
                }
                let detail: String = detail
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(60)
                    .collect();
                (it.label.clone(), detail, pos.clone())
            })
            .collect();
        let n = rows.len();
        let sel = s.selected;
        let anchor = Anchor::Line {
            x: s.x,
            top: caret.y,
            bottom: caret.y + caret.h,
            prefer_above: false,
        };
        let row_h = ui.theme().type_scale.body.line_height + ui.theme().spacing.xs;
        let h = n.min(SUGGEST_ROWS) as f32 * row_h;
        ui.update::<VirtualList, _>(list, |l| {
            l.set_model(SuggestRows(rows));
            l.select(sel);
            l.style_mut().size.height = patina_ui::taffy::Dimension::length(h);
        });
        ui.update::<patina_ui::widgets::Popup, _>(popup, |p| p.set_anchor(anchor));
        ui.set_hidden(popup, false);
        ui.request_layout(popup);
        self.lsp_suggest_selected(ui);
    }

    /// Shows the selected item's documentation and resolves it.
    fn lsp_suggest_selected(&mut self, ui: &mut Ui) {
        let Some(s) = &self.lsp.suggest else { return };
        let Some(&(i, _)) = s.shown.get(s.selected) else {
            return;
        };
        let it = &s.items[i];
        let mut doc = String::new();
        if let Some(d) = &it.detail {
            doc.push_str(d.trim());
        }
        if let Some(d) = &it.documentation {
            if !doc.is_empty() {
                doc.push_str("\n\n");
            }
            let d: String = d.lines().take(12).collect::<Vec<_>>().join("\n");
            doc.push_str(&d);
        }
        if let Some(l) = self.lsp.ids.suggest_doc {
            ui.update::<patina_ui::widgets::Label, _>(l, |lb| lb.set_text(doc.clone()));
            ui.set_hidden(l, doc.is_empty());
        }
        let needs_resolve = !s.resolved.contains(&i)
            && s.resolving.is_none_or(|(_, ri)| ri != i)
            && self
                .lsp
                .server(s.server)
                .and_then(|x| x.caps.as_ref())
                .is_some_and(|c| c.completion_resolve);
        if needs_resolve {
            let (server, view, item) = (s.server, s.view, Box::new(it.clone()));
            if let Some((old, _)) = self.lsp.suggest.as_ref().and_then(|s| s.resolving) {
                self.cancel(Some(server), old);
            }
            let Some(path) = self.doc_path_of_view(view) else {
                return;
            };
            let rev = ui
                .widget::<EditorView>(view)
                .map_or(0, |v| v.editor().revision());
            let id = self.new_req(ReqKind::Resolve, view, rev);
            if let Some(s) = self.lsp.suggest.as_mut() {
                s.resolving = Some((id, i));
            }
            self.send(server, id, Request::ResolveCompletion { path, item });
        }
    }

    fn lsp_hide_suggest_popup(&mut self, ui: &mut Ui) {
        if let Some(p) = self.lsp.ids.suggest_popup
            && !ui.is_hidden(p)
        {
            ui.set_hidden(p, true);
        }
    }

    pub(super) fn lsp_hide_suggest(&mut self, ui: &mut Ui) {
        self.lsp_hide_suggest_popup(ui);
        if let Some(s) = self.lsp.suggest.take()
            && let Some((id, _)) = s.resolving
        {
            self.cancel(Some(s.server), id);
        }
    }

    pub(super) fn lsp_suggest_move(&mut self, ui: &mut Ui, delta: isize) {
        let Some(s) = self.lsp.suggest.as_mut() else {
            return;
        };
        let n = s.shown.len() as isize;
        if n == 0 {
            return;
        }
        let next = s.selected as isize + delta;
        // Single steps wrap; pages clamp.
        s.selected = if delta.abs() == 1 {
            next.rem_euclid(n) as usize
        } else {
            next.clamp(0, n - 1) as usize
        };
        let sel = s.selected;
        if let Some(l) = self.lsp.ids.suggest_list {
            ui.update::<VirtualList, _>(l, |l| {
                l.select(sel);
            });
        }
        self.lsp_suggest_selected(ui);
    }

    /// Inserts the selected (or `index`) item.
    pub(super) fn lsp_accept_suggest(&mut self, ui: &mut Ui, index: Option<usize>) {
        let Some(mut s) = self.lsp.suggest.take() else {
            return;
        };
        self.lsp_hide_suggest_popup(ui);
        if let Some(i) = index {
            s.selected = i;
        }
        let Some(&(idx, _)) = s.shown.get(s.selected) else {
            return;
        };
        let item = s.items[idx].clone();
        let view = s.view;
        let replace_mode = self.settings.str("editor.suggest.insertMode") == "replace";
        let mut snippet_stops = None;
        let mut applied = false;
        ui.update::<EditorView, _>(view, |v| {
            let rope = v.editor().buffer().rope().clone();
            let caret = v.editor().primary().head;
            let caret_byte = rope.char_to_byte(caret);
            let len = rope.len_bytes();
            let typed = caret_byte.saturating_sub(s.req_caret_byte);
            let (range, text) = match &item.edit {
                Some(e) => {
                    let r = if replace_mode { &e.replace } else { &e.insert };
                    // Extend over what was typed since the request.
                    let end = if r.end >= s.req_caret_byte {
                        r.end + typed
                    } else {
                        r.end
                    };
                    (
                        r.start.min(len)..end.min(len).max(r.start.min(len)),
                        e.text.clone(),
                    )
                }
                None => {
                    let a = rope.char_to_byte(s.word_start.min(caret));
                    (a..caret_byte, item.insert_text.clone())
                }
            };
            let (text, stops) = if item.snippet {
                let sn = patina_lsp::snippet::parse(&text);
                (sn.text, Some(sn.stops))
            } else {
                (text, None)
            };
            let to_char = |b: usize| rope.byte_to_char(b.min(len));
            let mut changes = vec![Change::new(to_char(range.start)..to_char(range.end), &text)];
            // Additional edits that do not overlap the main one.
            for (r, t) in &item.additional_edits {
                if r.end <= range.start || r.start >= range.end {
                    changes.push(Change::new(to_char(r.start)..to_char(r.end), t.clone()));
                }
            }
            // Where the inserted text starts after the edits before it.
            let start_byte = range.start as isize
                + item
                    .additional_edits
                    .iter()
                    .filter(|(r, _)| r.end <= range.start)
                    .map(|(r, t)| t.len() as isize - r.len() as isize)
                    .sum::<isize>();
            let start_byte = start_byte.max(0) as usize;
            v.editor_mut().break_undo_group();
            v.editor_mut().edit(changes);
            v.editor_mut().break_undo_group();
            let rope2 = v.editor().buffer().rope().clone();
            let len2 = rope2.len_bytes();
            match stops {
                Some(stops) => {
                    let abs: Vec<Vec<std::ops::Range<usize>>> = stops
                        .into_iter()
                        .map(|rs| {
                            rs.into_iter()
                                .map(|r| {
                                    (start_byte + r.start).min(len2)..(start_byte + r.end).min(len2)
                                })
                                .collect()
                        })
                        .collect();
                    let first: Vec<std::ops::Range<usize>> = abs[0]
                        .iter()
                        .map(|r| rope2.byte_to_char(r.start)..rope2.byte_to_char(r.end))
                        .collect();
                    v.editor_mut().select_ranges(&first);
                    if abs.len() > 1 {
                        snippet_stops = Some(abs[1..].to_vec());
                    }
                }
                None => {
                    let end = rope2.byte_to_char((start_byte + text.len()).min(len2));
                    v.editor_mut().set_caret(end);
                }
            }
            v.request_reveal();
            applied = true;
        });
        if !applied {
            return;
        }
        ui.request_paint(view);
        let rev = ui
            .widget::<EditorView>(view)
            .map_or(0, |v| v.editor().revision());
        self.lsp.last_text = None;
        if let Some(stops) = snippet_stops {
            ui.update_paint::<EditorView, _>(view, |v| {
                v.set_tracked(stops.iter().flatten().cloned().collect());
            });
            self.lsp.snippet = Some(SnippetSession {
                view,
                stops,
                revision: rev,
            });
        }
        self.after_change(ui, view);
        // Resolve after the fact for edits only the resolved item has
        // (auto-imports).
        let caps_resolve = self
            .lsp
            .server(s.server)
            .and_then(|x| x.caps.as_ref())
            .is_some_and(|c| c.completion_resolve);
        if caps_resolve && !s.resolved.contains(&idx) && item.additional_edits.is_empty() {
            self.lsp_flush(ui, view);
            if let Some(path) = self.doc_path_of_view(view) {
                let id = self.new_req(ReqKind::Resolve, view, u64::MAX);
                self.send(
                    s.server,
                    id,
                    Request::ResolveCompletion {
                        path,
                        item: Box::new(item),
                    },
                );
            }
        }
    }

    fn lsp_resolved(&mut self, ui: &mut Ui, id: u64, pending: &PendingReq, item: Completion) {
        if pending.revision == u64::MAX {
            // Accepted before resolving: apply its extra edits now.
            if item.additional_edits.is_empty() {
                return;
            }
            let view = pending.view;
            ui.update::<EditorView, _>(view, |v| {
                let rope = v.editor().buffer().rope().clone();
                let len = rope.len_bytes();
                let to_char = |b: usize| rope.byte_to_char(b.min(len));
                let changes = item
                    .additional_edits
                    .iter()
                    .map(|(r, t)| Change::new(to_char(r.start)..to_char(r.end), t.clone()))
                    .collect();
                let sels = v.editor().selections().clone();
                v.editor_mut().edit(changes);
                // Keep the caret where the user is (after the import).
                let _ = sels;
            });
            ui.request_paint(view);
            self.after_change(ui, view);
            return;
        }
        let Some(s) = self.lsp.suggest.as_mut() else {
            return;
        };
        let Some((rid, i)) = s.resolving else { return };
        if rid != id {
            return;
        }
        s.resolving = None;
        s.resolved.insert(i);
        let it = &mut s.items[i];
        if item.documentation.is_some() {
            it.documentation = item.documentation;
        }
        if item.detail.is_some() {
            it.detail = item.detail;
        }
        if !item.additional_edits.is_empty() {
            it.additional_edits = item.additional_edits;
        }
        if s.shown.get(s.selected).is_some_and(|(x, _)| *x == i) {
            self.lsp_suggest_selected(ui);
        }
    }

    /// Tab in a snippet: select the next tab stop.
    pub(super) fn lsp_next_snippet_stop(&mut self, ui: &mut Ui) -> bool {
        let Some(sn) = self.lsp.snippet.as_mut() else {
            return false;
        };
        let view = sn.view;
        let Some(tracked) = ui.widget::<EditorView>(view).map(|v| v.tracked().to_vec()) else {
            self.lsp.snippet = None;
            return false;
        };
        // `tracked` holds the remaining stops' ranges in order.
        let first_len = sn.stops.first().map_or(0, Vec::len);
        let current: Vec<std::ops::Range<usize>> =
            tracked.iter().take(first_len).cloned().collect();
        sn.stops.remove(0);
        let rest: Vec<std::ops::Range<usize>> = tracked.into_iter().skip(first_len).collect();
        let done = sn.stops.is_empty();
        ui.update::<EditorView, _>(view, |v| {
            let rope = v.editor().buffer().rope().clone();
            let len = rope.len_bytes();
            let ranges: Vec<std::ops::Range<usize>> = current
                .iter()
                .map(|r| rope.byte_to_char(r.start.min(len))..rope.byte_to_char(r.end.min(len)))
                .collect();
            v.editor_mut().select_ranges(&ranges);
            v.set_tracked(rest.clone());
            v.request_reveal();
        });
        if done {
            self.lsp.snippet = None;
        } else if let Some(sn) = self.lsp.snippet.as_mut() {
            sn.revision = ui
                .widget::<EditorView>(view)
                .map_or(0, |v| v.editor().revision());
        }
        ui.request_paint(view);
        true
    }

    pub(super) fn lsp_leave_snippet(&mut self, ui: &mut Ui) {
        if let Some(sn) = self.lsp.snippet.take()
            && ui.widget::<EditorView>(sn.view).is_some()
        {
            ui.update_paint::<EditorView, _>(sn.view, |v| v.set_tracked(Vec::new()));
        }
    }

    // ----- hover --------------------------------------------------------------

    /// Hover at char `pos` of `view`; `at` is where to show it.
    pub(super) fn lsp_hover(&mut self, ui: &mut Ui, view: WidgetId, pos: usize, at: Point) {
        self.lsp_flush(ui, view);
        let Some(path) = self.doc_path_of_view(view) else {
            return;
        };
        let Some(v) = ui.widget::<EditorView>(view) else {
            return;
        };
        let rope = v.editor().buffer().rope().clone();
        let byte = rope.char_to_byte(pos.min(rope.len_chars()));
        let rev = v.editor().revision();
        let lh = v.line_height();
        // Diagnostics under the position.
        let diag_text: Vec<String> = v
            .markers()
            .iter()
            .enumerate()
            .filter(|(_, m)| m.bytes.start <= byte && byte <= m.bytes.end.max(m.bytes.start + 1))
            .filter_map(|(_, m)| {
                let ds = self.lsp.diagnostics.get(&path)?;
                ds.iter()
                    .flat_map(|(_, _, d)| d)
                    .find(|d| {
                        d.bytes.as_ref() == Some(&m.bytes) || {
                            d.bytes
                                .as_ref()
                                .is_some_and(|b| b.start <= byte && byte <= b.end)
                        }
                    })
                    .map(|d| {
                        let src = match (&d.source, &d.code) {
                            (Some(s), Some(c)) => format!(" {s}({c})"),
                            (Some(s), None) => format!(" {s}"),
                            (None, Some(c)) => format!(" ({c})"),
                            _ => String::new(),
                        };
                        format!("{}{}", d.message, src)
                    })
            })
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        self.lsp.hover_at = Some((view, at, lh, diag_text, pos));
        if let Some(server) = self.lsp.server_for(&path, |c| c.hover) {
            if let Some(old) = self.lsp.hover_req.take() {
                self.cancel(Some(server), old);
            }
            let id = self.new_req(ReqKind::Hover, view, rev);
            self.lsp.hover_req = Some(id);
            self.send(server, id, Request::Hover { path, byte });
        } else {
            self.lsp_show_hover(ui, None);
        }
    }

    fn lsp_show_hover(
        &mut self,
        ui: &mut Ui,
        reply: Option<(String, Option<std::ops::Range<usize>>)>,
    ) {
        let Some((view, at, lh, diags, pos)) = self.lsp.hover_at.clone() else {
            return;
        };
        let mut text = diags.join("\n");
        let mut range = pos..pos + 1;
        if let Some((h, r)) = reply {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            let h: String = h.lines().take(30).collect::<Vec<_>>().join("\n");
            text.push_str(&h);
            if let (Some(r), Some(v)) = (r, ui.widget::<EditorView>(view)) {
                let rope = v.editor().buffer().rope();
                let len = rope.len_bytes();
                range = rope.byte_to_char(r.start.min(len))..rope.byte_to_char(r.end.min(len));
            }
        }
        if text.trim().is_empty() {
            return;
        }
        let (Some(popup), Some(label)) = (self.lsp.ids.hover_popup, self.lsp.ids.hover_label)
        else {
            return;
        };
        ui.update::<patina_ui::widgets::Label, _>(label, |l| l.set_text(text));
        let anchor = Anchor::Line {
            x: at.x,
            top: at.y - lh * 0.6,
            bottom: at.y + lh * 0.6,
            prefer_above: true,
        };
        ui.update::<patina_ui::widgets::Popup, _>(popup, |p| p.set_anchor(anchor));
        ui.set_hidden(popup, false);
        ui.request_layout(popup);
        ui.update_paint::<EditorView, _>(view, |v| {
            v.set_hover_shown(Some(range.start.min(pos)..range.end.max(pos + 1)))
        });
        self.lsp.hover_shown = Some(view);
    }

    pub(super) fn lsp_hide_hover(&mut self, ui: &mut Ui) {
        if let Some(p) = self.lsp.ids.hover_popup
            && !ui.is_hidden(p)
        {
            ui.set_hidden(p, true);
        }
        if let Some(v) = self.lsp.hover_shown.take()
            && ui.widget::<EditorView>(v).is_some()
        {
            ui.update_paint::<EditorView, _>(v, |v| v.set_hover_shown(None));
        }
        self.lsp.hover_at = None;
        if let Some(id) = self.lsp.hover_req.take() {
            self.lsp.pending.remove(&id);
        }
    }

    pub(super) fn lsp_hover_visible(&self) -> bool {
        self.lsp.hover_shown.is_some()
    }

    /// Ctrl+K Ctrl+I: hover at the caret.
    pub(super) fn lsp_hover_at_caret(&mut self, ui: &mut Ui) {
        let Some(view) = self.active_view() else {
            return;
        };
        let Some(v) = ui.widget::<EditorView>(view) else {
            return;
        };
        let pos = v.editor().primary().head;
        let r = v.caret_rect().or_else(|| ui.rect(view)).unwrap_or_default();
        let at = Point::new(r.x, r.y + v.line_height() / 2.0);
        self.lsp_hover(ui, view, pos, at);
    }

    // ----- go to definition, symbols -------------------------------------------

    pub(super) fn lsp_goto_definition(&mut self, ui: &mut Ui) {
        let Some(view) = self.active_view() else {
            return;
        };
        let Some((path, _, byte, rev)) = self.caret_of(ui, view) else {
            self.set_message(ui, "No definition provider for this document");
            return;
        };
        let Some(server) = self.lsp.server_for(&path, |c| c.definition) else {
            self.set_message(ui, "No definition provider for this document (yet)");
            return;
        };
        let id = self.new_req(ReqKind::Definition, view, rev);
        self.send(server, id, Request::Definition { path, byte });
    }

    fn lsp_reveal(&mut self, ui: &mut Ui, loc: patina_lsp::Location, more: usize) {
        let g = self.active_group;
        self.open_path(ui, g, loc.path.clone(), true);
        let Some(i) = self.find_path(g, &loc.path) else {
            return;
        };
        let d: &Doc = &self.groups[g].docs[i];
        if d.loading {
            self.lsp.reveal_on_load = Some((d.id, loc.range, loc.encoding));
        } else {
            let view = d.view;
            select_lsp_range(ui, view, loc.range, loc.encoding);
            ui.focus_later(Some(view));
        }
        if more > 0 {
            self.set_message(ui, format!("{} definitions; showing the first", more + 1));
        }
    }

    /// After a file loaded: a pending definition jump into it.
    pub(super) fn lsp_loaded(&mut self, ui: &mut Ui, doc: u64, view: WidgetId) {
        if let Some((d, range, enc)) = self.lsp.reveal_on_load
            && d == doc
        {
            self.lsp.reveal_on_load = None;
            select_lsp_range(ui, view, range, enc);
        }
    }

    pub(super) fn lsp_request_symbols(&mut self, ui: &mut Ui) -> bool {
        let Some(view) = self.active_view() else {
            return false;
        };
        let Some((path, _, _, rev)) = self.caret_of(ui, view) else {
            return false;
        };
        let Some(server) = self.lsp.server_for(&path, |c| c.document_symbols) else {
            return false;
        };
        let id = self.new_req(ReqKind::Symbols, view, rev);
        self.lsp.symbols_req = Some(id);
        self.lsp.symbols = None;
        self.send(server, id, Request::DocumentSymbols { path });
        true
    }

    pub(super) fn symbol_rows(&self, query: &str) -> Vec<Row> {
        let Some((_, syms)) = &self.lsp.symbols else {
            return Vec::new();
        };
        let mut scorer = patina_workspace::fuzzy::Scorer::default();
        scorer.set_query(query);
        let mut rows: Vec<(i32, usize, Row)> = syms
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let mut pos = Vec::new();
                let score = scorer.score(&s.name, Some(&mut pos))?;
                let indent = "  ".repeat(s.depth.min(6));
                let shift = indent.chars().count();
                let detail = match &s.detail {
                    Some(d) if !d.is_empty() => {
                        format!(
                            "{} · {}",
                            symbol_kind_name(s.kind),
                            d.lines().next().unwrap_or("")
                        )
                    }
                    _ => symbol_kind_name(s.kind).to_owned(),
                };
                Some((
                    score,
                    i,
                    Row {
                        id: i.to_string(),
                        label: format!("{indent}{}", s.name),
                        detail,
                        positions: pos.into_iter().map(|p| p + shift).collect(),
                    },
                ))
            })
            .collect();
        if !query.trim().is_empty() {
            rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        rows.into_iter().map(|r| r.2).collect()
    }

    /// Selects symbol `index` of the palette list.
    pub(super) fn lsp_goto_symbol(&mut self, ui: &mut Ui, index: usize, doc: u64) {
        let Some((sdoc, syms)) = &self.lsp.symbols else {
            return;
        };
        if *sdoc != doc {
            return;
        }
        let Some(s) = syms.get(index) else { return };
        let Some((g, i)) = self.find_doc(doc) else {
            return;
        };
        let view = self.groups[g].docs[i].view;
        let sel = s.selection.clone();
        ui.update::<EditorView, _>(view, |v| {
            let rope = v.editor().buffer().rope().clone();
            let len = rope.len_bytes();
            let a = rope.byte_to_char(sel.start.min(len));
            let z = rope.byte_to_char(sel.end.min(len));
            v.editor_mut()
                .set_selections(Selections::single(Selection::new(a, z)));
            v.request_reveal();
        });
        ui.focus_later(Some(view));
    }

    // ----- diagnostics ------------------------------------------------------

    /// Puts the diagnostics for `path` on its views.
    fn lsp_show_markers(&mut self, ui: &mut Ui, path: &Path) {
        let owner = self.lsp.synced.get(path).map(|s| s.view);
        let views: Vec<WidgetId> = self
            .groups
            .iter()
            .flat_map(|g| &g.docs)
            .filter(|d| d.path.as_deref() == Some(path))
            .map(|d| d.view)
            .collect();
        let entries = self.lsp.diagnostics.get(path).cloned().unwrap_or_default();
        for view in views {
            if ui.widget::<EditorView>(view).is_none() {
                continue;
            }
            ui.update_paint::<EditorView, _>(view, |v| {
                let rope = v.editor().buffer().rope().clone();
                let mut odd = None;
                let mut markers = Vec::new();
                for (_, enc, ds) in &entries {
                    for d in ds {
                        let bytes = match (&d.bytes, Some(view) == owner) {
                            (Some(b), true) => b.clone(),
                            _ => {
                                let o = *odd.get_or_insert_with(|| {
                                    patina_lsp::position::rope_has_odd_breaks(&rope)
                                });
                                Lines::new(&rope, o, *enc).bytes(d.range)
                            }
                        };
                        markers.push(Marker {
                            bytes,
                            severity: marker_severity(&d.severity),
                        });
                    }
                }
                v.set_markers(markers);
            });
        }
    }

    fn lsp_rebuild_problems(&mut self, ui: &mut Ui) {
        let folder = self.config.folder.clone();
        let mut rows = Vec::new();
        let (mut errors, mut warnings, mut infos) = (0, 0, 0);
        for (path, entries) in &self.lsp.diagnostics {
            let mut ds: Vec<(&Diagnostic, Encoding)> = entries
                .iter()
                .flat_map(|(_, e, d)| d.iter().map(move |x| (x, *e)))
                .collect();
            if ds.is_empty() {
                continue;
            }
            ds.sort_by_key(|(d, _)| {
                (
                    d.severity.clone(),
                    d.range.start.line,
                    d.range.start.character,
                )
            });
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let dir = path
                .parent()
                .map(|p| {
                    folder
                        .as_ref()
                        .and_then(|f| p.strip_prefix(f).ok())
                        .map(|r| r.display().to_string())
                        .unwrap_or_else(|| p.display().to_string())
                })
                .unwrap_or_default();
            rows.push(ProblemRow {
                path: path.clone(),
                diag: None,
                label: name,
                detail: format!("{dir}  {}", ds.len()),
                depth: 0,
            });
            for (d, enc) in ds {
                match d.severity {
                    Severity::Error => errors += 1,
                    Severity::Warning => warnings += 1,
                    _ => infos += 1,
                }
                let src = match (&d.source, &d.code) {
                    (Some(s), Some(c)) => format!("{s}({c}) "),
                    (Some(s), None) => format!("{s} "),
                    (None, Some(c)) => format!("({c}) "),
                    _ => String::new(),
                };
                rows.push(ProblemRow {
                    path: path.clone(),
                    diag: Some((d.range, enc)),
                    label: d.message.lines().next().unwrap_or("").to_owned(),
                    detail: format!(
                        "{} · {src}[Ln {}, Col {}]",
                        severity_word(&d.severity),
                        d.range.start.line + 1,
                        d.range.start.character + 1
                    ),
                    depth: 1,
                });
            }
        }
        let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        self.lsp.summary = if errors + warnings + infos == 0 {
            String::new()
        } else {
            let mut s = format!(
                "{}, {}",
                plural(errors, "error"),
                plural(warnings, "warning")
            );
            if infos > 0 {
                s.push_str(&format!(", {infos} info"));
            }
            s
        };
        let empty = rows.is_empty();
        self.lsp.problem_rows = rows.clone();
        if let Some(t) = self.lsp.ids.problems_tree {
            ui.update::<patina_ui::widgets::Tree, _>(t, |t| t.set_model(ProblemModel(rows), None));
            ui.set_hidden(t, empty);
        }
        if let Some(e) = self.lsp.ids.problems_empty {
            ui.set_hidden(e, !empty);
        }
    }

    /// A Problems row was activated.
    pub(super) fn lsp_problem_activated(&mut self, ui: &mut Ui, row: usize) {
        let Some(r) = self.lsp.problem_rows.get(row).cloned() else {
            return;
        };
        let range = r
            .diag
            .unwrap_or((lsp_types::Range::default(), Encoding::Utf16));
        self.lsp_reveal(
            ui,
            patina_lsp::Location {
                path: r.path,
                range: range.0,
                encoding: range.1,
            },
            0,
        );
    }

    /// F8 / Shift+F8: the next (or previous) problem in this file, then
    /// other files with `in_files`.
    pub(super) fn lsp_next_problem(&mut self, ui: &mut Ui, forward: bool, in_files: bool) {
        let Some(view) = self.active_view() else {
            return;
        };
        let Some(v) = ui.widget::<EditorView>(view) else {
            return;
        };
        let rope = v.editor().buffer().rope().clone();
        let caret = rope.char_to_byte(v.editor().primary().head);
        let mut starts: Vec<usize> = v
            .markers()
            .iter()
            .filter(|m| m.severity != MarkerSeverity::Hint)
            .map(|m| m.bytes.start)
            .collect();
        starts.sort_unstable();
        starts.dedup();
        let target = if forward {
            starts.iter().copied().find(|&b| b > caret)
        } else {
            starts.iter().rev().copied().find(|&b| b < caret)
        };
        let target = match target {
            Some(t) => Some(t),
            None if in_files => {
                let here = self.active_doc().and_then(|d| d.path.clone());
                let files: Vec<&PathBuf> = self
                    .lsp
                    .diagnostics
                    .iter()
                    .filter(|(_, e)| e.iter().any(|(_, _, d)| !d.is_empty()))
                    .map(|(p, _)| p)
                    .collect();
                let pos = here
                    .as_ref()
                    .and_then(|h| files.iter().position(|p| *p == h));
                let next = match (pos, forward) {
                    (Some(i), true) => files.get(i + 1).or(files.first()),
                    (Some(i), false) => {
                        i.checked_sub(1).and_then(|j| files.get(j)).or(files.last())
                    }
                    (None, _) => files.first(),
                };
                if let Some(p) = next.map(|p| (*p).clone())
                    && Some(&p) != here.as_ref()
                {
                    if let Some(d) = self.lsp.diagnostics.get(&p).and_then(|e| {
                        e.iter()
                            .flat_map(|(_, enc, d)| d.iter().map(move |x| (x.range, *enc)))
                            .min_by_key(|(r, _)| (r.start.line, r.start.character))
                    }) {
                        self.lsp_reveal(
                            ui,
                            patina_lsp::Location {
                                path: p,
                                range: lsp_types::Range::new(d.0.start, d.0.start),
                                encoding: d.1,
                            },
                            0,
                        );
                    }
                    return;
                }
                if forward {
                    starts.first().copied()
                } else {
                    starts.last().copied()
                }
            }
            None => {
                if forward {
                    starts.first().copied()
                } else {
                    starts.last().copied()
                }
            }
        };
        let Some(t) = target else {
            self.set_message(ui, "No problems in this file");
            return;
        };
        ui.update::<EditorView, _>(view, |v| {
            let c = rope.byte_to_char(t.min(rope.len_bytes()));
            v.editor_mut().set_caret(c);
            v.request_reveal();
        });
        ui.request_paint(view);
        self.update_status(ui);
        // Show the message like VS Code's marker navigation.
        let at = ui
            .widget::<EditorView>(view)
            .and_then(|v| v.caret_rect())
            .map(|r| Point::new(r.x, r.y + r.h / 2.0));
        if let Some(at) = at {
            let c = rope.byte_to_char(t.min(rope.len_bytes()));
            self.lsp_hover(ui, view, c, at);
        }
    }

    // ----- events from servers ------------------------------------------------

    pub(super) fn lsp_event(&mut self, ui: &mut Ui, e: ServerEvent) {
        let key = e.server;
        match e.event {
            Event::Initialized { capabilities, .. } => {
                if let Some(s) = self.lsp.server_mut(key) {
                    s.caps = Some(capabilities);
                }
                self.update_status(ui);
            }
            Event::Diagnostics {
                path,
                encoding,
                diagnostics,
                ..
            } => {
                let entry = self.lsp.diagnostics.entry(path.clone()).or_default();
                entry.retain(|(k, _, _)| *k != key);
                if !diagnostics.is_empty() {
                    entry.push((key, encoding, diagnostics));
                }
                if entry.is_empty() {
                    self.lsp.diagnostics.remove(&path);
                }
                self.lsp_show_markers(ui, &path);
                self.lsp_rebuild_problems(ui);
                self.update_status(ui);
            }
            Event::Progress {
                token,
                title,
                message,
                percentage,
                done,
            } => {
                if let Some(s) = self.lsp.server_mut(key) {
                    if done {
                        s.progress.remove(&token);
                    } else {
                        let prev = s.progress.get(&token).cloned().unwrap_or_default();
                        let title = title.unwrap_or_else(|| {
                            prev.split(" — ").next().unwrap_or("").trim().to_owned()
                        });
                        let mut t = title;
                        if let Some(m) = message.filter(|m| !m.is_empty()) {
                            t = format!("{t} — {m}");
                        }
                        if let Some(p) = percentage {
                            t = format!("{t} {p}%");
                        }
                        s.progress.insert(token, t);
                    }
                }
                self.update_status(ui);
            }
            Event::Log(l) => {
                self.lsp.log(l);
                self.lsp_refresh_output(ui);
            }
            Event::ShowMessage { level, text } => {
                if level <= 2 {
                    let name = self
                        .lsp
                        .server(key)
                        .map(|s| s.name.clone())
                        .unwrap_or_default();
                    self.set_message(ui, format!("{name}: {}", text.lines().next().unwrap_or("")));
                }
            }
            Event::Reply { id, reply } => self.lsp_reply(ui, key, id, reply),
            Event::Exited { error } => self.lsp_exited(ui, key, error),
        }
    }

    fn lsp_reply(&mut self, ui: &mut Ui, server: ServerKey, id: u64, reply: Reply) {
        let Some(p) = self.lsp.pending.remove(&id) else {
            return;
        };
        let current_rev = ui
            .widget::<EditorView>(p.view)
            .map(|v| v.editor().revision());
        let Some(current_rev) = current_rev else {
            return;
        };
        match (p.kind, reply) {
            (_, Reply::Error(e)) => {
                tracing::debug!("lsp request failed: {e}");
                if p.kind == ReqKind::Definition {
                    self.set_message(ui, format!("Go to Definition: {e}"));
                }
            }
            (ReqKind::Completion, Reply::Completion { items, incomplete }) => {
                self.lsp_completion_reply(ui, server, p.view, items, incomplete);
            }
            (ReqKind::Resolve, Reply::Resolved(item)) => self.lsp_resolved(ui, id, &p, *item),
            (ReqKind::Hover, Reply::Hover(h))
                if self.lsp.hover_req == Some(id) && current_rev == p.revision =>
            {
                self.lsp.hover_req = None;
                self.lsp_show_hover(ui, h);
            }
            (ReqKind::Definition, Reply::Locations(l)) => {
                if current_rev != p.revision {
                    return;
                }
                match l.len() {
                    0 => self.set_message(ui, "No definition found"),
                    n => {
                        let first = l.into_iter().next().expect("one");
                        self.lsp_reveal(ui, first, n - 1);
                    }
                }
            }
            (ReqKind::Symbols, Reply::Symbols(s)) => {
                if self.lsp.symbols_req != Some(id) {
                    return;
                }
                let doc = self
                    .find_view(p.view)
                    .map(|(g, i)| self.groups[g].docs[i].id);
                if let Some(doc) = doc {
                    self.lsp.symbols = Some((doc, s));
                    if matches!(&self.palette, Some((PaletteMode::Symbols(d), _, _)) if *d == doc) {
                        self.filter_palette(ui);
                    }
                }
            }
            _ => {}
        }
    }

    fn lsp_exited(&mut self, ui: &mut Ui, key: ServerKey, error: Option<String>) {
        let Some(i) = self.lsp.servers.iter().position(|s| s.key == key) else {
            return;
        };
        let s = self.lsp.servers.remove(i);
        // Its diagnostics go.
        let paths: Vec<PathBuf> = self.lsp.diagnostics.keys().cloned().collect();
        for p in &paths {
            if let Some(e) = self.lsp.diagnostics.get_mut(p) {
                e.retain(|(k, _, _)| *k != key);
            }
        }
        self.lsp.diagnostics.retain(|_, e| !e.is_empty());
        for p in &paths {
            self.lsp_show_markers(ui, p);
        }
        self.lsp_rebuild_problems(ui);
        // Documents open in it are re-opened on the next reconcile.
        let affected: Vec<PathBuf> = self
            .lsp
            .synced
            .iter()
            .filter(|(_, x)| x.servers.contains(&key))
            .map(|(p, _)| p.clone())
            .collect();
        for p in affected {
            if let Some(x) = self.lsp.synced.remove(&p)
                && ui.widget::<EditorView>(x.view).is_some()
            {
                ui.update_paint::<EditorView, _>(x.view, |v| v.track_edits(false));
            }
        }
        if let Some(sg) = &self.lsp.suggest
            && sg.server == key
        {
            self.lsp_hide_suggest(ui);
        }
        let Some(err) = error else {
            self.update_status(ui);
            return;
        };
        let now = Instant::now();
        let times = self.lsp.crashes.entry(s.name.clone()).or_default();
        times.retain(|t| now.duration_since(*t) < CRASH_WINDOW);
        times.push(now);
        let n = times.len();
        if n >= MAX_CRASHES {
            let msg = format!(
                "{} crashed {n} times in the last 3 minutes and will not be restarted (run \"Restart Language Servers\" to try again)",
                s.name
            );
            self.lsp.log(msg.clone());
            self.set_message(ui, msg);
            // Keep a dead entry so reconcile does not start it again.
            self.lsp.servers.push(Server {
                client: None,
                caps: None,
                progress: BTreeMap::new(),
                ..s
            });
        } else {
            self.set_message(ui, format!("{err}; restarting"));
            self.lsp_reconcile(ui);
        }
        self.lsp_refresh_output(ui);
        self.update_status(ui);
    }

    pub(super) fn lsp_restart(&mut self, ui: &mut Ui) {
        self.lsp_hide_suggest(ui);
        self.lsp_hide_hover(ui);
        for s in std::mem::take(&mut self.lsp.servers) {
            if let Some(c) = s.client {
                c.shutdown_async();
            }
        }
        for (_, s) in std::mem::take(&mut self.lsp.synced) {
            if ui.widget::<EditorView>(s.view).is_some() {
                ui.update_paint::<EditorView, _>(s.view, |v| v.track_edits(false));
            }
        }
        let paths: Vec<PathBuf> = std::mem::take(&mut self.lsp.diagnostics)
            .into_keys()
            .collect();
        for p in &paths {
            self.lsp_show_markers(ui, p);
        }
        self.lsp_rebuild_problems(ui);
        self.lsp.pending.clear();
        self.lsp.crashes.clear();
        self.lsp.missing.clear();
        self.lsp.log("Restarting language servers");
        self.lsp_reconcile(ui);
        self.lsp_refresh_output(ui);
        self.update_status(ui);
    }

    /// Asks every server to shut down (on quit).
    pub(super) fn lsp_shutdown(&mut self) {
        for s in std::mem::take(&mut self.lsp.servers) {
            if let Some(c) = s.client {
                c.shutdown_async();
            }
        }
    }

    pub(super) fn lsp_refresh_output(&mut self, ui: &mut Ui) {
        let Some(list) = self.lsp.ids.output_list else {
            return;
        };
        if ui.is_hidden(list) && self.layout.panel_view != "workbench.panel.output" {
            return;
        }
        let lines = self.lsp.output.clone();
        let n = lines.len();
        ui.update::<VirtualList, _>(list, |l| {
            let follow = l.selected().is_none_or(|s| s + 2 >= l.len());
            l.set_model(Lines2(lines));
            if follow && n > 0 {
                l.select(n - 1);
            }
        });
    }

    /// Status bar text for language servers: progress, or the running ones.
    pub(super) fn lsp_status(&self) -> String {
        let mut parts = Vec::new();
        for s in &self.lsp.servers {
            if s.client.is_none() {
                parts.push(format!("{} (stopped)", s.name));
            } else if let Some(p) = s.progress.values().next() {
                parts.push(format!("{}: {p}", s.name));
            } else if s.caps.is_none() {
                parts.push(format!("{}: starting", s.name));
            }
        }
        parts.join("  ")
    }

    // ----- actions from the LSP widgets ---------------------------------------

    pub(super) fn lsp_action(&mut self, ui: &mut Ui, action: &Action) -> bool {
        let src = action.source;
        if Some(src) == self.lsp.ids.problems_tree {
            if let ActionKind::Activated(i) = action.kind {
                self.lsp_problem_activated(ui, i);
            }
            return true;
        }
        if Some(src) == self.lsp.ids.suggest_list {
            match action.kind {
                ActionKind::Activated(i) => {
                    self.lsp_accept_suggest(ui, Some(i));
                    if let Some(v) = self.active_view() {
                        ui.focus_later(Some(v));
                    }
                }
                ActionKind::SelectionChanged(i) => {
                    if let Some(s) = self.lsp.suggest.as_mut() {
                        s.selected = i;
                    }
                    self.lsp_suggest_selected(ui);
                }
                _ => {}
            }
            return true;
        }
        if Some(src) == self.lsp.ids.output_list
            || Some(src) == self.lsp.ids.hover_popup
            || Some(src) == self.lsp.ids.suggest_popup
        {
            return true;
        }
        false
    }

    /// An editor emitted `PointerRested` / `HoverEnded`.
    pub(super) fn lsp_editor_pointer(&mut self, ui: &mut Ui, view: WidgetId, kind: &ActionKind) {
        match kind {
            ActionKind::PointerRested => {
                let Some((pos, at)) = ui.widget::<EditorView>(view).and_then(|v| v.hover_target())
                else {
                    return;
                };
                if self.lsp.synced.values().any(|s| s.view == view) || {
                    ui.widget::<EditorView>(view)
                        .is_some_and(|v| !v.markers().is_empty())
                } {
                    self.lsp_hover(ui, view, pos, at);
                }
            }
            ActionKind::HoverEnded => self.lsp_hide_hover(ui),
            _ => {}
        }
    }
}

fn s_is_complete_and_empty(l: &LspState) -> bool {
    l.suggest
        .as_ref()
        .is_some_and(|s| !s.incomplete && s.shown.is_empty())
}

/// Start of the word ending at `caret` (chars).
fn word_start(b: &ropey::Rope, caret: usize) -> usize {
    let mut i = caret;
    while i > 0 && is_word_char(b.char(i - 1)) {
        i -= 1;
    }
    i
}

fn select_lsp_range(ui: &mut Ui, view: WidgetId, range: lsp_types::Range, enc: Encoding) {
    ui.update::<EditorView, _>(view, |v| {
        let rope = v.editor().buffer().rope().clone();
        let odd = patina_lsp::position::rope_has_odd_breaks(&rope);
        let b = Lines::new(&rope, odd, enc).bytes(range);
        let a = rope.byte_to_char(b.start);
        let z = rope.byte_to_char(b.end);
        v.editor_mut()
            .set_selections(Selections::single(Selection::new(a, z)));
        v.request_reveal();
    });
    ui.request_paint(view);
}
