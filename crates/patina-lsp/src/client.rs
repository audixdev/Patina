//! One language server: a process, a reader thread, and the client thread
//! that owns the protocol state.
//!
//! Every call on [`Client`] only queues a command, so the UI thread never
//! waits for a server. The client thread keeps the text the server has
//! seen for every open document; it turns buffer edits into incremental
//! changes and converts positions in both directions, so the editor only
//! deals in byte offsets. Results come back as [`ServerEvent`]s through
//! the sink given at start.

use crate::config::{ServerConfig, configuration};
use crate::convert;
use crate::position::{Encoding, Lines, has_odd_breaks, rope_has_odd_breaks};
use crate::types::*;
use crate::uri::{path_to_uri_string, uri_to_path};
use patina_rpc::{Id, Message, RpcError};
use patina_text::TextEdits;
use ropey::Rope;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// Receives events on the client thread; must not block.
pub type Sink = Arc<dyn Fn(ServerEvent) + Send + Sync>;

/// Documents larger than this are not sent to servers.
pub const MAX_DOC_BYTES: usize = 32 * 1024 * 1024;

const SHUTDOWN_WAIT: Duration = Duration::from_millis(1500);

enum Cmd {
    Open {
        path: PathBuf,
        language: String,
        version: i32,
        rope: Rope,
    },
    Change {
        path: PathBuf,
        version: i32,
        rope: Rope,
        edits: TextEdits,
    },
    Save {
        path: PathBuf,
    },
    Close {
        path: PathBuf,
    },
    Request {
        id: u64,
        req: Request,
    },
    Cancel(u64),
    Settings(Arc<Value>),
    Shutdown,
}

enum Input {
    Cmd(Cmd),
    Msg(Message),
    /// The server's stdout closed (it exited or crashed).
    Closed(Option<String>),
}

/// A handle to a running server. Dropping it shuts the server down.
pub struct Client {
    tx: Sender<Input>,
    name: String,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct DocState {
    uri: String,
    version: i32,
    rope: Rope,
    odd: bool,
}

enum Pending {
    Initialize,
    Shutdown,
    User { id: u64, path: PathBuf, kind: Kind },
}

#[derive(Clone, Copy)]
enum Kind {
    Completion,
    Resolve,
    Hover,
    Definition,
    Symbols,
}

#[derive(Clone, Copy, PartialEq)]
enum SyncKind {
    None,
    Full,
    Incremental,
}

struct State {
    key: ServerKey,
    name: String,
    root: PathBuf,
    config: ServerConfig,
    user: Arc<Value>,
    sink: Sink,
    out: BufWriter<Box<dyn Write + Send>>,
    child: Option<Child>,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    /// UI request id → server request id.
    by_user: HashMap<u64, u64>,
    docs: HashMap<PathBuf, DocState>,
    initialized: bool,
    queued: Vec<Cmd>,
    caps: Capabilities,
    sync: SyncKind,
    open_close: bool,
    save_text: bool,
    send_save: bool,
    /// Last stderr lines, for the crash message.
    stderr_tail: Arc<std::sync::Mutex<Vec<String>>>,
    shutting_down: Option<Instant>,
}

impl Client {
    /// Starts `config.command` in `root`. Fails when the program cannot
    /// be started (not found, not executable).
    pub fn start(
        key: ServerKey,
        config: &ServerConfig,
        root: &Path,
        user: Arc<Value>,
        sink: Sink,
    ) -> io::Result<Client> {
        let program = config
            .command
            .first()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no command"))?;
        let mut cmd = Command::new(program);
        cmd.args(&config.command[1..])
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &config.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        Ok(Self::with_io(
            key,
            config,
            root,
            user,
            sink,
            Box::new(stdout),
            Box::new(stdin),
            Some(stderr),
            Some(child),
        ))
    }

    /// A client over any transport (tests use in-process pipes).
    #[allow(clippy::too_many_arguments)]
    pub fn with_io(
        key: ServerKey,
        config: &ServerConfig,
        root: &Path,
        user: Arc<Value>,
        sink: Sink,
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        stderr: Option<std::process::ChildStderr>,
        child: Option<Child>,
    ) -> Client {
        let (tx, rx) = mpsc::channel();
        let tail = Arc::new(std::sync::Mutex::new(Vec::new()));
        {
            let tx = tx.clone();
            std::thread::Builder::new()
                .name(format!("lsp-read-{}", config.name))
                .spawn(move || read_loop(reader, tx))
                .expect("spawn reader");
        }
        if let Some(err) = stderr {
            let sink = sink.clone();
            let tail = tail.clone();
            let name = config.name.clone();
            std::thread::Builder::new()
                .name(format!("lsp-err-{}", config.name))
                .spawn(move || {
                    for line in BufReader::new(err).lines() {
                        let Ok(line) = line else { break };
                        {
                            let mut t = tail.lock().expect("stderr tail");
                            if t.len() >= 20 {
                                t.remove(0);
                            }
                            t.push(line.clone());
                        }
                        sink(ServerEvent {
                            server: key,
                            event: Event::Log(format!("[{name} stderr] {line}")),
                        });
                    }
                })
                .expect("spawn stderr reader");
        }
        let state = State {
            key,
            name: config.name.clone(),
            root: root.to_path_buf(),
            config: config.clone(),
            user,
            sink,
            out: BufWriter::new(writer),
            child,
            next_id: 1,
            pending: HashMap::new(),
            by_user: HashMap::new(),
            docs: HashMap::new(),
            initialized: false,
            queued: Vec::new(),
            caps: Capabilities::default(),
            sync: SyncKind::Full,
            open_close: true,
            save_text: false,
            send_save: false,
            stderr_tail: tail,
            shutting_down: None,
        };
        let thread = std::thread::Builder::new()
            .name(format!("lsp-{}", config.name))
            .spawn(move || state.run(rx))
            .expect("spawn client");
        Client {
            tx,
            name: config.name.clone(),
            thread: Some(thread),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn send(&self, c: Cmd) {
        let _ = self.tx.send(Input::Cmd(c));
    }

    /// `didOpen`. `rope` is cloned cheaply (ropes share their nodes).
    pub fn open(&self, path: PathBuf, language: &str, version: i32, rope: Rope) {
        self.send(Cmd::Open {
            path,
            language: language.into(),
            version,
            rope,
        });
    }

    /// `didChange`: `edits` are the buffer edits since the last open or
    /// change, `rope` the text after them.
    pub fn change(&self, path: PathBuf, version: i32, rope: Rope, edits: TextEdits) {
        self.send(Cmd::Change {
            path,
            version,
            rope,
            edits,
        });
    }

    pub fn save(&self, path: PathBuf) {
        self.send(Cmd::Save { path });
    }

    pub fn close(&self, path: PathBuf) {
        self.send(Cmd::Close { path });
    }

    /// Sends a request; the answer arrives as [`Event::Reply`] with `id`.
    pub fn request(&self, id: u64, req: Request) {
        self.send(Cmd::Request { id, req });
    }

    /// `$/cancelRequest`; no reply event follows.
    pub fn cancel(&self, id: u64) {
        self.send(Cmd::Cancel(id));
    }

    /// New user settings (`workspace/didChangeConfiguration`).
    pub fn set_settings(&self, user: Arc<Value>) {
        self.send(Cmd::Settings(user));
    }

    /// Shuts the server down and waits for it (at most ~3 s).
    pub fn shutdown(mut self) {
        self.send(Cmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    /// Starts the shutdown without waiting.
    pub fn shutdown_async(mut self) {
        self.send(Cmd::Shutdown);
        self.thread.take();
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.send(Cmd::Shutdown);
        }
    }
}

fn read_loop(reader: Box<dyn Read + Send>, tx: Sender<Input>) {
    let mut r = BufReader::with_capacity(64 * 1024, reader);
    loop {
        match patina_rpc::read_message_lenient(&mut r) {
            Ok(Some(Ok(m))) => {
                if tx.send(Input::Msg(m)).is_err() {
                    return;
                }
            }
            Ok(Some(Err(e))) => tracing::warn!("lsp: skipping a bad message: {e}"),
            Ok(None) => {
                let _ = tx.send(Input::Closed(None));
                return;
            }
            Err(e) => {
                let _ = tx.send(Input::Closed(Some(e.to_string())));
                return;
            }
        }
    }
}

impl State {
    fn emit(&self, event: Event) {
        (self.sink)(ServerEvent {
            server: self.key,
            event,
        });
    }

    fn log(&self, s: impl Into<String>) {
        self.emit(Event::Log(s.into()));
    }

    fn write(&mut self, m: &Message) -> io::Result<()> {
        if tracing::enabled!(tracing::Level::TRACE) {
            tracing::trace!(server = %self.name, "→ {}", m.to_json());
        }
        patina_rpc::write_message(&mut self.out, m)
    }

    fn notify(&mut self, method: &str, params: Value) {
        let m = Message::Notification {
            method: method.into(),
            params,
        };
        if let Err(e) = self.write(&m) {
            tracing::debug!("lsp {}: write failed: {e}", self.name);
        }
    }

    fn call(&mut self, method: &str, params: Value, p: Pending) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, p);
        let m = Message::Request {
            id: id.into(),
            method: method.into(),
            params,
        };
        if let Err(e) = self.write(&m) {
            tracing::debug!("lsp {}: write failed: {e}", self.name);
        }
        id
    }

    fn respond(&mut self, id: Id, result: Result<Value, RpcError>) {
        let m = Message::Response { id, result };
        let _ = self.write(&m);
    }

    fn run(mut self, rx: Receiver<Input>) {
        self.initialize();
        loop {
            let input = match self.shutting_down {
                Some(t) => match rx.recv_timeout(SHUTDOWN_WAIT.saturating_sub(t.elapsed())) {
                    Ok(i) => i,
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(i) => i,
                    Err(_) => {
                        self.begin_shutdown();
                        if !self.initialized {
                            break;
                        }
                        continue;
                    }
                },
            };
            match input {
                Input::Cmd(Cmd::Shutdown) => {
                    self.begin_shutdown();
                    if !self.initialized {
                        break; // nothing to shut down politely
                    }
                }
                Input::Cmd(c) if self.shutting_down.is_some() => drop(c),
                Input::Cmd(c) if !self.initialized => self.queued.push(c),
                Input::Cmd(c) => self.command(c),
                Input::Msg(m) => {
                    if self.message(m) {
                        break; // shutdown answered
                    }
                }
                Input::Closed(err) => {
                    if self.shutting_down.is_none() {
                        let status = self
                            .child
                            .as_mut()
                            .and_then(|c| {
                                // Give the process a moment to be reaped.
                                for _ in 0..20 {
                                    if let Ok(Some(s)) = c.try_wait() {
                                        return Some(s);
                                    }
                                    std::thread::sleep(Duration::from_millis(5));
                                }
                                None
                            })
                            .map(|s| format!(" ({s})"))
                            .unwrap_or_default();
                        let tail = self.stderr_tail.lock().expect("tail").join("\n");
                        let msg = match err {
                            Some(e) => format!("{} stopped: {e}{status}", self.name),
                            None => format!("{} exited{status}", self.name),
                        };
                        self.log(if tail.is_empty() {
                            msg.clone()
                        } else {
                            format!("{msg}\n{tail}")
                        });
                        self.fail_pending("the server exited");
                        self.emit(Event::Exited { error: Some(msg) });
                        self.child.take();
                        return;
                    }
                    break;
                }
            }
        }
        // Shutdown: `exit`, then make sure the process is gone.
        self.notify("exit", Value::Null);
        if let Some(mut c) = self.child.take() {
            let deadline = Instant::now() + SHUTDOWN_WAIT;
            loop {
                match c.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    _ => {
                        let _ = c.kill();
                        let _ = c.wait();
                        break;
                    }
                }
            }
        }
        self.fail_pending("the server was shut down");
        self.emit(Event::Exited { error: None });
    }

    fn fail_pending(&mut self, why: &str) {
        for (_, p) in std::mem::take(&mut self.pending) {
            if let Pending::User { id, .. } = p {
                self.emit(Event::Reply {
                    id,
                    reply: Reply::Error(why.into()),
                });
            }
        }
        self.by_user.clear();
    }

    fn begin_shutdown(&mut self) {
        if self.shutting_down.is_some() {
            return;
        }
        self.shutting_down = Some(Instant::now());
        if self.initialized {
            self.call("shutdown", Value::Null, Pending::Shutdown);
        }
    }

    fn initialize(&mut self) {
        let root_uri = path_to_uri_string(&self.root);
        let folder_name = self
            .root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root_uri.clone());
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": {"name": "Patina", "version": env!("CARGO_PKG_VERSION")},
            "locale": "en",
            "rootPath": self.root.to_string_lossy(),
            "rootUri": root_uri,
            "workspaceFolders": [{"uri": root_uri, "name": folder_name}],
            "initializationOptions": self.config.initialization_options.clone().unwrap_or(Value::Null),
            "trace": "off",
            "capabilities": {
                "general": {
                    "positionEncodings": ["utf-8", "utf-16"],
                    "markdown": {"parser": "Patina", "version": "0"},
                },
                "window": {
                    "workDoneProgress": true,
                    "showMessage": {"messageActionItem": {"additionalPropertiesSupport": false}},
                },
                "workspace": {
                    "configuration": true,
                    "workspaceFolders": true,
                    "didChangeConfiguration": {"dynamicRegistration": false},
                    "applyEdit": false,
                },
                "textDocument": {
                    "synchronization": {"didSave": true, "willSave": false, "willSaveWaitUntil": false, "dynamicRegistration": false},
                    "publishDiagnostics": {"relatedInformation": false, "tagSupport": {"valueSet": [1, 2]}, "versionSupport": true},
                    "completion": {
                        "completionItem": {
                            "snippetSupport": true,
                            "commitCharactersSupport": true,
                            "documentationFormat": ["markdown", "plaintext"],
                            "deprecatedSupport": true,
                            "preselectSupport": true,
                            "tagSupport": {"valueSet": [1]},
                            "insertReplaceSupport": true,
                            "labelDetailsSupport": true,
                            "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]},
                        },
                        "contextSupport": true,
                    },
                    "hover": {"contentFormat": ["markdown", "plaintext"]},
                    "definition": {"linkSupport": true},
                    "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
                },
            },
        });
        self.call("initialize", params, Pending::Initialize);
    }

    fn initialized(&mut self, result: Result<Value, RpcError>) {
        let v = match result {
            Ok(v) => v,
            Err(e) => {
                let msg = format!("{}: initialize failed: {}", self.name, e.message);
                self.log(msg.clone());
                self.emit(Event::Exited { error: Some(msg) });
                self.begin_shutdown();
                return;
            }
        };
        let caps: lsp_types::ServerCapabilities = v
            .get("capabilities")
            .cloned()
            .and_then(|c| serde_json::from_value(c).ok())
            .unwrap_or_default();
        use lsp_types::{OneOf, TextDocumentSyncCapability as S, TextDocumentSyncKind as K};
        let kind = |k: K| match k {
            K::FULL => SyncKind::Full,
            K::INCREMENTAL => SyncKind::Incremental,
            _ => SyncKind::None,
        };
        match &caps.text_document_sync {
            Some(S::Kind(k)) => {
                self.sync = kind(*k);
                self.open_close = *k != K::NONE;
            }
            Some(S::Options(o)) => {
                self.sync = o.change.map(kind).unwrap_or(SyncKind::None);
                self.open_close = o.open_close.unwrap_or(false);
                match &o.save {
                    Some(lsp_types::TextDocumentSyncSaveOptions::Supported(b)) => {
                        self.send_save = *b
                    }
                    Some(lsp_types::TextDocumentSyncSaveOptions::SaveOptions(s)) => {
                        self.send_save = true;
                        self.save_text = s.include_text.unwrap_or(false);
                    }
                    None => {}
                }
            }
            None => {
                self.sync = SyncKind::None;
                self.open_close = false;
            }
        }
        fn on<T>(o: &Option<OneOf<bool, T>>) -> bool {
            match o {
                Some(OneOf::Left(b)) => *b,
                Some(OneOf::Right(_)) => true,
                None => false,
            }
        }
        self.caps = Capabilities {
            completion: caps.completion_provider.is_some(),
            completion_triggers: caps
                .completion_provider
                .as_ref()
                .and_then(|c| c.trigger_characters.clone())
                .unwrap_or_default(),
            completion_resolve: caps
                .completion_provider
                .as_ref()
                .and_then(|c| c.resolve_provider)
                .unwrap_or(false),
            hover: match caps.hover_provider {
                Some(lsp_types::HoverProviderCapability::Simple(b)) => b,
                Some(_) => true,
                None => false,
            },
            definition: on(&caps.definition_provider),
            document_symbols: on(&caps.document_symbol_provider),
            encoding: Encoding::from_kind(caps.position_encoding.as_ref()),
        };
        let info = v.get("serverInfo");
        let server_name = info
            .and_then(|i| i.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let server_version = info
            .and_then(|i| i.get("version"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        self.initialized = true;
        self.notify("initialized", json!({}));
        let settings = self.settings_for(None);
        if !settings.is_null() {
            self.notify(
                "workspace/didChangeConfiguration",
                json!({ "settings": settings }),
            );
        }
        self.log(format!(
            "{} initialized ({} {}; {:?} positions)",
            self.name,
            server_name.as_deref().unwrap_or("?"),
            server_version.as_deref().unwrap_or(""),
            self.caps.encoding
        ));
        self.emit(Event::Initialized {
            capabilities: self.caps.clone(),
            server_name,
            server_version,
        });
        for c in std::mem::take(&mut self.queued) {
            self.command(c);
        }
    }

    fn settings_for(&self, section: Option<&str>) -> Value {
        configuration(section, self.config.settings.as_ref(), &self.user)
    }

    fn lines<'a>(&self, d: &'a DocState) -> Lines<'a> {
        Lines::new(&d.rope, d.odd, self.caps.encoding)
    }

    fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Open {
                path,
                language,
                version,
                rope,
            } => {
                if rope.len_bytes() > MAX_DOC_BYTES {
                    self.log(format!(
                        "{}: not opening {} (larger than {} MB)",
                        self.name,
                        path.display(),
                        MAX_DOC_BYTES >> 20
                    ));
                    return;
                }
                let uri = path_to_uri_string(&path);
                let odd = rope_has_odd_breaks(&rope);
                if self.open_close {
                    let text = rope.to_string();
                    self.notify(
                        "textDocument/didOpen",
                        json!({"textDocument": {"uri": uri, "languageId": language, "version": version, "text": text}}),
                    );
                }
                self.docs.insert(
                    path,
                    DocState {
                        uri,
                        version,
                        rope,
                        odd,
                    },
                );
            }
            Cmd::Change {
                path,
                version,
                rope,
                edits,
            } => {
                let Some(d) = self.docs.get(&path) else {
                    return;
                };
                if rope.len_bytes() > MAX_DOC_BYTES {
                    // Grew too large: close it on the server.
                    self.command(Cmd::Close { path });
                    return;
                }
                let full = || {
                    vec![lsp_types::TextDocumentContentChangeEvent {
                        range: None,
                        range_length: None,
                        text: rope.to_string(),
                    }]
                };
                let changes = match (&edits, self.sync) {
                    (_, SyncKind::None) => Vec::new(),
                    (TextEdits::None, _) => Vec::new(),
                    (TextEdits::Some(e), SyncKind::Incremental) => {
                        crate::sync::changes(&d.rope, d.odd, &rope, e, self.caps.encoding)
                    }
                    _ => full(),
                };
                let odd = match &edits {
                    TextEdits::Some(_) => {
                        d.odd || changes.iter().any(|c| has_odd_breaks(&c.text)) || {
                            // Full sync sent no ranges: scan the new text.
                            self.sync != SyncKind::Incremental && rope_has_odd_breaks(&rope)
                        }
                    }
                    _ => rope_has_odd_breaks(&rope),
                };
                let uri = d.uri.clone();
                if !changes.is_empty() && self.open_close {
                    self.notify(
                        "textDocument/didChange",
                        json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": changes}),
                    );
                }
                if let Some(d) = self.docs.get_mut(&path) {
                    d.rope = rope;
                    d.version = version;
                    d.odd = odd;
                }
            }
            Cmd::Save { path } => {
                let Some(d) = self.docs.get(&path) else {
                    return;
                };
                if self.send_save && self.open_close {
                    let mut p = json!({"textDocument": {"uri": d.uri}});
                    if self.save_text {
                        p["text"] = Value::String(d.rope.to_string());
                    }
                    self.notify("textDocument/didSave", p);
                }
            }
            Cmd::Close { path } => {
                if let Some(d) = self.docs.remove(&path)
                    && self.open_close
                {
                    self.notify(
                        "textDocument/didClose",
                        json!({"textDocument": {"uri": d.uri}}),
                    );
                }
            }
            Cmd::Request { id, req } => self.request(id, req),
            Cmd::Cancel(id) => {
                if let Some(sid) = self.by_user.remove(&id) {
                    self.pending.remove(&sid);
                    self.notify("$/cancelRequest", json!({ "id": sid }));
                }
            }
            Cmd::Settings(user) => {
                self.user = user;
                let settings = self.settings_for(None);
                self.notify(
                    "workspace/didChangeConfiguration",
                    json!({ "settings": settings }),
                );
            }
            Cmd::Shutdown => self.begin_shutdown(),
        }
    }

    fn request(&mut self, id: u64, req: Request) {
        let fail = |s: &mut Self, why: String| {
            s.emit(Event::Reply {
                id,
                reply: Reply::Error(why),
            })
        };
        let (path, kind, method, params) = {
            let path = match &req {
                Request::Completion { path, .. }
                | Request::ResolveCompletion { path, .. }
                | Request::Hover { path, .. }
                | Request::Definition { path, .. }
                | Request::DocumentSymbols { path } => path.clone(),
            };
            let Some(d) = self.docs.get(&path) else {
                return fail(self, format!("{} is not open", path.display()));
            };
            let l = self.lines(d);
            let tdp =
                |byte: usize| json!({"textDocument": {"uri": d.uri}, "position": l.position(byte)});
            match req {
                Request::Completion { byte, trigger, .. } => {
                    let mut p = tdp(byte);
                    p["context"] = match trigger {
                        CompletionTrigger::Invoked => json!({"triggerKind": 1}),
                        CompletionTrigger::Character(c) => {
                            json!({"triggerKind": 2, "triggerCharacter": c.to_string()})
                        }
                        CompletionTrigger::Incomplete => json!({"triggerKind": 3}),
                    };
                    (path, Kind::Completion, "textDocument/completion", p)
                }
                Request::ResolveCompletion { item, .. } => {
                    (path, Kind::Resolve, "completionItem/resolve", item.raw)
                }
                Request::Hover { byte, .. } => (path, Kind::Hover, "textDocument/hover", tdp(byte)),
                Request::Definition { byte, .. } => {
                    (path, Kind::Definition, "textDocument/definition", tdp(byte))
                }
                Request::DocumentSymbols { .. } => (
                    path,
                    Kind::Symbols,
                    "textDocument/documentSymbol",
                    json!({"textDocument": {"uri": d.uri}}),
                ),
            }
        };
        let sid = self.call(method, params, Pending::User { id, path, kind });
        self.by_user.insert(id, sid);
    }

    /// Handles a message from the server. True when the shutdown
    /// request was answered.
    fn message(&mut self, m: Message) -> bool {
        if tracing::enabled!(tracing::Level::TRACE) {
            tracing::trace!(server = %self.name, "← {}", m.to_json());
        }
        match m {
            Message::Response { id, result } => {
                let Some(p) = id.as_num().and_then(|n| self.pending.remove(&n)) else {
                    return false;
                };
                match p {
                    Pending::Initialize => self.initialized(result),
                    Pending::Shutdown => return true,
                    Pending::User { id, path, kind } => {
                        self.by_user.remove(&id);
                        let reply = match result {
                            Err(e) if e.code == -32800 => return false, // cancelled
                            Err(e) => Reply::Error(e.message),
                            Ok(v) => self.convert(kind, &path, v),
                        };
                        self.emit(Event::Reply { id, reply });
                    }
                }
            }
            Message::Notification { method, params } => self.notification(&method, params),
            Message::Request { id, method, params } => {
                let r = self.server_request(&method, params);
                self.respond(id, r);
            }
        }
        false
    }

    fn convert(&self, kind: Kind, path: &Path, v: Value) -> Reply {
        let enc = self.caps.encoding;
        if let Kind::Definition = kind {
            return convert::locations(v, enc);
        }
        let Some(d) = self.docs.get(path) else {
            return Reply::Error("the document was closed".into());
        };
        let l = self.lines(d);
        match kind {
            Kind::Completion => convert::completion(v, &l),
            Kind::Resolve => match convert::completion_item(v, &l) {
                Some(c) => Reply::Resolved(Box::new(c)),
                None => Reply::Error("bad completion item".into()),
            },
            Kind::Hover => convert::hover(v, &l),
            Kind::Symbols => convert::symbols(v, &l),
            Kind::Definition => unreachable!(),
        }
    }

    fn notification(&mut self, method: &str, params: Value) {
        match method {
            "textDocument/publishDiagnostics" => {
                let Ok(p) = serde_json::from_value::<lsp_types::PublishDiagnosticsParams>(params)
                else {
                    return;
                };
                let Some(path) = uri_to_path(p.uri.as_str()) else {
                    return;
                };
                let doc = self.docs.get(&path);
                // Diagnostics for an older version than the text we have
                // would land in the wrong places; the server sends new
                // ones for the current version.
                if let (Some(v), Some(d)) = (p.version, doc)
                    && v < d.version
                {
                    return;
                }
                let lines = doc.map(|d| self.lines(d));
                let diagnostics = convert::diagnostics(p.diagnostics, lines.as_ref());
                self.emit(Event::Diagnostics {
                    path,
                    version: p.version,
                    encoding: self.caps.encoding,
                    diagnostics,
                });
            }
            "$/progress" => {
                let Ok(p) = serde_json::from_value::<lsp_types::ProgressParams>(params) else {
                    return;
                };
                let token = match p.token {
                    lsp_types::NumberOrString::Number(n) => n.to_string(),
                    lsp_types::NumberOrString::String(s) => s,
                };
                use lsp_types::{ProgressParamsValue as P, WorkDoneProgress as W};
                let P::WorkDone(w) = p.value;
                let e = match w {
                    W::Begin(b) => Event::Progress {
                        token,
                        title: Some(b.title),
                        message: b.message,
                        percentage: b.percentage,
                        done: false,
                    },
                    W::Report(r) => Event::Progress {
                        token,
                        title: None,
                        message: r.message,
                        percentage: r.percentage,
                        done: false,
                    },
                    W::End(e) => Event::Progress {
                        token,
                        title: None,
                        message: e.message,
                        percentage: None,
                        done: true,
                    },
                };
                self.emit(e);
            }
            "window/logMessage" => {
                let text = params
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                self.log(format!("[{}] {text}", self.name));
            }
            "window/showMessage" => self.show_message(&params),
            _ => tracing::debug!("lsp {}: ignoring {method}", self.name),
        }
    }

    fn show_message(&self, params: &Value) {
        let level = params.get("type").and_then(Value::as_u64).unwrap_or(3) as u8;
        let text = params
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        self.log(format!("[{}] {text}", self.name));
        self.emit(Event::ShowMessage { level, text });
    }

    fn server_request(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        match method {
            "workspace/configuration" => {
                let items = params
                    .get("items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                Ok(Value::Array(
                    items
                        .iter()
                        .map(|i| self.settings_for(i.get("section").and_then(Value::as_str)))
                        .collect(),
                ))
            }
            "workspace/workspaceFolders" => {
                let uri = path_to_uri_string(&self.root);
                let name = self
                    .root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                Ok(json!([{"uri": uri, "name": name}]))
            }
            "window/workDoneProgress/create"
            | "client/registerCapability"
            | "client/unregisterCapability"
            | "workspace/semanticTokens/refresh"
            | "workspace/inlayHint/refresh"
            | "workspace/codeLens/refresh"
            | "workspace/diagnostic/refresh"
            | "workspace/inlineValue/refresh" => Ok(Value::Null),
            "window/showMessageRequest" => {
                self.show_message(&params);
                Ok(Value::Null)
            }
            "workspace/applyEdit" => Ok(
                json!({"applied": false, "failureReason": "Patina does not apply workspace edits yet"}),
            ),
            _ => Err(RpcError::new(
                RpcError::METHOD_NOT_FOUND,
                format!("{method} is not supported"),
            )),
        }
    }
}
