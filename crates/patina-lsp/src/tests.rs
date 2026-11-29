//! The client against an in-process fake server over pipes.

use crate::client::Client;
use crate::config::ServerConfig;
use crate::types::*;
use patina_rpc::{Id, Message, read_message, write_message};
use patina_text::Buffer;
use serde_json::{Value, json};
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn config() -> ServerConfig {
    ServerConfig {
        name: "fake".into(),
        command: vec!["fake".into()],
        languages: vec!["rust".into()],
        enabled: true,
        initialization_options: None,
        settings: Some(json!({"fake": {"fromServerConfig": true}})),
        env: Vec::new(),
        root_markers: Vec::new(),
    }
}

/// What the fake server saw.
#[derive(Default)]
struct Seen {
    notifications: Vec<(String, Value)>,
    /// The document text as the server reconstructs it from changes.
    text: String,
    config_answer: Option<Value>,
    cancelled: Vec<Value>,
}

type Transport = (
    Box<dyn std::io::Read + Send>,
    Box<dyn std::io::Write + Send>,
    Arc<Mutex<Seen>>,
);

/// Runs a fake server on the other ends of the pipes. `encoding` is what
/// it announces.
fn fake_server(encoding: &'static str, incremental: bool) -> Transport {
    let (client_r, server_w) = std::io::pipe().unwrap();
    let (server_r, client_w) = std::io::pipe().unwrap();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s = seen.clone();
    std::thread::spawn(move || {
        let mut r = BufReader::new(server_r);
        let mut w = server_w;
        let enc = match encoding {
            "utf-8" => crate::Encoding::Utf8,
            _ => crate::Encoding::Utf16,
        };
        let mut uri = String::new();
        let mut version = 0;
        while let Ok(Some(m)) = read_message(&mut r) {
            match m {
                Message::Request { id, method, params } => {
                    let result = match method.as_str() {
                        "initialize" => {
                            assert_eq!(
                                params["capabilities"]["general"]["positionEncodings"][0],
                                "utf-8"
                            );
                            // Ask for configuration before answering.
                            write_message(
                                &mut w,
                                &Message::Request {
                                    id: Id::Str("cfg".into()),
                                    method: "workspace/configuration".into(),
                                    params: json!({"items": [{"section": "fake"}]}),
                                },
                            )
                            .unwrap();
                            json!({"capabilities": {
                                "positionEncoding": encoding,
                                "textDocumentSync": {"openClose": true, "change": if incremental {2} else {1}, "save": {"includeText": false}},
                                "completionProvider": {"triggerCharacters": ["."], "resolveProvider": true},
                                "hoverProvider": true,
                                "definitionProvider": true,
                                "documentSymbolProvider": true,
                            }, "serverInfo": {"name": "fake-ls", "version": "1.0"}})
                        }
                        "textDocument/completion" => {
                            let p = &params["position"];
                            json!({"isIncomplete": false, "items": [
                                {"label": "len", "kind": 2, "textEdit": {"range": {"start": p, "end": p}, "newText": "len()"}},
                                {"label": "push", "data": 7}
                            ]})
                        }
                        "completionItem/resolve" => {
                            let mut it = params.clone();
                            it["documentation"] = json!("Appends an element.");
                            it
                        }
                        "textDocument/hover" => {
                            json!({"contents": {"kind": "markdown", "value": "```rust\nfn main()\n```"},
                                   "range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 7}}})
                        }
                        "textDocument/definition" => {
                            json!({"uri": uri, "range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 7}}})
                        }
                        "textDocument/documentSymbol" => json!([]),
                        "shutdown" => Value::Null,
                        _ => Value::Null,
                    };
                    if method == "textDocument/documentSymbol" {
                        // Never answer: the test cancels it.
                        continue;
                    }
                    write_message(
                        &mut w,
                        &Message::Response {
                            id,
                            result: Ok(result),
                        },
                    )
                    .unwrap();
                }
                Message::Response { id, result } => {
                    if id == Id::Str("cfg".into()) {
                        s.lock().unwrap().config_answer = result.ok();
                    }
                }
                Message::Notification { method, params } => {
                    let mut st = s.lock().unwrap();
                    match method.as_str() {
                        "textDocument/didOpen" => {
                            st.text = params["textDocument"]["text"].as_str().unwrap().into();
                            uri = params["textDocument"]["uri"].as_str().unwrap().into();
                            version = params["textDocument"]["version"].as_i64().unwrap();
                        }
                        "textDocument/didChange" => {
                            let changes: Vec<lsp_types::TextDocumentContentChangeEvent> =
                                serde_json::from_value(params["contentChanges"].clone()).unwrap();
                            crate::sync::apply(&mut st.text, &changes, enc);
                            version = params["textDocument"]["version"].as_i64().unwrap();
                        }
                        "$/cancelRequest" => st.cancelled.push(params.clone()),
                        _ => {}
                    }
                    st.notifications.push((method.clone(), params));
                    if method == "exit" {
                        return;
                    }
                    if method == "textDocument/didChange" || method == "textDocument/didOpen" {
                        drop(st);
                        write_message(
                            &mut w,
                            &Message::Notification {
                                method: "textDocument/publishDiagnostics".into(),
                                params: json!({"uri": uri, "version": version, "diagnostics": [
                                    {"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 2}},
                                     "severity": 2, "message": "unused", "source": "fake", "code": 42, "tags": [1]}
                                ]}),
                            },
                        )
                        .unwrap();
                        write_message(
                            &mut w,
                            &Message::Notification {
                                method: "$/progress".into(),
                                params: json!({"token": 1, "value": {"kind": "begin", "title": "Indexing", "percentage": 10}}),
                            },
                        )
                        .unwrap();
                    }
                }
            }
        }
    });
    (Box::new(client_r), Box::new(client_w), seen)
}

struct Harness {
    client: Option<Client>,
    events: mpsc::Receiver<ServerEvent>,
    seen: Arc<Mutex<Seen>>,
}

impl Harness {
    fn new(encoding: &'static str, incremental: bool) -> Self {
        let (r, w, seen) = fake_server(encoding, incremental);
        let (tx, events) = mpsc::channel();
        let tx = Mutex::new(tx);
        let sink: crate::Sink = Arc::new(move |e| {
            let _ = tx.lock().unwrap().send(e);
        });
        let user = Arc::new(json!({"fake.fromUser": 1, "other.key": 2}));
        let client = Client::with_io(
            9,
            &config(),
            std::path::Path::new("/w"),
            user,
            sink,
            r,
            w,
            None,
            None,
        );
        Harness {
            client: Some(client),
            events,
            seen,
        }
    }

    fn client(&self) -> &Client {
        self.client.as_ref().unwrap()
    }

    /// Next event matching `f` (others are skipped).
    fn wait<T>(&self, mut f: impl FnMut(&Event) -> Option<T>) -> T {
        loop {
            let e = self
                .events
                .recv_timeout(Duration::from_secs(5))
                .expect("event in time");
            assert_eq!(e.server, 9);
            if let Some(t) = f(&e.event) {
                return t;
            }
        }
    }

    fn reply(&self, want: u64) -> Reply {
        self.wait(|e| match e {
            Event::Reply { id, reply } if *id == want => Some(reply.clone()),
            _ => None,
        })
    }
}

fn path() -> PathBuf {
    PathBuf::from("/w/src/main.rs")
}

#[test]
fn lifecycle_sync_and_requests() {
    for (enc, incremental) in [("utf-8", true), ("utf-16", true), ("utf-16", false)] {
        let h = Harness::new(enc, incremental);
        let mut b = Buffer::from_str("fn main() {\n    let v = Vec::new();\n}\n");
        // Commands before `initialize` returns are queued.
        h.client().open(path(), "rust", 1, b.rope().clone());
        let caps = h.wait(|e| match e {
            Event::Initialized {
                capabilities,
                server_name,
                ..
            } => {
                assert_eq!(server_name.as_deref(), Some("fake-ls"));
                Some(capabilities.clone())
            }
            _ => None,
        });
        assert!(caps.completion && caps.hover && caps.definition && caps.completion_resolve);
        assert_eq!(caps.completion_triggers, vec!["."]);

        let d = h.wait(|e| match e {
            Event::Diagnostics {
                diagnostics,
                version,
                ..
            } => Some((diagnostics.clone(), *version)),
            _ => None,
        });
        assert_eq!(d.1, Some(1));
        assert_eq!(d.0[0].bytes, Some(0..2));
        assert_eq!(d.0[0].severity, Severity::Warning);
        assert_eq!(d.0[0].code.as_deref(), Some("42"));
        assert!(d.0[0].unnecessary);

        // Edits with non-ASCII text: the server's copy must match ours.
        b.insert(b.len_chars() - 2, "ü😀");
        b.insert(0, "// é\n");
        let line1 = b.line_to_char(2);
        b.remove(line1..line1 + 4);
        let edits = b.take_text_edits();
        h.client().change(path(), 2, b.rope().clone(), edits);
        let v = h.wait(|e| match e {
            Event::Diagnostics { version, .. } => *version,
            _ => None,
        });
        assert_eq!(v, 2);
        assert_eq!(
            h.seen.lock().unwrap().text,
            b.rope().to_string(),
            "{enc} {incremental}"
        );

        // Completion at the end of "Vec::new()" + resolve.
        let at = b.rope().to_string().find("new()").unwrap() + 3;
        h.client().request(
            1,
            Request::Completion {
                path: path(),
                byte: at,
                trigger: CompletionTrigger::Character('.'),
            },
        );
        let Reply::Completion { items, .. } = h.reply(1) else {
            panic!()
        };
        assert_eq!(items[0].edit.as_ref().unwrap().insert, at..at);
        assert_eq!(items[1].label, "push");
        h.client().request(
            2,
            Request::ResolveCompletion {
                path: path(),
                item: Box::new(items[1].clone()),
            },
        );
        let Reply::Resolved(r) = h.reply(2) else {
            panic!()
        };
        assert_eq!(r.documentation.as_deref(), Some("Appends an element."));
        assert_eq!(r.raw["data"], 7);

        h.client().request(
            3,
            Request::Hover {
                path: path(),
                byte: 8,
            },
        );
        let Reply::Hover(Some((text, range))) = h.reply(3) else {
            panic!()
        };
        assert_eq!(text, "fn main()");
        // Line 0 is now "// é": the range clamps at its end.
        assert_eq!(range, Some(3..5));

        h.client().request(
            4,
            Request::Definition {
                path: path(),
                byte: 8,
            },
        );
        let Reply::Locations(l) = h.reply(4) else {
            panic!()
        };
        assert_eq!(l[0].path, path());

        // A request for a document that is not open fails at once.
        h.client().request(
            5,
            Request::Hover {
                path: PathBuf::from("/nope.rs"),
                byte: 0,
            },
        );
        assert!(matches!(h.reply(5), Reply::Error(_)));

        // Cancelled requests are cancelled on the server and never answered.
        h.client()
            .request(6, Request::DocumentSymbols { path: path() });
        h.client().cancel(6);

        h.client().save(path());
        h.client().close(path());

        let Harness {
            client,
            events,
            seen,
        } = h;
        client.unwrap().shutdown();
        let exited = events
            .try_iter()
            .any(|e| matches!(e.event, Event::Exited { error: None }));
        assert!(exited);
        let s = seen.lock().unwrap();
        let methods: Vec<&str> = s.notifications.iter().map(|n| n.0.as_str()).collect();
        assert!(methods.contains(&"textDocument/didSave"), "{methods:?}");
        assert!(methods.contains(&"textDocument/didClose"));
        assert_eq!(methods.last(), Some(&"exit"));
        assert_eq!(s.cancelled.len(), 1);
        assert_eq!(
            s.config_answer,
            Some(json!([{"fromUser": 1, "fromServerConfig": true}]))
        );
    }
}

#[test]
fn missing_program_fails_to_start() {
    let mut c = config();
    c.command = vec!["surely-not-a-language-server-patina".into()];
    let sink: crate::Sink = Arc::new(|_| {});
    assert!(
        Client::start(
            1,
            &c,
            std::path::Path::new("/"),
            Arc::new(Value::Null),
            sink
        )
        .is_err()
    );
}

#[test]
fn a_crashing_server_reports_exit() {
    let mut c = config();
    c.command = vec!["sh".into(), "-c".into(), "echo boom >&2; exit 3".into()];
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let sink: crate::Sink = Arc::new(move |e| {
        let _ = tx.lock().unwrap().send(e);
    });
    let client = Client::start(1, &c, &std::env::temp_dir(), Arc::new(Value::Null), sink).unwrap();
    client.request(1, Request::DocumentSymbols { path: path() });
    let mut exited = None;
    while let Ok(e) = rx.recv_timeout(Duration::from_secs(5)) {
        if let Event::Exited { error } = e.event {
            exited = Some(error);
            break;
        }
    }
    let err = exited.expect("exit event").expect("an error");
    assert!(err.contains("exited"), "{err}");
    drop(client);
}
