//! The workbench shell (M5): activity bar, side bar (explorer), editor
//! groups with tabs (split, drag between groups), bottom panel, status bar,
//! the command palette, the keybinding engine and settings.
//!
//! Widget tree:
//!
//! ```text
//! root (column)
//! ├─ body (row)
//! │  ├─ activity bar
//! │  └─ outer split [side bar | main split [editor groups split | panel]]
//! ├─ status bar
//! └─ popups (palette, menus), hidden when closed
//! ```
//!
//! Submodules (M6): `find_bar` (in-editor find/replace), `quick_open`
//! (Ctrl+P, Ctrl+G), `search_view` (workspace search), `files` (explorer
//! file operations and file watching).
//!
//! Every editor tab owns an `EditorView`; only the active one in a group
//! is shown. Split Editor copies the document into the new group (a model
//! shared between groups comes later; see `docs/handoff.md`).

use crate::activity::{ACTIVITY_W, ActivityButton};
use crate::commands::{PaletteItem, Registry};
use crate::explorer::{Entry, Explorer};
use crate::keybindings::{Keymap, Resolution};
use crate::keys::KeyPress;
use crate::settings::{self, Settings};
use crate::state::{self, GlobalState, GroupState, LayoutState};
use crate::when::{Context, Value};
use patina_editor::EditorView;
use patina_text::io::{LoadOptions, TextEncoding, load, save};
use patina_text::{Buffer, Editor, IndentStyle, LineEnding};
use patina_ui::event::{Event, KeyEvent, Modifiers, NamedKey, ScrollPhase};
use patina_ui::taffy::{self, Dimension, LengthPercentage};
use patina_ui::theme::Theme;
use patina_ui::widgets::{
    Anchor, Axis, Container, Label, ListModel, Menu, MenuItem, Popup, Sides, Split, Tab, TabBar,
    TextInput, TextRole, Track, Tree, VirtualList,
};
use patina_ui::{Action, ActionKind, App, Bench, Icon, Proxy, Ui, WidgetId};
use serde_json::Value as Json;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

mod files;
mod find_bar;
mod language;
mod lsp;
mod quick_open;
mod search_view;
mod terminal;
mod update;

#[derive(Clone, Debug, Default)]
pub struct ShellConfig {
    /// The opened folder (or a file's parent).
    pub folder: Option<PathBuf>,
    /// File opened in the editor at startup.
    pub file: Option<PathBuf>,
    /// `--wrap`: soft wrap on, whatever the settings say.
    pub wrap: bool,
    /// `--no-lsp`: start no language servers.
    pub no_lsp: bool,
    /// Patina's config directory (settings.json, keybindings.json).
    pub config_dir: Option<PathBuf>,
    /// The state directory (layout per workspace, recent commands).
    pub state_dir: Option<PathBuf>,
    /// Start with the default layout instead of the saved one (benches).
    pub fresh_layout: bool,
    /// Commands to run after startup (`--command`): an ID, optionally
    /// followed by a space and JSON arguments.
    pub commands: Vec<String>,
}

pub enum ShellMsg {
    Dir(PathBuf, Result<Vec<Entry>, String>),
    /// The syntax worker finished parsing this editor's text.
    Syntax(WidgetId),
    Loaded {
        doc: u64,
        path: PathBuf,
        result: Result<Box<Loaded>, String>,
        took: Duration,
    },
    Saved {
        doc: u64,
        path: PathBuf,
        revision: u64,
        result: Result<(), String>,
    },
    /// The workspace's files were listed (Quick Open); `None`: cancelled.
    Files {
        index: Option<std::sync::Arc<patina_workspace::quick_open::PathIndex>>,
        took: Duration,
    },
    /// The watcher saw changes.
    FsChanged(patina_workspace::watch::Changes),
    /// An open file changed on disk and was read again.
    Reloaded {
        doc: u64,
        result: Result<Buffer, String>,
    },
    SearchBatch {
        generation: u64,
        files: Vec<patina_workspace::search::FileMatches>,
    },
    SearchDone {
        generation: u64,
        result: Result<patina_workspace::search::SearchStats, String>,
        took: Duration,
    },
    ReplacedInFiles {
        results: Vec<(PathBuf, Result<usize, String>)>,
        in_editors: usize,
    },
    /// A terminal's session reported something (M9).
    Terminal {
        key: u64,
        event: patina_terminal::TermEvent,
    },
    /// A language server event (M8).
    Lsp(Box<patina_lsp::ServerEvent>),
    /// An update check finished (`manual`: the user ran the command).
    Update {
        manual: bool,
        result: Result<crate::update::Release, String>,
    },
}

/// A file read on the loader thread.
pub struct Loaded {
    editor: Editor,
    encoding: TextEncoding,
    read_only: bool,
    lossy: bool,
}

/// Built-in benchmarks (`patina --bench-type N` / `--bench-scroll N`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorBench {
    /// Alternately type a character and delete it, at the start of the file.
    Type,
    /// Jump 1.37 viewports per frame (every visible line is new), back to
    /// the top at the end.
    Scroll,
    /// Page through 10,000 lines of colored terminal scrollback, one
    /// screen per frame (needs a focused terminal).
    TerminalScroll,
}

/// Colored lines for the terminal benchmark (like `ls --color` and
/// compiler output).
fn terminal_bench_text(lines: usize) -> Vec<u8> {
    let mut s = String::new();
    for i in 0..lines {
        let c = 31 + i % 7;
        s.push_str(&format!(
            "\x1b[1;{c}m{i:>6}\x1b[0m  \x1b[34msrc/module_{}/file_{i}.rs\x1b[0m:{}:{}  \x1b[2mwarning: unused variable `value_{i}`\x1b[0m \x1b[48;5;{}m  \x1b[0m done\r\n",
            i % 13,
            i % 997 + 1,
            i % 80 + 1,
            16 + i % 216
        ));
    }
    s.into_bytes()
}

struct Doc {
    id: u64,
    view: WidgetId,
    path: Option<PathBuf>,
    /// `Untitled-N` for new files.
    untitled: Option<usize>,
    encoding: TextEncoding,
    read_only: bool,
    lossy: bool,
    loading: bool,
    saving: bool,
    /// Focus the editor when its file has loaded.
    focus_on_load: bool,
    /// The dirty state the tab shows (to refresh tabs only on change).
    shown_dirty: bool,
    /// Select (line, char columns) when the file has loaded.
    select_on_load: Option<(usize, std::ops::Range<usize>)>,
    /// The file's modification time when we last read or wrote it (the
    /// watcher skips our own saves).
    mtime: Option<std::time::SystemTime>,
    /// Set by Change Language Mode (a language ID); detection otherwise.
    language_override: Option<&'static str>,
}

fn doc_title(path: Option<&Path>, untitled: Option<usize>) -> String {
    match (path, untitled) {
        (Some(p), _) => p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.display().to_string()),
        (None, Some(n)) => format!("Untitled-{n}"),
        (None, None) => "Untitled".into(),
    }
}

impl Doc {
    fn title(&self) -> String {
        doc_title(self.path.as_deref(), self.untitled)
    }
}

/// A document before its view exists.
struct NewDoc {
    path: Option<PathBuf>,
    untitled: Option<usize>,
    encoding: TextEncoding,
    read_only: bool,
    lossy: bool,
    loading: bool,
}

impl NewDoc {
    fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            untitled: None,
            encoding: TextEncoding::UTF8,
            read_only: false,
            lossy: false,
            loading: false,
        }
    }
}

struct Group {
    root: WidgetId,
    tabs: WidgetId,
    body: WidgetId,
    empty: WidgetId,
    docs: Vec<Doc>,
    active: Option<usize>,
    /// The find bar, built when first opened.
    find: Option<find_bar::FindBar>,
}

/// Side bar views, in activity bar order: (command, title, icon, empty text).
const VIEWS: &[(&str, &str, Icon, &str)] = &[
    (
        "workbench.view.explorer",
        "Explorer",
        Icon::Files,
        "You have not yet opened a folder.",
    ),
    (
        "workbench.view.search",
        "Search",
        Icon::Search,
        "Open a folder to search its files.",
    ),
    (
        "workbench.view.scm",
        "Source Control",
        Icon::GitBranch,
        "Source control arrives in Phase 3.",
    ),
    (
        "workbench.view.extensions",
        "Extensions",
        Icon::Blocks,
        "Extensions arrive in Phase 2.",
    ),
];

/// Panel views: (id, title, empty text).
const PANEL_VIEWS: &[(&str, &str, &str)] = &[
    (
        "workbench.panel.markers",
        "Problems",
        "No problems have been detected in the workspace.",
    ),
    (
        "workbench.panel.output",
        "Output",
        "Output from language servers and tasks arrives in M8.",
    ),
    (terminal::VIEW_ID, "Terminal", ""),
];

const MAX_GROUPS: usize = 8;

#[derive(Clone, Debug, PartialEq)]
enum PaletteMode {
    Commands,
    Themes,
    /// Change Language Mode for the active editor.
    Languages,
    /// VS Code user directories to import from.
    Import(Vec<PathBuf>),
    /// A path for Save As (the input is the path).
    SaveAs(u64),
    /// Quick Open (Ctrl+P), also Go to Line with a `:` prefix.
    Files,
    /// A name for a new file / folder in this folder, or a new name.
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    /// Go to Symbol in Editor (Ctrl+Shift+O) for this document.
    Symbols(u64),
}

impl PaletteMode {
    /// Modes where the input is the answer (no list).
    fn takes_text(&self) -> bool {
        matches!(
            self,
            PaletteMode::SaveAs(_)
                | PaletteMode::NewFile(_)
                | PaletteMode::NewFolder(_)
                | PaletteMode::Rename(_)
        )
    }
}

#[derive(Clone, Debug)]
struct Row {
    id: String,
    label: String,
    detail: String,
    positions: Vec<usize>,
}

struct Rows(Vec<Row>);

impl ListModel for Rows {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn label(&self, i: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.0[i].label)
    }

    fn detail(&self, i: usize) -> Option<Cow<'_, str>> {
        let d = &self.0[i].detail;
        (!d.is_empty()).then_some(Cow::Borrowed(d.as_str()))
    }

    fn highlights(&self, i: usize) -> &[usize] {
        &self.0[i].positions
    }
}

#[derive(Clone, Debug, PartialEq)]
enum MenuKind {
    /// The gear menu: one command per item (None for separators).
    Commands(Vec<Option<String>>),
    /// Unsaved changes when closing a document.
    CloseDoc(u64),
    /// Unsaved changes when quitting.
    Quit,
    /// Confirm deleting a file or folder.
    Delete { path: PathBuf, permanent: bool },
    /// Confirm Replace All in the Search view.
    ReplaceInFiles,
}

#[derive(Default)]
struct Ids {
    root: Option<WidgetId>,
    activity: Option<WidgetId>,
    activity_items: Vec<WidgetId>,
    gear: Option<WidgetId>,
    outer: Option<WidgetId>,
    sidebar: Option<WidgetId>,
    sidebar_title: Option<WidgetId>,
    /// One per side bar view.
    views: Vec<WidgetId>,
    tree: Option<WidgetId>,
    main: Option<WidgetId>,
    editors: Option<WidgetId>,
    panel: Option<WidgetId>,
    panel_tabs: Option<WidgetId>,
    panel_views: Vec<WidgetId>,
    status: Option<WidgetId>,
    status_left: Option<WidgetId>,
    status_pos: Option<WidgetId>,
    status_indent: Option<WidgetId>,
    status_encoding: Option<WidgetId>,
    status_eol: Option<WidgetId>,
    status_lang: Option<WidgetId>,
    status_problems: Option<WidgetId>,
    status_lsp: Option<WidgetId>,
    /// "Update available" notice (hidden until a check finds one).
    status_update: Option<WidgetId>,
    palette: Option<WidgetId>,
    palette_input: Option<WidgetId>,
    palette_list: Option<WidgetId>,
}

/// Sends messages from worker threads to the UI thread (the event loop's
/// proxy, or a channel in tests).
type Sender = std::sync::Arc<dyn Fn(ShellMsg) -> bool + Send + Sync>;

pub struct Shell {
    config: ShellConfig,
    /// The last theme loaded by name (theme files are parsed once).
    theme_cache: std::cell::RefCell<Option<(String, Theme)>>,
    ids: Ids,
    proxy: Option<Sender>,
    settings: Settings,
    keymap: Keymap,
    /// First presses of every rule (keys that never match skip the
    /// context computation).
    first_keys: HashSet<KeyPress>,
    registry: Registry,
    layout: LayoutState,
    explorer: Explorer,
    groups: Vec<Group>,
    active_group: usize,
    next_doc: u64,
    next_untitled: usize,
    palette: Option<(PaletteMode, Vec<Row>, Option<WidgetId>)>,
    menu: Option<(WidgetId, WidgetId, MenuKind, Option<WidgetId>)>,
    /// Status message and when it was set.
    message: Option<String>,
    /// The active editor view, shared with benchmark closures.
    editor: Rc<Cell<Option<WidgetId>>>,
    problems: Vec<String>,
    /// Documents to close once their save finished ("Save" in the prompt).
    close_after_save: HashSet<u64>,
    quit_after_save: bool,
    discard_on_quit: bool,
    find: find_bar::FindState,
    search: search_view::SearchState,
    quick: quick_open::QuickState,
    watcher: Option<patina_workspace::watch::Watcher>,
    /// The explorer row a context menu was opened on.
    explorer_context: Option<PathBuf>,
    /// Select this path in the explorer once its row exists.
    pending_reveal: Option<PathBuf>,
    lsp: lsp::LspState,
    term: terminal::TermState,
    update: update::UpdateUi,
}

/// A file's modification time, if readable.
fn mtime_of(p: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

fn pad(h: f32, v: f32) -> taffy::Rect<LengthPercentage> {
    taffy::Rect {
        left: lp(h),
        right: lp(h),
        top: lp(v),
        bottom: lp(v),
    }
}

fn gap(v: f32) -> taffy::Size<LengthPercentage> {
    taffy::Size {
        width: lp(v),
        height: lp(v),
    }
}

fn zero_min() -> taffy::Size<taffy::LengthPercentageAuto> {
    taffy::Size {
        width: taffy::LengthPercentageAuto::length(0.0),
        height: taffy::LengthPercentageAuto::length(0.0),
    }
}

fn grow(st: &mut taffy::Style) {
    st.flex_grow = 1.0;
    st.flex_basis = Dimension::length(0.0);
    st.min_size = zero_min();
}

/// The theme for a `workbench.colorTheme` value without a config
/// directory (built-ins, else a Verdigris variant by name).
pub fn theme_for(name: &str) -> Theme {
    crate::themes::resolve(name, None).0
}

impl Shell {
    pub fn new(config: ShellConfig) -> Self {
        let settings = match &config.config_dir {
            Some(d) => Settings::load(d, config.folder.as_deref()),
            None => Settings::new(),
        };
        let mut problems = settings.problems.clone();
        let mut keymap = Keymap::defaults();
        if let Some(d) = &config.config_dir
            && let Ok(text) = std::fs::read_to_string(settings::user_keybindings_path(d))
        {
            match Keymap::parse_user(&text) {
                Ok(rules) => problems.extend(
                    keymap
                        .apply_user(&rules)
                        .into_iter()
                        .map(|e| format!("keybindings.json: {e}")),
                ),
                Err(e) => problems.push(format!("keybindings.json: {e}")),
            }
        }
        let layout = match (&config.state_dir, config.fresh_layout) {
            (Some(s), false) => state::load_layout(s, config.folder.as_deref()),
            _ => LayoutState {
                folder: config.folder.clone(),
                ..LayoutState::default()
            },
        };
        let mut registry = Registry::new();
        if let Some(s) = &config.state_dir {
            registry.set_recent(state::load_global(s).recent_commands);
        }
        for p in &problems {
            tracing::warn!("{p}");
        }
        let mut explorer = Explorer::new(config.folder.clone());
        explorer.hide_ignored = settings.bool("explorer.excludeGitIgnore");
        let mut s = Self {
            theme_cache: Default::default(),
            config,
            ids: Ids::default(),
            proxy: None,
            settings,
            first_keys: HashSet::new(),
            keymap,
            registry,
            layout,
            explorer,
            groups: Vec::new(),
            active_group: 0,
            next_doc: 1,
            next_untitled: 1,
            palette: None,
            menu: None,
            message: None,
            editor: Rc::new(Cell::new(None)),
            problems,
            close_after_save: HashSet::new(),
            quit_after_save: false,
            discard_on_quit: false,
            find: Default::default(),
            search: Default::default(),
            quick: Default::default(),
            watcher: None,
            explorer_context: None,
            pending_reveal: None,
            lsp: Default::default(),
            term: Default::default(),
            update: Default::default(),
        };
        s.index_keys();
        s
    }

    /// The theme the settings ask for (applied before the first frame).
    pub fn theme(&self) -> Theme {
        let name = self.settings.str("workbench.colorTheme");
        let mut cache = self.theme_cache.borrow_mut();
        let mut t = match &*cache {
            Some((n, t)) if n == name => t.clone(),
            _ => {
                let (t, warning) = crate::themes::resolve(name, self.config.config_dir.as_deref());
                if let Some(w) = warning {
                    tracing::warn!("{w}");
                }
                *cache = Some((name.to_owned(), t.clone()));
                t
            }
        };
        self.apply_font(&mut t);
        t
    }

    fn apply_font(&self, t: &mut Theme) {
        let size = self.settings.int("editor.fontSize").clamp(6, 100) as f32;
        let lh = match self.settings.int("editor.lineHeight") {
            0 => (size * 10.0 / 7.0).round(),
            n if n < 8 => (size * n as f32).round(),
            n => n as f32,
        };
        t.type_scale.code.size = size;
        t.type_scale.code.line_height = lh.max(size);
    }

    fn index_keys(&mut self) {
        self.first_keys = self
            .keymap
            .rules()
            .iter()
            .map(|r| r.chord.0[0].clone())
            .collect();
    }

    fn folder_name(&self) -> String {
        self.config
            .folder
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "No folder opened".into())
    }

    /// A benchmark driving the editor, for [`patina_ui::RunOptions::bench`].
    pub fn bench(&self, kind: EditorBench, steps: usize) -> Bench {
        let slot = self.editor.clone();
        let mut i = 0usize;
        let (name, step): (&str, patina_ui::BenchStep) = match kind {
            EditorBench::Type => (
                "type",
                Box::new(move |_ui: &Ui| {
                    i += 1;
                    if i > steps {
                        return None;
                    }
                    slot.get()?;
                    Some(Event::Key(if i % 2 == 1 {
                        KeyEvent::character("x", Modifiers::NONE)
                    } else {
                        KeyEvent::named(NamedKey::Backspace, Modifiers::NONE)
                    }))
                }),
            ),
            EditorBench::Scroll => (
                "scroll",
                Box::new(move |ui: &Ui| {
                    i += 1;
                    if i > steps {
                        return None;
                    }
                    let id = slot.get()?;
                    let v = ui.widget::<EditorView>(id)?;
                    let r = ui.rect(id)?;
                    let dy = v.viewport_height() * 1.37;
                    if v.scroll_y() + dy > v.max_scroll_y() {
                        return Some(Event::Key(KeyEvent::named(NamedKey::Home, Modifiers::CTRL)));
                    }
                    Some(Event::Wheel {
                        pos: r.center(),
                        dx: 0.0,
                        dy,
                        phase: ScrollPhase::Moved,
                        modifiers: Modifiers::NONE,
                    })
                }),
            ),
            EditorBench::TerminalScroll => {
                let mut filled = false;
                let mut up = true;
                (
                    "terminal_scroll",
                    Box::new(move |ui: &Ui| {
                        i += 1;
                        if i > steps {
                            return None;
                        }
                        let id = ui.focused()?;
                        let t = ui.widget::<patina_terminal::TerminalView>(id)?;
                        if !filled {
                            t.feed(&terminal_bench_text(10_000));
                            filled = true;
                        }
                        let (history, offset) = t.scroll_state();
                        let (rows, lh) = t.rows_and_line_height().unwrap_or((24, 18.0));
                        if offset + rows >= history {
                            up = false;
                        } else if offset < rows {
                            up = true;
                        }
                        let dy = rows as f32 * lh * if up { -1.0 } else { 1.0 };
                        Some(Event::Wheel {
                            pos: ui.rect(id)?.center(),
                            dx: 0.0,
                            dy,
                            phase: ScrollPhase::Moved,
                            modifiers: Modifiers::NONE,
                        })
                    }),
                )
            }
        };
        Bench::new(name, step)
    }

    // ----- layout building ------------------------------------------------

    fn build_layout(&mut self, ui: &mut Ui) {
        let t = ui.theme().clone();
        let s = t.spacing;
        let root = ui.add(Container::column().background(|c| c.window_bg));
        ui.set_root(root);
        self.ids.root = Some(root);
        let body = ui.add_to(
            root,
            Container::row().with_style(|st| {
                st.flex_grow = 1.0;
                st.min_size = zero_min();
            }),
        );

        // Activity bar.
        let activity = ui.add_to(
            body,
            Container::column()
                .background(|c| c.surface)
                .separators(Sides::RIGHT)
                .semantics(patina_ui::accesskit::Role::TabList, "Activity bar")
                .with_style(|st| {
                    st.size.width = Dimension::length(ACTIVITY_W);
                    st.flex_shrink = 0.0;
                }),
        );
        self.ids.activity = Some(activity);
        for (_, title, icon, _) in VIEWS {
            let b = ui.add_to(activity, ActivityButton::new(*icon, *title));
            self.ids.activity_items.push(b);
        }
        ui.add_to(
            activity,
            Container::column().with_style(|st| st.flex_grow = 1.0),
        );
        self.ids.gear = Some(ui.add_to(activity, ActivityButton::new(Icon::Settings, "Manage")));

        // Side bar | main.
        let outer = ui.add_to(
            body,
            Split::new(
                Axis::Horizontal,
                vec![Track::Fixed(self.layout.sidebar_width), Track::Flex(1.0)],
            ),
        );
        self.ids.outer = Some(outer);
        let sidebar = ui.add_to(
            outer,
            Container::column()
                .background(|c| c.surface)
                .semantics(patina_ui::accesskit::Role::Navigation, "Primary side bar")
                .with_style(|st| st.min_size = zero_min()),
        );
        self.ids.sidebar = Some(sidebar);
        let header = ui.add_to(
            sidebar,
            Container::row().with_style(|st| {
                st.padding = pad(s.lg, s.md);
                st.flex_shrink = 0.0;
            }),
        );
        self.ids.sidebar_title = Some(ui.add_to(
            header,
            Label::new("EXPLORER").role(TextRole::Caption).muted(),
        ));
        for (i, (_, _, _, empty)) in VIEWS.iter().enumerate() {
            let v = ui.add_to(sidebar, Container::column().with_style(grow));
            if i == 0 && self.config.folder.is_some() {
                let folder = ui.add_to(
                    v,
                    Container::row().with_style(|st| {
                        st.padding = pad(s.lg, s.xs);
                        st.flex_shrink = 0.0;
                    }),
                );
                ui.add_to(
                    folder,
                    Label::new(self.folder_name().to_uppercase()).role(TextRole::Caption),
                );
                self.ids.tree = Some(ui.add_to(v, Tree::new("Files", self.explorer.model())));
            } else if i == 1 && self.config.folder.is_some() {
                self.build_search_view(ui, v);
            } else {
                let c = ui.add_to(
                    v,
                    Container::column().with_style(|st| st.padding = pad(s.lg, s.md)),
                );
                ui.add_to(c, Label::new(*empty).muted().wrap());
            }
            self.ids.views.push(v);
        }

        let main = ui.add_to(
            outer,
            Split::new(
                Axis::Vertical,
                vec![Track::Flex(1.0), Track::Fixed(self.layout.panel_height)],
            ),
        );
        self.ids.main = Some(main);
        let editors = ui.add_to(main, Split::new(Axis::Horizontal, Vec::new()));
        self.ids.editors = Some(editors);

        // Panel.
        let panel = ui.add_to(
            main,
            Container::column()
                .background(|c| c.surface)
                .semantics(patina_ui::accesskit::Role::Region, "Panel")
                .with_style(|st| st.min_size = zero_min()),
        );
        self.ids.panel = Some(panel);
        let mut ptabs = TabBar::new("Panel views");
        ptabs.closable = false;
        ptabs.set_tabs(
            PANEL_VIEWS.iter().map(|(_, t, _)| Tab::new(*t)).collect(),
            Some(0),
        );
        self.ids.panel_tabs = Some(ui.add_to(panel, ptabs));
        for (id, _, empty) in PANEL_VIEWS {
            let is_term = *id == terminal::VIEW_ID;
            let v = ui.add_to(
                panel,
                Container::column().with_style(|st| {
                    grow(st);
                    if !is_term {
                        st.padding = pad(s.lg, s.md);
                    }
                }),
            );
            let e = if is_term {
                let e = ui.add_to(
                    v,
                    Container::column().with_style(|st| st.padding = pad(s.lg, s.md)),
                );
                ui.add_to(e, terminal::empty_label());
                e
            } else {
                ui.add_to(v, Label::new(*empty).muted().wrap())
            };
            match *id {
                "workbench.panel.markers" => {
                    self.lsp.ids.problems_empty = Some(e);
                    let t = ui.add_to(v, Tree::new("Problems", lsp::problems_model()));
                    ui.set_hidden(t, true);
                    self.lsp.ids.problems_tree = Some(t);
                }
                "workbench.panel.output" => {
                    ui.set_hidden(e, true);
                    self.lsp.ids.output_list =
                        Some(ui.add_to(v, VirtualList::new("Output", lsp::Lines2(Vec::new()))));
                }
                terminal::VIEW_ID => self.build_terminal_view(ui, v, e),
                _ => {}
            }
            self.ids.panel_views.push(v);
        }

        // Status bar.
        let status = ui.add_to(
            root,
            Container::row()
                .background(|c| c.status_bar)
                .separators(Sides::TOP)
                .semantics(patina_ui::accesskit::Role::Status, "Status bar")
                .with_style(|st| {
                    st.padding = pad(s.md, s.xxs);
                    st.align_items = taffy::AlignItems::CENTER;
                    st.justify_content = taffy::JustifyContent::SPACE_BETWEEN;
                    st.flex_shrink = 0.0;
                    st.gap = gap(s.lg);
                }),
        );
        self.ids.status = Some(status);
        let left = ui.add_to(
            status,
            Container::row().with_style(|st| {
                st.gap = gap(s.lg);
                st.align_items = taffy::AlignItems::CENTER;
                st.min_size = zero_min();
                st.flex_shrink = 1.0;
            }),
        );
        self.ids.status_problems =
            Some(ui.add_to(left, Label::new("").role(TextRole::Caption).muted()));
        self.ids.status_left = Some(
            ui.add_to(
                left,
                Label::new(self.folder_name())
                    .role(TextRole::Caption)
                    .muted(),
            ),
        );
        let right = ui.add_to(
            status,
            Container::row().with_style(|st| {
                st.gap = gap(s.lg);
                st.align_items = taffy::AlignItems::CENTER;
                st.flex_shrink = 0.0;
            }),
        );
        let item = |ui: &mut Ui, text: &str| {
            Some(ui.add_to(right, Label::new(text).role(TextRole::Caption).muted()))
        };
        self.ids.status_update = Some(self.build_update_notice(ui, right));
        self.ids.status_lsp = item(ui, "");
        self.ids.status_pos = item(ui, "");
        self.ids.status_indent = item(ui, "");
        self.ids.status_encoding = item(ui, "");
        self.ids.status_eol = item(ui, "");
        self.ids.status_lang = item(ui, "");

        // Command palette (hidden until opened).
        let palette = ui.add_to(
            root,
            Popup::new("Command palette", Anchor::TopCenter { y: 8.0 }),
        );
        let frame = ui.add_to(
            palette,
            Container::column()
                .background(|c| c.surface_raised)
                .radius(t.radii.md)
                .separators(Sides {
                    top: true,
                    right: true,
                    bottom: true,
                    left: true,
                })
                .with_style(|st| {
                    st.size.width = Dimension::length(620.0);
                    st.max_size.width = taffy::LengthPercentageAuto::percent(0.9);
                    st.padding = pad(s.sm, s.sm);
                    st.gap = gap(s.sm);
                }),
        );
        self.ids.palette_input = Some(ui.add_to(
            frame,
            TextInput::new().placeholder("Type the name of a command"),
        ));
        self.ids.palette_list = Some(ui.add_to(
            frame,
            VirtualList::new("Commands", Rows(Vec::new())).with_style(|st| {
                st.flex_grow = 0.0;
                st.size.height = Dimension::length(340.0);
                st.flex_basis = Dimension::auto();
            }),
        ));
        self.ids.palette = Some(palette);
        ui.set_hidden(palette, true);

        // Completion list and hover (non-modal: the editor keeps the
        // pointer and the keyboard).
        let frame_style = |c: Container| {
            c.background(|c| c.surface_raised)
                .radius(t.radii.sm)
                .separators(Sides {
                    top: true,
                    right: true,
                    bottom: true,
                    left: true,
                })
        };
        let suggest = ui.add_to(
            root,
            Popup::non_modal("Suggestions", Anchor::At(patina_ui::geom::Point::ZERO)),
        );
        let sframe = ui.add_to(
            suggest,
            frame_style(Container::column()).with_style(|st| {
                st.size.width = Dimension::length(440.0);
                st.padding = pad(s.xxs, s.xxs);
            }),
        );
        self.lsp.ids.suggest_list = Some(ui.add_to(
            sframe,
            VirtualList::new("Suggestions", Rows(Vec::new())).with_style(|st| {
                st.flex_grow = 0.0;
                st.flex_basis = Dimension::auto();
                st.size.height = Dimension::length(200.0);
            }),
        ));
        let sdoc = ui.add_to(
            sframe,
            Label::new("").wrap().muted().with_style(|st| {
                st.padding = pad(s.sm, s.xs);
                st.max_size.height = taffy::LengthPercentageAuto::length(180.0);
            }),
        );
        ui.set_hidden(sdoc, true);
        self.lsp.ids.suggest_doc = Some(sdoc);
        self.lsp.ids.suggest_popup = Some(suggest);
        ui.set_hidden(suggest, true);

        let hover = ui.add_to(
            root,
            Popup::non_modal("Hover", Anchor::At(patina_ui::geom::Point::ZERO)),
        );
        let hframe = ui.add_to(
            hover,
            frame_style(Container::column()).with_style(|st| {
                st.max_size.width = taffy::LengthPercentageAuto::length(560.0);
                st.max_size.height = taffy::LengthPercentageAuto::length(320.0);
                st.padding = pad(s.md, s.sm);
            }),
        );
        self.lsp.ids.hover_label =
            Some(ui.add_to(hframe, Label::new("").role(TextRole::Code).wrap()));
        self.lsp.ids.hover_popup = Some(hover);
        ui.set_hidden(hover, true);
    }

    fn add_group(&mut self, ui: &mut Ui, at: usize, weight: f32) -> usize {
        let Some(editors) = self.ids.editors else {
            return 0;
        };
        let at = at.min(self.groups.len());
        let t = ui.theme().clone();
        let root = ui.add(
            Container::column()
                .background(|c| c.editor_bg)
                .semantics(patina_ui::accesskit::Role::Group, "Editor group")
                .with_style(|st| st.min_size = zero_min()),
        );
        ui.insert_child(editors, at, root);
        let tabs = ui.add_to(root, TabBar::new("Open editors"));
        let body = ui.add_to(root, Container::column().with_style(grow));
        let empty = ui.add_to(
            body,
            Container::column().with_style(|st| {
                grow(st);
                st.align_items = taffy::AlignItems::CENTER;
                st.justify_content = taffy::JustifyContent::CENTER;
                st.gap = gap(t.spacing.sm);
            }),
        );
        let hint = |cmd: &str, keymap: &Keymap| {
            keymap
                .binding_for(cmd)
                .map(|c| c.to_string())
                .unwrap_or_default()
        };
        for (label, cmd) in [
            ("Show All Commands", "workbench.action.showCommands"),
            (
                "New Untitled File",
                "workbench.action.files.newUntitledFile",
            ),
            ("Open Settings", "workbench.action.openSettingsJson"),
        ] {
            let row = ui.add_to(
                empty,
                Container::row().with_style(|st| st.gap = gap(t.spacing.lg)),
            );
            ui.add_to(row, Label::new(label).muted());
            ui.add_to(
                row,
                Label::new(hint(cmd, &self.keymap))
                    .role(TextRole::Code)
                    .muted(),
            );
        }
        ui.update::<Split, _>(editors, |s| s.insert_track(at, Track::Flex(weight)));
        ui.request_layout(editors);
        self.groups.insert(
            at,
            Group {
                root,
                tabs,
                body,
                empty,
                docs: Vec::new(),
                active: None,
                find: None,
            },
        );
        if self.groups.len() > 1 && self.active_group >= at {
            self.active_group += 1;
        }
        at
    }

    fn remove_group(&mut self, ui: &mut Ui, g: usize) {
        if self.groups.len() <= 1 || g >= self.groups.len() {
            return;
        }
        let grp = self.groups.remove(g);
        ui.remove(grp.root);
        if let Some(e) = self.ids.editors {
            ui.update::<Split, _>(e, |s| s.remove_track(g));
            ui.request_layout(e);
        }
        if self.active_group >= self.groups.len() || self.active_group > g {
            self.active_group = self.active_group.saturating_sub(1);
        }
        self.active_group = self.active_group.min(self.groups.len() - 1);
    }

    // ----- settings ----------------------------------------------------------

    fn indent(&self) -> IndentStyle {
        IndentStyle {
            tab_size: self.settings.int("editor.tabSize").clamp(1, 32) as usize,
            insert_spaces: self.settings.bool("editor.insertSpaces"),
        }
    }

    fn wrap_on(&self) -> bool {
        self.config.wrap || self.settings.str("editor.wordWrap") != "off"
    }

    /// Applies settings to the theme, the layout and every editor.
    fn apply_settings(&mut self, ui: &mut Ui) {
        let t = self.theme();
        if *ui.theme() != t {
            ui.set_theme(t);
        }
        if let Some(st) = self.ids.status {
            ui.set_hidden(st, !self.settings.bool("workbench.statusBar.visible"));
        }
        if let Some(a) = self.ids.activity {
            ui.set_hidden(a, !self.settings.bool("workbench.activityBar.visible"));
        }
        let indent = self.indent();
        let wrap = self.wrap_on();
        let sel = self.settings.bool("editor.selectionClipboard");
        let hover = self.hover_delay();
        for g in &self.groups {
            for d in &g.docs {
                ui.update::<EditorView, _>(d.view, |v| {
                    v.set_indent(indent);
                    v.set_word_wrap(wrap);
                    v.selection_clipboard = sel && cfg!(target_os = "linux");
                    v.hover_delay = hover;
                });
                ui.request_paint(d.view);
            }
        }
        self.lsp_apply_settings();
        self.update_apply_settings(ui);
        // `files.associations` may have changed.
        for g in 0..self.groups.len() {
            for i in 0..self.groups[g].docs.len() {
                self.apply_language(ui, g, i);
            }
        }
        let n = self
            .settings
            .int("workbench.commandPalette.history")
            .clamp(0, 50) as usize;
        let mut recent = self.registry.recent().to_vec();
        recent.truncate(n);
        self.registry.set_recent(recent);
    }

    fn reload_settings(&mut self, ui: &mut Ui) {
        let Some(dir) = self.config.config_dir.clone() else {
            return;
        };
        self.settings = Settings::load(&dir, self.config.folder.as_deref());
        // Theme files may have changed too.
        self.theme_cache.borrow_mut().take();
        let mut problems = self.settings.problems.clone();
        self.keymap = Keymap::defaults();
        if let Ok(text) = std::fs::read_to_string(settings::user_keybindings_path(&dir)) {
            match Keymap::parse_user(&text) {
                Ok(rules) => problems.extend(
                    self.keymap
                        .apply_user(&rules)
                        .into_iter()
                        .map(|e| format!("keybindings.json: {e}")),
                ),
                Err(e) => problems.push(format!("keybindings.json: {e}")),
            }
        }
        self.index_keys();
        self.apply_settings(ui);
        self.problems = problems;
        let msg = if self.problems.is_empty() {
            "Settings and keybindings reloaded".to_owned()
        } else {
            format!(
                "Settings reloaded with problems: {}",
                self.problems.join("; ")
            )
        };
        self.set_message(ui, msg);
    }

    // ----- documents and groups -----------------------------------------

    fn new_view(&self, editor: Editor, label: &str) -> EditorView {
        let mut v = EditorView::new(editor);
        v.builtin_keymap = false;
        v.set_indent(self.indent());
        v.set_word_wrap(self.wrap_on());
        v.selection_clipboard =
            self.settings.bool("editor.selectionClipboard") && cfg!(target_os = "linux");
        v.set_label(label);
        v.hover_delay = self.hover_delay();
        v
    }

    /// `editor.hover.enabled` / `editor.hover.delay`.
    fn hover_delay(&self) -> Option<Duration> {
        let on = self
            .settings
            .get("editor.hover.enabled")
            .and_then(Json::as_bool)
            .unwrap_or(true);
        on.then(|| Duration::from_millis(self.settings.int("editor.hover.delay").max(0) as u64))
    }

    fn new_line_ending(&self) -> LineEnding {
        match self.settings.str("files.eol") {
            "\n" => LineEnding::Lf,
            "\r\n" => LineEnding::CrLf,
            _ => LineEnding::native(),
        }
    }

    /// Adds a document to group `g` and makes it active. Returns its id.
    fn add_doc(&mut self, ui: &mut Ui, g: usize, nd: NewDoc, editor: Editor, focus: bool) -> u64 {
        let doc_id = self.next_id();
        let title = doc_title(nd.path.as_deref(), nd.untitled);
        let view = self.new_view(editor, &title);
        let grp = &mut self.groups[g];
        let view = ui.add_to(grp.body, view);
        grp.docs.push(Doc {
            id: doc_id,
            view,
            path: nd.path,
            untitled: nd.untitled,
            encoding: nd.encoding,
            read_only: nd.read_only,
            lossy: nd.lossy,
            loading: nd.loading,
            saving: false,
            focus_on_load: focus,
            shown_dirty: false,
            select_on_load: None,
            mtime: None,
            language_override: None,
        });
        let i = grp.docs.len() - 1;
        if !nd.loading {
            // Loading files get theirs when the text (and a `#!` line) is in.
            self.apply_language(ui, g, i);
        }
        self.activate(ui, g, i, focus);
        doc_id
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_doc;
        self.next_doc += 1;
        id
    }

    fn find_doc(&self, id: u64) -> Option<(usize, usize)> {
        self.groups
            .iter()
            .enumerate()
            .find_map(|(g, grp)| grp.docs.iter().position(|d| d.id == id).map(|i| (g, i)))
    }

    fn find_view(&self, view: WidgetId) -> Option<(usize, usize)> {
        self.groups
            .iter()
            .enumerate()
            .find_map(|(g, grp)| grp.docs.iter().position(|d| d.view == view).map(|i| (g, i)))
    }

    fn find_path(&self, g: usize, path: &Path) -> Option<usize> {
        self.groups[g]
            .docs
            .iter()
            .position(|d| d.path.as_deref() == Some(path))
    }

    fn active_doc(&self) -> Option<&Doc> {
        let g = self.groups.get(self.active_group)?;
        g.docs.get(g.active?)
    }

    fn active_view(&self) -> Option<WidgetId> {
        self.active_doc().map(|d| d.view)
    }

    /// Opens `path` in group `g` (or activates it if already open there).
    fn open_path(&mut self, ui: &mut Ui, g: usize, path: PathBuf, focus: bool) {
        let g = g.min(self.groups.len().saturating_sub(1));
        if let Some(i) = self.find_path(g, &path) {
            self.activate(ui, g, i, focus);
            return;
        }
        let mut doc = NewDoc::new(Some(path.clone()));
        let exists = path.is_file();
        doc.loading = exists;
        let id = self.add_doc(ui, g, doc, Editor::new(Buffer::new()), focus);
        if !exists {
            // A new file (created on save), e.g. settings.json.
            let initial = self.initial_text(&path);
            if let Some((g, i)) = self.find_doc(id) {
                let le = self.new_line_ending();
                let view = self.groups[g].docs[i].view;
                ui.update::<EditorView, _>(view, |v| {
                    let mut e = Editor::new(Buffer::from_str(&initial));
                    e.line_ending = le;
                    e.indent = v.editor().indent;
                    e.mark_saved();
                    v.set_editor(e);
                });
                if focus {
                    ui.focus_later(Some(view));
                }
            }
            return;
        }
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        std::thread::Builder::new()
            .name("patina-load".into())
            .spawn(move || {
                let t = Instant::now();
                let result = load(&path, &LoadOptions::default())
                    .map(|f| {
                        let mut e = Editor::new(f.decoded.buffer);
                        if let Some(le) = f.decoded.line_endings.majority() {
                            e.line_ending = le;
                        }
                        Box::new(Loaded {
                            editor: e,
                            encoding: f.decoded.encoding,
                            read_only: f.read_only,
                            lossy: f.decoded.lossy,
                        })
                    })
                    .map_err(|e| e.to_string());
                proxy(ShellMsg::Loaded {
                    doc: id,
                    path,
                    result,
                    took: t.elapsed(),
                });
            })
            .ok();
    }

    /// Initial text for a file that does not exist yet.
    fn initial_text(&self, path: &Path) -> String {
        let cfg = self.config.config_dir.as_deref();
        if cfg.is_some_and(|d| path == settings::user_settings_path(d)) {
            "// Patina user settings. Keys and values follow VS Code's.\n{\n}\n".into()
        } else if cfg.is_some_and(|d| path == settings::user_keybindings_path(d)) {
            "// Patina keybindings. Rules here override the defaults; a command\n// starting with \"-\" removes a default rule.\n[\n]\n".into()
        } else {
            String::new()
        }
    }

    fn new_untitled(&mut self, ui: &mut Ui, text: &str) {
        let mut doc = NewDoc::new(None);
        doc.untitled = Some(self.next_untitled);
        self.next_untitled += 1;
        let mut e = Editor::new(Buffer::from_str(text));
        e.line_ending = self.new_line_ending();
        e.mark_saved();
        let g = self.active_group;
        self.add_doc(ui, g, doc, e, true);
    }

    /// Shows doc `i` of group `g` (hides the others) and makes `g` active.
    fn activate(&mut self, ui: &mut Ui, g: usize, i: usize, focus: bool) {
        let Some(grp) = self.groups.get_mut(g) else {
            return;
        };
        if i >= grp.docs.len() {
            return;
        }
        grp.active = Some(i);
        for (k, d) in grp.docs.iter().enumerate() {
            ui.set_hidden(d.view, k != i);
        }
        ui.set_hidden(grp.empty, true);
        let view = grp.docs[i].view;
        let path = grp.docs[i].path.clone();
        self.active_group = g;
        if focus && !grp.docs[i].loading {
            ui.focus_later(Some(view));
        }
        if let Some(p) = path {
            self.quick.note_recent(&p);
        }
        self.refresh_tabs(ui);
        self.refresh_find(ui, g, find_bar::Refresh::Keep);
        self.update_status(ui);
    }

    fn refresh_tabs(&mut self, ui: &mut Ui) {
        let active_group = self.active_group;
        for (g, grp) in self.groups.iter_mut().enumerate() {
            let mut tabs = Vec::new();
            for d in grp.docs.iter_mut() {
                let dirty = ui
                    .widget::<EditorView>(d.view)
                    .is_some_and(|v| v.editor().is_modified());
                d.shown_dirty = dirty;
                let mut t = Tab::new(d.title());
                t.dirty = dirty;
                t.description = d
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                tabs.push(t);
            }
            let active = grp.active;
            let emphasized = g == active_group;
            let w = ui.rect(grp.tabs).map(|r| r.w).unwrap_or(0.0);
            ui.update::<TabBar, _>(grp.tabs, |b| {
                b.set_tabs(tabs, active);
                b.emphasized = emphasized;
                b.reveal_active(w);
            });
            ui.request_paint(grp.tabs);
            if grp.docs.is_empty() {
                ui.set_hidden(grp.empty, false);
            }
        }
        self.editor.set(self.active_view());
        self.update_title(ui);
        self.lsp_reconcile(ui);
    }

    fn update_title(&self, ui: &mut Ui) {
        let mut parts = Vec::new();
        if let Some(d) = self.active_doc() {
            let dirty = ui
                .widget::<EditorView>(d.view)
                .is_some_and(|v| v.editor().is_modified());
            parts.push(format!("{}{}", if dirty { "● " } else { "" }, d.title()));
        }
        if self.config.folder.is_some() {
            parts.push(self.folder_name());
        }
        parts.push("Patina".into());
        ui.set_window_title(parts.join(" — "));
    }

    /// Closes doc `i` of group `g`; asks first if it has unsaved changes
    /// (unless `force`).
    fn close_doc(&mut self, ui: &mut Ui, g: usize, i: usize, force: bool) {
        let Some(d) = self.groups.get(g).and_then(|grp| grp.docs.get(i)) else {
            return;
        };
        let dirty = ui
            .widget::<EditorView>(d.view)
            .is_some_and(|v| v.editor().is_modified());
        // Copies in other groups are independent documents: always ask.
        if dirty && !force {
            let title = d.title();
            let id = d.id;
            self.open_menu(
                ui,
                &format!("Do you want to save the changes you made to {title}?"),
                vec![
                    MenuItem::command("Save", ""),
                    MenuItem::command("Don't Save", ""),
                    MenuItem::Separator,
                    MenuItem::command("Cancel", "Escape"),
                ],
                MenuKind::CloseDoc(id),
                None,
            );
            return;
        }
        let grp = &mut self.groups[g];
        let d = grp.docs.remove(i);
        ui.remove(d.view);
        if grp.docs.is_empty() {
            grp.active = None;
            ui.set_hidden(grp.empty, false);
            if self.groups.len() > 1 {
                self.remove_group(ui, g);
                let ag = self.active_group;
                if let Some(a) = self.groups[ag].active {
                    self.activate(ui, ag, a, true);
                }
            }
        } else {
            let next = i.min(grp.docs.len() - 1);
            self.activate(ui, g, next, true);
        }
        self.refresh_tabs(ui);
        self.update_status(ui);
    }

    /// Moves doc `i` of group `from` to group `to` (appended, activated).
    fn move_doc(&mut self, ui: &mut Ui, from: usize, i: usize, to: usize) {
        if from == to || from >= self.groups.len() || to >= self.groups.len() {
            return;
        }
        if i >= self.groups[from].docs.len() {
            return;
        }
        let d = self.groups[from].docs.remove(i);
        let body = self.groups[to].body;
        ui.add_child(body, d.view);
        self.groups[to].docs.push(d);
        let n = self.groups[to].docs.len() - 1;
        if self.groups[from].docs.is_empty() {
            self.groups[from].active = None;
            self.remove_group(ui, from);
            let to = if to > from { to - 1 } else { to };
            self.activate(ui, to, n, true);
        } else {
            let k = i.min(self.groups[from].docs.len() - 1);
            self.activate(ui, from, k, false);
            self.activate(ui, to, n, true);
        }
        self.refresh_tabs(ui);
    }

    fn split(&mut self, ui: &mut Ui, axis_down: bool) {
        if self.groups.len() >= MAX_GROUPS {
            self.set_message(ui, format!("At most {MAX_GROUPS} editor groups"));
            return;
        }
        if axis_down {
            self.set_message(
                ui,
                "Vertical editor splits come later; splitting to the right",
            );
        }
        let src = self.active_doc().map(|d| {
            (
                d.path.clone(),
                d.untitled,
                d.encoding,
                d.read_only,
                d.lossy,
                d.view,
                d.loading,
            )
        });
        let g = self.active_group + 1;
        let g = self.add_group(ui, g, 1.0);
        self.active_group = g;
        if let Some((Some(path), _, _, _, _, _, true)) = &src {
            // Still loading: load it again for the new group.
            self.open_path(ui, g, path.clone(), true);
        } else if let Some((path, untitled, encoding, read_only, lossy, view, _)) = src {
            let editor = ui.widget::<EditorView>(view).map(|v| v.editor().clone());
            if let Some(editor) = editor {
                let mut doc = NewDoc::new(path);
                doc.untitled = untitled;
                doc.encoding = encoding;
                doc.read_only = read_only;
                doc.lossy = lossy;
                self.add_doc(ui, g, doc, editor, true);
            }
        }
        self.refresh_tabs(ui);
        if let Some(v) = self.active_view() {
            ui.focus_later(Some(v));
        }
    }

    fn focus_group(&mut self, ui: &mut Ui, g: usize) {
        if g >= self.groups.len() {
            // VS Code creates the group; we split from the last one.
            if g == self.groups.len() && !self.groups.is_empty() {
                self.active_group = self.groups.len() - 1;
                self.split(ui, false);
            }
            return;
        }
        self.active_group = g;
        match self.groups[g].active {
            Some(i) => self.activate(ui, g, i, true),
            None => {
                ui.focus_later(None);
                self.refresh_tabs(ui);
            }
        }
    }

    fn cycle_editor(&mut self, ui: &mut Ui, forward: bool) {
        let g = self.active_group;
        let Some(grp) = self.groups.get(g) else {
            return;
        };
        let n = grp.docs.len();
        let Some(a) = grp.active else { return };
        if n < 2 {
            return;
        }
        let next = if forward {
            (a + 1) % n
        } else {
            (a + n - 1) % n
        };
        self.activate(ui, g, next, true);
    }

    fn move_in_group(&mut self, ui: &mut Ui, right: bool) {
        let g = self.active_group;
        let Some(grp) = self.groups.get_mut(g) else {
            return;
        };
        let Some(a) = grp.active else { return };
        let to = if right {
            (a + 1).min(grp.docs.len() - 1)
        } else {
            a.saturating_sub(1)
        };
        if to != a {
            let d = grp.docs.remove(a);
            grp.docs.insert(to, d);
            grp.active = Some(to);
            self.refresh_tabs(ui);
        }
    }

    // ----- saving --------------------------------------------------------------

    fn save_doc(&mut self, ui: &mut Ui, g: usize, i: usize) {
        let Some(d) = self.groups.get(g).and_then(|grp| grp.docs.get(i)) else {
            return;
        };
        if d.loading || d.saving {
            return;
        }
        let Some(path) = d.path.clone() else {
            let id = d.id;
            self.open_palette(ui, PaletteMode::SaveAs(id));
            return;
        };
        if d.lossy {
            let msg = format!(
                "{} was not valid {} and was opened with replacement characters; not saved",
                d.title(),
                d.encoding.name()
            );
            self.set_message(ui, msg);
            return;
        }
        let Some(v) = ui.widget::<EditorView>(d.view) else {
            return;
        };
        let buffer = v.editor().buffer().clone();
        let revision = v.editor().revision();
        let enc = d.encoding;
        let id = d.id;
        self.groups[g].docs[i].saving = true;
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        std::thread::Builder::new()
            .name("patina-save".into())
            .spawn(move || {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let result = save(&path, &buffer, enc).map_err(|e| e.to_string());
                proxy(ShellMsg::Saved {
                    doc: id,
                    path,
                    revision,
                    result,
                });
            })
            .ok();
    }

    fn save_all(&mut self, ui: &mut Ui) {
        let mut todo = Vec::new();
        for (g, grp) in self.groups.iter().enumerate() {
            for (i, d) in grp.docs.iter().enumerate() {
                let dirty = ui
                    .widget::<EditorView>(d.view)
                    .is_some_and(|v| v.editor().is_modified());
                if dirty && d.path.is_some() {
                    todo.push((g, i));
                }
            }
        }
        for (g, i) in todo {
            self.save_doc(ui, g, i);
        }
    }

    fn dirty_count(&self, ui: &Ui) -> usize {
        self.groups
            .iter()
            .flat_map(|g| &g.docs)
            .filter(|d| {
                ui.widget::<EditorView>(d.view)
                    .is_some_and(|v| v.editor().is_modified())
            })
            .count()
    }

    // ----- status bar ------------------------------------------------------------

    fn set_message(&mut self, ui: &mut Ui, msg: impl Into<String>) {
        let msg = msg.into();
        tracing::info!("{msg}");
        self.message = Some(msg);
        self.update_status(ui);
    }

    fn update_status(&self, ui: &mut Ui) {
        let set = |ui: &mut Ui, id: Option<WidgetId>, text: String| {
            if let Some(id) = id {
                ui.update::<Label, _>(id, |l| l.set_text(text));
            }
        };
        let left = match &self.message {
            Some(m) => m.clone(),
            None => match self.active_doc() {
                Some(d) => format!("{} › {}", self.folder_name(), d.title()),
                None => self.folder_name(),
            },
        };
        set(ui, self.ids.status_left, left);
        let info = self.active_doc().and_then(|d| {
            let v = ui.widget::<EditorView>(d.view)?;
            let e = v.editor();
            let (line, col) = e.caret_line_col();
            let n = e.selections().len();
            let mut pos = format!("Ln {}, Col {}", line + 1, col + 1);
            if n > 1 {
                pos.push_str(&format!(" ({n} selections)"));
            }
            if v.word_wrap() {
                pos.push_str(" · Wrap");
            }
            let ind = e.indent;
            let indent = if ind.insert_spaces {
                format!("Spaces: {}", ind.tab_size)
            } else {
                format!("Tab Size: {}", ind.tab_size)
            };
            let mut enc = d.encoding.name().to_owned();
            if d.encoding.bom {
                enc.push_str(" with BOM");
            }
            let eol = match e.line_ending {
                LineEnding::CrLf => "CRLF",
                _ => "LF",
            };
            Some((
                pos,
                indent,
                enc,
                eol.to_owned(),
                v.language().name.to_owned(),
            ))
        });
        let (pos, indent, enc, eol, lang) = info.unwrap_or_default();
        set(ui, self.ids.status_problems, self.lsp.summary.clone());
        set(ui, self.ids.status_lsp, self.lsp_status());
        set(ui, self.ids.status_lang, lang);
        set(ui, self.ids.status_pos, pos);
        set(ui, self.ids.status_indent, indent);
        set(ui, self.ids.status_encoding, enc);
        set(ui, self.ids.status_eol, eol);
    }

    // ----- side bar and panel ---------------------------------------------------

    fn show_view(&mut self, ui: &mut Ui, view: &str, toggle: bool) {
        self.show_view_focus(ui, view, toggle, true);
    }

    fn show_view_focus(&mut self, ui: &mut Ui, view: &str, toggle: bool, focus: bool) {
        let Some(k) = VIEWS.iter().position(|v| v.0 == view) else {
            return;
        };
        let visible = self.layout.sidebar_visible;
        if toggle && visible && self.layout.sidebar_view == view {
            self.set_sidebar(ui, false);
            return;
        }
        self.layout.sidebar_view = view.to_owned();
        self.set_sidebar(ui, true);
        for (i, &v) in self.ids.views.iter().enumerate() {
            ui.set_hidden(v, i != k);
        }
        for (i, &b) in self.ids.activity_items.iter().enumerate() {
            ui.update::<ActivityButton, _>(b, |a| a.active = i == k);
            ui.request_paint(b);
        }
        if let Some(t) = self.ids.sidebar_title {
            let title = VIEWS[k].1.to_uppercase();
            ui.update::<Label, _>(t, |l| l.set_text(title));
        }
        if focus
            && k == 0
            && let Some(tree) = self.ids.tree
        {
            ui.focus_later(Some(tree));
        }
    }

    fn set_sidebar(&mut self, ui: &mut Ui, visible: bool) {
        self.layout.sidebar_visible = visible;
        if let (Some(sb), Some(outer)) = (self.ids.sidebar, self.ids.outer) {
            ui.set_hidden(sb, !visible);
            ui.update::<Split, _>(outer, |s| s.set_track_hidden(0, !visible));
            ui.request_layout(outer);
        }
        if !visible {
            for &b in &self.ids.activity_items {
                ui.update::<ActivityButton, _>(b, |a| a.active = false);
                ui.request_paint(b);
            }
            if let (Some(f), Some(sb)) = (ui.focused(), self.ids.sidebar)
                && ui.ancestors(f).any(|a| a == sb)
            {
                self.focus_editor(ui);
            }
        } else if let Some(k) = VIEWS.iter().position(|v| v.0 == self.layout.sidebar_view) {
            for (i, &b) in self.ids.activity_items.iter().enumerate() {
                ui.update::<ActivityButton, _>(b, |a| a.active = i == k);
                ui.request_paint(b);
            }
        }
    }

    fn set_panel(&mut self, ui: &mut Ui, visible: bool) {
        self.layout.panel_visible = visible;
        if let (Some(p), Some(main)) = (self.ids.panel, self.ids.main) {
            ui.set_hidden(p, !visible);
            ui.update::<Split, _>(main, |s| s.set_track_hidden(1, !visible));
            ui.request_layout(main);
            if !visible
                && let Some(f) = ui.focused()
                && ui.ancestors(f).any(|a| a == p)
            {
                self.focus_editor(ui);
            }
        }
    }

    fn show_panel_view(&mut self, ui: &mut Ui, view: &str, toggle: bool) {
        let Some(k) = PANEL_VIEWS.iter().position(|v| v.0 == view) else {
            return;
        };
        if toggle && self.layout.panel_visible && self.layout.panel_view == view {
            self.set_panel(ui, false);
            return;
        }
        self.layout.panel_view = view.to_owned();
        self.set_panel(ui, true);
        for (i, &v) in self.ids.panel_views.iter().enumerate() {
            ui.set_hidden(v, i != k);
        }
        if let Some(t) = self.ids.panel_tabs {
            ui.update::<TabBar, _>(t, |b| b.set_active(Some(k)));
            ui.request_paint(t);
        }
        if view == terminal::VIEW_ID {
            self.terminal_view_shown(ui);
        }
    }

    fn focus_editor(&mut self, ui: &mut Ui) {
        if let Some(v) = self.active_view() {
            ui.focus_later(Some(v));
        } else {
            ui.focus_later(None);
        }
    }

    // ----- explorer --------------------------------------------------------------

    fn refresh_tree(&self, ui: &mut Ui, selected: Option<usize>) {
        if let Some(t) = self.ids.tree {
            let model = self.explorer.model();
            ui.update::<Tree, _>(t, |tree| tree.set_model(model, selected));
            ui.request_paint(t);
        }
    }

    // ----- palette ----------------------------------------------------------------

    fn open_palette(&mut self, ui: &mut Ui, mode: PaletteMode) {
        let (Some(p), Some(input)) = (self.ids.palette, self.ids.palette_input) else {
            return;
        };
        self.close_menu(ui);
        let prev = match &self.palette {
            Some((_, _, prev)) => *prev,
            None => ui.focus_target(),
        };
        let (placeholder, text) = match &mode {
            PaletteMode::Commands => ("Type the name of a command".to_owned(), String::new()),
            PaletteMode::Themes => ("Select Color Theme".to_owned(), String::new()),
            PaletteMode::Languages => ("Select Language Mode".to_owned(), String::new()),
            PaletteMode::Symbols(_) => (
                "Go to symbol in editor (results appear when the language server answers)"
                    .to_owned(),
                String::new(),
            ),
            PaletteMode::Import(_) => ("Import from".to_owned(), String::new()),
            PaletteMode::Files => (
                "Search files by name (append :line to go to a line, or type : alone)".to_owned(),
                String::new(),
            ),
            PaletteMode::NewFile(dir) | PaletteMode::NewFolder(dir) => {
                let what = if matches!(mode, PaletteMode::NewFile(_)) {
                    "file"
                } else {
                    "folder"
                };
                let rel = self
                    .config
                    .folder
                    .as_ref()
                    .and_then(|f| dir.strip_prefix(f).ok())
                    .map(|r| r.display().to_string())
                    .unwrap_or_else(|| dir.display().to_string());
                let place = if rel.is_empty() {
                    "the folder root".to_owned()
                } else {
                    rel
                };
                (
                    format!("New {what} in {place}: type a name and press Enter"),
                    String::new(),
                )
            }
            PaletteMode::Rename(p) => (
                "Rename: type the new name and press Enter".to_owned(),
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            PaletteMode::SaveAs(id) => {
                let name = self
                    .find_doc(*id)
                    .map(|(g, i)| self.groups[g].docs[i].title())
                    .unwrap_or_else(|| "Untitled".into());
                let base = self
                    .config
                    .folder
                    .clone()
                    .or_else(|| std::env::current_dir().ok())
                    .unwrap_or_default();
                (
                    "Save As: type a path and press Enter".to_owned(),
                    base.join(format!("{name}.txt")).display().to_string(),
                )
            }
        };
        ui.update::<TextInput, _>(input, |t| {
            *t = TextInput::new().placeholder(placeholder).with_text(text);
        });
        ui.set_hidden(p, false);
        self.palette = Some((mode, Vec::new(), prev));
        self.filter_palette(ui);
        ui.focus_later(Some(input));
        ui.request_layout(p);
    }

    fn close_palette(&mut self, ui: &mut Ui) {
        let Some((_, _, prev)) = self.palette.take() else {
            return;
        };
        if let Some(p) = self.ids.palette {
            ui.set_hidden(p, true);
        }
        match prev.filter(|&p| ui.contains(p) && !ui.is_hidden(p)) {
            Some(p) => ui.focus_later(Some(p)),
            None => self.focus_editor(ui),
        }
    }

    fn filter_palette(&mut self, ui: &mut Ui) {
        let (Some(input), Some(list)) = (self.ids.palette_input, self.ids.palette_list) else {
            return;
        };
        let query = ui
            .widget::<TextInput>(input)
            .map(|t| t.text().to_owned())
            .unwrap_or_default();
        let file_rows = match &self.palette {
            Some((PaletteMode::Files, _, _)) => Some(self.quick_rows(ui, &query)),
            Some((PaletteMode::Languages, _, _)) => Some(self.language_rows(ui, &query)),
            Some((PaletteMode::Symbols(_), _, _)) => Some(self.symbol_rows(&query)),
            _ => None,
        };
        let Some((mode, rows, _)) = &mut self.palette else {
            return;
        };
        let theme_name = self.settings.str("workbench.colorTheme").to_owned();
        *rows = match mode {
            PaletteMode::Commands => self
                .registry
                .search(&query)
                .into_iter()
                .map(
                    |PaletteItem {
                         id,
                         label,
                         positions,
                         recent,
                     }| Row {
                        detail: self
                            .keymap
                            .binding_for(&id)
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| {
                                if recent {
                                    "recently used".into()
                                } else {
                                    String::new()
                                }
                            }),
                        id,
                        label,
                        positions,
                    },
                )
                .collect(),
            PaletteMode::Themes => crate::themes::list(self.config.config_dir.as_deref())
                .into_iter()
                .filter_map(|t| {
                    let m = crate::fuzzy::fuzzy_match(&query, &t.label)?;
                    Some(Row {
                        detail: if t.label.eq_ignore_ascii_case(&theme_name) {
                            "current".into()
                        } else if t.path.is_some() {
                            "imported".into()
                        } else {
                            String::new()
                        },
                        id: t.label.clone(),
                        label: t.label,
                        positions: m.positions,
                    })
                })
                .collect(),
            PaletteMode::Languages => file_rows.unwrap_or_default(),
            PaletteMode::Import(dirs) => dirs
                .iter()
                .map(|d| Row {
                    id: d.display().to_string(),
                    label: d
                        .parent()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    detail: d.display().to_string(),
                    positions: Vec::new(),
                })
                .collect(),
            PaletteMode::Files | PaletteMode::Symbols(_) => file_rows.unwrap_or_default(),
            PaletteMode::SaveAs(_)
            | PaletteMode::NewFile(_)
            | PaletteMode::NewFolder(_)
            | PaletteMode::Rename(_) => Vec::new(),
        };
        let model = Rows(rows.clone());
        let any = !rows.is_empty();
        ui.update::<VirtualList, _>(list, |l| {
            l.set_model(model);
            if any {
                l.select(0);
            }
        });
        let hide = mode.takes_text();
        ui.set_hidden(list, hide);
        ui.request_paint(list);
    }

    fn palette_move(&mut self, ui: &mut Ui, delta: isize) {
        let Some(list) = self.ids.palette_list else {
            return;
        };
        ui.update::<VirtualList, _>(list, |l| {
            let n = l.len();
            if n == 0 {
                return;
            }
            let page = ((340.0 / l.row_height()).floor() as isize - 1).max(1);
            let d = match delta {
                2 => page,
                -2 => -page,
                d => d,
            };
            let cur = l.selected().map(|s| s as isize).unwrap_or(-1);
            let next = if d.abs() == 1 {
                (cur + d).rem_euclid(n as isize)
            } else {
                (cur + d).clamp(0, n as isize - 1)
            };
            l.select(next as usize);
        });
        ui.request_paint(list);
    }

    fn palette_accept(&mut self, ui: &mut Ui, index: Option<usize>) {
        let Some((mode, rows, _)) = self.palette.clone() else {
            return;
        };
        let sel = index.or_else(|| {
            self.ids
                .palette_list
                .and_then(|l| ui.widget::<VirtualList>(l))
                .and_then(|l| l.selected())
        });
        let query = self
            .ids
            .palette_input
            .and_then(|i| ui.widget::<TextInput>(i))
            .map(|t| t.text().to_owned())
            .unwrap_or_default();
        if matches!(
            mode,
            PaletteMode::NewFile(_) | PaletteMode::NewFolder(_) | PaletteMode::Rename(_)
        ) {
            self.close_palette(ui);
            if !query.trim().is_empty() {
                self.file_name_accepted(ui, mode, &query);
            }
            return;
        }
        if let PaletteMode::SaveAs(id) = mode {
            let text = self
                .ids
                .palette_input
                .and_then(|i| ui.widget::<TextInput>(i))
                .map(|t| t.text().trim().to_owned())
                .unwrap_or_default();
            self.close_palette(ui);
            if text.is_empty() {
                return;
            }
            let mut path = PathBuf::from(text);
            if path.is_relative()
                && let Some(f) = &self.config.folder
            {
                path = f.join(path);
            }
            if let Some((g, i)) = self.find_doc(id) {
                let d = &mut self.groups[g].docs[i];
                d.path = Some(path.clone());
                d.untitled = None;
                let title = d.title();
                let view = d.view;
                ui.update::<EditorView, _>(view, |v| v.set_label(title));
                self.apply_language(ui, g, i);
                self.save_doc(ui, g, i);
                self.refresh_tabs(ui);
            }
            return;
        }
        let Some(row) = sel.and_then(|i| rows.get(i)).cloned() else {
            return;
        };
        self.close_palette(ui);
        match mode {
            PaletteMode::Commands => {
                self.registry.used(&row.id);
                self.run(ui, &row.id, None);
            }
            PaletteMode::Themes => self.set_theme_setting(ui, &row.id),
            PaletteMode::Languages => self.set_language_mode(ui, &row.id),
            PaletteMode::Import(_) => self.import_from(ui, &PathBuf::from(&row.id)),
            PaletteMode::Files => self.quick_accept(ui, &row, &query),
            PaletteMode::Symbols(doc) => {
                if let Ok(i) = row.id.parse::<usize>() {
                    self.lsp_goto_symbol(ui, i, doc);
                }
            }
            PaletteMode::SaveAs(_)
            | PaletteMode::NewFile(_)
            | PaletteMode::NewFolder(_)
            | PaletteMode::Rename(_) => {}
        }
    }

    fn set_theme_setting(&mut self, ui: &mut Ui, name: &str) {
        let Some(dir) = self.config.config_dir.clone() else {
            ui.set_theme(theme_for(name));
            return;
        };
        let path = settings::user_settings_path(&dir);
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let text = settings::set_string_in_text(&old, "workbench.colorTheme", name);
        let r = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, text));
        match r {
            Ok(()) => self.reload_settings(ui),
            Err(e) => {
                ui.set_theme(theme_for(name));
                self.set_message(ui, format!("Cannot write {}: {e}", path.display()));
            }
        }
    }

    fn import_from(&mut self, ui: &mut Ui, src: &Path) {
        let Some(dir) = self.config.config_dir.clone() else {
            return;
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.set_message(ui, format!("Cannot create {}: {e}", dir.display()));
            return;
        }
        let report = crate::import::import(src, &dir);
        self.reload_settings(ui);
        self.set_message(ui, report.summary());
    }

    // ----- menus and prompts ------------------------------------------------------

    fn open_menu(
        &mut self,
        ui: &mut Ui,
        title: &str,
        items: Vec<MenuItem>,
        kind: MenuKind,
        at: Option<patina_ui::geom::Point>,
    ) {
        self.close_menu(ui);
        let Some(root) = self.ids.root else { return };
        let t = ui.theme().clone();
        let anchor = match at {
            Some(p) => Anchor::At(p),
            None => Anchor::TopCenter { y: 80.0 },
        };
        let popup = ui.add_to(root, Popup::new(title, anchor));
        let parent = if at.is_none() {
            // A prompt: the question above the choices.
            let frame = ui.add_to(
                popup,
                Container::column()
                    .background(|c| c.surface_raised)
                    .radius(t.radii.md)
                    .separators(Sides {
                        top: true,
                        right: true,
                        bottom: true,
                        left: true,
                    })
                    .with_style(|st| {
                        st.padding = pad(t.spacing.lg, t.spacing.md);
                        st.gap = gap(t.spacing.md);
                        st.max_size.width = taffy::LengthPercentageAuto::length(460.0);
                    }),
            );
            ui.add_to(frame, Label::new(title).wrap());
            frame
        } else {
            popup
        };
        let menu = ui.add_to(parent, Menu::new(title, items));
        let prev = ui.focus_target();
        ui.focus_later(Some(menu));
        self.menu = Some((popup, menu, kind, prev));
    }

    fn close_menu(&mut self, ui: &mut Ui) -> Option<MenuKind> {
        let (popup, _, kind, prev) = self.menu.take()?;
        ui.remove(popup);
        match prev.filter(|&p| ui.contains(p)) {
            Some(p) => ui.focus_later(Some(p)),
            None => self.focus_editor(ui),
        }
        Some(kind)
    }

    fn gear_menu(&mut self, ui: &mut Ui) {
        let entries: &[Option<&str>] = &[
            Some("workbench.action.showCommands"),
            None,
            Some("workbench.action.openSettingsJson"),
            Some("workbench.action.openGlobalKeybindingsFile"),
            Some("workbench.action.selectTheme"),
            None,
            Some("patina.importVSCodeSettings"),
        ];
        let mut items = Vec::new();
        let mut cmds = Vec::new();
        for e in entries {
            match e {
                None => {
                    items.push(MenuItem::Separator);
                    cmds.push(None);
                }
                Some(id) => {
                    let label = self
                        .registry
                        .get(id)
                        .map(|c| c.title.clone())
                        .unwrap_or_else(|| (*id).to_owned());
                    let hint = self
                        .keymap
                        .binding_for(id)
                        .map(|c| c.to_string())
                        .unwrap_or_default();
                    items.push(MenuItem::command(label, hint));
                    cmds.push(Some((*id).to_owned()));
                }
            }
        }
        let at = self
            .ids
            .gear
            .and_then(|g| ui.rect(g))
            .map(|r| patina_ui::geom::Point::new(r.right() + 2.0, r.y));
        self.open_menu(ui, "Manage", items, MenuKind::Commands(cmds), at);
    }

    fn menu_chosen(&mut self, ui: &mut Ui, i: usize) {
        let Some(kind) = self.close_menu(ui) else {
            return;
        };
        match kind {
            MenuKind::Commands(cmds) => {
                if let Some(Some(id)) = cmds.get(i) {
                    self.run(ui, &id.clone(), None);
                }
            }
            MenuKind::CloseDoc(id) => {
                let Some((g, k)) = self.find_doc(id) else {
                    return;
                };
                match i {
                    0 => {
                        // Save, then close once saved.
                        let has_path = self.groups[g].docs[k].path.is_some();
                        self.save_doc(ui, g, k);
                        if has_path {
                            self.close_after_save.insert(id);
                        }
                    }
                    1 => self.close_doc(ui, g, k, true),
                    _ => {}
                }
            }
            MenuKind::Delete { path, permanent } => {
                if i == 0 {
                    self.delete_confirmed(ui, path, permanent);
                }
            }
            MenuKind::ReplaceInFiles => {
                if i == 0 {
                    self.replace_in_files(ui);
                }
            }
            MenuKind::Quit => match i {
                0 => {
                    self.quit_after_save = true;
                    self.save_all(ui);
                    if self.dirty_count(ui) == 0 {
                        ui.request_exit();
                    }
                }
                1 => {
                    self.discard_on_quit = true;
                    ui.request_exit();
                }
                _ => {}
            },
        }
    }

    // ----- commands ---------------------------------------------------------------

    /// Runs a command by ID.
    pub fn run_command(&mut self, ui: &mut Ui, id: &str) {
        self.run(ui, id, None);
    }

    fn run(&mut self, ui: &mut Ui, id: &str, args: Option<Json>) {
        tracing::debug!(id, "command");
        if !id.starts_with("workbench.action.quickOpen")
            && id != "workbench.action.acceptSelectedQuickOpenItem"
            && id != "workbench.action.closeQuickOpen"
            && id != "workbench.action.showCommands"
        {
            self.message = None;
        }
        let cfg = self.config.config_dir.clone();
        match id {
            "workbench.action.showCommands" => self.open_palette(ui, PaletteMode::Commands),
            "workbench.action.closeQuickOpen" => self.close_palette(ui),
            "workbench.action.quickOpenSelectNext" => self.palette_move(ui, 1),
            "workbench.action.quickOpenSelectPrevious" => self.palette_move(ui, -1),
            "workbench.action.quickOpenPageNext" => self.palette_move(ui, 2),
            "workbench.action.quickOpenPagePrevious" => self.palette_move(ui, -2),
            "workbench.action.acceptSelectedQuickOpenItem" => self.palette_accept(ui, None),
            "workbench.action.toggleSidebarVisibility" => {
                let v = !self.layout.sidebar_visible;
                if v {
                    let view = self.layout.sidebar_view.clone();
                    self.show_view(ui, &view, false);
                } else {
                    self.set_sidebar(ui, false);
                }
            }
            "workbench.action.focusSideBar" => {
                let view = self.layout.sidebar_view.clone();
                self.show_view(ui, &view, false);
            }
            "workbench.action.togglePanel" => {
                let v = !self.layout.panel_visible;
                if v {
                    let view = self.layout.panel_view.clone();
                    self.show_panel_view(ui, &view, false);
                } else {
                    self.set_panel(ui, false);
                }
            }
            "workbench.action.toggleStatusbarVisibility"
            | "workbench.action.toggleActivityBarVisibility" => {
                let target = if id.contains("Statusbar") {
                    self.ids.status
                } else {
                    self.ids.activity
                };
                if let Some(t) = target {
                    let h = ui.is_hidden(t);
                    ui.set_hidden(t, !h);
                }
            }
            "workbench.view.explorer"
            | "workbench.view.search"
            | "workbench.view.scm"
            | "workbench.view.extensions" => self.show_view(ui, id, false),
            "workbench.actions.view.problems" => {
                self.show_panel_view(ui, "workbench.panel.markers", false)
            }
            "workbench.action.output.toggleOutput" => {
                self.show_panel_view(ui, "workbench.panel.output", true);
                self.lsp_refresh_output(ui);
            }
            "editor.action.triggerSuggest" => {
                if let Some(v) = self.active_view() {
                    self.lsp_request_completion(ui, v, patina_lsp::CompletionTrigger::Invoked);
                }
            }
            "selectNextSuggestion" => self.lsp_suggest_move(ui, 1),
            "selectPrevSuggestion" => self.lsp_suggest_move(ui, -1),
            "selectNextPageSuggestion" => self.lsp_suggest_move(ui, 10),
            "selectPrevPageSuggestion" => self.lsp_suggest_move(ui, -10),
            "acceptSelectedSuggestion" => self.lsp_accept_suggest(ui, None),
            "hideSuggestWidget" => self.lsp_hide_suggest(ui),
            "jumpToNextSnippetPlaceholder" => {
                self.lsp_next_snippet_stop(ui);
            }
            "leaveSnippet" => self.lsp_leave_snippet(ui),
            "editor.action.showHover" => self.lsp_hover_at_caret(ui),
            "editor.action.hideHover" => self.lsp_hide_hover(ui),
            "editor.action.revealDefinition" | "editor.action.goToDeclaration" => {
                self.lsp_goto_definition(ui)
            }
            "editor.action.marker.next" => self.lsp_next_problem(ui, true, false),
            "editor.action.marker.prev" => self.lsp_next_problem(ui, false, false),
            "editor.action.marker.nextInFiles" => self.lsp_next_problem(ui, true, true),
            "editor.action.marker.prevInFiles" => self.lsp_next_problem(ui, false, true),
            "workbench.action.gotoSymbol" => {
                let doc = self.active_doc().map(|d| d.id);
                match doc {
                    Some(doc) if self.lsp_request_symbols(ui) => {
                        self.open_palette(ui, PaletteMode::Symbols(doc));
                    }
                    _ => self
                        .set_message(ui, "No language server provides symbols for this document"),
                }
            }
            _ if id.starts_with("workbench.action.terminal.")
                && self.terminal_command(ui, id, args.as_ref()) => {}
            "patina.lsp.restart" => self.lsp_restart(ui),
            "patina.update.check" => self.update_check_now(ui),
            "patina.update.openReleasePage" => self.update_open_page(ui),
            "patina.lsp.showOutput" => {
                self.show_panel_view(ui, "workbench.panel.output", false);
                self.lsp_refresh_output(ui);
            }
            "workbench.action.splitEditor" | "workbench.action.splitEditorRight" => {
                self.split(ui, false)
            }
            "workbench.action.splitEditorDown" => self.split(ui, true),
            "workbench.action.focusFirstEditorGroup" => self.focus_group(ui, 0),
            "workbench.action.focusSecondEditorGroup" => self.focus_group(ui, 1),
            "workbench.action.focusThirdEditorGroup" => self.focus_group(ui, 2),
            "workbench.action.focusLeftGroup" => {
                let g = self.active_group.saturating_sub(1);
                self.focus_group(ui, g);
            }
            "workbench.action.focusRightGroup" => {
                let g = (self.active_group + 1).min(self.groups.len() - 1);
                self.focus_group(ui, g);
            }
            "workbench.action.closeActiveEditor" => {
                let g = self.active_group;
                if let Some(i) = self.groups.get(g).and_then(|grp| grp.active) {
                    self.close_doc(ui, g, i, false);
                } else if self.groups.len() > 1 {
                    self.remove_group(ui, g);
                    let ag = self.active_group;
                    self.focus_group(ui, ag);
                }
            }
            "workbench.action.closeEditorsInGroup" | "workbench.action.closeAllEditors" => {
                let groups: Vec<usize> = if id.ends_with("InGroup") {
                    vec![self.active_group]
                } else {
                    (0..self.groups.len()).rev().collect()
                };
                for g in groups {
                    self.close_clean_in_group(ui, g);
                }
                if self.dirty_count(ui) > 0 {
                    self.set_message(ui, "Editors with unsaved changes were kept open");
                }
            }
            "workbench.action.closeEditorsInOtherGroups" => {
                let keep = self.active_group;
                for g in (0..self.groups.len()).rev() {
                    if g != keep {
                        self.close_clean_in_group(ui, g);
                    }
                }
            }
            "workbench.action.nextEditor" => self.cycle_editor(ui, true),
            "workbench.action.previousEditor" => self.cycle_editor(ui, false),
            "workbench.action.moveEditorLeftInGroup" => self.move_in_group(ui, false),
            "workbench.action.moveEditorRightInGroup" => self.move_in_group(ui, true),
            "workbench.action.moveEditorToNextGroup"
            | "workbench.action.moveEditorToPreviousGroup" => {
                let g = self.active_group;
                if let Some(i) = self.groups[g].active {
                    let next = id.ends_with("NextGroup");
                    if next && g + 1 >= self.groups.len() {
                        if self.groups.len() < MAX_GROUPS && self.groups[g].docs.len() > 1 {
                            let ng = self.add_group(ui, g + 1, 1.0);
                            self.move_doc(ui, g, i, ng);
                        }
                    } else if next {
                        self.move_doc(ui, g, i, g + 1);
                    } else if g > 0 {
                        self.move_doc(ui, g, i, g - 1);
                    }
                }
            }
            "workbench.action.evenEditorWidths" => {
                if let Some(e) = self.ids.editors {
                    ui.update::<Split, _>(e, |s| s.even_out());
                    ui.request_layout(e);
                }
            }
            "workbench.action.files.newUntitledFile" => self.new_untitled(ui, ""),
            "workbench.action.files.save" => {
                let g = self.active_group;
                if let Some(i) = self.groups.get(g).and_then(|grp| grp.active) {
                    self.save_doc(ui, g, i);
                }
            }
            "workbench.action.files.saveAll" => self.save_all(ui),
            "workbench.action.files.revert" => {
                if let Some(d) = self.active_doc()
                    && let Some(p) = d.path.clone()
                {
                    let (g, i) = (
                        self.active_group,
                        self.groups[self.active_group].active.unwrap_or(0),
                    );
                    self.close_doc(ui, g, i, true);
                    self.open_path(ui, g, p, true);
                }
            }
            "workbench.action.openSettingsJson" => match cfg {
                Some(d) => {
                    let g = self.active_group;
                    self.open_path(ui, g, settings::user_settings_path(&d), true);
                }
                None => self.set_message(ui, "No config directory"),
            },
            "workbench.action.openWorkspaceSettingsFile" => match self.config.folder.clone() {
                Some(f) => {
                    let g = self.active_group;
                    self.open_path(ui, g, settings::workspace_settings_path(&f), true);
                }
                None => self.set_message(ui, "Open a folder to use workspace settings"),
            },
            "workbench.action.openGlobalKeybindingsFile" => match cfg {
                Some(d) => {
                    let g = self.active_group;
                    self.open_path(ui, g, settings::user_keybindings_path(&d), true);
                }
                None => self.set_message(ui, "No config directory"),
            },
            "workbench.action.openDefaultKeybindingsFile" => {
                let text = self.default_keybindings_text();
                self.new_untitled(ui, &text);
            }
            "workbench.action.openDefaultSettingsFile" => {
                let text = self.settings.defaults_document();
                self.new_untitled(ui, &text);
            }
            "workbench.action.selectTheme" => self.open_palette(ui, PaletteMode::Themes),
            "workbench.action.editor.changeLanguageMode" => {
                if self.active_doc().is_some() {
                    self.open_palette(ui, PaletteMode::Languages);
                }
            }
            "patina.importColorThemes" => self.import_color_themes(ui),
            "workbench.action.toggleLightDarkThemes" => {
                let next = if ui.theme().kind == patina_ui::theme::ThemeKind::Dark {
                    "Verdigris Light"
                } else {
                    "Verdigris Dark"
                };
                self.set_theme_setting(ui, next);
            }
            "patina.importVSCodeSettings" => {
                let dirs = crate::import::find_vscode_user_dirs();
                if dirs.is_empty() {
                    self.set_message(ui, "No VS Code, VSCodium or Code - OSS settings found");
                } else {
                    self.open_palette(ui, PaletteMode::Import(dirs));
                }
            }
            "workbench.action.reloadSettings" => self.reload_settings(ui),
            "workbench.action.quickOpen" => self.open_quick(ui, ""),
            "workbench.action.gotoLine" => self.open_quick(ui, ":"),
            "actions.find" => self.open_find(ui, false),
            "editor.action.startFindReplaceAction" => self.open_find(ui, true),
            "editor.action.nextMatchFindAction" => self.find_step(ui, true),
            "editor.action.previousMatchFindAction" => self.find_step(ui, false),
            "editor.action.selectAllMatches" => self.find_select_all(ui),
            "closeFindWidget" => self.close_find(ui),
            "toggleFindCaseSensitive" => self.toggle_find_option(ui, find_bar::Toggle::Case),
            "toggleFindWholeWord" => self.toggle_find_option(ui, find_bar::Toggle::Word),
            "toggleFindRegex" => self.toggle_find_option(ui, find_bar::Toggle::Regex),
            "editor.action.replaceOne" => self.find_replace_one(ui),
            "editor.action.replaceAll" => self.find_replace_all(ui),
            "workbench.action.findInFiles" => self.open_search_with(ui, false, args.as_ref()),
            "workbench.action.replaceInFiles" => self.open_search_with(ui, true, args.as_ref()),
            "editor.actions.findWithArgs" => self.find_with_args(ui, args.as_ref()),
            "search.action.clearSearchResults" => self.clear_search(ui),
            "search.action.refreshSearchResults" => self.run_search(ui),
            "search.action.collapseSearchResults" => self.collapse_search(ui),
            "explorer.newFile" => self.explorer_new(ui, false),
            "explorer.newFolder" => self.explorer_new(ui, true),
            "renameFile" => self.explorer_rename(ui),
            "moveFileToTrash" => self.explorer_delete(ui, false),
            "deleteFile" => self.explorer_delete(ui, true),
            "copyFilePath" => self.copy_path(ui, false),
            "copyRelativeFilePath" => self.copy_path(ui, true),
            "workbench.files.action.refreshFilesExplorer" => self.refresh_explorer(ui),
            "workbench.files.action.showActiveFileInExplorer" => self.reveal_active(ui),
            "workbench.action.quit" => {
                if self.close_requested(ui) {
                    ui.request_exit();
                }
            }
            _ => {
                // Editor commands go to the focused (or active) editor.
                let target = ui
                    .focused()
                    .filter(|&f| self.find_view(f).is_some())
                    .or_else(|| self.active_view());
                let known = patina_editor::Command::from_id(id, Some("x")).is_some();
                match target {
                    Some(v) if known => {
                        let arg = args
                            .as_ref()
                            .and_then(|a| a.get("text"))
                            .and_then(Json::as_str)
                            .map(str::to_owned);
                        ui.post(
                            v,
                            Event::Command {
                                id: id.to_owned(),
                                arg,
                            },
                        );
                    }
                    _ if known => {}
                    _ => self.set_message(ui, format!("Command '{id}' not found")),
                }
            }
        }
        self.update_status(ui);
    }

    fn close_clean_in_group(&mut self, ui: &mut Ui, g: usize) {
        if g >= self.groups.len() {
            return;
        }
        let mut i = self.groups[g].docs.len();
        while i > 0 {
            i -= 1;
            if g >= self.groups.len() {
                return;
            }
            let d = &self.groups[g].docs[i];
            let dirty = ui
                .widget::<EditorView>(d.view)
                .is_some_and(|v| v.editor().is_modified());
            if !dirty {
                self.close_doc(ui, g, i, true);
            }
        }
    }

    fn default_keybindings_text(&self) -> String {
        let mut out = String::from(
            "// Patina's default keybindings (read only; copy rules to\n// keybindings.json to change them).\n[\n",
        );
        let rules: Vec<_> = self.keymap.rules().iter().filter(|r| !r.user).collect();
        for (i, r) in rules.iter().enumerate() {
            let mut obj = serde_json::Map::new();
            obj.insert("key".into(), Json::String(r.chord_source()));
            obj.insert("command".into(), Json::String(r.command.clone()));
            if !r.when_src.is_empty() {
                obj.insert("when".into(), Json::String(r.when_src.clone()));
            }
            let comma = if i + 1 < rules.len() { "," } else { "" };
            out.push_str(&format!("  {}{comma}\n", Json::Object(obj)));
        }
        out.push_str("]\n");
        out
    }

    /// Builds the widget tree and starts loading (the shared part of
    /// `App::build` and tests).
    fn setup(&mut self, ui: &mut Ui, tx: Sender) {
        self.proxy = Some(tx);
        ui.set_theme(self.theme());
        self.build_layout(ui);
        self.restore(ui);
        self.apply_settings(ui);
        if let Some(f) = self.config.file.clone() {
            let g = self.active_group;
            self.open_path(ui, g, f, true);
        }
        if let Some(root) = self.config.folder.clone() {
            self.explorer.mark_loading(&root);
            self.read_dir_async(root);
            self.start_watcher();
        }
        if self.active_view().is_none() && self.config.folder.is_none() {
            // Start typing right away in an empty window.
            self.new_untitled(ui, "");
        }
        if !self.problems.is_empty() {
            let msg = format!("Settings problems: {}", self.problems.join("; "));
            self.set_message(ui, msg);
        }
        // Focus the active editor (now, or when its file has loaded).
        let ag = self.active_group;
        if let Some(a) = self.groups.get(ag).and_then(|g| g.active) {
            let d = &mut self.groups[ag].docs[a];
            if d.loading {
                d.focus_on_load = true;
            } else {
                ui.focus_later(Some(d.view));
            }
        }
        self.refresh_tabs(ui);
        self.update_status(ui);
        for c in self.config.commands.clone() {
            let (id, args) = match c.split_once(' ') {
                Some((id, json)) => match serde_json::from_str::<Json>(json) {
                    Ok(a) => (id.to_owned(), Some(a)),
                    Err(e) => {
                        self.set_message(ui, format!("--command {id}: bad arguments: {e}"));
                        continue;
                    }
                },
                None => (c.clone(), None),
            };
            self.run(ui, &id, args);
        }
    }

    // ----- context keys -----------------------------------------------------------

    fn context(&self, ui: &Ui) -> Context {
        let mut c = Context::new();
        c.set("isLinux", cfg!(target_os = "linux"));
        c.set("isMac", cfg!(target_os = "macos"));
        c.set("isWindows", cfg!(windows));
        c.set("sideBarVisible", self.layout.sidebar_visible);
        c.set("panelVisible", self.layout.panel_visible);
        c.set("inQuickOpen", self.palette.is_some());
        c.set("activeEditorGroupIndex", self.active_group + 1);
        c.set("editorGroupCount", self.groups.len());
        c.set("multipleEditorGroups", self.groups.len() > 1);
        c.set("editorIsOpen", self.active_doc().is_some());
        c.set("activeViewlet", self.layout.sidebar_view.as_str());
        c.set("activePanel", self.layout.panel_view.as_str());
        if let Some(f) = ui.focused() {
            if let Some((g, i)) = self.find_view(f) {
                let d = &self.groups[g].docs[i];
                c.set("editorFocus", true);
                c.set("editorTextFocus", true);
                c.set("textInputFocus", true);
                c.set("editorReadonly", false);
                if let Some(v) = ui.widget::<EditorView>(f) {
                    let sels = v.editor().selections();
                    c.set("editorHasMultipleSelections", sels.len() > 1);
                    c.set("editorHasSelection", sels.iter().any(|s| !s.is_empty()));
                    c.set("activeEditorIsDirty", v.editor().is_modified());
                    c.set("editorLangId", v.language().id);
                    c.set("resourceLangId", v.language().id);
                }
                if let Some(p) = &d.path {
                    if let Some(n) = p.file_name() {
                        c.set("resourceFilename", n.to_string_lossy().into_owned());
                    }
                    if let Some(e) = p.extension() {
                        c.set("resourceExtname", format!(".{}", e.to_string_lossy()));
                    }
                    c.set("resourcePath", p.display().to_string());
                }
                c.set(
                    "resourceScheme",
                    if d.path.is_some() { "file" } else { "untitled" },
                );
            } else if Some(f) == self.ids.palette_input {
                c.set("inputFocus", true);
                c.set("textInputFocus", true);
            } else {
                if let Some(sb) = self.ids.sidebar
                    && ui.ancestors(f).any(|a| a == sb)
                {
                    c.set("sideBarFocus", true);
                    c.set("filesExplorerFocus", Some(f) == self.ids.tree);
                    c.set("listFocus", Some(f) == self.ids.tree);
                }
                if let Some(p) = self.ids.panel
                    && ui.ancestors(f).any(|a| a == p)
                {
                    c.set("panelFocus", true);
                }
                if ui.widget::<TextInput>(f).is_some() {
                    c.set("inputFocus", true);
                    c.set("textInputFocus", true);
                }
            }
        }
        self.find_context(ui, &mut c);
        self.search_context(ui, &mut c);
        c.set("suggestWidgetVisible", self.lsp.has_suggest());
        c.set("inSnippetMode", self.lsp.in_snippet());
        c.set("editorHoverVisible", self.lsp_hover_visible());
        c.set("terminalIsOpen", !self.term.terms.is_empty());
        c.set("terminalCount", self.term.terms.len());
        if let Some(t) = self.terminal_focused(ui) {
            c.set("terminalFocus", true);
            let selected = ui
                .widget::<patina_terminal::TerminalView>(t)
                .is_some_and(|v| v.selection_text().is_some());
            c.set("terminalTextSelected", selected);
        }
        for k in self.settings.keys() {
            let v = match self.settings.get(&k) {
                Some(Json::Bool(b)) => Value::Bool(*b),
                Some(Json::Number(n)) => Value::Num(n.as_f64().unwrap_or(0.0)),
                Some(Json::String(s)) => Value::Str(s.clone()),
                _ => continue,
            };
            c.set(format!("config.{k}"), v);
        }
        c
    }

    // ----- layout state -------------------------------------------------------------

    fn capture_layout(&self, ui: &Ui) -> LayoutState {
        let mut l = self.layout.clone();
        if let Some(Track::Fixed(w)) = self
            .ids
            .outer
            .and_then(|o| ui.widget::<Split>(o))
            .and_then(|s| s.tracks().first().copied())
        {
            l.sidebar_width = w;
        }
        if let Some(Track::Fixed(h)) = self
            .ids
            .main
            .and_then(|o| ui.widget::<Split>(o))
            .and_then(|s| s.tracks().get(1).copied())
        {
            l.panel_height = h;
        }
        let weights: Vec<f32> = self
            .ids
            .editors
            .and_then(|e| ui.widget::<Split>(e))
            .map(|s| {
                s.tracks()
                    .iter()
                    .map(|t| match t {
                        Track::Flex(w) => *w,
                        Track::Fixed(_) => 1.0,
                    })
                    .collect()
            })
            .unwrap_or_default();
        l.groups = self
            .groups
            .iter()
            .enumerate()
            .map(|(g, grp)| {
                let files: Vec<PathBuf> = grp.docs.iter().filter_map(|d| d.path.clone()).collect();
                let active = grp
                    .active
                    .and_then(|a| grp.docs.get(a))
                    .and_then(|d| d.path.as_ref())
                    .and_then(|p| files.iter().position(|f| f == p))
                    .unwrap_or(0);
                GroupState {
                    files,
                    active,
                    weight: weights.get(g).copied().unwrap_or(1.0),
                }
            })
            .collect();
        l.active_group = self.active_group;
        l
    }

    fn restore(&mut self, ui: &mut Ui) {
        let layout = self.layout.clone();
        for (g, gs) in layout.groups.iter().enumerate() {
            let g = self.add_group(ui, g, gs.weight);
            for f in &gs.files {
                if f.is_file() {
                    self.open_path(ui, g, f.clone(), false);
                }
            }
            let n = self.groups[g].docs.len();
            if n > 0 {
                self.activate(ui, g, gs.active.min(n - 1), false);
            }
        }
        if self.groups.is_empty() {
            self.add_group(ui, 0, 1.0);
        }
        // Groups whose files are all gone collapse into the first one.
        let mut g = self.groups.len();
        while g > 1 {
            g -= 1;
            if self.groups[g].docs.is_empty() {
                self.remove_group(ui, g);
            }
        }
        self.active_group = layout.active_group.min(self.groups.len() - 1);
        let view = layout.sidebar_view.clone();
        self.show_view_focus(ui, &view, false, false);
        if !layout.sidebar_visible {
            self.set_sidebar(ui, false);
        }
        let pv = layout.panel_view.clone();
        self.show_panel_view(ui, &pv, false);
        if !layout.panel_visible {
            self.set_panel(ui, false);
        }
    }

    fn save_state(&self, ui: &Ui) {
        let Some(dir) = &self.config.state_dir else {
            return;
        };
        if self.config.fresh_layout {
            return;
        }
        if let Err(e) = state::save_layout(dir, &self.capture_layout(ui)) {
            tracing::warn!("cannot save the layout: {e}");
        }
        let g = GlobalState {
            recent_commands: self.registry.recent().to_vec(),
        };
        if let Err(e) = state::save_global(dir, &g) {
            tracing::warn!("cannot save state: {e}");
        }
    }

    /// The group whose widget contains `id`.
    fn group_of(&self, ui: &Ui, id: WidgetId) -> Option<usize> {
        let anc: Vec<WidgetId> = ui.ancestors(id).collect();
        self.groups.iter().position(|g| anc.contains(&g.root))
    }

    fn after_change(&mut self, ui: &mut Ui, view: WidgetId) {
        let Some((g, i)) = self.find_view(view) else {
            return;
        };
        let dirty = ui
            .widget::<EditorView>(view)
            .is_some_and(|v| v.editor().is_modified());
        if dirty != self.groups[g].docs[i].shown_dirty {
            self.refresh_tabs(ui);
        }
        if self.groups[g].active == Some(i) {
            self.refresh_find(ui, g, find_bar::Refresh::Keep);
        }
        if g == self.active_group {
            self.update_status(ui);
        }
    }
}

impl App for Shell {
    type Message = ShellMsg;

    fn build(&mut self, ui: &mut Ui, proxy: Proxy<ShellMsg>) {
        self.setup(ui, std::sync::Arc::new(move |m| proxy.send(m)));
    }

    fn key(&mut self, ui: &mut Ui, k: &KeyEvent) -> bool {
        let Some(press) = KeyPress::from_event(k) else {
            return false;
        };
        if self.keymap.pending().is_none() && !self.first_keys.contains(&press) {
            return false;
        }
        let cx = self.context(ui);
        let in_terminal = self.terminal_focused(ui).is_some();
        match self.keymap.resolve(&press, &cx) {
            Resolution::NoMatch => false,
            // In a terminal, keys go to the shell unless the command is
            // one that skips it (`terminal.integrated.commandsToSkipShell`).
            Resolution::Pending(_) if in_terminal && !self.terminal_allows_chords() => {
                self.keymap.cancel_chord();
                false
            }
            Resolution::Command { command, .. }
                if in_terminal && !self.terminal_skips_shell(&command) =>
            {
                false
            }
            Resolution::Pending(p) => {
                self.set_message(
                    ui,
                    format!("({p}) was pressed. Waiting for second key of chord…"),
                );
                true
            }
            Resolution::ChordFailed(c) => {
                self.set_message(ui, format!("The key combination ({c}) is not a command."));
                true
            }
            Resolution::Command { command, args } => {
                self.run(ui, &command, args);
                true
            }
        }
    }

    fn action(&mut self, ui: &mut Ui, action: Action) {
        let src = action.source;
        let ids = &self.ids;
        // Activity bar.
        if action.kind == ActionKind::Clicked {
            if let Some(k) = ids.activity_items.iter().position(|&b| b == src) {
                self.show_view(ui, VIEWS[k].0, true);
                return;
            }
            if Some(src) == ids.gear {
                self.gear_menu(ui);
                return;
            }
            if Some(src) == ids.status_update {
                self.update_open_page(ui);
                return;
            }
        }
        // Palette.
        if Some(src) == ids.palette_input {
            match action.kind {
                ActionKind::TextChanged => self.filter_palette(ui),
                ActionKind::Submitted => self.palette_accept(ui, None),
                _ => {}
            }
            return;
        }
        if Some(src) == ids.palette_list {
            if let ActionKind::Activated(i) = action.kind {
                self.palette_accept(ui, Some(i));
            }
            return;
        }
        if Some(src) == ids.palette {
            if action.kind == ActionKind::Dismissed {
                self.close_palette(ui);
            }
            return;
        }
        // Menus.
        if let Some((popup, menu, _, _)) = &self.menu {
            let (popup, menu) = (*popup, *menu);
            if src == popup && action.kind == ActionKind::Dismissed {
                self.close_menu(ui);
                self.explorer_context = None;
                return;
            }
            if src == menu
                && let ActionKind::Activated(i) = action.kind
            {
                self.menu_chosen(ui, i);
                return;
            }
        }
        if self.find_action(ui, &action)
            || self.search_action(ui, &action)
            || self.lsp_action(ui, &action)
            || self.terminal_action(ui, &action)
        {
            return;
        }
        // Explorer.
        if Some(src) == self.ids.tree {
            match action.kind {
                ActionKind::Expanded(i, open) => {
                    if let Some(dir) = self.explorer.set_expanded(i, open) {
                        self.read_dir_async(dir);
                    }
                    self.refresh_tree(ui, Some(i));
                    self.sync_watches();
                }
                ActionKind::ContextMenu(i) => self.explorer_context_menu(ui, i),
                ActionKind::Activated(i) => {
                    if let Some(row) = self.explorer.row(i).cloned() {
                        let g = self.active_group;
                        self.open_path(ui, g, row.path, false);
                    }
                }
                _ => {}
            }
            return;
        }
        // Panel tabs.
        if Some(src) == self.ids.panel_tabs {
            if let ActionKind::TabSelected(i) = action.kind
                && let Some(v) = PANEL_VIEWS.get(i)
            {
                self.show_panel_view(ui, v.0, false);
            }
            return;
        }
        // Editor groups.
        if let Some(g) = self.groups.iter().position(|grp| grp.tabs == src) {
            match action.kind {
                ActionKind::TabSelected(i) => self.activate(ui, g, i, true),
                ActionKind::TabClosed(i) => self.close_doc(ui, g, i, false),
                ActionKind::TabMoved { from, to } => {
                    let grp = &mut self.groups[g];
                    if from < grp.docs.len() && to < grp.docs.len() {
                        let active_id = grp.active.map(|a| grp.docs[a].id);
                        let d = grp.docs.remove(from);
                        grp.docs.insert(to, d);
                        grp.active =
                            active_id.and_then(|id| grp.docs.iter().position(|d| d.id == id));
                        self.refresh_tabs(ui);
                    }
                }
                ActionKind::TabDropped(i) => {
                    let target = ui
                        .pointer()
                        .and_then(|p| ui.hit_test(p))
                        .and_then(|h| self.group_of(ui, h));
                    if let Some(to) = target {
                        self.move_doc(ui, g, i, to);
                    }
                }
                _ => {}
            }
            return;
        }
        // Editors.
        if self.find_view(src).is_some() {
            match action.kind {
                ActionKind::TextChanged | ActionKind::CaretMoved => {
                    if self.message.take().is_some() {
                        self.update_status(ui);
                    }
                    self.after_change(ui, src);
                    self.lsp_after_change(ui, src, action.kind == ActionKind::TextChanged);
                }
                ActionKind::PointerRested | ActionKind::HoverEnded => {
                    self.lsp_editor_pointer(ui, src, &action.kind);
                }
                ActionKind::Focused => {
                    if self.lsp.has_suggest() {
                        self.lsp_hide_suggest(ui);
                    }
                    if let Some((g, _)) = self.find_view(src)
                        && g != self.active_group
                    {
                        self.active_group = g;
                        self.refresh_tabs(ui);
                    }
                    self.update_status(ui);
                }
                _ => {}
            }
        }
    }

    fn ready(&self, _ui: &Ui) -> bool {
        !self.groups.iter().flat_map(|g| &g.docs).any(|d| d.loading)
    }

    fn message(&mut self, ui: &mut Ui, msg: ShellMsg) {
        match msg {
            ShellMsg::Syntax(view) => {
                if ui.widget::<EditorView>(view).is_some() {
                    ui.update_paint::<EditorView, _>(view, |v| {
                        v.poll_syntax();
                    });
                }
            }
            ShellMsg::Files { index, took } => self.files_listed(ui, index, took),
            ShellMsg::Lsp(e) => self.lsp_event(ui, *e),
            ShellMsg::Update { manual, result } => self.update_result(ui, manual, result),
            ShellMsg::Terminal { key, event } => self.terminal_event(ui, key, event),
            ShellMsg::FsChanged(c) => self.fs_changed(ui, c),
            ShellMsg::Reloaded { doc, result } => self.reloaded(ui, doc, result),
            ShellMsg::SearchBatch { generation, files } => self.search_batch(ui, generation, files),
            ShellMsg::SearchDone {
                generation,
                result,
                took,
            } => self.search_done(ui, generation, result, took),
            ShellMsg::ReplacedInFiles {
                results,
                in_editors,
            } => self.replaced_in_files(ui, results, in_editors),
            ShellMsg::Dir(dir, r) => match r {
                Ok(entries) => {
                    self.explorer.loaded(dir, entries);
                    self.refresh_tree_keep(ui);
                    self.sync_watches();
                }
                Err(e) => {
                    self.explorer.loaded(dir.clone(), Vec::new());
                    self.set_message(ui, format!("Cannot read {}: {e}", dir.display()));
                }
            },
            ShellMsg::Loaded {
                doc,
                path,
                result,
                took,
            } => {
                let Some((g, i)) = self.find_doc(doc) else {
                    return;
                };
                self.groups[g].docs[i].loading = false;
                let view = self.groups[g].docs[i].view;
                match result {
                    Ok(l) => {
                        tracing::info!(
                            path = %path.display(),
                            ms = took.as_secs_f64() * 1e3,
                            lines = l.editor.buffer().len_lines(),
                            "file loaded"
                        );
                        let Loaded {
                            mut editor,
                            encoding,
                            read_only,
                            lossy,
                        } = *l;
                        let indent = self.indent();
                        editor.indent = indent;
                        ui.update::<EditorView, _>(view, |v| v.set_editor(editor));
                        self.apply_language(ui, g, i);
                        let d = &mut self.groups[g].docs[i];
                        d.mtime = mtime_of(&path);
                        d.encoding = encoding;
                        d.read_only = read_only;
                        d.lossy = lossy;
                        if lossy {
                            let msg = format!(
                                "{} is not valid {}; shown with replacement characters and not saved",
                                path.display(),
                                encoding.name()
                            );
                            self.set_message(ui, msg);
                        }
                        if let Some((line, cols)) = self.groups[g].docs[i].select_on_load.take() {
                            ui.update::<EditorView, _>(view, |v| {
                                let b = v.editor().buffer();
                                let a = b.line_col_to_char(line, cols.start);
                                let z = b.line_col_to_char(line, cols.end);
                                v.editor_mut()
                                    .set_selections(patina_text::Selections::single(
                                        patina_text::Selection::new(a, z),
                                    ));
                                v.request_reveal();
                            });
                        }
                        let doc_id = self.groups[g].docs[i].id;
                        self.lsp_loaded(ui, doc_id, view);
                        let wanted = std::mem::take(&mut self.groups[g].docs[i].focus_on_load);
                        if wanted
                            && g == self.active_group
                            && self.groups[g].active == Some(i)
                            && self.palette.is_none()
                            && self.menu.is_none()
                        {
                            ui.focus_later(Some(view));
                        }
                        ui.request_paint(view);
                        self.refresh_tabs(ui);
                        self.invalidate_find(g);
                        self.refresh_find(ui, g, find_bar::Refresh::Keep);
                        self.update_status(ui);
                        self.sync_watches();
                    }
                    Err(e) => {
                        tracing::warn!(path = %path.display(), "cannot open: {e}");
                        self.close_doc(ui, g, i, true);
                        self.set_message(ui, format!("Cannot open {}: {e}", path.display()));
                    }
                }
            }
            ShellMsg::Saved {
                doc,
                path,
                revision,
                result,
            } => {
                let found = self.find_doc(doc);
                if let Some((g, i)) = found {
                    self.groups[g].docs[i].saving = false;
                }
                match result {
                    Ok(()) => {
                        if let Some((g, i)) = found {
                            self.groups[g].docs[i].mtime = mtime_of(&path);
                        }
                        self.lsp_flush_all(ui);
                        self.lsp_saved(&path);
                        let mut saved = None;
                        if let Some((g, i)) = found {
                            let view = self.groups[g].docs[i].view;
                            ui.update::<EditorView, _>(view, |v| {
                                if v.editor().revision() == revision {
                                    v.editor_mut().mark_saved();
                                }
                                saved = Some(v.editor().clone());
                            });
                        }
                        // Other copies of the file: reload clean ones.
                        let mut conflicts = 0;
                        if let Some(saved) = saved {
                            for grp in &self.groups {
                                for d in &grp.docs {
                                    if d.id == doc || d.path.as_deref() != Some(path.as_path()) {
                                        continue;
                                    }
                                    let view = d.view;
                                    ui.update::<EditorView, _>(view, |v| {
                                        if v.editor().is_modified() {
                                            conflicts += 1;
                                        } else {
                                            let mut e = saved.clone();
                                            e.set_selections(v.editor().selections().clone());
                                            e.mark_saved();
                                            v.set_editor(e);
                                        }
                                    });
                                    ui.request_paint(view);
                                }
                            }
                        }
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        self.refresh_tabs(ui);
                        let cfg = self.config.config_dir.clone();
                        let is_config = cfg.as_ref().is_some_and(|d| {
                            path == settings::user_settings_path(d)
                                || path == settings::user_keybindings_path(d)
                        }) || self
                            .config
                            .folder
                            .as_ref()
                            .is_some_and(|f| path == settings::workspace_settings_path(f));
                        if is_config {
                            self.reload_settings(ui);
                        } else if conflicts > 0 {
                            self.set_message(
                                ui,
                                format!("Saved {name}; another editor of it has unsaved changes"),
                            );
                        } else {
                            self.set_message(ui, format!("Saved {name}"));
                        }
                        if self.close_after_save.remove(&doc)
                            && let Some((g, i)) = self.find_doc(doc)
                        {
                            self.close_doc(ui, g, i, false);
                        }
                        if self.quit_after_save && self.dirty_count(ui) == 0 {
                            ui.request_exit();
                        }
                    }
                    Err(e) => {
                        self.close_after_save.remove(&doc);
                        self.quit_after_save = false;
                        self.set_message(ui, format!("Cannot save {}: {e}", path.display()));
                    }
                }
            }
        }
    }

    fn close_requested(&mut self, ui: &mut Ui) -> bool {
        if self.discard_on_quit {
            return true;
        }
        let n = self.dirty_count(ui);
        if n == 0 {
            return true;
        }
        let q = if n == 1 {
            "1 file has unsaved changes. Save it before quitting?".to_owned()
        } else {
            format!("{n} files have unsaved changes. Save them before quitting?")
        };
        self.open_menu(
            ui,
            &q,
            vec![
                MenuItem::command("Save All", ""),
                MenuItem::command("Don't Save", ""),
                MenuItem::Separator,
                MenuItem::command("Cancel", "Escape"),
            ],
            MenuKind::Quit,
            None,
        );
        false
    }

    fn exiting(&mut self, ui: &mut Ui) {
        self.save_state(ui);
        self.lsp_shutdown();
        self.terminal_shutdown(ui);
    }
}

impl crate::keybindings::Keybinding {
    /// The chord in keybindings.json notation (`ctrl+k ctrl+s`).
    pub fn chord_source(&self) -> String {
        self.chord
            .0
            .iter()
            .map(|p| {
                let mut s = String::new();
                if p.ctrl {
                    s.push_str("ctrl+");
                }
                if p.shift {
                    s.push_str("shift+");
                }
                if p.alt {
                    s.push_str("alt+");
                }
                if p.meta {
                    s.push_str("meta+");
                }
                s.push_str(&p.key);
                s
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
