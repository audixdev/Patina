# Manual test matrix

Things automated tests cannot cover: real input methods, screen readers,
display servers and scaling. Record the date, commit, machine and result
for every run. M10 needs every row run at least once.

Run Patina with a scratch home so your real config stays untouched:

```bash
PATINA_HOME=/tmp/patina-test target/release/patina path/to/file.rs
```

## IME (M4)

Inline pre-edit: the composition appears at the primary caret, underlined
in the copper pre-edit colour, and the text after the caret moves right
while composing. The candidate window opens at the caret (the IME cursor
area is set from the primary caret each frame). Keys go to the IME while
composing; Enter/Space commit through the IME, not the editor.

For each cell: type Japanese (Mozc or Anthy: `nihongo` → 日本語), Chinese
pinyin (`zhongwen` → 中文) and a dead-key/compose sequence (`'` + `e` →
é). Check: pre-edit inline, candidate window at the caret (also after
scrolling and with soft wrap on), commit inserts at every caret with
multiple carets, Escape cancels composition, focus loss drops the
pre-edit, undo removes the committed text in one step.

| Input method | Wayland (KDE) | Wayland (GNOME) | X11 / XWayland |
|---|---|---|---|
| fcitx5 | not run | not run | not run |
| IBus | not run | not run | not run |

Known limitations (M4): the text after the pre-edit on the *same row* is
shifted for the primary caret only; other carets on that row are drawn at
their unshifted positions while composing.

## Clipboard (M4)

| Case | Wayland | X11 |
|---|---|---|
| Ctrl+C / Ctrl+V within Patina | not run | not run |
| Copy in Patina, paste in another app (and back) | not run | not run |
| Select text, middle-click paste in another app (primary selection) | not run | not run |
| Middle-click in Patina pastes another app's selection | not run | not run |
| Copy with no selection copies the line; paste inserts it above | not run | not run |

Wayland uses the data-control protocol (`wl-clipboard-rs` through
`arboard`). Compositors without it fall back to X11 (XWayland) and, if
that fails too, to an in-memory clipboard (logged once as a warning).

## Mouse and touchpad (M4)

| Case | Result |
|---|---|
| Click, double click (word), triple click (line), drag; drag past the edges autoscrolls | not run |
| Shift+click extends; Alt+click adds/removes a caret; Alt+drag adds a selection | not run |
| Shift+Alt+click/drag and middle-drag make a box selection | not run |
| Gutter click selects a line, drag selects lines | not run |
| Wheel (smooth), touchpad (direct, momentum), Shift+wheel horizontal | not run |

## Workbench (M5)

Headless tests cover the logic (`crates/patina-workbench/src/shell_tests.rs`:
palette, chords, open/edit/save, splits, explorer, settings, layout
restore, quit prompt). These rows need a real window and pointer.

| Case | Result |
|---|---|
| Drag a sash: side bar width, panel height, between editor groups; double-click a sash between groups evens them | not run |
| Drag a tab within its bar (insertion marker), and onto another group | not run |
| Middle-click a tab closes it; the close button and the dirty dot swap on hover | not run |
| Activity bar: click switches views; clicking the active one hides the side bar | not run |
| Tooltips appear after ~0.6 s on activity bar items and icon buttons, and vanish on any input | not run |
| Command palette: Ctrl+Shift+P/F1, typing filters with highlighted matches, Up/Down/PageUp/PageDown/Enter/Escape, click outside closes | not run |
| Gear menu (activity bar): keyboard (Up/Down/Enter/Escape) and pointer | not run |
| Closing the window with unsaved changes asks (Save All / Don't Save / Cancel) | not run |
| Scrollbar thumbs drag (editor vertical and horizontal, explorer, lists); a click on the track jumps | not run |
| Settings: change `workbench.colorTheme`, `editor.tabSize`, `editor.fontSize` in settings.json and save; they apply at once | not run |
| Layout restore: restart in the same folder restores groups, open files, side bar and panel | not run |

## Workspace (M6)

Run on this repository (`patina .`) with `PATINA_HOME` set to a scratch
directory. The automated tests cover the logic headlessly; these rows
check the real window, the real file system and the real trash.

| Case | Result |
|---|---|
| Explorer: `target/` and other git-ignored entries are dimmed; `"explorer.excludeGitIgnore": true` hides them | not run |
| Create, rename and delete a file in a terminal: the explorer follows within ~0.1 s (root and expanded folders) | not run |
| Edit an open, unsaved-free file in another program: the editor reloads it and keeps the caret; with unsaved changes it does not | not run |
| Right-click a row (and Shift+F10): New File, New Folder, Copy Path, Copy Relative Path, Rename, Delete, Delete Permanently | not run |
| Delete (Del key) moves to the trash: the file shows in the desktop's trash and can be restored from there | not run |
| Ctrl+P: type parts of a path, highlights in the name, `:12` suffix opens at the line; Ctrl+G `:40` jumps | not run |
| Ctrl+F: seeded from the word at the caret, count "k of n", Enter/Shift+Enter/F3 cycle, Alt+C/W/R toggle, Escape closes | not run |
| Ctrl+H: Replace (Enter in the replace field) and Replace All, Ctrl+Z undoes Replace All in one step | not run |
| Ctrl+D adds the next occurrence; Ctrl+Shift+L selects all; typing edits all of them | not run |
| Ctrl+Shift+F: results stream in while typing (after 300 ms), file rows collapse, clicking a line opens it with the match selected | not run |
| Search include/exclude globs (`*.rs`, `crates/**`), toggles; Replace All asks, edits open files in their editors and others on disk | not run |
| Large file (100 MB): typing in the find field does not freeze; Enter searches (~20 ms) | not run |

## Syntax and themes (M7)

| Case | Result |
|---|---|
| Open a Rust, Markdown (with code fences), TOML, JSON, Python, TS/TSX, Go, C, YAML and shell file: colors appear within a frame or two; status bar shows the language | Rust and Markdown seen in screenshots (2026-11-29); the rest not run |
| Type fast in a 10k-line Rust file: colors follow the text (no flashing to plain), no stutter | not run |
| Open a `.txt` file, Ctrl+K M → "Python": highlighting starts; "Auto Detect" goes back | not run |
| `"files.associations": { "*.conf": "shellscript" }` in settings: open `.conf` files are colored after saving the settings | not run |
| Preferences: Import Color Themes from VS Code (with themes installed in VSCodium/Code): message counts them, picker lists them; choosing one recolors editor and chrome; restart keeps it | not run |
| Imported light theme: selection, find matches, line numbers and status bar readable | not run |
| Ctrl+/ toggles the comment token of the detected language (`#` in Python/YAML/shell, `//` in Rust/JSONC) | not run |

## Language servers (M8)

With rust-analyzer on `PATH` (it is in `nix-shell`), open this repository.

| Case | Result |
|---|---|
| Open a `.rs` file: status bar shows "rust-analyzer: starting", then its indexing progress, then nothing; Output panel (Ctrl+Shift+U) has the start line and server log | not run (automated with a fake server: `language_server_features`) |
| Type an error (`let x: u32 = "a";`): a red squiggle appears within a second or two, the status bar counts it, the Problems panel (Ctrl+Shift+M) lists it; Enter on the row jumps there; fixing it clears all three | not run |
| Rest the pointer on an identifier: a hover with its type/docs appears above it and goes away when the pointer leaves the word; on a squiggle it shows the message first | not run |
| Type `self.` / `Vec::`: the list opens below the caret, Up/Down/PageUp/PageDown move, typing filters, Enter/Tab insert, Escape closes; a function inserts with its argument placeholder selected, Tab moves to the next one | not run |
| Accept a completion for an item from a crate that is not imported: the `use` line is added at the top | not run |
| F12 on a function from another file opens that file at the definition | not run |
| Ctrl+Shift+O lists the file's symbols (indented by nesting); typing filters; Enter selects the name | not run |
| F8 / Shift+F8 walk through problems (and into other files with problems) | not run |
| Rename `rust-analyzer` away from `PATH` (or set `"patina.lsp.servers": {"rust-analyzer": {"command": ["nope"]}}`): opening a `.rs` file says once that it was not found, with the setting to fix it; no download happens | automated (`a_missing_language_server_is_reported_once`) |
| `kill` the rust-analyzer process: the status bar says it restarts; diagnostics come back; after 5 kills in 3 minutes it stays stopped until "Language Servers: Restart" | not run |
| Type quickly in a 10k-line file with completion lists popping up: no stutter, no lag behind the keys | not run (headless: `lsp_keystroke_cost`, see `docs/perf.md` "M8") |

## Integrated terminal (M9)

Open this repository (`PATINA_HOME` set to a scratch directory).

| Case | Result |
|---|---|
| Ctrl+` opens the panel's Terminal view with your login shell in the repository folder; Ctrl+` again hides it; Ctrl+Shift+` adds a second terminal and a tab bar | automated (`integrated_terminal`), not looked at |
| Prompt colors, bold, `ls --color`, `git log --graph --color`, 256-color and truecolor test scripts look right in both Verdigris themes and an imported theme | not run |
| `htop`, `vim`/`nvim`, `less`: full-screen apps draw, resize with the panel (drag the sash), the mouse works in apps that use it, the wheel scrolls `less` | not run |
| Scrollback: `seq 5000`, wheel and Shift+PageUp/PageDown scroll back, the thumb shows; typing jumps to the bottom | not run |
| Select with the mouse (double click: word, triple: line, Alt+drag: block); Ctrl+Shift+C copies; Ctrl+Shift+V pastes (bracketed in bash/zsh: a pasted multi-line command does not run); middle click pastes the selection | partly automated (select all + copy) |
| `cargo build` with an error: Ctrl+click on `src/main.rs:3:5` opens the file at that spot; Ctrl+click on a URL opens the browser | automated for `path:line:col` |
| Ctrl+C interrupts `sleep 100`; Ctrl+D exits the shell and closes the terminal; `exit 3` keeps it with a note until a key | automated for `exit`/`exit 7` |
| Keys that reach the shell: Ctrl+K, Ctrl+W, Ctrl+R, Ctrl+A/E, Alt+B/F, arrows, Home/End, F-keys; Ctrl+P and Ctrl+Shift+P still open Quick Open / the palette | partly automated (Ctrl+K, Ctrl+Shift+P) |
| IME (fcitx5 / IBus): composing in the terminal commits the text to the shell | not run |
| `cargo test` in the integrated terminal while editing in another group: typing in the editor stays smooth | not run |

## Releases and desktop integration (ADR 0005)

| Case | Result |
|---|---|
| Push a test tag (`0.0.1`): `release.yml` goes green and a draft release with the archive and `.sha256` appears; publishing it works | not run |
| On another distro (Ubuntu, Fedora): unpack the archive, `./install.sh`; Patina is in the application menu with its icon and starts from it; the running window groups under the launcher's icon in the taskbar/dock; `./install.sh --uninstall` removes it | install/uninstall into a scratch prefix checked; launch not run |
| NixOS: `nix-env -if .` puts Patina in the application menu (KDE, GNOME); it starts from there and from "Open With" on a text file in the file manager | not run |
| "Patina: Check for Updates" before any release is published: "Update check failed: no published release found" | not run |
| With `patina.update.checkAutomatically` on and a published release newer than the build: "Update available: X.Y.Z" in the status bar within ~10 s; clicking it opens the release page; with the setting off nothing is requested (check with `strace -f -e execve`: no `curl`) | not run |

## Screen reader (M10)

Orca on GNOME and KDE: the editor reads as a multi-line text field; arrow
keys read characters, words and lines; say-all reads through the document
past the viewport (the exposed window follows the caret, see
`crates/patina-editor/src/a11y.rs`); selection changes are announced.

| Case | GNOME | KDE |
|---|---|---|
| Orca reads widgets of the shell | not run | not run |
| Orca caret navigation in the editor | not run | not run |
| Orca say-all over more than 400 lines | not run | not run |

## Scaling (M10)

| Case | Result |
|---|---|
| 1× and 2× | not run |
| Fractional (1.25×, 1.5×) on Wayland | not run |
| Moving the window between monitors with different scales | not run |
