//! Patina's bridge to the Node extension host.
//!
//! * [`rpc`] — JSON-RPC 2.0 with `Content-Length` framing over stdio.
//! * [`vsix`] — installing `.vsix` archives and reading their manifests.
//! * [`HostProcess`] — one running Node host, bidirectional requests.
//! * [`ExtensionManager`] — knows installed extensions and starts the host
//!   **lazily**, only when something needs an extension to activate.
//!
//! Protocol (host-side implementation in `exthost/src/main.js`):
//!
//! core → host: `initialize`, `extension/activate`, `command/execute`,
//!              `shutdown`
//! host → core: `command/registered` (notification), `command/execute`
//!              (for commands the core owns), `window/showMessage`, `log`

pub use patina_rpc as rpc;
pub mod vsix;

use rpc::{Message, RpcError};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{self, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vsix::InstalledExtension;

/// Handles requests and notifications the host sends to the core.
/// Returns the response for requests; ignored for notifications.
pub type CoreHandler = dyn Fn(&str, Value) -> Result<Value, RpcError> + Send + Sync;

/// How to launch the host.
#[derive(Debug, Clone)]
pub struct HostConfig {
    /// Node executable. Defaults to `$PATINA_NODE` or `node` on `PATH`.
    pub node: PathBuf,
    /// Path to `exthost/src/main.js`.
    pub entry: PathBuf,
    pub request_timeout: Duration,
}

impl HostConfig {
    pub fn new(entry: impl Into<PathBuf>) -> Self {
        Self {
            node: std::env::var_os("PATINA_NODE")
                .map(PathBuf::from)
                .unwrap_or_else(|| "node".into()),
            entry: entry.into(),
            request_timeout: Duration::from_secs(10),
        }
    }
}

type Pending = Arc<Mutex<HashMap<u64, Sender<Result<Value, RpcError>>>>>;

/// A running extension host process.
pub struct HostProcess {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    next_id: AtomicU64,
    timeout: Duration,
    /// Time from spawn until `initialize` answered.
    pub startup: Duration,
}

impl HostProcess {
    pub fn spawn(cfg: &HostConfig, handler: Arc<CoreHandler>) -> io::Result<Self> {
        let t0 = Instant::now();
        let mut child = Command::new(&cfg.node)
            .arg(&cfg.entry)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            // The host must never phone home; also keeps Node quiet.
            .env("NODE_NO_WARNINGS", "1")
            .spawn()?;
        let stdin = Arc::new(Mutex::new(child.stdin.take().expect("piped stdin")));
        let stdout = child.stdout.take().expect("piped stdout");
        let pending: Pending = Arc::default();

        {
            let pending = pending.clone();
            let stdin = stdin.clone();
            std::thread::Builder::new()
                .name("exthost-reader".into())
                .spawn(move || reader_loop(BufReader::new(stdout), pending, stdin, handler))?;
        }

        let mut host = Self {
            child,
            stdin,
            pending,
            next_id: AtomicU64::new(1),
            timeout: cfg.request_timeout,
            startup: Duration::ZERO,
        };
        host.request(
            "initialize",
            json!({ "coreVersion": env!("CARGO_PKG_VERSION") }),
        )
        .map_err(io::Error::other)?;
        host.startup = t0.elapsed();
        Ok(host)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().expect("pending lock").insert(id, tx);
        let msg = Message::Request {
            id: id.into(),
            method: method.into(),
            params,
        };
        if let Err(e) = rpc::write_message(&mut *self.stdin.lock().expect("stdin lock"), &msg) {
            self.pending.lock().expect("pending lock").remove(&id);
            return Err(RpcError::new(
                RpcError::INTERNAL,
                format!("host write failed: {e}"),
            ));
        }
        match rx.recv_timeout(self.timeout) {
            Ok(r) => r,
            Err(_) => {
                self.pending.lock().expect("pending lock").remove(&id);
                Err(RpcError::new(
                    RpcError::INTERNAL,
                    format!("{method}: host timed out"),
                ))
            }
        }
    }

    /// Asks the host to deactivate extensions and exit; kills it if it hangs.
    pub fn shutdown(mut self) {
        let _ = self.request("shutdown", Value::Null);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for HostProcess {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn reader_loop(
    mut r: BufReader<std::process::ChildStdout>,
    pending: Pending,
    stdin: Arc<Mutex<ChildStdin>>,
    handler: Arc<CoreHandler>,
) {
    loop {
        let msg = match rpc::read_message(&mut r) {
            Ok(Some(m)) => m,
            Ok(None) => break,
            Err(e) => {
                eprintln!("exthost: bad message from host: {e}");
                break;
            }
        };
        match msg {
            Message::Response { id, result } => {
                if let Some(tx) = id
                    .as_num()
                    .and_then(|id| pending.lock().expect("pending lock").remove(&id))
                {
                    let _ = tx.send(result);
                }
            }
            Message::Notification { method, params } => {
                let _ = handler(&method, params);
            }
            Message::Request { id, method, params } => {
                // Host→core requests may block (e.g. a modal message), so
                // answer them off the reader thread.
                let handler = handler.clone();
                let stdin = stdin.clone();
                std::thread::spawn(move || {
                    let result = handler(&method, params);
                    let resp = Message::Response { id, result };
                    let _ = rpc::write_message(&mut *stdin.lock().expect("stdin lock"), &resp);
                });
            }
        }
    }
    // Host exited: fail everything still waiting.
    for (_, tx) in pending.lock().expect("pending lock").drain() {
        let _ = tx.send(Err(RpcError::new(
            RpcError::INTERNAL,
            "extension host exited",
        )));
    }
}

/// Installed extensions plus the lazily started host.
pub struct ExtensionManager {
    cfg: HostConfig,
    handler: Arc<CoreHandler>,
    extensions: Vec<InstalledExtension>,
    host: Option<HostProcess>,
    activated: HashSet<String>,
}

impl ExtensionManager {
    pub fn new(cfg: HostConfig, handler: Arc<CoreHandler>) -> Self {
        Self {
            cfg,
            handler,
            extensions: Vec::new(),
            host: None,
            activated: HashSet::new(),
        }
    }

    pub fn add(&mut self, ext: InstalledExtension) {
        self.extensions.push(ext);
    }

    pub fn host(&self) -> Option<&HostProcess> {
        self.host.as_ref()
    }

    fn ensure_host(&mut self) -> Result<&HostProcess, RpcError> {
        if self.host.is_none() {
            let h = HostProcess::spawn(&self.cfg, self.handler.clone())
                .map_err(|e| RpcError::new(RpcError::INTERNAL, format!("start host: {e}")))?;
            self.host = Some(h);
        }
        Ok(self.host.as_ref().expect("just started"))
    }

    /// Activates every extension whose activation events match `command`.
    /// Returns how many were activated by this call.
    pub fn activate_for_command(&mut self, command: &str) -> Result<usize, RpcError> {
        let todo: Vec<InstalledExtension> = self
            .extensions
            .iter()
            .filter(|e| !self.activated.contains(&e.manifest.id()))
            .filter(|e| e.manifest.activates_on_command(command))
            .cloned()
            .collect();
        for ext in &todo {
            let host = self.ensure_host()?;
            host.request(
                "extension/activate",
                json!({
                    "id": ext.manifest.id(),
                    "root": ext.root,
                    "main": ext.manifest.main,
                    "reason": format!("onCommand:{command}"),
                }),
            )?;
            self.activated.insert(ext.manifest.id());
        }
        Ok(todo.len())
    }

    /// Runs an extension command, activating its extension (and starting the
    /// host) first if needed.
    pub fn execute_command(&mut self, command: &str, args: Value) -> Result<Value, RpcError> {
        self.activate_for_command(command)?;
        let host = self.host.as_ref().ok_or_else(|| {
            RpcError::new(
                RpcError::METHOD_NOT_FOUND,
                format!("command '{command}' not found"),
            )
        })?;
        host.request(
            "command/execute",
            json!({ "command": command, "args": args }),
        )
    }

    pub fn shutdown(&mut self) {
        if let Some(h) = self.host.take() {
            h.shutdown();
        }
        self.activated.clear();
    }
}
