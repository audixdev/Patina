//! A terminal session: a shell on a PTY, parsed into `alacritty_terminal`'s
//! grid by its I/O thread.
//!
//! The I/O thread (alacritty's `EventLoop`) reads the PTY, feeds the VT
//! parser under a fair mutex and reports through [`TermEvent`]s. Wakeups
//! are coalesced: one is outstanding until the UI calls
//! [`Session::take_wakeup`] (when it paints), so a flood of output costs
//! the UI one message per frame, not one per read.

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::Rgb;
use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// What a session reports to the application (from its I/O thread).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermEvent {
    /// New output to paint. Not sent again until [`Session::take_wakeup`].
    Wakeup,
    /// The application set the title (OSC 0/2); `None`: reset it.
    Title(Option<String>),
    Bell,
    /// The application asked to copy text (OSC 52).
    Copy(String),
    /// The shell exited, with its exit code when it had one.
    Exited(Option<i32>),
}

pub type Notify = Arc<dyn Fn(TermEvent) + Send + Sync>;

/// How to start the shell.
#[derive(Clone, Debug, Default)]
pub struct SpawnOptions {
    /// Program and arguments; `None`: the user's login shell (`$SHELL`, or
    /// the passwd entry).
    pub shell: Option<(String, Vec<String>)>,
    pub cwd: Option<PathBuf>,
    /// Extra environment variables (on top of `TERM`, `COLORTERM`,
    /// `TERM_PROGRAM`).
    pub env: HashMap<String, String>,
    /// Lines of scrollback.
    pub scrollback: usize,
}

/// Grid size in cells plus the cell size in pixels (for `TIOCSWINSZ`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_w: u16,
    pub cell_h: u16,
}

impl GridSize {
    fn window(self) -> WindowSize {
        WindowSize {
            num_lines: self.rows.max(1),
            num_cols: self.cols.max(2),
            cell_width: self.cell_w.max(1),
            cell_height: self.cell_h.max(1),
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        self.rows.max(1) as usize
    }

    fn columns(&self) -> usize {
        self.cols.max(2) as usize
    }
}

/// Colors the terminal answers OSC 4/10/11 queries with.
pub type QueryPalette = Arc<Mutex<HashMap<usize, Rgb>>>;

/// Receives the parser's events on the I/O thread.
#[derive(Clone)]
pub struct Listener {
    notify: Notify,
    pending_wakeup: Arc<AtomicBool>,
    writer: Arc<OnceLock<EventLoopSender>>,
    size: Arc<Mutex<WindowSize>>,
    palette: QueryPalette,
    exited: Arc<AtomicBool>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup => {
                if !self.pending_wakeup.swap(true, Ordering::AcqRel) {
                    (self.notify)(TermEvent::Wakeup);
                }
            }
            Event::Title(t) => (self.notify)(TermEvent::Title(Some(t))),
            Event::ResetTitle => (self.notify)(TermEvent::Title(None)),
            Event::Bell => (self.notify)(TermEvent::Bell),
            Event::ClipboardStore(_, text) => (self.notify)(TermEvent::Copy(text)),
            Event::PtyWrite(text) => self.write(text.into_bytes()),
            Event::ColorRequest(index, format) => {
                let rgb = self
                    .palette
                    .lock()
                    .ok()
                    .and_then(|p| p.get(&index).copied());
                if let Some(rgb) = rgb {
                    self.write(format(rgb).into_bytes());
                }
            }
            Event::TextAreaSizeRequest(format) => {
                let size = *self.size.lock().expect("size lock");
                self.write(format(size).into_bytes());
            }
            Event::ChildExit(status) => {
                if !self.exited.swap(true, Ordering::AcqRel) {
                    (self.notify)(TermEvent::Exited(status.code()));
                }
            }
            Event::Exit => {
                if !self.exited.swap(true, Ordering::AcqRel) {
                    (self.notify)(TermEvent::Exited(None));
                }
            }
            // Clipboard reads (OSC 52 query) are refused; cursor blinking
            // and mouse-cursor changes have no UI here yet.
            Event::ClipboardLoad(..) | Event::CursorBlinkingChange | Event::MouseCursorDirty => {}
        }
    }
}

impl Listener {
    fn write(&self, bytes: Vec<u8>) {
        if let Some(w) = self.writer.get() {
            let _ = w.send(Msg::Input(Cow::Owned(bytes)));
        }
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub struct Session {
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    listener: Listener,
    size: GridSize,
    pid: u32,
    id: u64,
    cwd: Option<PathBuf>,
    io_thread: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    /// Starts the shell on a new PTY of `size`.
    pub fn spawn(opts: &SpawnOptions, size: GridSize, notify: Notify) -> io::Result<Session> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let mut env = HashMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ("TERM_PROGRAM".to_owned(), "patina".to_owned()),
            (
                "TERM_PROGRAM_VERSION".to_owned(),
                env!("CARGO_PKG_VERSION").to_owned(),
            ),
        ]);
        env.extend(opts.env.clone());
        let options = tty::Options {
            shell: opts
                .shell
                .clone()
                .map(|(program, args)| tty::Shell::new(program, args)),
            working_directory: opts.cwd.clone(),
            drain_on_exit: true,
            env,
        };
        let pty = tty::new(&options, size.window(), id)?;
        let pid = pty.child().id();

        let listener = Listener {
            notify,
            pending_wakeup: Arc::new(AtomicBool::new(false)),
            writer: Arc::new(OnceLock::new()),
            size: Arc::new(Mutex::new(size.window())),
            palette: Arc::default(),
            exited: Arc::new(AtomicBool::new(false)),
        };
        let config = Config {
            scrolling_history: opts.scrollback,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let event_loop = EventLoop::new(term.clone(), listener.clone(), pty, true, false)?;
        let sender = event_loop.channel();
        let _ = listener.writer.set(sender.clone());
        let handle = event_loop.spawn();
        // The PTY is dropped (SIGHUP + wait for the child) where the
        // thread is joined: here, never on the UI thread.
        let io_thread = std::thread::Builder::new()
            .name("patina-term-join".into())
            .spawn(move || {
                let _ = handle.join();
            })?;
        Ok(Session {
            term,
            sender,
            listener,
            size,
            pid,
            id,
            cwd: opts.cwd.clone(),
            io_thread: Some(io_thread),
        })
    }

    /// Sends bytes to the shell.
    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let _ = self.sender.send(Msg::Input(bytes.into()));
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    /// Resizes the grid and the PTY (no-op when unchanged).
    pub fn resize(&mut self, size: GridSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        *self.listener.size.lock().expect("size lock") = size.window();
        self.term.lock().resize(size);
        let _ = self.sender.send(Msg::Resize(size.window()));
    }

    /// Locks the grid (briefly: the I/O thread waits meanwhile).
    pub fn lock(&self) -> impl std::ops::DerefMut<Target = Term<Listener>> + '_ {
        self.term.lock()
    }

    /// Re-arms the wakeup notification; call before reading the grid.
    pub fn take_wakeup(&self) {
        self.listener.pending_wakeup.store(false, Ordering::Release);
    }

    pub fn has_exited(&self) -> bool {
        self.listener.exited.load(Ordering::Acquire)
    }

    /// Colors to answer OSC 4/10/11 queries with (index as in
    /// `alacritty_terminal`: 0–255, 256 foreground, 257 background).
    pub fn query_palette(&self) -> &QueryPalette {
        &self.listener.palette
    }

    /// The shell's process id.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Unique per process; also the PTY's `WINDOWID`.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The directory the shell started in.
    pub fn initial_cwd(&self) -> Option<&PathBuf> {
        self.cwd.as_ref()
    }

    /// The shell's current directory, where the OS tells (Linux: `/proc`).
    pub fn current_cwd(&self) -> Option<PathBuf> {
        if cfg!(target_os = "linux") {
            std::fs::read_link(format!("/proc/{}/cwd", self.pid)).ok()
        } else {
            None
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
        // Detach: the join thread drops the PTY.
        drop(self.io_thread.take());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn size() -> GridSize {
        GridSize {
            cols: 40,
            rows: 10,
            cell_w: 8,
            cell_h: 16,
        }
    }

    fn spawn(program: &str, args: &[&str]) -> (Session, mpsc::Receiver<TermEvent>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let opts = SpawnOptions {
            shell: Some((program.into(), args.iter().map(|s| s.to_string()).collect())),
            cwd: Some(std::env::temp_dir()),
            env: HashMap::from([("PS1".into(), "$ ".into())]),
            scrollback: 100,
        };
        let notify: Notify = Arc::new(move |e| {
            let _ = tx.lock().unwrap().send(e);
        });
        (Session::spawn(&opts, size(), notify).expect("spawn"), rx)
    }

    fn screen(s: &Session) -> String {
        let term = s.lock();
        let mut out = String::new();
        for l in 0..term.screen_lines() as i32 {
            let row = &term.grid()[alacritty_terminal::index::Line(l)];
            for c in 0..term.columns() {
                out.push(row[alacritty_terminal::index::Column(c)].c);
            }
            out.push('\n');
        }
        out
    }

    /// Waits until the screen contains `needle`, re-arming wakeups.
    fn wait_for(s: &Session, rx: &mpsc::Receiver<TermEvent>, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            s.take_wakeup();
            let text = screen(s);
            if text.contains(needle) {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {needle:?}:\n{text}"
            );
            // Keep the exit for `wait_exit`.
            if let Ok(e @ TermEvent::Exited(_)) = rx.recv_timeout(Duration::from_millis(50)) {
                EXITS.with(|x| x.borrow_mut().push(e));
            }
        }
    }

    thread_local! {
        static EXITS: std::cell::RefCell<Vec<TermEvent>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn wait_exit(rx: &mpsc::Receiver<TermEvent>) -> Option<i32> {
        if let Some(TermEvent::Exited(code)) = EXITS.with(|x| x.borrow_mut().pop()) {
            return code;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(TermEvent::Exited(code)) = rx.recv_timeout(Duration::from_millis(100)) {
                return code;
            }
        }
        panic!("no exit event");
    }

    #[test]
    fn output_reaches_the_grid_and_the_exit_code_is_reported() {
        let (s, rx) = spawn(
            "sh",
            &["-c", "printf 'hello\\033[31m red\\033[0m\\n'; exit 3"],
        );
        wait_for(&s, &rx, "hello red");
        assert_eq!(wait_exit(&rx), Some(3));
        assert!(s.has_exited());
    }

    #[test]
    fn input_round_trips_through_the_shell() {
        let (s, rx) = spawn("sh", &[]);
        s.write(&b"echo $((6*7)) $TERM_PROGRAM\r"[..]);
        wait_for(&s, &rx, "42 patina");
        s.write(&b"exit\r"[..]);
        assert_eq!(wait_exit(&rx), Some(0));
    }

    #[test]
    fn resize_reaches_the_pty() {
        let (mut s, rx) = spawn("sh", &[]);
        s.resize(GridSize {
            cols: 33,
            rows: 7,
            ..size()
        });
        assert_eq!(s.lock().columns(), 33);
        s.write(&b"stty size\r"[..]);
        wait_for(&s, &rx, "7 33");
    }

    #[test]
    fn dropping_a_session_ends_the_shell() {
        let (s, _rx) = spawn("sh", &[]);
        let pid = s.pid();
        drop(s);
        let deadline = Instant::now() + Duration::from_secs(10);
        // The join thread sends SIGHUP and reaps the shell.
        while cfg!(target_os = "linux") && std::path::Path::new(&format!("/proc/{pid}")).exists() {
            assert!(Instant::now() < deadline, "shell {pid} still running");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
