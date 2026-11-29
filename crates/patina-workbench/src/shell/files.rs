//! Explorer file operations and file watching (M6).
//!
//! - New File / New Folder / Rename take the name in the palette's input
//!   (like Save As); Delete asks first and moves to the trash, or deletes
//!   permanently with Shift+Delete (or when there is no trash).
//! - The watcher covers the root, the expanded folders and the folders of
//!   open files (non-recursive, see `patina_workspace::watch`). A change
//!   re-reads the folder's listing, and reloads open files that have no
//!   unsaved changes (keeping the selection; identical text is left
//!   alone, so the undo history survives our own saves).

use super::*;
use patina_ui::ClipboardKind;
use patina_workspace::fileops::{self, TrashError};
use patina_workspace::watch::{Changes, Watcher};

impl Shell {
    pub(super) fn start_watcher(&mut self) {
        let (Some(_), Some(proxy)) = (self.config.folder.as_ref(), self.proxy.clone()) else {
            return;
        };
        match Watcher::new(move |c| {
            proxy(ShellMsg::FsChanged(c));
        }) {
            Ok(w) => self.watcher = Some(w),
            Err(e) => tracing::warn!("file watching is off: {e}"),
        }
        self.sync_watches();
    }

    /// Watches exactly the shown folders and the folders of open files.
    pub(super) fn sync_watches(&mut self) {
        let Some(w) = self.watcher.as_mut() else {
            return;
        };
        let mut dirs = self.explorer.shown_dirs();
        for d in self.groups.iter().flat_map(|g| &g.docs) {
            if let Some(p) = d.path.as_ref().and_then(|p| p.parent()) {
                dirs.insert(p.to_path_buf());
            }
        }
        dirs.retain(|d| d.is_dir());
        w.set_watched(&dirs);
    }

    pub(super) fn read_dir_async(&self, dir: PathBuf) {
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        let root = self.explorer.root.clone();
        let parent_ignored = self.explorer.is_ignored(&dir);
        std::thread::Builder::new()
            .name("patina-list-dir".into())
            .spawn(move || {
                let r = crate::explorer::read_dir(root.as_deref(), &dir, parent_ignored)
                    .map_err(|e| e.to_string());
                proxy(ShellMsg::Dir(dir, r));
            })
            .ok();
    }

    pub(super) fn fs_changed(&mut self, ui: &mut Ui, c: Changes) {
        let mut dirs: Vec<PathBuf> = c.dirs().into_iter().collect();
        // A watched folder itself may be gone.
        dirs.extend(
            c.paths
                .iter()
                .filter(|p| self.explorer.is_cached(p))
                .cloned(),
        );
        if c.rescan {
            dirs.extend(self.explorer.cached_dirs());
        }
        dirs.sort();
        dirs.dedup();
        for d in dirs {
            if !self.explorer.is_cached(&d) {
                continue;
            }
            if d.is_dir() {
                self.read_dir_async(d);
            } else {
                self.explorer.forget(&d);
                self.refresh_tree_keep(ui);
            }
        }
        // Reload clean documents whose file changed.
        let mut reload = Vec::new();
        for grp in &self.groups {
            for d in &grp.docs {
                let Some(p) = &d.path else { continue };
                if d.loading || d.saving || !(c.rescan || c.paths.contains(p)) || !p.is_file() {
                    continue;
                }
                // Our own save (or nothing new since we read it).
                if d.mtime.is_some() && d.mtime == mtime_of(p) {
                    continue;
                }
                let clean = ui
                    .widget::<EditorView>(d.view)
                    .is_some_and(|v| !v.editor().is_modified());
                if clean {
                    reload.push((d.id, p.clone()));
                }
            }
        }
        for (id, p) in reload {
            self.reload_async(id, p);
        }
        self.sync_watches();
    }

    fn reload_async(&self, doc: u64, path: PathBuf) {
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        std::thread::Builder::new()
            .name("patina-reload".into())
            .spawn(move || {
                let result = load(&path, &LoadOptions::default())
                    .map(|f| f.decoded.buffer)
                    .map_err(|e| e.to_string());
                proxy(ShellMsg::Reloaded { doc, result });
            })
            .ok();
    }

    pub(super) fn reloaded(&mut self, ui: &mut Ui, doc: u64, result: Result<Buffer, String>) {
        let Some((g, i)) = self.find_doc(doc) else {
            return;
        };
        let Ok(buf) = result else {
            return;
        };
        let view = self.groups[g].docs[i].view;
        let mut changed = false;
        ui.update::<EditorView, _>(view, |v| {
            let e = v.editor();
            if e.is_modified() || e.buffer().rope() == buf.rope() {
                return;
            }
            let sels = e.selections().clone();
            let (indent, le) = (e.indent, e.line_ending);
            let mut ne = Editor::new(buf);
            ne.indent = indent;
            ne.line_ending = le;
            ne.set_selections(sels.clamp(ne.buffer().len_chars()));
            ne.mark_saved();
            v.set_editor(ne);
            changed = true;
        });
        if let Some(p) = self.groups[g].docs[i].path.clone() {
            self.groups[g].docs[i].mtime = mtime_of(&p);
        }
        if changed {
            ui.request_paint(view);
            self.invalidate_find(g);
            self.refresh_find(ui, g, find_bar::Refresh::Keep);
            self.update_status(ui);
        }
    }

    /// Rebuilds the tree, keeping the selected path selected.
    pub(super) fn refresh_tree_keep(&mut self, ui: &mut Ui) {
        let sel_path = self
            .ids
            .tree
            .and_then(|t| ui.widget::<Tree>(t))
            .and_then(|t| t.selected())
            .and_then(|i| self.explorer.row(i))
            .map(|r| r.path.clone());
        let mut sel = sel_path.and_then(|p| self.explorer.index_of(&p));
        if let Some(p) = &self.pending_reveal
            && let Some(i) = self.explorer.index_of(p)
        {
            sel = Some(i);
            self.pending_reveal = None;
            if let Some(t) = self.ids.tree {
                let model = self.explorer.model();
                ui.update::<Tree, _>(t, |tree| {
                    tree.set_model(model, Some(i));
                    tree.select(i);
                });
                ui.request_paint(t);
                return;
            }
        }
        self.refresh_tree(ui, sel);
    }

    /// The explorer entry a file command acts on: the context menu's row,
    /// else the selected row.
    fn explorer_target(&mut self, ui: &Ui) -> Option<(PathBuf, bool)> {
        if let Some(p) = self.explorer_context.take() {
            let is_dir = p.is_dir();
            return Some((p, is_dir));
        }
        let i = self
            .ids
            .tree
            .and_then(|t| ui.widget::<Tree>(t))
            .and_then(|t| t.selected())?;
        self.explorer.row(i).map(|r| (r.path.clone(), r.is_dir))
    }

    pub(super) fn explorer_context_menu(&mut self, ui: &mut Ui, i: usize) {
        let Some(row) = self.explorer.row(i).cloned() else {
            return;
        };
        self.explorer_context = Some(row.path.clone());
        let entries: &[Option<&str>] = &[
            Some("explorer.newFile"),
            Some("explorer.newFolder"),
            None,
            Some("copyFilePath"),
            Some("copyRelativeFilePath"),
            None,
            Some("renameFile"),
            Some("moveFileToTrash"),
            Some("deleteFile"),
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
                    let label = match *id {
                        "copyFilePath" => "Copy Path".to_owned(),
                        "copyRelativeFilePath" => "Copy Relative Path".to_owned(),
                        "moveFileToTrash" => "Delete".to_owned(),
                        id => self
                            .registry
                            .get(id)
                            .map(|c| c.title.clone())
                            .unwrap_or_else(|| id.to_owned()),
                    };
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
        let at = ui.pointer();
        self.open_menu(ui, &row.name, items, MenuKind::Commands(cmds), at);
    }

    /// New File / New Folder: asks for the name in the palette.
    pub(super) fn explorer_new(&mut self, ui: &mut Ui, folder: bool) {
        let dir = match self.explorer_target(ui) {
            Some((p, true)) => p,
            Some((p, false)) => p.parent().map(Path::to_path_buf).unwrap_or(p),
            None => match self.config.folder.clone() {
                Some(f) => f,
                None => {
                    self.set_message(ui, "Open a folder to create files in it");
                    return;
                }
            },
        };
        let mode = if folder {
            PaletteMode::NewFolder(dir)
        } else {
            PaletteMode::NewFile(dir)
        };
        self.open_palette(ui, mode);
    }

    pub(super) fn explorer_rename(&mut self, ui: &mut Ui) {
        let Some((p, _)) = self.explorer_target(ui) else {
            return;
        };
        self.open_palette(ui, PaletteMode::Rename(p));
        if let Some(input) = self.ids.palette_input {
            ui.update::<TextInput, _>(input, |t| t.select_all());
        }
    }

    pub(super) fn explorer_delete(&mut self, ui: &mut Ui, permanent: bool) {
        let Some((p, is_dir)) = self.explorer_target(ui) else {
            return;
        };
        self.confirm_delete(ui, p, is_dir, permanent, None);
    }

    fn confirm_delete(
        &mut self,
        ui: &mut Ui,
        p: PathBuf,
        is_dir: bool,
        permanent: bool,
        why: Option<String>,
    ) {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.display().to_string());
        let what = if is_dir {
            format!("the folder '{name}' and its contents")
        } else {
            format!("'{name}'")
        };
        let (q, action) = if permanent {
            let mut q = format!("Permanently delete {what}? This cannot be undone.");
            if let Some(w) = why {
                q = format!("{w}. {q}");
            }
            (q, "Delete Permanently")
        } else {
            (format!("Move {what} to the trash?"), "Move to Trash")
        };
        self.open_menu(
            ui,
            &q,
            vec![
                MenuItem::command(action, ""),
                MenuItem::Separator,
                MenuItem::command("Cancel", "Escape"),
            ],
            MenuKind::Delete { path: p, permanent },
            None,
        );
    }

    pub(super) fn delete_confirmed(&mut self, ui: &mut Ui, path: PathBuf, permanent: bool) {
        let is_dir = path.is_dir();
        let r = if permanent {
            fileops::delete_permanently(&path).map_err(TrashError::Io)
        } else {
            fileops::trash(&path)
        };
        match r {
            Ok(()) => {
                self.set_message(ui, format!("Deleted {}", path.display()));
                self.after_fs_op(ui, &path, None);
            }
            Err(TrashError::Unsupported(why)) => {
                self.confirm_delete(ui, path, is_dir, true, Some(why));
            }
            Err(TrashError::Io(e)) => {
                self.set_message(ui, format!("Cannot delete {}: {e}", path.display()));
            }
        }
    }

    /// Accepts a name typed for New File / New Folder / Rename.
    pub(super) fn file_name_accepted(&mut self, ui: &mut Ui, mode: PaletteMode, name: &str) {
        let r = match &mode {
            PaletteMode::NewFile(dir) => fileops::create_file(dir, name),
            PaletteMode::NewFolder(dir) => fileops::create_dir(dir, name),
            PaletteMode::Rename(p) => fileops::rename(p, name),
            _ => return,
        };
        let new = match r {
            Ok(p) => p,
            Err(e) => {
                self.set_message(ui, e.to_string());
                return;
            }
        };
        match mode {
            PaletteMode::NewFile(_) => {
                self.after_fs_op(ui, &new, Some(new.clone()));
                let g = self.active_group;
                self.open_path(ui, g, new, true);
            }
            PaletteMode::NewFolder(_) => self.after_fs_op(ui, &new, Some(new.clone())),
            PaletteMode::Rename(old) => {
                self.renamed(ui, &old, &new);
                self.after_fs_op(ui, &old, Some(new));
            }
            _ => {}
        }
    }

    /// Open documents under `old` follow a rename.
    fn renamed(&mut self, ui: &mut Ui, old: &Path, new: &Path) {
        let mut views = Vec::new();
        for grp in &mut self.groups {
            for d in &mut grp.docs {
                let Some(p) = &d.path else { continue };
                if let Ok(rest) = p.strip_prefix(old) {
                    let np = if rest.as_os_str().is_empty() {
                        new.to_path_buf()
                    } else {
                        new.join(rest)
                    };
                    d.path = Some(np.clone());
                    views.push((d.view, d.title(), np));
                }
            }
        }
        for (view, title, _) in views {
            ui.update::<EditorView, _>(view, |v| v.set_label(title));
            if let Some((g, i)) = self.find_view(view) {
                self.apply_language(ui, g, i);
            }
        }
        self.refresh_tabs(ui);
        self.update_title(ui);
    }

    /// Re-reads the folders around a changed path and selects `reveal`.
    fn after_fs_op(&mut self, ui: &mut Ui, changed: &Path, reveal: Option<PathBuf>) {
        if let Some(parent) = changed.parent()
            && self.explorer.is_cached(parent)
        {
            self.read_dir_async(parent.to_path_buf());
        }
        if !changed.exists() {
            self.explorer.forget(changed);
        }
        if let Some(r) = reveal {
            if let Some(parent) = r.parent()
                && self.explorer.is_cached(parent)
            {
                self.read_dir_async(parent.to_path_buf());
            }
            for d in self.explorer.expand_to(&r) {
                self.read_dir_async(d);
            }
            self.pending_reveal = Some(r);
        }
        self.quick.index = None;
        self.refresh_tree_keep(ui);
        self.sync_watches();
    }

    pub(super) fn copy_path(&mut self, ui: &mut Ui, relative: bool) {
        let target = self
            .explorer_context
            .take()
            .or_else(|| self.active_doc().and_then(|d| d.path.clone()));
        let Some(p) = target else {
            self.set_message(ui, "No file to copy the path of");
            return;
        };
        let text = match (relative, &self.config.folder) {
            (true, Some(f)) => p
                .strip_prefix(f)
                .map(|r| r.display().to_string())
                .unwrap_or_else(|_| p.display().to_string()),
            _ => p.display().to_string(),
        };
        ui.clipboard().set(ClipboardKind::Clipboard, text);
    }

    /// Reveals the active file in the explorer.
    pub(super) fn reveal_active(&mut self, ui: &mut Ui) {
        let Some(p) = self.active_doc().and_then(|d| d.path.clone()) else {
            return;
        };
        if self
            .explorer
            .root
            .as_ref()
            .is_none_or(|r| !p.starts_with(r))
        {
            return;
        }
        self.show_view(ui, "workbench.view.explorer", false);
        for d in self.explorer.expand_to(&p) {
            self.read_dir_async(d);
        }
        self.pending_reveal = Some(p);
        self.refresh_tree_keep(ui);
        self.sync_watches();
    }

    pub(super) fn refresh_explorer(&mut self, ui: &mut Ui) {
        for d in self.explorer.cached_dirs() {
            self.read_dir_async(d);
        }
        self.refresh_tree_keep(ui);
    }
}
