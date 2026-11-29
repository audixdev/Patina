//! What the client reports to the editor: positions already converted to
//! byte offsets in the text the server saw (when the document is open).

use crate::position::Encoding;
use std::ops::Range;
use std::path::PathBuf;

/// Identifies one running server (assigned by the caller).
pub type ServerKey = u64;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error = 1,
    Warning = 2,
    Information = 3,
    Hint = 4,
}

impl Severity {
    pub fn from_lsp(s: Option<lsp_types::DiagnosticSeverity>) -> Self {
        match s {
            Some(lsp_types::DiagnosticSeverity::WARNING) => Severity::Warning,
            Some(lsp_types::DiagnosticSeverity::INFORMATION) => Severity::Information,
            Some(lsp_types::DiagnosticSeverity::HINT) => Severity::Hint,
            _ => Severity::Error,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    /// As the server sent it (line, column in `encoding`).
    pub range: lsp_types::Range,
    /// Byte offsets, when the document is open in this client.
    pub bytes: Option<Range<usize>>,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
    /// `Unnecessary` / `Deprecated` tags (faded / struck through).
    pub unnecessary: bool,
    pub deprecated: bool,
}

/// What the server can do (the parts Patina uses).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capabilities {
    pub completion: bool,
    pub completion_triggers: Vec<String>,
    pub completion_resolve: bool,
    pub hover: bool,
    pub definition: bool,
    pub document_symbols: bool,
    pub encoding: Encoding,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// `initialize` finished.
    Initialized {
        capabilities: Capabilities,
        server_name: Option<String>,
        server_version: Option<String>,
    },
    Diagnostics {
        path: PathBuf,
        version: Option<i32>,
        encoding: Encoding,
        diagnostics: Vec<Diagnostic>,
    },
    /// `$/progress` work done: begin (title), report, end (`done`).
    Progress {
        token: String,
        title: Option<String>,
        message: Option<String>,
        percentage: Option<u32>,
        done: bool,
    },
    /// `window/logMessage`, stderr lines, lifecycle notes (Output panel).
    Log(String),
    /// `window/showMessage` (and `showMessageRequest`): 1 error … 4 log.
    ShowMessage {
        level: u8,
        text: String,
    },
    Reply {
        id: u64,
        reply: Reply,
    },
    /// The process exited (or could not be talked to).
    Exited {
        error: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub struct ServerEvent {
    pub server: ServerKey,
    pub event: Event,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CompletionTrigger {
    Invoked,
    Character(char),
    /// Re-request after typing when the last list was incomplete.
    Incomplete,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Completion {
        path: PathBuf,
        byte: usize,
        trigger: CompletionTrigger,
    },
    ResolveCompletion {
        path: PathBuf,
        item: Box<Completion>,
    },
    Hover {
        path: PathBuf,
        byte: usize,
    },
    Definition {
        path: PathBuf,
        byte: usize,
    },
    DocumentSymbols {
        path: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompletionEdit {
    /// Replaced when inserting (VS Code's default `editor.suggest.insertMode`
    /// is `insert`).
    pub insert: Range<usize>,
    /// Replaced when replacing (`replace` mode).
    pub replace: Range<usize>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub label: String,
    /// `labelDetails` (signature, module) shown after the label.
    pub label_detail: Option<String>,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub kind: Option<lsp_types::CompletionItemKind>,
    pub filter_text: String,
    pub sort_text: String,
    pub preselect: bool,
    pub deprecated: bool,
    /// The text edit, in bytes; `None`: insert `insert_text` over the word
    /// before the caret.
    pub edit: Option<CompletionEdit>,
    pub insert_text: String,
    pub snippet: bool,
    /// Other edits (imports), in bytes, applied with the item.
    pub additional_edits: Vec<(Range<usize>, String)>,
    pub commit_characters: Vec<String>,
    /// The server's item, sent back for `completionItem/resolve`.
    pub raw: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub path: PathBuf,
    pub range: lsp_types::Range,
    pub encoding: Encoding,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub detail: Option<String>,
    pub kind: lsp_types::SymbolKind,
    /// The name's range (bytes).
    pub selection: Range<usize>,
    /// Nesting depth (0 = top level).
    pub depth: usize,
    pub container: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Completion {
        items: Vec<Completion>,
        incomplete: bool,
    },
    Resolved(Box<Completion>),
    /// Plain text (Markdown flattened) and the hovered range.
    Hover(Option<(String, Option<Range<usize>>)>),
    Locations(Vec<Location>),
    Symbols(Vec<Symbol>),
    Error(String),
}
