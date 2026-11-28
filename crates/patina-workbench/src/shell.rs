//! Preview shell (pre-M5). Replaced by the real workbench layout in M5.

use patina_ui::taffy::{self, Dimension, FlexDirection, LengthPercentage, Style};
use patina_ui::widgets::ListModel;
use patina_ui::widgets::{
    Button, Container, Label, ScrollView, Sides, TextInput, TextRole, VirtualList,
};
use patina_ui::{Action, ActionKind, App, Icon, Proxy, Ui, WidgetId};
use std::borrow::Cow;
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct ShellConfig {
    /// Folder shown in the side bar (the opened folder, or a file's parent).
    pub folder: Option<PathBuf>,
}

pub enum ShellMsg {
    /// Directory entries, read on a background thread.
    Entries(Vec<String>),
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
    input: Option<WidgetId>,
    echo_button: Option<WidgetId>,
    echo: Option<WidgetId>,
    theme_button: Option<WidgetId>,
    status: Option<WidgetId>,
}

pub struct Shell {
    config: ShellConfig,
    ids: Ids,
    entries: Vec<String>,
}

impl Shell {
    pub fn new(config: ShellConfig) -> Self {
        Self {
            config,
            ids: Ids::default(),
            entries: Vec::new(),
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

const TIPS: &[&str] = &[
    "Tab and Shift+Tab move keyboard focus; a copper ring shows where it is.",
    "The file list is virtualised: only visible rows are shaped and drawn.",
    "Arrow keys, Home, End and Page Up/Down move the list selection.",
    "The text field supports IME composition, word motions and selection.",
    "Double-click a word in the text field to select it.",
    "Wheel scrolling is smoothed; touchpad flings coast to a stop.",
    "Nothing redraws while you are idle: frames only follow input.",
    "The status bar button switches between Verdigris dark and light.",
    "Screen readers see buttons, inputs, lists and their rows via AccessKit.",
    "Layout is flexbox (taffy); widgets live in a retained tree.",
    "Rounded corners and borders are drawn with a distance field shader.",
    "Text is shaped once per distinct line and cached across frames.",
    "On Linux the GL backend starts first (fastest); Vulkan is the fallback.",
    "Fonts are discovered on a second thread while the GPU starts.",
    "This panel is a scroll view: its children are clipped to it.",
    "The editor view arrives in milestone M4, the workbench in M5.",
];

impl App for Shell {
    type Message = ShellMsg;

    fn build(&mut self, ui: &mut Ui, proxy: Proxy<ShellMsg>) {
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

        // Main area.
        let main = ui.add_to(
            body,
            Container::column()
                .background(|c| c.editor_bg)
                .semantics(patina_ui::accesskit::Role::Main, "Welcome")
                .with_style(|st| {
                    st.flex_grow = 1.0;
                    st.min_size = zero_min();
                    st.padding = pad(s.xxl, s.xxl);
                    st.gap = gap(s.lg);
                }),
        );
        ui.add_to(main, Label::new("Patina").role(TextRole::Heading));
        ui.add_to(
            main,
            Label::new("A native code editor that runs VS Code extensions. Toolkit preview (M3).")
                .muted(),
        );
        let row = ui.add_to(
            main,
            Container::row().with_style(|st| {
                st.gap = gap(s.sm);
                st.align_items = taffy::AlignItems::CENTER;
            }),
        );
        self.ids.input = Some(
            ui.add_to(
                row,
                TextInput::new()
                    .placeholder("Type something and press Enter")
                    .width(320.0),
            ),
        );
        self.ids.echo_button = Some(ui.add_to(row, Button::new("Echo").primary()));
        self.ids.echo = Some(ui.add_to(main, Label::new(" ")));

        let tips = ui.add_to(
            main,
            ScrollView::new(Style {
                flex_grow: 1.0,
                min_size: zero_min(),
                padding: pad(s.lg, s.md),
                ..Default::default()
            }),
        );
        let list = ui.add_to(
            tips,
            Container::new(Style {
                flex_direction: FlexDirection::Column,
                flex_shrink: 0.0,
                gap: gap(s.sm),
                ..Default::default()
            }),
        );
        for tip in TIPS {
            ui.add_to(list, Label::new(*tip));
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
        self.ids.theme_button =
            Some(ui.add_to(status, Button::new(theme_label(&t)).icon(theme_icon(&t))));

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
            ActionKind::Clicked | ActionKind::Submitted
                if src == self.ids.echo_button || src == self.ids.input =>
            {
                let text = self
                    .ids
                    .input
                    .and_then(|i| ui.widget::<TextInput>(i))
                    .map(|t| t.text().to_owned())
                    .unwrap_or_default();
                if let Some(e) = self.ids.echo {
                    let msg = if text.is_empty() {
                        " ".to_owned()
                    } else {
                        format!("You typed: {text}")
                    };
                    ui.update::<Label, _>(e, |l| l.set_text(msg));
                }
            }
            ActionKind::SelectionChanged(i) | ActionKind::Activated(i) if src == self.ids.list => {
                if let (Some(s), Some(name)) = (self.ids.status, self.entries.get(i)) {
                    let text = format!("{} › {name}", self.folder_name());
                    ui.update::<Label, _>(s, |l| l.set_text(text));
                }
            }
            _ => {}
        }
    }

    fn message(&mut self, ui: &mut Ui, msg: ShellMsg) {
        match msg {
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
