//! Talks to a real language server and prints timings (manual check and
//! `docs/perf.md`):
//!
//! ```text
//! cargo run -p patina-lsp --example lsp-probe -- FILE LANGUAGE_ID [NEEDLE]
//! ```
//!
//! Opens FILE with the default server for LANGUAGE_ID, waits for
//! diagnostics (up to 60 s), then asks for hover, completion and the
//! definition just after the first occurrence of NEEDLE, and the document
//! symbols.

use patina_lsp::{Client, CompletionTrigger, Event, Reply, Request, config};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let file = std::fs::canonicalize(args.next().expect("FILE")).expect("file exists");
    let lang = args.next().expect("LANGUAGE_ID");
    let needle = args.next();
    let (servers, _) = config::servers(None);
    let cfg = servers
        .into_iter()
        .find(|s| s.languages.contains(&lang))
        .expect("a server for the language");
    let program = config::find_program(&cfg.command[0]).expect("server on PATH");
    println!("server: {} ({})", cfg.name, program.display());
    let root = config::root_for(&file, None, &cfg.root_markers);
    println!("root: {}", root.display());
    let text = std::fs::read_to_string(&file).unwrap();
    let rope = ropey::Rope::from_str(&text);

    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let sink: patina_lsp::Sink = Arc::new(move |e| {
        let _ = tx.lock().unwrap().send(e);
    });
    let t0 = Instant::now();
    let client = Client::start(1, &cfg, &root, Arc::new(serde_json::Value::Null), sink).unwrap();
    client.open(file.clone(), &lang, 1, rope);
    let wait = |what: &str, f: &mut dyn FnMut(&Event) -> bool, limit: Duration| {
        let start = Instant::now();
        while start.elapsed() < limit {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(e) => {
                    if let Event::Log(l) = &e.event
                        && std::env::var_os("PROBE_LOG").is_some()
                    {
                        println!("  log: {l}");
                    }
                    if f(&e.event) {
                        println!("{what}: {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
                        return true;
                    }
                }
                Err(_) => continue,
            }
        }
        println!("{what}: timed out");
        false
    };
    wait(
        "initialize",
        &mut |e| matches!(e, Event::Initialized { .. }),
        Duration::from_secs(10),
    );
    wait(
        "first diagnostics after initialize",
        &mut |e| {
            if let Event::Diagnostics { diagnostics, .. } = e {
                println!("  {} diagnostics", diagnostics.len());
                return true;
            }
            false
        },
        Duration::from_secs(60),
    );
    println!(
        "total since start: {:.1} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    let at = needle
        .and_then(|n| text.find(&n).map(|i| i + n.len()))
        .unwrap_or(0);
    let mut id = 10;
    let mut ask = |name: &str, req: Request| {
        id += 1;
        let want = id;
        client.request(want, req);
        wait(
            name,
            &mut |e| match e {
                Event::Reply { id, reply } if *id == want => {
                    match reply {
                        Reply::Hover(h) => println!(
                            "  {:?}",
                            h.as_ref()
                                .map(|h| h.0.lines().next().unwrap_or("").to_owned())
                        ),
                        Reply::Completion { items, incomplete } => println!(
                            "  {} items (incomplete: {incomplete}), first: {:?}",
                            items.len(),
                            items.first().map(|i| &i.label)
                        ),
                        Reply::Locations(l) => println!("  {l:?}"),
                        Reply::Symbols(s) => println!("  {} symbols", s.len()),
                        Reply::Error(e) => println!("  error: {e}"),
                        Reply::Resolved(_) => {}
                    }
                    true
                }
                _ => false,
            },
            Duration::from_secs(30),
        );
    };
    for round in 0..2 {
        println!("-- round {round}");
        ask(
            "hover",
            Request::Hover {
                path: file.clone(),
                byte: at.saturating_sub(1),
            },
        );
        ask(
            "completion",
            Request::Completion {
                path: file.clone(),
                byte: at,
                trigger: CompletionTrigger::Invoked,
            },
        );
        ask(
            "definition",
            Request::Definition {
                path: file.clone(),
                byte: at.saturating_sub(1),
            },
        );
        ask(
            "document symbols",
            Request::DocumentSymbols { path: file.clone() },
        );
    }
    let t = Instant::now();
    client.shutdown();
    println!("shutdown: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
}
