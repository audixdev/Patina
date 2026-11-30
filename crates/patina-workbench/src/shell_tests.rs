//! Headless workbench tests: a real `Ui` on `MonoMeasure`, the shell's
//! worker threads reporting through a channel instead of the event loop.

use super::*;
use patina_text::{Selection, Selections};
use patina_ui::geom::Size;
use patina_ui::{ClipboardKind, MonoMeasure};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

struct H {
    ui: Ui,
    shell: Shell,
    rx: Receiver<ShellMsg>,
    dir: PathBuf,
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "patina-shell-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("project/src")).unwrap();
    std::fs::create_dir_all(d.join("config")).unwrap();
    std::fs::create_dir_all(d.join("state")).unwrap();
    std::fs::write(d.join("project/a.txt"), "alpha\n").unwrap();
    std::fs::write(d.join("project/b.rs"), "fn main() {}\n").unwrap();
    std::fs::write(d.join("project/src/lib.rs"), "// lib\n").unwrap();
    d
}

fn config(dir: &Path) -> ShellConfig {
    ShellConfig {
        folder: Some(dir.join("project")),
        file: None,
        wrap: false,
        no_lsp: true,
        config_dir: Some(dir.join("config")),
        state_dir: Some(dir.join("state")),
        fresh_layout: false,
        commands: Vec::new(),
    }
}

impl H {
    fn new(name: &str) -> H {
        let dir = tmp(name);
        H::with(dir.clone(), config(&dir))
    }

    fn with(dir: PathBuf, cfg: ShellConfig) -> H {
        let mut shell = Shell::new(cfg);
        let mut ui = Ui::new(shell.theme());
        ui.set_viewport(Size::new(1200.0, 800.0));
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        shell.setup(
            &mut ui,
            Arc::new(move |m| tx.lock().unwrap().send(m).is_ok()),
        );
        let mut h = H { ui, shell, rx, dir };
        h.pump();
        h
    }

    /// Delivers posted events, actions and worker messages until quiet.
    fn pump(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut busy = false;
            for _ in 0..16 {
                self.ui.flush_posted(&mut MonoMeasure);
                let acts = self.ui.take_actions();
                if acts.is_empty() {
                    break;
                }
                busy = true;
                for a in acts {
                    self.shell.action(&mut self.ui, a);
                }
            }
            let pending = self
                .shell
                .groups
                .iter()
                .flat_map(|g| &g.docs)
                .any(|d| d.loading || d.saving)
                || self.shell.explorer.any_loading()
                || self.shell.quick.walking.is_some()
                || self.shell.search.running;
            let wait = if pending {
                Duration::from_millis(200)
            } else {
                Duration::from_millis(1)
            };
            match self.rx.recv_timeout(wait) {
                Ok(m) => {
                    self.shell.message(&mut self.ui, m);
                    busy = true;
                }
                Err(_) if !pending => {}
                Err(_) => {}
            }
            self.ui.layout(&mut MonoMeasure);
            if !busy || Instant::now() > deadline {
                self.ui.flush_posted(&mut MonoMeasure);
                return;
            }
        }
    }

    /// A key press in VS Code notation, routed like the event loop does.
    fn key(&mut self, spec: &str) {
        let kp = KeyPress::parse(spec).unwrap();
        let mods = Modifiers {
            ctrl: kp.ctrl,
            shift: kp.shift,
            alt: kp.alt,
            meta: kp.meta,
        };
        let named = [
            ("enter", NamedKey::Enter),
            ("escape", NamedKey::Escape),
            ("tab", NamedKey::Tab),
            ("backspace", NamedKey::Backspace),
            ("down", NamedKey::ArrowDown),
            ("up", NamedKey::ArrowUp),
            ("left", NamedKey::ArrowLeft),
            ("right", NamedKey::ArrowRight),
            ("pagedown", NamedKey::PageDown),
            ("pageup", NamedKey::PageUp),
            ("home", NamedKey::Home),
            ("end", NamedKey::End),
            ("f1", NamedKey::F(1)),
            ("f2", NamedKey::F(2)),
            ("f3", NamedKey::F(3)),
            ("delete", NamedKey::Delete),
        ];
        let ev = match named.iter().find(|(n, _)| *n == kp.key) {
            Some((_, k)) => KeyEvent::named(*k, mods),
            None => KeyEvent::character(&kp.key, mods),
        };
        self.ui.flush_posted(&mut MonoMeasure);
        if !self.shell.key(&mut self.ui, &ev) {
            self.ui.dispatch(Event::Key(ev), &mut MonoMeasure);
        }
        self.pump();
    }

    fn typ(&mut self, text: &str) {
        for c in text.chars() {
            let ev = KeyEvent::character(&c.to_string(), Modifiers::NONE);
            if !self.shell.key(&mut self.ui, &ev) {
                self.ui.dispatch(Event::Key(ev), &mut MonoMeasure);
            }
        }
        self.pump();
    }

    fn run(&mut self, id: &str) {
        self.shell.run_command(&mut self.ui, id);
        self.pump();
    }

    fn active_text(&self) -> String {
        let v = self.shell.active_view().expect("an active editor");
        self.ui
            .widget::<EditorView>(v)
            .unwrap()
            .editor()
            .buffer()
            .to_string()
    }

    fn tabs(&self, g: usize) -> Vec<String> {
        self.shell.groups[g]
            .docs
            .iter()
            .map(|d| d.title())
            .collect()
    }

    fn open(&mut self, rel: &str) {
        let p = self.dir.join("project").join(rel);
        let g = self.shell.active_group;
        self.shell.open_path(&mut self.ui, g, p, true);
        self.pump();
    }

    /// Pumps until `cond` holds (watcher events arrive with a delay).
    fn wait_for(&mut self, mut cond: impl FnMut(&H) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(m) = self.rx.recv_timeout(Duration::from_millis(50)) {
                self.shell.message(&mut self.ui, m);
            }
            self.pump();
            if cond(self) {
                return true;
            }
        }
        false
    }

    fn active_editor(&self) -> &EditorView {
        let v = self.shell.active_view().expect("an active editor");
        self.ui.widget::<EditorView>(v).unwrap()
    }

    fn find_count(&self) -> String {
        let b = self.shell.groups[self.shell.active_group]
            .find
            .as_ref()
            .expect("find bar");
        self.ui.widget::<Label>(b.count).unwrap().text().to_owned()
    }

    fn palette_text(&mut self, text: &str) {
        let input = self.shell.ids.palette_input.unwrap();
        self.ui.update::<TextInput, _>(input, |t| t.set_text(text));
        self.shell.filter_palette(&mut self.ui);
        self.pump();
    }

    fn status(&self) -> String {
        let id = self.shell.ids.status_left.unwrap();
        self.ui.widget::<Label>(id).unwrap().text().to_owned()
    }
}

impl Drop for H {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn builds_the_layout_and_reads_the_folder() {
    let h = H::new("layout");
    let names: Vec<&str> = h
        .shell
        .explorer
        .rows()
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(names, ["src", "a.txt", "b.rs"]);
    assert_eq!(h.shell.groups.len(), 1);
    assert!(
        h.shell.groups[0].docs.is_empty(),
        "a folder opens without an editor"
    );
    let tree = h.shell.ids.tree.unwrap();
    assert_eq!(h.ui.widget::<Tree>(tree).unwrap().len(), 3);
    // Panel hidden by default, side bar shown.
    assert!(h.ui.is_hidden(h.shell.ids.panel.unwrap()));
    assert!(!h.ui.is_hidden(h.shell.ids.sidebar.unwrap()));
}

#[test]
fn palette_filters_and_runs_commands() {
    let mut h = H::new("palette");
    h.key("ctrl+shift+p");
    assert!(h.shell.palette.is_some());
    let input = h.shell.ids.palette_input.unwrap();
    assert_eq!(h.ui.focused(), Some(input));
    h.typ("toggle side bar");
    let rows = &h.shell.palette.as_ref().unwrap().1;
    assert_eq!(rows[0].id, "workbench.action.toggleSidebarVisibility");
    assert_eq!(rows[0].detail, "Ctrl+B", "keybinding hint");
    h.key("enter");
    assert!(h.shell.palette.is_none());
    assert!(h.ui.is_hidden(h.shell.ids.sidebar.unwrap()));
    // Recently used comes first next time; Escape closes.
    h.key("f1");
    assert_eq!(
        h.shell.palette.as_ref().unwrap().1[0].id,
        "workbench.action.toggleSidebarVisibility"
    );
    h.key("down");
    let list = h.shell.ids.palette_list.unwrap();
    assert_eq!(
        h.ui.widget::<VirtualList>(list).unwrap().selected(),
        Some(1)
    );
    h.key("escape");
    assert!(h.shell.palette.is_none());
    assert!(h.ui.is_hidden(h.shell.ids.palette.unwrap()));
}

#[test]
fn open_edit_save_and_close() {
    let mut h = H::new("edit");
    h.open("a.txt");
    assert_eq!(h.tabs(0), ["a.txt"]);
    assert_eq!(h.active_text(), "alpha\n");
    let view = h.shell.active_view().unwrap();
    assert_eq!(h.ui.focused(), Some(view));
    h.typ("x");
    h.key("backspace");
    h.typ("Y");
    assert_eq!(h.active_text(), "Yalpha\n");
    assert!(
        h.shell.groups[0].docs[0].shown_dirty,
        "the tab shows the dot"
    );
    // Editor keys go through the keymap: Ctrl+A then typing replaces all.
    h.key("ctrl+z");
    assert_eq!(h.active_text(), "alpha\n");
    h.typ("Z");
    h.key("ctrl+s");
    assert_eq!(
        std::fs::read_to_string(h.dir.join("project/a.txt")).unwrap(),
        "Zalpha\n"
    );
    assert!(!h.shell.groups[0].docs[0].shown_dirty);
    assert!(h.status().contains("Saved a.txt"), "{}", h.status());
    // Closing a modified editor asks first.
    h.typ("!");
    h.key("ctrl+w");
    assert!(matches!(
        h.shell.menu,
        Some((_, _, MenuKind::CloseDoc(_), _))
    ));
    h.key("escape");
    assert!(h.shell.menu.is_none());
    assert_eq!(h.tabs(0), ["a.txt"]);
    h.key("ctrl+w");
    let menu = h.shell.menu.as_ref().unwrap().1;
    h.ui.update::<Menu, _>(menu, |_| {});
    h.shell.menu_chosen(&mut h.ui, 1); // Don't Save
    h.pump();
    assert!(h.tabs(0).is_empty());
    assert_eq!(
        std::fs::read_to_string(h.dir.join("project/a.txt")).unwrap(),
        "Zalpha\n"
    );
}

#[test]
fn chords_and_status_messages() {
    let mut h = H::new("chords");
    h.open("a.txt");
    h.key("ctrl+k");
    assert!(
        h.status().contains("Waiting for second key"),
        "{}",
        h.status()
    );
    h.key("q");
    assert!(h.status().contains("is not a command"), "{}", h.status());
    assert_eq!(h.active_text(), "alpha\n", "the failed chord did not type");
    // Ctrl+K Ctrl+S opens keybindings.json (a new file with a template).
    h.key("ctrl+k");
    h.key("ctrl+s");
    assert_eq!(h.tabs(0), ["a.txt", "keybindings.json"]);
    assert!(h.active_text().starts_with("// Patina keybindings"));
}

#[test]
fn user_keybindings_apply_after_save() {
    let mut h = H::new("userkeys");
    h.open("a.txt");
    h.key("ctrl+k");
    h.key("ctrl+s");
    // Replace the template with a rule binding Ctrl+E to typing "é" and
    // remove Ctrl+B.
    h.key("ctrl+a");
    h.typ(r#"[{"key":"ctrl+e","command":"type","args":{"text":"é"},"when":"editorTextFocus"},{"key":"ctrl+b","command":"-workbench.action.toggleSidebarVisibility"}]"#);
    h.key("ctrl+s");
    assert!(h.status().contains("reloaded"), "{}", h.status());
    h.key("ctrl+pageup");
    assert_eq!(h.tabs(0)[h.shell.groups[0].active.unwrap()], "a.txt");
    h.key("ctrl+e");
    assert_eq!(h.active_text(), "éalpha\n");
    h.key("ctrl+b");
    assert!(
        !h.ui.is_hidden(h.shell.ids.sidebar.unwrap()),
        "Ctrl+B was removed"
    );
}

#[test]
fn split_focus_move_and_close_groups() {
    let mut h = H::new("split");
    h.open("a.txt");
    h.typ("1");
    h.key("ctrl+\\");
    assert_eq!(h.shell.groups.len(), 2);
    assert_eq!(h.shell.active_group, 1);
    // The copy has the unsaved text too.
    assert_eq!(h.active_text(), "1alpha\n");
    assert_eq!(h.tabs(1), ["a.txt"]);
    h.open("b.rs");
    assert_eq!(h.tabs(1), ["a.txt", "b.rs"]);
    h.key("ctrl+1");
    assert_eq!(h.shell.active_group, 0);
    assert_eq!(h.ui.focused(), h.shell.active_view());
    h.key("ctrl+2");
    assert_eq!(h.shell.active_group, 1);
    // Move b.rs into the first group.
    h.run("workbench.action.moveEditorToPreviousGroup");
    assert_eq!(h.tabs(0), ["a.txt", "b.rs"]);
    assert_eq!(h.tabs(1), ["a.txt"]);
    assert_eq!(h.shell.active_group, 0);
    // Closing the last editor of a group removes the group.
    h.key("ctrl+2");
    h.key("ctrl+w");
    // The copy is modified: confirm "Don't Save".
    h.shell.menu_chosen(&mut h.ui, 1);
    h.pump();
    assert_eq!(h.shell.groups.len(), 1);
    assert_eq!(h.tabs(0), ["a.txt", "b.rs"]);
}

#[test]
fn saving_reloads_clean_copies() {
    let mut h = H::new("copies");
    h.open("a.txt");
    h.key("ctrl+\\");
    h.key("ctrl+1");
    h.typ("Q");
    h.key("ctrl+s");
    h.key("ctrl+2");
    assert_eq!(
        h.active_text(),
        "Qalpha\n",
        "the clean copy follows the save"
    );
}

#[test]
fn explorer_expands_and_opens() {
    let mut h = H::new("explorer");
    let tree = h.shell.ids.tree.unwrap();
    // Expand `src` (row 0) as a click would.
    h.ui.focus_later(Some(tree));
    h.pump();
    h.key("down");
    h.key("right");
    let names: Vec<String> = h
        .shell
        .explorer
        .rows()
        .iter()
        .map(|r| r.name.clone())
        .collect();
    assert_eq!(names, ["src", "lib.rs", "a.txt", "b.rs"]);
    h.key("down");
    h.key("enter");
    assert_eq!(h.tabs(0), ["lib.rs"]);
    assert_eq!(h.active_text(), "// lib\n");
}

#[test]
fn settings_apply_and_theme_is_persisted() {
    let dir = tmp("settings");
    std::fs::write(
        dir.join("config/settings.json"),
        r#"{ "editor.tabSize": 2, "editor.insertSpaces": false, "workbench.statusBar.visible": false }"#,
    )
    .unwrap();
    let mut h = H::with(dir.clone(), config(&dir));
    h.open("a.txt");
    let v = h.shell.active_view().unwrap();
    let e = h.ui.widget::<EditorView>(v).unwrap().editor().indent;
    assert_eq!((e.tab_size, e.insert_spaces), (2, false));
    assert!(h.ui.is_hidden(h.shell.ids.status.unwrap()));
    h.key("ctrl+k");
    h.key("ctrl+t");
    assert!(matches!(h.shell.palette, Some((PaletteMode::Themes, _, _))));
    h.typ("light");
    h.key("enter");
    assert_eq!(h.ui.theme().kind, patina_ui::theme::ThemeKind::Light);
    let text = std::fs::read_to_string(dir.join("config/settings.json")).unwrap();
    let m = settings::parse_object(&text).unwrap();
    assert_eq!(m["workbench.colorTheme"], "Verdigris Light");
    assert_eq!(m["editor.tabSize"], 2, "other settings kept");
}

#[test]
fn layout_is_restored_per_workspace() {
    let dir = tmp("restore");
    {
        let mut h = H::with(dir.clone(), config(&dir));
        h.open("a.txt");
        h.key("ctrl+\\");
        h.open("b.rs");
        h.key("ctrl+j");
        assert!(!h.ui.is_hidden(h.shell.ids.panel.unwrap()));
        h.key("ctrl+b");
        h.shell.exiting(&mut h.ui);
        // Keep the directory for the second run.
        h.dir = std::env::temp_dir().join("patina-nonexistent-dir");
    }
    let mut h = H::with(dir.clone(), config(&dir));
    h.pump();
    assert_eq!(h.shell.groups.len(), 2);
    assert_eq!(h.tabs(0), ["a.txt"]);
    assert_eq!(h.tabs(1), ["a.txt", "b.rs"]);
    assert_eq!(h.shell.active_group, 1);
    assert_eq!(h.active_text(), "fn main() {}\n");
    assert!(!h.ui.is_hidden(h.shell.ids.panel.unwrap()));
    assert!(h.ui.is_hidden(h.shell.ids.sidebar.unwrap()));
    // Benchmarks ignore the saved layout.
    let mut cfg = config(&dir);
    cfg.fresh_layout = true;
    let h2 = H::with(dir.clone(), cfg);
    assert_eq!(h2.shell.groups.len(), 1);
    drop(h2);
    h.dir = dir;
}

#[test]
fn quitting_with_unsaved_changes_asks() {
    let mut h = H::new("quit");
    h.open("a.txt");
    assert!(h.shell.close_requested(&mut h.ui), "nothing to save");
    h.typ("x");
    assert!(!h.shell.close_requested(&mut h.ui));
    assert!(matches!(h.shell.menu, Some((_, _, MenuKind::Quit, _))));
    h.shell.menu_chosen(&mut h.ui, 0); // Save All
    h.pump();
    assert!(h.ui.exit_requested());
    assert_eq!(
        std::fs::read_to_string(h.dir.join("project/a.txt")).unwrap(),
        "xalpha\n"
    );
}

#[test]
fn untitled_save_as_through_the_palette() {
    let mut h = H::new("saveas");
    h.key("ctrl+n");
    assert_eq!(h.tabs(0), ["Untitled-1"]);
    h.typ("new");
    h.key("ctrl+s");
    assert!(matches!(
        h.shell.palette,
        Some((PaletteMode::SaveAs(_), _, _))
    ));
    let input = h.shell.ids.palette_input.unwrap();
    h.ui.update::<TextInput, _>(input, |t| t.set_text("notes.txt"));
    h.key("enter");
    assert_eq!(h.tabs(0), ["notes.txt"]);
    assert_eq!(
        std::fs::read_to_string(h.dir.join("project/notes.txt")).unwrap(),
        "new"
    );
}

#[test]
fn splitting_a_loading_file_loads_it_in_the_new_group() {
    let mut h = H::new("splitload");
    let p = h.dir.join("project/a.txt");
    // Open without pumping: the load is still in flight when splitting.
    h.shell.open_path(&mut h.ui, 0, p, true);
    assert!(h.shell.groups[0].docs[0].loading);
    h.shell
        .run_command(&mut h.ui, "workbench.action.splitEditor");
    h.pump();
    assert_eq!(h.shell.groups.len(), 2);
    assert_eq!(h.active_text(), "alpha\n");
    h.key("ctrl+1");
    assert_eq!(h.active_text(), "alpha\n");
}

#[test]
fn find_bar_finds_replaces_and_closes() {
    let mut h = H::new("find");
    std::fs::write(h.dir.join("project/f.txt"), "foo bar foo\nFoo foo\n").unwrap();
    h.open("f.txt");
    h.key("ctrl+f");
    let g = h.shell.active_group;
    let bar = h.shell.groups[g].find.as_ref().unwrap();
    let (input, rinput) = (bar.input, bar.replace_input);
    assert_eq!(h.ui.focused(), Some(input));
    assert!(h.shell.find_visible(g));
    // Seeded with the word at the caret.
    assert_eq!(h.ui.widget::<TextInput>(input).unwrap().text(), "foo");
    assert_eq!(h.active_editor().find_matches().len(), 4);
    h.key("enter");
    assert_eq!(h.active_editor().editor().primary().range(), 8..11);
    assert_eq!(h.find_count(), "2 of 4");
    h.key("shift+enter");
    assert_eq!(h.active_editor().editor().primary().range(), 0..3);
    h.key("alt+c");
    assert_eq!(h.active_editor().find_matches().len(), 3, "case-sensitive");
    h.key("alt+c");
    // Typing narrows; a bad regex shows the error.
    h.key("alt+r");
    h.ui.update::<TextInput, _>(input, |t| t.set_text("(f"));
    h.shell.action(
        &mut h.ui,
        Action {
            source: input,
            kind: ActionKind::TextChanged,
        },
    );
    h.pump();
    assert!(h.active_editor().find_matches().is_empty());
    assert!(!h.find_count().contains("result"), "{}", h.find_count());
    h.key("alt+r");
    h.ui.update::<TextInput, _>(input, |t| t.set_text("foo"));
    h.shell.action(
        &mut h.ui,
        Action {
            source: input,
            kind: ActionKind::TextChanged,
        },
    );
    h.pump();
    // Alt+Enter selects all matches.
    h.key("alt+enter");
    assert_eq!(h.active_editor().editor().selections().len(), 4);
    // Replace all, then undo in one step.
    h.key("ctrl+h");
    assert!(
        !h.ui
            .is_hidden(h.shell.groups[g].find.as_ref().unwrap().replace_row)
    );
    h.ui.update::<TextInput, _>(rinput, |t| t.set_text("X"));
    h.key("ctrl+alt+enter");
    assert_eq!(h.active_text(), "X bar X\nX X\n");
    assert_eq!(h.find_count(), "No results");
    let v = h.shell.active_view().unwrap();
    h.ui.focus_later(Some(v));
    h.pump();
    h.key("ctrl+z");
    assert_eq!(h.active_text(), "foo bar foo\nFoo foo\n");
    // Replace one replaces the selected match and moves on.
    h.ui.update::<EditorView, _>(v, |v| {
        v.editor_mut()
            .set_selections(Selections::single(Selection::new(0, 3)))
    });
    h.run("editor.action.replaceOne");
    assert_eq!(h.active_text(), "X bar foo\nFoo foo\n");
    assert_eq!(h.active_editor().editor().primary().range(), 6..9);
    // Escape (editor focused) closes the bar and clears highlights.
    h.ui.focus_later(Some(v));
    h.pump();
    h.key("escape");
    assert!(!h.shell.find_visible(g));
    assert!(h.active_editor().find_matches().is_empty());
}

#[test]
fn ctrl_d_adds_the_next_occurrence() {
    let mut h = H::new("ctrld");
    std::fs::write(h.dir.join("project/d.txt"), "ab x ab ab\n").unwrap();
    h.open("d.txt");
    h.key("ctrl+d");
    h.key("ctrl+d");
    h.key("ctrl+d");
    assert_eq!(h.active_editor().editor().selections().len(), 3);
    h.typ("Z");
    assert_eq!(h.active_text(), "Z x Z Z\n");
}

#[test]
fn quick_open_and_go_to_line() {
    let mut h = H::new("quickopen");
    std::fs::write(h.dir.join("project/.gitignore"), "ignored.rs\n").unwrap();
    std::fs::write(h.dir.join("project/ignored.rs"), "").unwrap();
    std::fs::write(h.dir.join("project/src/many.txt"), "1\n2\n3\n4\n").unwrap();
    h.key("ctrl+p");
    assert!(matches!(h.shell.palette, Some((PaletteMode::Files, _, _))));
    let n = h.shell.quick.index.as_ref().map(|i| i.len());
    assert_eq!(n, Some(5), "a.txt b.rs .gitignore src/lib.rs src/many.txt");
    h.palette_text("lib");
    let rows = &h.shell.palette.as_ref().unwrap().1;
    assert_eq!(rows[0].label, "lib.rs");
    assert_eq!(rows[0].detail, "src");
    assert_eq!(rows[0].positions, [0, 1, 2]);
    h.palette_text("ignored");
    assert!(h.shell.palette.as_ref().unwrap().1.is_empty(), "gitignored");
    h.palette_text("many:3");
    h.key("enter");
    assert_eq!(h.tabs(0), ["many.txt"]);
    assert_eq!(h.active_editor().editor().caret_line_col(), (2, 0));
    // Recently opened files come first for an empty query.
    h.open("a.txt");
    h.key("ctrl+p");
    let rows = &h.shell.palette.as_ref().unwrap().1;
    assert_eq!(rows[0].label, "many.txt");
    h.key("escape");
    // Ctrl+G: go to a line in the active editor.
    h.open("src/many.txt");
    h.key("ctrl+g");
    h.palette_text(":2");
    assert_eq!(h.shell.palette.as_ref().unwrap().1[0].label, "Go to line 2");
    h.key("enter");
    assert_eq!(h.active_editor().editor().caret_line_col(), (1, 0));
}

#[test]
fn search_view_streams_results_and_replaces() {
    let mut h = H::new("search");
    std::fs::write(h.dir.join("project/src/lib.rs"), "fn a() {}\nfn b() {}\n").unwrap();
    h.open("b.rs");
    // Make b.rs dirty so Replace All edits its buffer, not the file.
    h.typ("// ");
    h.key("ctrl+shift+f");
    let ids = h.shell.search.ids.as_ref().unwrap();
    let (input, replace, replace_all, tree) = (ids.input, ids.replace, ids.replace_all, ids.tree);
    assert_eq!(h.ui.focused(), Some(input));
    h.typ("fn");
    assert!(h.shell.search.files.is_empty(), "debounced");
    h.ui.fire_action_timers(Instant::now() + Duration::from_secs(1));
    h.pump();
    assert!(h.wait_for(|h| !h.shell.search.running));
    let files: Vec<PathBuf> = h
        .shell
        .search
        .files
        .iter()
        .map(|f| f.path.clone())
        .collect();
    assert_eq!(
        files,
        [h.dir.join("project/b.rs"), h.dir.join("project/src/lib.rs")],
        "sorted by path; b.rs on disk still has `fn main`"
    );
    // Rows: file, its matches; activating a match opens it selected.
    assert_eq!(h.ui.widget::<Tree>(tree).unwrap().len(), 5);
    let k = h
        .shell
        .search
        .rows
        .iter()
        .position(|&(f, m)| f == 1 && m == Some(1))
        .unwrap();
    h.shell.action(
        &mut h.ui,
        Action {
            source: tree,
            kind: ActionKind::Activated(k),
        },
    );
    h.pump();
    assert_eq!(h.tabs(0), ["b.rs", "lib.rs"]);
    let sel = h.active_editor().editor().primary().range();
    assert_eq!(sel, 10..12, "second line's `fn`");
    // Replace All: open editors in their buffers, others on disk.
    h.ui.update::<TextInput, _>(replace, |t| t.set_text("func"));
    h.shell.action(
        &mut h.ui,
        Action {
            source: replace_all,
            kind: ActionKind::Clicked,
        },
    );
    assert!(matches!(
        h.shell.menu,
        Some((_, _, MenuKind::ReplaceInFiles, _))
    ));
    h.shell.menu_chosen(&mut h.ui, 0);
    assert!(h.wait_for(|h| h.status().starts_with("Replaced")));
    assert_eq!(
        std::fs::read_to_string(h.dir.join("project/b.rs")).unwrap(),
        "fn main() {}\n",
        "open (dirty) file edited in its editor only"
    );
    let b = h.shell.find_path(0, &h.dir.join("project/b.rs")).unwrap();
    let view = h.shell.groups[0].docs[b].view;
    let text =
        h.ui.widget::<EditorView>(view)
            .unwrap()
            .editor()
            .buffer()
            .to_string();
    assert_eq!(text, "// func main() {}\n");
    // lib.rs is open too (not dirty): edited in its buffer.
    assert_eq!(h.active_text(), "func a() {}\nfunc b() {}\n");
}

#[test]
fn search_replaces_closed_files_on_disk() {
    let mut h = H::new("searchdisk");
    h.key("ctrl+shift+f");
    let ids = h.shell.search.ids.as_ref().unwrap();
    let (input, replace) = (ids.input, ids.replace);
    h.ui.update::<TextInput, _>(input, |t| t.set_text("alpha"));
    h.shell.run_search(&mut h.ui);
    assert!(h.wait_for(|h| !h.shell.search.running));
    assert_eq!(h.shell.search.files.len(), 1);
    h.ui.update::<TextInput, _>(replace, |t| t.set_text("omega"));
    h.shell.confirm_replace_in_files(&mut h.ui);
    h.shell.menu_chosen(&mut h.ui, 0);
    assert!(h.wait_for(|h| h.status().starts_with("Replaced")));
    assert_eq!(
        std::fs::read_to_string(h.dir.join("project/a.txt")).unwrap(),
        "omega\n"
    );
}

#[test]
fn explorer_dims_ignored_and_does_file_operations() {
    let dir = tmp("fileops");
    std::fs::write(dir.join("project/.gitignore"), "*.txt\n").unwrap();
    let mut h = H::with(dir.clone(), config(&dir));
    let row = |h: &H, name: &str| {
        h.shell
            .explorer
            .rows()
            .iter()
            .find(|r| r.name == name)
            .cloned()
    };
    assert!(row(&h, "a.txt").unwrap().ignored);
    assert!(!row(&h, "b.rs").unwrap().ignored);
    // New file (with a folder on the way) through the palette.
    h.run("explorer.newFile");
    assert!(matches!(
        h.shell.palette,
        Some((PaletteMode::NewFile(_), _, _))
    ));
    h.palette_text("new/x.rs");
    h.key("enter");
    let x = dir.join("project/new/x.rs");
    assert!(x.is_file());
    assert_eq!(h.tabs(0), ["x.rs"]);
    assert!(
        h.wait_for(|h| h.shell.explorer.index_of(&x).is_some()),
        "revealed"
    );
    // Rename the selected (new) file; its editor follows.
    let tree = h.shell.ids.tree.unwrap();
    let i = h.shell.explorer.index_of(&x).unwrap();
    h.ui.update::<Tree, _>(tree, |t| {
        t.select(i);
    });
    h.run("renameFile");
    h.palette_text("y.rs");
    h.key("enter");
    let y = dir.join("project/new/y.rs");
    assert!(y.is_file() && !x.exists());
    assert_eq!(h.tabs(0), ["y.rs"]);
    assert_eq!(h.shell.groups[0].docs[0].path.as_deref(), Some(y.as_path()));
    // Delete permanently, after the prompt.
    assert!(h.wait_for(|h| h.shell.explorer.index_of(&y).is_some()));
    let i = h.shell.explorer.index_of(&y).unwrap();
    h.ui.update::<Tree, _>(tree, |t| {
        t.select(i);
    });
    h.run("deleteFile");
    assert!(matches!(
        h.shell.menu,
        Some((
            _,
            _,
            MenuKind::Delete {
                permanent: true,
                ..
            },
            _
        ))
    ));
    h.shell.menu_chosen(&mut h.ui, 0);
    h.pump();
    assert!(!y.exists());
    assert!(h.wait_for(|h| h.shell.explorer.index_of(&y).is_none()));
}

#[test]
fn watcher_updates_the_tree_and_reloads_clean_files() {
    let mut h = H::new("watch");
    h.open("a.txt");
    std::fs::write(h.dir.join("project/new.txt"), "x").unwrap();
    let p = h.dir.join("project/new.txt");
    assert!(h.wait_for(|h| h.shell.explorer.index_of(&p).is_some()));
    // A clean editor follows the file; selections are kept.
    std::fs::write(h.dir.join("project/a.txt"), "beta\ngamma\n").unwrap();
    assert!(h.wait_for(|h| h.active_text() == "beta\ngamma\n"));
    assert!(!h.active_editor().editor().is_modified());
    // Deleted files disappear from the tree.
    std::fs::remove_file(&p).unwrap();
    assert!(h.wait_for(|h| h.shell.explorer.index_of(&p).is_none()));
}

#[test]
fn commands_with_vs_code_arguments() {
    let dir = tmp("cmdargs");
    let mut cfg = config(&dir);
    cfg.file = Some(dir.join("project/b.rs"));
    cfg.commands = vec![
        r#"workbench.action.findInFiles {"query":"MAIN","isCaseSensitive":false,"filesToInclude":"*.rs"}"#.into(),
        r#"editor.actions.findWithArgs {"searchString":"m.in","isRegex":true}"#.into(),
    ];
    let mut h = H::with(dir.clone(), cfg);
    assert!(h.wait_for(|h| !h.shell.search.running && !h.shell.search.files.is_empty()));
    assert_eq!(h.shell.search.files.len(), 1);
    assert!(h.wait_for(|h| h.active_editor().find_matches().len() == 1));
    assert!(h.shell.find.query.regex);
}

/// Colored text runs painted for the active editor: (text, color) pairs.
fn painted_spans(h: &mut H) -> Vec<(String, patina_ui::theme::Color)> {
    let scene = h.ui.paint(&mut MonoMeasure);
    let mut out = Vec::new();
    for t in scene.texts() {
        for sp in &t.spans {
            out.push((
                t.text[sp.start as usize..sp.end as usize].to_owned(),
                sp.color,
            ));
        }
    }
    out
}

#[test]
fn languages_are_detected_and_highlighted() {
    let mut h = H::new("lang");
    h.open("b.rs");
    assert_eq!(h.active_editor().language().id, "rust");
    let lang = h.shell.ids.status_lang.unwrap();
    assert_eq!(h.ui.widget::<Label>(lang).unwrap().text(), "Rust");
    assert_eq!(h.active_editor().comment_prefix.as_deref(), Some("//"));
    // The parse arrives through ShellMsg::Syntax; then `fn` is colored.
    assert!(h.wait_for(|h| h.active_editor().syntax().is_some_and(|s| s.is_ready())));
    let spans = painted_spans(&mut h);
    let kw =
        h.ui.theme()
            .syntax
            .tokens
            .resolve(&["source.rust", "keyword"])
            .foreground;
    assert!(
        spans.iter().any(|(t, c)| t == "fn" && Some(*c) == kw),
        "{spans:?}"
    );
    // Typing re-highlights.
    h.key("ctrl+end");
    h.typ("struct S;");
    assert!(h.wait_for(|h| h.active_editor().syntax().is_some_and(|s| s.is_current())));
    let spans = painted_spans(&mut h);
    assert!(spans.iter().any(|(t, _)| t == "struct"), "{spans:?}");

    // Plain text has no syntax; Change Language Mode switches it.
    h.open("a.txt");
    assert_eq!(h.active_editor().language().id, "plaintext");
    assert!(h.active_editor().syntax().is_none());
    h.run("workbench.action.editor.changeLanguageMode");
    assert!(matches!(
        h.shell.palette,
        Some((PaletteMode::Languages, _, _))
    ));
    h.typ("python");
    h.key("enter");
    assert_eq!(h.active_editor().language().id, "python");
    assert!(h.active_editor().syntax().is_some());
    let v = h.shell.active_view();
    h.ui.set_focus(v, &mut MonoMeasure);
    let c = h.shell.context(&h.ui);
    assert_eq!(
        c.get("editorLangId"),
        Some(&crate::when::Value::Str("python".into()))
    );
}

#[test]
fn files_associations_and_imported_themes() {
    let dir = tmp("assoc");
    std::fs::create_dir_all(dir.join("config/themes")).unwrap();
    std::fs::write(
        dir.join("config/themes/ocean.json"),
        r##"{ "name": "Ocean", "type": "light",
             "colors": { "editor.background": "#f0f8ff" },
             "tokenColors": [{ "scope": "keyword", "settings": { "foreground": "#aa0000" } }] }"##,
    )
    .unwrap();
    std::fs::write(
        dir.join("config/settings.json"),
        r#"{ "files.associations": { "*.txt": "shellscript" }, "workbench.colorTheme": "Ocean" }"#,
    )
    .unwrap();
    let mut h = H::with(dir.clone(), config(&dir));
    assert_eq!(h.ui.theme().name, "Ocean");
    assert_eq!(
        h.ui.theme().colors.editor_bg,
        patina_ui::theme::Color::hex(0xf0f8ff)
    );
    h.open("a.txt");
    assert_eq!(h.active_editor().language().id, "shellscript");
    // The theme picker lists it.
    h.run("workbench.action.selectTheme");
    let Some((PaletteMode::Themes, rows, _)) = &h.shell.palette else {
        panic!("theme picker open")
    };
    assert!(
        rows.iter()
            .any(|r| r.label == "Ocean" && r.detail == "current")
    );
}

/// Not a test on its own: the language server for `language_server_features`
/// (the test binary runs itself with `PATINA_FAKE_LS=1`). Speaks LSP on
/// stdin/stdout; libtest's own lines on stdout are skipped by the client's
/// lenient reader.
#[test]
fn fake_language_server() {
    if std::env::var_os("PATINA_FAKE_LS").is_none() {
        return;
    }
    use patina_rpc::{Message, read_message, write_message};
    use serde_json::json;
    let stdin = std::io::stdin();
    let mut r = std::io::BufReader::new(stdin.lock());
    let mut w = std::io::stdout();
    let mut text = String::new();
    let mut uri = String::new();
    let pos_of = |text: &str, byte: usize| {
        let before = &text[..byte.min(text.len())];
        let line = before.matches('\n').count();
        let col = before.len() - before.rfind('\n').map_or(0, |i| i + 1);
        json!({"line": line, "character": col})
    };
    let diags = |text: &str| match text.find("bad") {
        Some(b) => json!([{"range": {"start": pos_of(text, b), "end": pos_of(text, b + 3)},
                           "severity": 1, "message": "bad is not allowed", "source": "fake"}]),
        None => json!([]),
    };
    while let Ok(Some(m)) = read_message(&mut r) {
        match m {
            Message::Request { id, method, params } => {
                let result = match method.as_str() {
                    "initialize" => json!({"capabilities": {
                        "positionEncoding": "utf-8",
                        "textDocumentSync": {"openClose": true, "change": 2, "save": {}},
                        "completionProvider": {"triggerCharacters": ["."], "resolveProvider": true},
                        "hoverProvider": true, "definitionProvider": true, "documentSymbolProvider": true}}),
                    "textDocument/completion" => {
                        let p = params["position"].clone();
                        let line = p["line"].as_u64().unwrap() as usize;
                        let ch = p["character"].as_u64().unwrap() as usize;
                        let l = text.lines().nth(line).unwrap_or("");
                        let start = l[..ch.min(l.len())]
                            .rfind(|c: char| !c.is_alphanumeric() && c != '_')
                            .map_or(0, |i| i + 1);
                        let range = json!({"start": {"line": line, "character": start}, "end": p});
                        json!({"isIncomplete": false, "items": [
                            {"label": "println", "kind": 3, "insertTextFormat": 2, "sortText": "a",
                             "textEdit": {"range": range, "newText": "println!(${1:msg})$0"}},
                            {"label": "print", "kind": 3, "sortText": "b", "data": 1},
                            {"label": "zebra", "kind": 6, "sortText": "c"}
                        ]})
                    }
                    "completionItem/resolve" => {
                        let mut it = params.clone();
                        it["documentation"] = json!("Prints to stdout.");
                        if it["label"] == "print" {
                            it["additionalTextEdits"] = json!([{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "use std::fmt;\n"}]);
                        }
                        it
                    }
                    "textDocument/hover" => {
                        json!({"contents": {"kind": "markdown", "value": "```rust\nfn main()\n```\nThe entry point."}})
                    }
                    "textDocument/definition" => {
                        let at = text.find("main").unwrap_or(0);
                        json!({"uri": uri, "range": {"start": pos_of(&text, at), "end": pos_of(&text, at + 4)}})
                    }
                    "textDocument/documentSymbol" => json!([{"name": "main", "kind": 12,
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 12}},
                        "selectionRange": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 7}}}]),
                    _ => serde_json::Value::Null,
                };
                write_message(
                    &mut w,
                    &Message::Response {
                        id,
                        result: Ok(result),
                    },
                )
                .unwrap();
            }
            Message::Notification { method, params } => {
                match method.as_str() {
                    "exit" => std::process::exit(0),
                    "textDocument/didOpen" => {
                        text = params["textDocument"]["text"].as_str().unwrap().into();
                        uri = params["textDocument"]["uri"].as_str().unwrap().into();
                    }
                    "textDocument/didChange" => {
                        let ch: Vec<patina_lsp::lsp_types::TextDocumentContentChangeEvent> =
                            serde_json::from_value(params["contentChanges"].clone()).unwrap();
                        patina_lsp::sync::apply(&mut text, &ch, patina_lsp::Encoding::Utf8);
                    }
                    _ => continue,
                }
                write_message(
                    &mut w,
                    &Message::Notification {
                        method: "textDocument/publishDiagnostics".into(),
                        params: json!({"uri": uri, "diagnostics": diags(&text)}),
                    },
                )
                .unwrap();
            }
            Message::Response { .. } => {}
        }
    }
    std::process::exit(0);
}

fn lsp_dir(name: &str) -> PathBuf {
    let dir = tmp(name);
    let exe = std::env::current_exe().unwrap();
    let settings = serde_json::json!({
        "patina.lsp.servers": {
            "rust-analyzer": {"enabled": false},
            "fake": {
                "command": [exe.to_string_lossy(), "--exact", "shell::tests::fake_language_server",
                            "--nocapture", "--test-threads=1", "-q"],
                "languages": ["rust"],
                "env": {"PATINA_FAKE_LS": "1"}
            }
        },
        "editor.hover.delay": 50
    });
    std::fs::write(dir.join("config/settings.json"), settings.to_string()).unwrap();
    dir
}

#[test]
fn language_server_features() {
    let dir = lsp_dir("lsp");
    let mut cfg = config(&dir);
    cfg.no_lsp = false;
    let mut h = H::with(dir.clone(), cfg);
    h.open("b.rs");
    assert!(
        h.wait_for(|h| h.shell.lsp.servers.iter().any(|s| s.caps.is_some())),
        "server initialized"
    );
    // Diagnostics: squiggle, Problems panel, status bar.
    h.key("ctrl+end");
    h.typ("bad");
    assert!(h.wait_for(|h| h.active_editor().markers().len() == 1));
    let m = h.active_editor().markers()[0].clone();
    assert_eq!(m.bytes, 13..16);
    assert_eq!(m.severity, patina_editor::Severity::Error);
    assert_eq!(h.shell.lsp.summary, "1 error, 0 warnings");
    let st = h.shell.ids.status_problems.unwrap();
    assert_eq!(
        h.ui.widget::<Label>(st).unwrap().text(),
        "1 error, 0 warnings"
    );
    // Markers follow edits before the server answers.
    h.key("ctrl+home");
    h.typ("x");
    assert_eq!(h.active_editor().markers()[0].bytes.start, 14);
    h.key("backspace");
    // Fixing it clears them.
    h.key("ctrl+end");
    h.key("backspace");
    h.key("backspace");
    h.key("backspace");
    assert!(h.wait_for(|h| h.active_editor().markers().is_empty()));
    assert_eq!(h.shell.lsp.summary, "");

    // Completion: quick suggestions while typing, filtered locally; Enter
    // inserts the snippet with its placeholder selected, Tab goes to $0.
    h.typ("pr");
    assert!(
        h.wait_for(|h| h.shell.lsp.has_suggest()),
        "suggestions shown"
    );
    let popup = h.shell.lsp.ids.suggest_popup.unwrap();
    assert!(!h.ui.is_hidden(popup));
    let shown: Vec<String> = {
        let s = h.shell.lsp.suggest.as_ref().unwrap();
        s.shown
            .iter()
            .map(|(i, _)| s.items[*i].label.clone())
            .collect()
    };
    assert_eq!(shown, vec!["println", "print"], "zebra filtered out");
    h.key("enter");
    assert!(h.ui.is_hidden(popup));
    assert_eq!(h.active_text(), "fn main() {}\nprintln!(msg)");
    let sel = h.active_editor().editor().primary();
    assert_eq!(
        h.active_editor()
            .editor()
            .buffer()
            .rope()
            .slice(sel.start()..sel.end())
            .to_string(),
        "msg"
    );
    assert!(h.shell.lsp.in_snippet());
    h.key("tab");
    assert!(!h.shell.lsp.in_snippet());
    assert_eq!(
        h.active_editor().editor().primary().head,
        "fn main() {}\nprintln!(msg)".chars().count()
    );

    // Escape closes the list; an item resolved after accepting adds its
    // import.
    h.typ(";");
    h.key("enter");
    h.typ("pri");
    assert!(h.wait_for(|h| h.shell.lsp.has_suggest()));
    h.key("escape");
    assert!(!h.shell.lsp.has_suggest());
    h.run("editor.action.triggerSuggest");
    assert!(h.wait_for(|h| h.shell.lsp.has_suggest()));
    h.key("down");
    h.key("tab");
    assert!(
        h.wait_for(|h| h.active_text().starts_with("use std::fmt;\n")),
        "{}",
        h.active_text()
    );
    assert!(h.active_text().ends_with("print"), "{}", h.active_text());

    // Hover at the caret and with the pointer.
    h.key("ctrl+home");
    h.key("down");
    h.key("right");
    h.key("right");
    h.key("right");
    h.key("right");
    h.run("editor.action.showHover");
    let hover = h.shell.lsp.ids.hover_popup.unwrap();
    assert!(h.wait_for(|h| !h.ui.is_hidden(hover)));
    let label = h.shell.lsp.ids.hover_label.unwrap();
    assert_eq!(
        h.ui.widget::<Label>(label).unwrap().text(),
        "fn main()\nThe entry point."
    );
    h.key("escape");
    assert!(h.ui.is_hidden(hover));

    // Go to Definition selects `main`.
    h.run("editor.action.revealDefinition");
    assert!(h.wait_for(|h| {
        let p = h.active_editor().editor().primary();
        (p.start(), p.end()) == (17, 21)
    }));

    // Go to Symbol lists the document's symbols.
    h.run("workbench.action.gotoSymbol");
    assert!(h.wait_for(|h| matches!(&h.shell.palette, Some((PaletteMode::Symbols(_), rows, _)) if rows.iter().any(|r| r.label == "main"))));
    h.key("escape");

    // Restarting brings the server back.
    h.run("patina.lsp.restart");
    assert!(h.wait_for(|h| h.shell.lsp.servers.iter().any(|s| s.caps.is_some())));
    assert!(h.shell.lsp.output.iter().any(|l| l.contains("Restarting")));
}

#[test]
fn a_missing_language_server_is_reported_once() {
    let dir = tmp("lsp-missing");
    std::fs::write(
        dir.join("config/settings.json"),
        r#"{ "patina.lsp.servers": { "rust-analyzer": { "command": ["surely-missing-ra-patina"] } } }"#,
    )
    .unwrap();
    let mut cfg = config(&dir);
    cfg.no_lsp = false;
    let mut h = H::with(dir.clone(), cfg);
    h.open("b.rs");
    h.open("src/lib.rs");
    let notes: Vec<&String> = h
        .shell
        .lsp
        .output
        .iter()
        .filter(|l| l.contains("surely-missing-ra-patina was not found"))
        .collect();
    assert_eq!(notes.len(), 1, "{:?}", h.shell.lsp.output);
    assert!(h.status().contains("not found"), "{}", h.status());
    assert!(h.shell.lsp.servers.is_empty());
}

/// UI-thread cost of the language-server path per keystroke, with a real
/// server (`docs/perf.md` "M8"). Run in release:
/// `PATINA_LSP_BENCH=/path/to/crate/src/main.rs cargo test --release -p
/// patina-workbench lsp_keystroke_cost -- --ignored --nocapture`
#[test]
#[ignore]
fn lsp_keystroke_cost() {
    let Some(file) = std::env::var_os("PATINA_LSP_BENCH").map(PathBuf::from) else {
        return;
    };
    let project = file.parent().unwrap().parent().unwrap().to_path_buf();
    for no_lsp in [true, false] {
        let dir = tmp(if no_lsp { "bench-off" } else { "bench-on" });
        if std::env::var_os("PATINA_LSP_BENCH_NOQS").is_some() {
            std::fs::write(
                dir.join("config/settings.json"),
                r#"{"editor.quickSuggestions": false}"#,
            )
            .unwrap();
        }
        let cfg = ShellConfig {
            folder: Some(project.clone()),
            config_dir: Some(dir.join("config")),
            state_dir: Some(dir.join("state")),
            no_lsp,
            ..Default::default()
        };
        let mut h = H::with(dir.clone(), cfg);
        let g = h.shell.active_group;
        h.shell.open_path(&mut h.ui, g, file.clone(), true);
        h.pump();
        if !no_lsp {
            let t = Instant::now();
            let mut quiet = Instant::now();
            while t.elapsed() < Duration::from_secs(90) {
                if let Ok(m) = h.rx.recv_timeout(Duration::from_millis(50)) {
                    h.shell.message(&mut h.ui, m);
                }
                h.pump();
                // Indexing reports progress after `initialize`: wait until
                // it has been quiet for 3 s.
                let ready = h.shell.lsp.servers.iter().any(|s| s.caps.is_some());
                if !ready || !h.shell.lsp_status().is_empty() {
                    quiet = Instant::now();
                } else if quiet.elapsed() > Duration::from_secs(3) {
                    break;
                }
            }
            println!("server ready after {:.1} s", t.elapsed().as_secs_f64());
        }
        // Both runs with highlighting on (the first parse landed).
        assert!(h.wait_for(|h| h.active_editor().syntax().is_some_and(|s| s.is_ready())));
        h.key("ctrl+home");
        let mut key_ms = Vec::new();
        let mut reply_ms = Vec::new();
        let mut frame_ms = Vec::new();
        let mut shown = 0;
        for i in 0..400 {
            let ev = if i % 2 == 0 {
                KeyEvent::character("x", Modifiers::NONE)
            } else {
                KeyEvent::named(NamedKey::Backspace, Modifiers::NONE)
            };
            let t = Instant::now();
            if !h.shell.key(&mut h.ui, &ev) {
                h.ui.dispatch(Event::Key(ev), &mut MonoMeasure);
            }
            for a in h.ui.take_actions() {
                h.shell.action(&mut h.ui, a);
            }
            key_ms.push(t.elapsed().as_secs_f64() * 1e3);
            // Answers that arrive within a frame or two.
            let until = Instant::now() + Duration::from_millis(25);
            while let Ok(m) =
                h.rx.recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                let lsp = matches!(m, ShellMsg::Lsp(_));
                let t = Instant::now();
                h.shell.message(&mut h.ui, m);
                for a in h.ui.take_actions() {
                    h.shell.action(&mut h.ui, a);
                }
                if lsp {
                    reply_ms.push(t.elapsed().as_secs_f64() * 1e3);
                }
            }
            if h.shell.lsp.has_suggest() {
                shown += 1;
            }
            let t = Instant::now();
            h.ui.flush_posted(&mut MonoMeasure);
            h.ui.layout(&mut MonoMeasure);
            h.ui.paint(&mut MonoMeasure);
            frame_ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        // With the list open: the reply (N items) and filtering keys.
        let mut list_reply_ms = Vec::new();
        let mut filter_ms = Vec::new();
        let mut items = 0;
        if !no_lsp {
            h.key("ctrl+home");
            h.key("down");
            h.key("down");
            h.key("end");
            for _ in 0..20 {
                h.key("enter");
                h.pump();
                let ev = KeyEvent::character("f", Modifiers::NONE);
                if !h.shell.key(&mut h.ui, &ev) {
                    h.ui.dispatch(Event::Key(ev), &mut MonoMeasure);
                }
                for a in h.ui.take_actions() {
                    h.shell.action(&mut h.ui, a);
                }
                let until = Instant::now() + Duration::from_secs(5);
                while !h.shell.lsp.has_suggest() && Instant::now() < until {
                    if let Ok(m) = h.rx.recv_timeout(Duration::from_millis(20)) {
                        let reply = matches!(&m, ShellMsg::Lsp(e) if matches!(e.event, patina_lsp::Event::Reply { .. }));
                        let t = Instant::now();
                        h.shell.message(&mut h.ui, m);
                        if reply {
                            list_reply_ms.push(t.elapsed().as_secs_f64() * 1e3);
                        }
                    }
                }
                items = items.max(h.shell.lsp.suggest.as_ref().map_or(0, |s| s.items.len()));
                for c in ["1", "2"] {
                    let ev = KeyEvent::character(c, Modifiers::NONE);
                    let t = Instant::now();
                    if !h.shell.key(&mut h.ui, &ev) {
                        h.ui.dispatch(Event::Key(ev), &mut MonoMeasure);
                    }
                    for a in h.ui.take_actions() {
                        h.shell.action(&mut h.ui, a);
                    }
                    filter_ms.push(t.elapsed().as_secs_f64() * 1e3);
                }
                h.key("escape");
                h.key("ctrl+z");
                h.key("ctrl+z");
                h.key("ctrl+z");
            }
        }
        let stats = |v: &mut Vec<f64>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            if v.is_empty() {
                return "-".to_owned();
            }
            let p = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
            format!(
                "p50 {:.3} p99 {:.3} max {:.3} (n={})",
                p(0.5),
                p(0.99),
                v[v.len() - 1],
                v.len()
            )
        };
        println!(
            "lsp {}: key+actions {} | server messages {} | layout+paint (mono) {} | list shown after {shown} of 400 keys",
            if no_lsp { "off" } else { "on" },
            stats(&mut key_ms),
            stats(&mut reply_ms),
            stats(&mut frame_ms)
        );
        if !no_lsp {
            println!(
                "  completion reply with up to {items} items {} | filtering keys {}",
                stats(&mut list_reply_ms),
                stats(&mut filter_ms)
            );
        }
        if std::env::var_os("PATINA_LSP_BENCH_LOG").is_some() {
            for l in h.shell.lsp.output.iter().take(40) {
                println!("  out: {l}");
            }
        }
    }
}

fn terminal_screen(h: &H) -> Vec<String> {
    match h.shell.active_terminal_view() {
        Some(v) => {
            h.ui.widget::<patina_terminal::TerminalView>(v)
                .unwrap()
                .screen_text()
        }
        None => Vec::new(),
    }
}

#[test]
fn integrated_terminal() {
    let dir = tmp("terminal");
    std::fs::write(
        dir.join("config/settings.json"),
        r#"{
            "terminal.integrated.defaultProfile.linux": "sh",
            "terminal.integrated.profiles.linux": { "sh": { "path": "sh" } },
            "terminal.integrated.env.linux": { "PS1": "$ ", "ENV": "" }
        }"#,
    )
    .unwrap();
    let mut h = H::with(dir.clone(), config(&dir));

    // Ctrl+` shows the Terminal view with a shell in the workspace folder.
    h.key("ctrl+`");
    assert!(h.shell.layout.panel_visible);
    assert_eq!(h.shell.layout.panel_view, "terminal");
    assert_eq!(h.shell.term.terms.len(), 1);
    let view = h.shell.active_terminal_view().unwrap();
    assert_eq!(h.ui.focused(), Some(view));
    h.ui.paint(&mut MonoMeasure);

    // Typing reaches the shell; Ctrl+K is not swallowed as a chord.
    h.typ("echo $((6*7)) $(basename $PWD)");
    h.key("enter");
    assert!(
        h.wait_for(|h| terminal_screen(h).iter().any(|l| l == "42 project")),
        "{:?}",
        terminal_screen(&h)
    );
    h.key("ctrl+k");
    assert!(h.shell.keymap.pending().is_none());
    // Workbench commands that skip the shell still run.
    h.key("ctrl+shift+p");
    assert!(h.shell.palette.is_some());
    h.key("escape");
    assert!(h.shell.palette.is_none());
    h.ui.set_focus(Some(view), &mut MonoMeasure);
    h.pump();

    // Select all + Ctrl+Shift+C copies.
    h.run("workbench.action.terminal.selectAll");
    h.ui.set_focus(Some(view), &mut MonoMeasure);
    h.key("ctrl+shift+c");
    let copied = h.ui.clipboard().get(ClipboardKind::Clipboard).unwrap();
    assert!(copied.contains("42 project"), "{copied:?}");

    // Ctrl+click on `path:line` opens the file there.
    h.typ("printf 'see src/lib.rs:1:4 now\\n'");
    h.key("enter");
    assert!(
        h.wait_for(|h| {
            terminal_screen(h)
                .iter()
                .any(|l| l == "see src/lib.rs:1:4 now")
        }),
        "{:?}",
        terminal_screen(&h)
    );
    h.ui.paint(&mut MonoMeasure);
    let screen = terminal_screen(&h);
    let row = screen
        .iter()
        .position(|l| l == "see src/lib.rs:1:4 now")
        .unwrap();
    let rect = h.ui.rect(view).unwrap();
    let pos =
        h.ui.widget::<patina_terminal::TerminalView>(view)
            .unwrap()
            .cell_center(rect, row, 6)
            .unwrap();
    h.ui.dispatch(
        Event::PointerDown {
            pos,
            button: patina_ui::event::PointerButton::Primary,
            modifiers: Modifiers::CTRL,
            clicks: 1,
        },
        &mut MonoMeasure,
    );
    h.ui.dispatch(
        Event::PointerUp {
            pos,
            button: patina_ui::event::PointerButton::Primary,
            modifiers: Modifiers::CTRL,
        },
        &mut MonoMeasure,
    );
    h.pump();
    assert_eq!(h.tabs(0), ["lib.rs"]);
    let head = h.active_editor().editor().primary().head;
    assert_eq!(head, 3);

    // A second terminal, then `exit` closes it; killing the last one
    // hides the panel.
    h.run("workbench.action.terminal.new");
    assert_eq!(h.shell.term.terms.len(), 2);
    let second = h.shell.active_terminal_view().unwrap();
    assert_eq!(h.ui.focused(), Some(second));
    h.typ("exit");
    h.key("enter");
    assert!(h.wait_for(|h| h.shell.term.terms.len() == 1));
    h.run("workbench.action.terminal.kill");
    assert!(h.shell.term.terms.is_empty());
    assert!(!h.shell.layout.panel_visible);
}

#[test]
fn a_failing_shell_keeps_its_terminal_until_a_key() {
    let dir = tmp("terminal-exit");
    std::fs::write(
        dir.join("config/settings.json"),
        r#"{
            "terminal.integrated.defaultProfile.linux": "f",
            "terminal.integrated.profiles.linux": {
                "f": { "path": "sh", "args": ["-c", "echo bye; exit 7"] }
            }
        }"#,
    )
    .unwrap();
    let mut h = H::with(dir.clone(), config(&dir));
    h.run("workbench.action.terminal.focus");
    assert_eq!(h.shell.term.terms.len(), 1);
    // The note shows once the exit is reported; the terminal stays.
    let note = |h: &H| {
        let v = h.shell.active_terminal_view()?;
        let t = h.ui.widget::<patina_terminal::TerminalView>(v)?;
        t.exit_note().map(str::to_owned)
    };
    assert!(h.wait_for(|h| note(h).is_some()));
    assert!(note(&h).unwrap().contains("code 7"));
    assert!(terminal_screen(&h).iter().any(|l| l == "bye"));
    assert_eq!(h.shell.term.terms.len(), 1);
    let view = h.shell.active_terminal_view().unwrap();
    h.ui.set_focus(Some(view), &mut MonoMeasure);
    h.key("x");
    assert!(h.shell.term.terms.is_empty());
}

#[test]
fn update_notice() {
    use crate::update::{self, Release, UpdateState};
    use patina_ui::widgets::Button;
    use std::sync::atomic::Ordering;
    let release = |v: &str| Release {
        version: v.into(),
        url: format!("{}/releases/tag/{v}", update::REPOSITORY),
    };
    let mut h = H::new("update-notice");
    let notice = h.shell.ids.status_update.unwrap();
    // Off by default: no notice, no background thread.
    assert!(h.ui.is_hidden(notice));
    assert!(!h.shell.update.running.load(Ordering::SeqCst));

    // A check that finds a newer release shows the notice.
    h.shell
        .update_result(&mut h.ui, true, Ok(release("999.0.0")));
    assert!(!h.ui.is_hidden(notice));
    assert_eq!(
        h.ui.widget::<Button>(notice).unwrap().label(),
        "Update available: 999.0.0"
    );
    assert!(h.status().contains("Patina 999.0.0 is available"));
    // Up to date: hidden again.
    h.shell
        .update_result(&mut h.ui, true, Ok(release(update::CURRENT)));
    assert!(h.ui.is_hidden(notice));
    assert!(h.status().contains("is up to date"));
    // Failures only show up for the command.
    h.shell
        .update_result(&mut h.ui, true, Err("no published release found".into()));
    assert!(h.status().contains("Update check failed"));

    // Turning the setting on shows what the last check found, without
    // asking again (checked just now: the thread waits a day).
    let state = h.dir.join("state");
    update::save_state(
        &state,
        &UpdateState {
            checked_at: update::unix_now(),
            latest: Some(release("v999.1.0")),
        },
    )
    .unwrap();
    std::fs::write(
        h.dir.join("config/settings.json"),
        r#"{ "patina.update.checkAutomatically": true }"#,
    )
    .unwrap();
    h.shell.reload_settings(&mut h.ui);
    assert!(!h.ui.is_hidden(notice));
    assert_eq!(
        h.ui.widget::<Button>(notice).unwrap().label(),
        "Update available: 999.1.0"
    );
    assert!(h.shell.update.running.load(Ordering::SeqCst));
    assert_eq!(
        h.shell.update.notice.as_ref().map(|r| r.url.as_str()),
        Some(release("v999.1.0").url.as_str())
    );
    // Off again: the sleeping thread ends when it wakes (before it would
    // see the deleted state directory as due and go online).
    std::fs::write(h.dir.join("config/settings.json"), "{}").unwrap();
    h.shell.reload_settings(&mut h.ui);
    assert!(!h.shell.update.enabled.load(Ordering::SeqCst));
}
