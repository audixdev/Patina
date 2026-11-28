//! Preview shell (pre-M5): a side bar with the folder's files, an editor
//! (M4) and a status bar. Replaced by the real workbench layout in M5.

use patina_editor::EditorView;
use patina_text::io::{LoadOptions, load};
use patina_text::{Buffer, Editor};
use patina_ui::event::{Event, KeyEvent, Modifiers, NamedKey, ScrollPhase};
use patina_ui::taffy::{self, Dimension, LengthPercentage};
use patina_ui::widgets::ListModel;
use patina_ui::widgets::{Button, Container, Label, Sides, TextRole, VirtualList};
use patina_ui::{Action, ActionKind, App, Bench, Icon, Proxy, Ui, WidgetId};
use std::borrow::Cow;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct ShellConfig {
    /// Folder shown in the side bar (the opened folder, or a file's parent).
    pub folder: Option<PathBuf>,
    /// File opened in the editor at startup.
    pub file: Option<PathBuf>,
    /// Soft wrap on (until settings exist, M5).
    pub wrap: bool,
}

pub enum ShellMsg {
    /// Directory entries, read on a background thread.
    Entries(Vec<String>),
    /// A file finished loading (or failed), with the time it took.
    Loaded(PathBuf, Result<Box<Editor>, String>, Duration),
}

/// Built-in benchmarks (`patina --bench-type N` / `--bench-scroll N`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorBench {
    /// Alternately type a character and delete it, at the start of the file.
    Type,
    /// Jump 1.37 viewports per frame (every visible line is new), back to
    /// the top at the end.
    Scroll,
}

/// Directory entries; folders end with `/` (shown with a folder icon).
struct DirEntries(Vec<String>);

impl ListModel for DirEntries {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn label(&self, i: usize) -> Cow<'_, str> {
        Cow::Borrowed(self.0[i].trim_end_matches('/'))
    }

    fn icon(&self, i: usize) -> Option<Icon> {
        Some(if self.0[i].ends_with('/') {
            Icon::Folder
        } else {
            Icon::File
        })
    }
}

#[derive(Default)]
struct Ids {
    list: Option<WidgetId>,
    theme_button: Option<WidgetId>,
    status: Option<WidgetId>,
    position: Option<WidgetId>,
}

pub struct Shell {
    config: ShellConfig,
    ids: Ids,
    /// Shared with benchmark closures.
    editor: Rc<Cell<Option<WidgetId>>>,
    proxy: Option<Proxy<ShellMsg>>,
    entries: Vec<String>,
    file: Option<PathBuf>,
    loading: bool,
}

impl Shell {
    pub fn new(config: ShellConfig) -> Self {
        let loading = config.file.as_ref().is_some_and(|f| f.is_file());
        Self {
            config,
            ids: Ids::default(),
            editor: Rc::new(Cell::new(None)),
            proxy: None,
            entries: Vec::new(),
            file: None,
            loading,
        }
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
        };
        Bench::new(name, step)
    }

    fn open(&mut self, path: PathBuf) {
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        self.loading = true;
        std::thread::Builder::new()
            .name("patina-load".into())
            .spawn(move || {
                let t = Instant::now();
                let r = load(&path, &LoadOptions::default())
                    .map(|f| {
                        let mut e = Editor::new(f.decoded.buffer);
                        if let Some(le) = f.decoded.line_endings.majority() {
                            e.line_ending = le;
                        }
                        Box::new(e)
                    })
                    .map_err(|e| e.to_string());
                proxy.send(ShellMsg::Loaded(path, r, t.elapsed()));
            })
            .ok();
    }

    fn update_status(&self, ui: &mut Ui) {
        let Some(id) = self.editor.get() else { return };
        let Some(v) = ui.widget::<EditorView>(id) else {
            return;
        };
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
        let name = match &self.file {
            Some(f) => format!(
                "{}{}",
                f.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                if e.is_modified() { " ●" } else { "" }
            ),
            None => "Untitled".into(),
        };
        let status = format!("{} › {name}", self.folder_name());
        if let Some(s) = self.ids.status {
            ui.update::<Label, _>(s, |l| l.set_text(status));
        }
        if let Some(p) = self.ids.position {
            ui.update::<Label, _>(p, |l| l.set_text(pos));
        }
    }
}

/// Line comment prefix by file extension, until languages arrive (M7).
fn comment_prefix(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let p = match ext.as_str() {
        "rs" | "c" | "h" | "cc" | "cpp" | "hpp" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "go"
        | "java" | "kt" | "swift" | "cs" | "dart" | "zig" | "jsonc" => "//",
        "py" | "sh" | "bash" | "toml" | "yaml" | "yml" | "nix" | "rb" | "pl" | "r" => "#",
        "lua" | "sql" | "hs" => "--",
        _ => return None,
    };
    Some(p.into())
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

impl App for Shell {
    type Message = ShellMsg;

    fn build(&mut self, ui: &mut Ui, proxy: Proxy<ShellMsg>) {
        self.proxy = Some(proxy.clone());
        let t = ui.theme().clone();
        let s = t.spacing;
        let root = ui.add(Container::column().background(|c| c.window_bg));
        ui.set_root(root);

        let body = ui.add_to(
            root,
            Container::row().with_style(|st| {
                st.flex_grow = 1.0;
                st.min_size = zero_min();
            }),
        );

        // Side bar.
        let side = ui.add_to(
            body,
            Container::column()
                .background(|c| c.surface)
                .separators(Sides::RIGHT)
                .semantics(patina_ui::accesskit::Role::Navigation, "Side bar")
                .with_style(|st| {
                    st.size.width = Dimension::length(260.0);
                    st.flex_shrink = 0.0;
                    st.min_size = zero_min();
                }),
        );
        let header = ui.add_to(
            side,
            Container::row().with_style(|st| st.padding = pad(s.lg, s.md)),
        );
        ui.add_to(
            header,
            Label::new(self.folder_name().to_uppercase())
                .role(TextRole::Caption)
                .muted(),
        );
        self.ids.list = Some(ui.add_to(side, VirtualList::new("Files", DirEntries(Vec::new()))));

        // Main area: the editor (M4). An empty, untitled buffer until a
        // file is opened.
        let main = ui.add_to(
            body,
            Container::column()
                .background(|c| c.editor_bg)
                .semantics(patina_ui::accesskit::Role::Main, "Editor")
                .with_style(|st| {
                    st.flex_grow = 1.0;
                    st.min_size = zero_min();
                }),
        );
        let mut view = EditorView::new(Editor::new(Buffer::new()));
        view.set_word_wrap(self.config.wrap);
        let editor = ui.add_to(main, view);
        self.editor.set(Some(editor));
        if !self.loading {
            // Start typing right away in an empty window.
            ui.set_focus(Some(editor), &mut patina_ui::MonoMeasure);
        }

        // Status bar.
        let status = ui.add_to(
            root,
            Container::row()
                .background(|c| c.status_bar)
                .separators(Sides::TOP)
                .with_style(|st| {
                    st.padding = pad(s.md, s.xxs);
                    st.align_items = taffy::AlignItems::CENTER;
                    st.justify_content = taffy::JustifyContent::SPACE_BETWEEN;
                    st.flex_shrink = 0.0;
                }),
        );
        self.ids.status = Some(
            ui.add_to(
                status,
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
            }),
        );
        self.ids.position = Some(ui.add_to(
            right,
            Label::new("Ln 1, Col 1").role(TextRole::Caption).muted(),
        ));
        self.ids.theme_button =
            Some(ui.add_to(right, Button::new(theme_label(&t)).icon(theme_icon(&t))));
        if let Some(f) = self.config.file.clone().filter(|f| f.is_file()) {
            self.open(f);
        }

        // Read the folder off the UI thread; the window opens meanwhile.
        if let Some(dir) = self.config.folder.clone() {
            std::thread::Builder::new()
                .name("patina-list-dir".into())
                .spawn(move || {
                    let mut names: Vec<(bool, String)> = std::fs::read_dir(&dir)
                        .map(|rd| {
                            rd.filter_map(|e| e.ok())
                                .map(|e| {
                                    let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                                    let mut n = e.file_name().to_string_lossy().into_owned();
                                    if is_dir {
                                        n.push('/');
                                    }
                                    (!is_dir, n)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    names.sort_by(|a, b| {
                        a.0.cmp(&b.0)
                            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                    });
                    proxy.send(ShellMsg::Entries(
                        names.into_iter().map(|(_, n)| n).collect(),
                    ));
                })
                .ok();
        }
    }

    fn action(&mut self, ui: &mut Ui, action: Action) {
        let src = Some(action.source);
        match action.kind {
            ActionKind::Clicked if src == self.ids.theme_button => {
                let next = ui.theme().toggled();
                let label = theme_label(&next);
                let icon = theme_icon(&next);
                ui.set_theme(next);
                if let Some(b) = self.ids.theme_button {
                    ui.update::<Button, _>(b, |b| {
                        b.set_label(label);
                        b.set_icon(Some(icon));
                    });
                }
            }
            ActionKind::Activated(i) if src == self.ids.list => {
                if let (Some(dir), Some(name)) = (&self.config.folder, self.entries.get(i))
                    && !name.ends_with('/')
                {
                    let path = dir.join(name);
                    self.open(path);
                }
            }
            ActionKind::TextChanged | ActionKind::CaretMoved if src == self.editor.get() => {
                self.update_status(ui);
            }
            _ => {}
        }
    }

    fn ready(&self, _ui: &Ui) -> bool {
        !self.loading
    }

    fn message(&mut self, ui: &mut Ui, msg: ShellMsg) {
        match msg {
            ShellMsg::Loaded(path, r, took) => {
                self.loading = false;
                let Some(id) = self.editor.get() else { return };
                match r {
                    Ok(editor) => {
                        tracing::info!(
                            path = %path.display(),
                            ms = took.as_secs_f64() * 1e3,
                            lines = editor.buffer().len_lines(),
                            "file loaded"
                        );
                        let label = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let prefix = comment_prefix(&path);
                        ui.update::<EditorView, _>(id, |v| {
                            v.set_editor(*editor);
                            v.set_label(label);
                            v.comment_prefix = prefix;
                        });
                        self.file = Some(path);
                        ui.set_focus(Some(id), &mut patina_ui::MonoMeasure);
                        ui.request_paint(id);
                        self.update_status(ui);
                    }
                    Err(e) => {
                        tracing::warn!(path = %path.display(), "cannot open: {e}");
                        if let Some(s) = self.ids.status {
                            let text = format!("Cannot open {}: {e}", path.display());
                            ui.update::<Label, _>(s, |l| l.set_text(text));
                        }
                    }
                }
            }
            ShellMsg::Entries(e) => {
                self.entries = e.clone();
                if let Some(l) = self.ids.list {
                    ui.update::<VirtualList, _>(l, |l| l.set_model(DirEntries(e)));
                }
            }
        }
    }
}

/// The icon of the theme the button switches *to*.
fn theme_icon(t: &patina_ui::theme::Theme) -> Icon {
    match t.kind {
        patina_ui::theme::ThemeKind::Dark => Icon::Sun,
        patina_ui::theme::ThemeKind::Light => Icon::Moon,
    }
}

fn theme_label(t: &patina_ui::theme::Theme) -> &'static str {
    match t.kind {
        patina_ui::theme::ThemeKind::Dark => "Light theme",
        patina_ui::theme::ThemeKind::Light => "Dark theme",
    }
}
