//! Headless workbench tests: a real `Ui` on `MonoMeasure`, the shell's
//! worker threads reporting through a channel instead of the event loop.

use super::*;
use patina_ui::MonoMeasure;
use patina_ui::geom::Size;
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
        config_dir: Some(dir.join("config")),
        state_dir: Some(dir.join("state")),
        fresh_layout: false,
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
                || self
                    .shell
                    .explorer
                    .root
                    .as_ref()
                    .is_some_and(|r| self.shell.explorer.is_loading(r));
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
