# Roadmap

Task list per phase. Check items off as they land; add new items as they
come up. Plan each phase before coding it.

## Phase 0: spikes ✅

- [x] Project guide (`CLAUDE.md`), license files, `deny.toml`, CI workflow
- [x] Nix dev shell (`shell.nix`), including a fix for host `NIX_LDFLAGS` pointing at FHS `/usr`
- [x] `patina-text`: rope buffer, selection, motions, CRLF-safe carets, unit + property tests, criterion benches
- [x] UI spike (`spikes/ui-spike`): winit + wgpu + glyphon editor surface, IME wiring, selection, scrolling, gutter, large-file loading, AccessKit tree, bench modes
- [x] GPUI comparison build (`spikes/gpui-hello`)
- [x] ADR 0001 (UI stack)
- [x] Extension host spike: `.vsix` install, lazy Node host, `vscode` shim, bidirectional JSON-RPC, benchmarks
- [x] ADR 0002 (extension host)
- [x] `docs/perf.md` with first measurements
- [x] ADR 0001 and 0002 accepted by the maintainer (2026-11-28)
- [ ] Still open: Node runtime packaging (needed in Phase 2), icon set and codicon-name mapping (needed in Phase 1), the other items in `docs/design-notes.md`

## Phase 1: usable editor

Planned 2026-11-28, after ADR 0001/0002 were accepted.

### Goal and exit criteria

Phase 1 is done when Patina is good enough to develop Patina in it for a
full day. Concretely:

1. Open the Patina repo, browse the file tree, fuzzy-open files, switch
   tabs and split editor groups.
2. Edit with multicursor, undo/redo, find/replace and clipboard, with IME
   input verified by hand (fcitx5 and IBus).
3. Rust, TOML, Markdown, JSON and JS/TS are highlighted, both with our own
   themes and with an imported VS Code theme.
4. rust-analyzer gives diagnostics, completion, hover and go-to-definition.
5. `cargo test` runs in the integrated terminal.
6. Every budget in `CLAUDE.md` has a fresh measurement in `docs/perf.md`.
   Cold start is either under 150 ms on reference machine A, or the gap is
   explained in an ADR with a plan.

Out of scope for Phase 1: extensions (Phase 2), git UI, debugging, remote
development, a settings UI (Phase 3), and macOS/Windows builds (keep the
code portable, but CI is Linux only).

### Crate layout

```
patina-app ──► patina-workbench ──► patina-ui ──► patina-theme
    │                │                  │
    │                ├► patina-editor ──┴► patina-text, patina-syntax
    │                ├► patina-workspace (files, watcher, search)
    │                ├► patina-lsp ─────► patina-rpc
    │                └► patina-terminal
    └► patina-exthost (Phase 2; already uses patina-rpc)
```

- `patina-rpc`: Content-Length JSON-RPC moved out of `patina-exthost`,
  shared by LSP and the extension host (and DAP later).
- `patina-ui`: renderer (from the spike), GPU bring-up, widget tree,
  layout, input routing, focus, accessibility. No editor knowledge.
- `patina-editor`: the editor view widget (text, carets, gutter, IME,
  scrolling, folding later) on top of `patina-text` + `patina-syntax`.
- `patina-workbench`: activity bar, side bar, editor groups, panel, status
  bar, command registry, keybindings, settings.
- `patina-app`: the `patina` binary, CLI arguments, startup orchestration.

### Milestones

Each milestone ends with tests green, clippy/deny clean, and its numbers
in `docs/perf.md`. The order is chosen so the riskiest pieces (UI toolkit,
startup) come first.

#### M1: Foundations ✅
- [x] Raise workspace `rust-version` to 1.95 (gix, notify and tree-sitter
      need ≥ 1.90; resolver 3 then picks crates compatible with our
      toolchain, e.g. `grep-*` 0.1.18 needs 1.96). Update `CLAUDE.md`
- [x] Crate skeletons per the layout above; move `rpc` into `patina-rpc`
- [x] `patina` binary: CLI (`patina [PATH]`), XDG config/data/cache dirs,
      `tracing` logging to stderr and a log file (local only)
- [x] Startup harness script (`scripts/bench-startup.sh`): N cold/warm
      runs, median and p90, machine info. Used for every startup number

#### M2: Text model (`patina-text`) ✅
- [x] `ChangeSet`: sorted non-overlapping replacements; apply returns the
      inverse; O(log n) position mapping. Every edit goes through it
- [x] Multicursor: `Selections` (normalised, primary, goal column), edits
      on all selections, column (box) selection with visual columns,
      add caret above/below, alt-click toggle, multi-paste spread,
      empty-selection line copy
- [x] Undo tree with grouping (typing/deleting runs until the caret moves,
      Enter, or save), selection restore, `earlier`/`later` across
      branches, modified-since-save tracking
- [x] Grapheme-aware motions and deletion (ASCII fast path), word motions
      with VS Code's default word separators, smart Home, Backspace to tab
      stops, Enter keeps indentation, Tab/Shift+Tab
- [x] Line operations: move/copy/delete lines, indent/outdent, toggle line
      comment (prefix supplied by the caller; languages come in M7), insert
      line above/below. Guarded against fusing a lone CR with a following
      LF in mixed-ending files
- [x] File I/O (`patina_text::io`): BOM / UTF-8 / chardetng detection,
      binary detection, streaming decode, lossy-decode flag (read-only),
      line-ending counts, encode check before writing, atomic save
      (temp + rename + fsync, permissions kept, symlinks followed, hard
      links rewritten in place), large-file flag
- [x] Unit tests (49) and property tests (7 properties, run at up to 8,192
      cases); criterion benches for 1 / 100 / 10k carets
- Known limitations (accepted): moving a block whose last line is empty to
  the end of the file loses that line from the selection (see
  `Editor::move_lines`); visual columns count wide CJK chars as one column;
  UTF-16 files without a BOM are detected as binary

#### M3: UI toolkit (`patina-ui`) ✅
- [x] **ADR 0003: widget architecture** (`docs/adr/0003-widget-architecture.md`,
      accepted): retained tree, taffy flexbox, events down-then-bubble,
      action queue, explicit invalidation, plain `Scene` display list
- [x] GPU bring-up: one backend at a time; **GL first on Linux (D5)**,
      Vulkan as the fallback (on an early thread when preferred); surface
      config and resize; a fallback backend is remembered in
      `$state/gpu-fallback`. 80 ms p50 to first frame (budget met)
- [x] Renderer: instanced SDF quads with rounded corners, inner borders and
      per-instance clip rectangles; glyphon text with the content-addressed
      shaped-line cache keyed by (style, text); layers (base, overlay,
      popup); font faces warmed on the font thread
- [x] Icons: Lucide subset (D1) in `assets/icons/lucide/`, rasterised with
      resvg into the glyph atlas as tinted masks; in buttons and list rows
- [x] No continuous redraw: frames only on input, animation (`WaitUntil`
      pacing at the monitor refresh rate) or async results (`Proxy`).
      Measured: 0 frames and 0 CPU ticks in 10 s without input; unit-tested
- [x] Input routing (hit test → bubble), focus and keyboard-only focus
      ring, Tab / Shift+Tab, pointer capture, hover enter/leave, cursor
      icons, scroll containers with smooth wheel scrolling and momentum
- [x] Widgets: label, button (with icon), single-line text input (IME,
      word motions, mouse and double-click selection), scroll view,
      virtualised list
- [x] AccessKit nodes for every widget (roles, labels, bounds, focus,
      Focus/Click actions, list rows as virtual children with position/size
      of set, input value + selection via a text run)
- [x] Theme tokens (`patina-theme`): colors, spacing, radii, type scale,
      motion; own "Verdigris" dark and light themes, WCAG AA as unit tests
- Moved out of M3 (built when first needed): virtualised tree, tabs, split
  panes, popup/menu, tooltip, text wrapping, scroll-into-view on Tab,
  horizontal scrolling and scrollbar dragging → **M5/M6**; full-document
  accessibility for the editor → **M4**; Orca verification and partial
  present (damage is already tracked) → **M10**. Dropped: a softbuffer
  first frame (GL meets the startup budget)

#### M4: Editor view (`patina-editor`) ✅ (manual checks pending)
- [x] Rendering from `patina-text`: multiple carets and selections,
      current line, gutter, horizontal scroll, soft wrap (Alt+Z; rows move
      by Up/Down; off for files over 16 MB). Tabs expanded; lines drawn up
      to 10,000 chars (`editor.stopRenderingLineAfter`). `Buffer` logs the
      lines each edit touches, so the wrap map updates incrementally
- [x] Mouse: click, double/triple click (word/line) with drag by word or
      line, drag with autoscroll, Shift+click, Alt+click adds/removes a
      caret, Alt+drag adds a selection, column selection (Shift+Alt and
      middle-drag), gutter click/drag selects lines
- [x] IME: pre-edit inline at the primary caret, candidate window placed
      at it. **Manual test matrix (fcitx5 + IBus × Wayland + X11) written
      in `docs/manual-tests.md`, not run yet**
- [x] Clipboard via `arboard` (MIT/Apache; Wayland data-control) as a
      toolkit service (`EventCx::clipboard`) plus the primary selection
      (offered on mouse/Shift selections, middle-click paste); VS Code
      multicursor semantics: one line per caret when counts match, copy
      without a selection copies the line and paste puts it above
- [x] Shaping ahead of the scroll direction on a worker (own
      `FontSystem` over a cloned font db, started lazily); the line cache
      is keyed by (style, text). Benches re-measured through the real
      toolkit (`patina --bench-type/--bench-scroll`): keystroke p99
      3.0–3.7 ms, 100 MB page-jump p99 7.3–8.4 ms. Worker lowers the
      median, not the worst-case p99. Per-span colour attributes in the
      cache key come with highlighting (M7)
- [x] Accessibility (moved from M3): full-document exposure through a
      400-line window that follows the caret (design in
      `crates/patina-editor/src/a11y.rs`); runs per display row of ≤ 200
      chars, paragraph ends, grid character positions, word starts,
      `SetTextSelection`. Orca check stays in M10
- Editor commands carry VS Code command IDs (`patina_editor::Command`);
  the built-in keymap is VS Code's Linux defaults until M5's engine
- Left for later: Home/End by display row under wrap; Tab focus mode
  (Ctrl+M); Ctrl+D / find (M6); save (M5/M6 commands); caret blinking
  (off; open question); profiling the keystroke path (M10)

#### M5: Workbench shell (`patina-workbench`) ✅ (manual checks pending)
- [x] Layout: activity bar, side bar (explorer tree; search, source
      control and extensions are placeholders), editor groups side by side
      (Split Editor, focus/move between groups, drag tabs within and
      between groups), bottom panel (Problems / Output / Terminal
      placeholders), status bar (Ln/Col, indentation, encoding, EOL,
      messages); the layout and open files are restored per workspace
      (`$state/workspaces/<hash>.json`)
- [x] Command registry with VS Code command IDs (workbench and editor
      commands); command palette (own fuzzy matcher, decision D2: no MPL;
      recently used first; keybinding hints; match highlights), also used
      for the theme picker, the VS Code import and Save As
- [x] Keybinding engine: VS Code notation and chords, `when` clauses
      (`!`, `&&`, `||`, comparisons, `=~`, `in`/`not in`), context keys
      (focus, selections, groups, `resource*`, `config.*`), VS Code's
      resolution order and `-command` removal, the default Linux keymap.
      Editor keys now go through it (`EditorView::builtin_keymap = false`)
- [x] Settings: JSONC user (`$config/settings.json`) and workspace
      (`.vscode/settings.json`) files via `jsonc-parser` (MIT), a schema
      registry for the core settings Patina applies, reload on save, import
      of VS Code / VSCodium / Code - OSS `settings.json` and
      `keybindings.json` (copy, or merge with a `.bak`)
- [x] Toolkit widgets moved from M3: tabs, split panes (grid tracks with
      sashes), popup/menu, tooltips (toolkit-level, one-shot wakeup),
      virtualised tree, label wrapping, Tab scrolls the focused widget into
      view, horizontal scrolling in `ScrollView`, scrollbar dragging
      (lists, tree, scroll view, editor). The preview shell and
      `PATINA_THEME` are gone (`workbench.colorTheme` instead)
- Toolkit additions on the way: `App::key` (keybindings before widgets),
  `App::close_requested`, `Ui::post`/`focus_later` (commands and focus
  with the real text measurer), timers, hidden nodes, floating layers,
  `ActionKind::Focused`, physical key codes (`KeyEvent::physical`)
- Left for later: one document model shared by editors in several groups
  (Split Editor copies the document; saving reloads clean copies and warns
  about modified ones); vertical (down) splits; drop zones that split a
  group; tab context menus; preview tabs; theme preview while choosing;
  keyboard resizing of sashes; a settings UI (Phase 3); `.gitignore` and
  live updates in the explorer (M6); detecting indentation from the file
  (`editor.detectIndentation`)

#### M6: Workspace (`patina-workspace`) ✅ (manual checks pending)
- [x] Explorer honours `.gitignore`/`.ignore`/global excludes (`ignore`,
      MIT/Unlicense): ignored entries dimmed, or hidden with
      `explorer.excludeGitIgnore`; `files.exclude` names never listed. Live
      updates (`notify` 9, CC0): non-recursive watches on the root,
      expanded folders and folders of open files, 75 ms debounce; clean
      open files reload when changed on disk. File operations: New File
      (`a/b.rs` creates folders), New Folder, Rename (open editors follow),
      Delete to the freedesktop trash (home trash only) or permanently,
      Copy (Relative) Path, Reveal Active File; context menu on rows
      (right click, Shift+F10)
- [x] Quick Open (Ctrl+P / Ctrl+E) over a fresh walk of the folder
      (`files.exclude`, `search.exclude`, `search.useIgnoreFiles`), recent
      files first for an empty query, `name:line:col`; Go to Line (Ctrl+G,
      `:line`). Matcher: char-bag prefilter + banded ASCII scorer +
      narrowing; 100k paths 7–15 ms per query (`docs/perf.md` "M6")
- [x] In-buffer find/replace (`patina_text::find`): find bar per editor
      group (Ctrl+F, Ctrl+H, F3/Shift+F3, Enter/Shift+Enter, Alt+C/W/R,
      Alt+Enter select all matches, Ctrl+Shift+1 / Ctrl+Alt+Enter replace,
      `$1` in regex replacements), match highlights and count (capped at
      19,999 like VS Code), seeded from the selection or word.
      Ctrl+D / Ctrl+K Ctrl+D / Ctrl+Shift+L (occurrences into carets).
      `editor.actions.findWithArgs` with VS Code's arguments
- [x] Workspace search (Ctrl+Shift+F, side bar): ripgrep's libraries
      (`grep-searcher`/`grep-regex`, MIT/Unlicense) over the parallel
      walker, cancellable, results streamed every 50 ms sorted by path,
      include/exclude globs, case/word/regex, 20,000 result cap, 300 ms
      search-on-type debounce; Replace All (asks first; open files are
      edited in their buffers, others on disk keeping their encoding).
      `workbench.action.findInFiles` with VS Code's arguments
- Toolkit additions on the way: `Button` toggle/short/compact,
  `TreeModel::{muted, highlights, detail}`, `ActionKind::ContextMenu`,
  app timers (`Ui::request_action_timer`, `ActionKind::Timer`),
  `Ui::update_paint`, `TextInput::select_all`; theme tokens `find_match`,
  `find_match_current`; `patina --command ID [JSON]`
- Left for later: search results in the editor area / a search editor;
  multi-root workspaces; drag and drop and copy/paste of files in the
  explorer; undo of file operations; the per-volume trash
  (`$topdir/.Trash-$uid`) and macOS/Windows trash; preserve case in
  replace; find in selection; incremental match updates (map highlights
  through edits instead of re-searching); Quick Open on a worker thread
  for huge repositories; icons for the find bar toggles (text for now)

#### M7: Syntax and themes (`patina-syntax`, `patina-theme`) ✅ (manual checks pending)
- [x] **ADR 0004: highlighting** (`docs/adr/0004-highlighting.md`,
      accepted): tree-sitter core with statically linked grammars and
      incremental reparse on a worker thread; TextMate scopes as the
      common token language, so Phase 2's TextMate grammars (for
      extension languages) and semantic tokens reuse the same theme
      engine; runtime-loaded grammars deferred to Phase 2
- [x] Bundled grammars (crates.io, all MIT, nothing vendored): Rust, TOML,
      JSON/JSONC, Markdown (+ inline), JavaScript/JSX, TypeScript/TSX,
      Python, C, Go, YAML, shell (bash). Their own highlight and
      injection queries; injections for code fences, Markdown inline
      text and Rust macro token trees. Language registry with VS Code
      language IDs, file names/extensions/`#!` detection,
      `files.associations`, comment tokens; Change Language Mode
      (Ctrl+K M), status bar language, `editorLangId`/`resourceLangId`
- [x] Capture names → TextMate scopes (`patina_syntax::highlights`);
      `TokenTheme` resolves VS Code-style selectors (prefix segments,
      parent scopes, precedence; font styles); `SemanticTheme`
      (`semanticTokenColors` + VS Code's standard fallbacks) ready for
      LSP semantic tokens in M8. Verdigris got an original syntax palette
      (AA on the editor background and current line, unit-tested)
- [x] VS Code theme import (`patina_theme::vscode`): JSON/JSONC themes
      with `include`, `colors` (mapped onto Patina tokens with Verdigris
      fallbacks; table `COLOR_KEYS`, translucent backgrounds flattened),
      `tokenColors`, `semanticHighlighting`, `semanticTokenColors`.
      Themes live in `<config>/themes/*.json`; `Preferences: Import Color
      Themes from VS Code` copies (includes merged) the themes contributed
      by extensions in `~/.vscode-oss/extensions` and
      `~/.vscode/extensions`; the theme picker lists them
- Toolkit: colored text runs (`Scene::rich_text`, `TextSpan`, a rich-line
  cache in `TextSystem`, colored rows shaped ahead on the worker with
  `prefetch_rich`); `patina_text::TextEdits` (byte edits in tree-sitter's
  shape)
- Left for later: the M7 GUI benches (keystroke, scroll, startup, idle
  with highlighting on); locals-based highlighting (parameters/variables by scope); the
  `keyword.control` split for themes; HTML/CSS grammars (no bundled
  grammar; regex/jsdoc/html injections are skipped); `.tmTheme` token
  colors; VS Code's built-in themes (they ship with the VS Code app, not
  in the extensions folder; see the questions in `docs/handoff.md`);
  theme preview while choosing; language-specific settings
  (`"[rust]": {…}`); folding and indentation from the tree

#### M8: LSP (`patina-lsp`) ✅ (manual checks pending)
- [x] Client on `patina-rpc` with `lsp-types` (MIT): one protocol thread
      per server (`patina_lsp::Client`; the UI only queues commands and
      gets `ServerEvent`s), lifecycle (initialize/initialized, shutdown/
      exit with a kill after 1.5 s, crash detection with stderr tail),
      incremental document sync (buffer byte edits merged into disjoint
      regions, `patina_lsp::sync`; property-tested against a server-side
      replay), UTF-8/UTF-16/UTF-32 position encodings (UTF-8 preferred;
      `patina_lsp::position`, including LSP's line breaks vs ropey's),
      `$/cancelRequest`, `$/progress` work-done progress, server requests
      (`workspace/configuration` from settings, `workspaceFolders`,
      `workDoneProgress/create`, registrations acknowledged), multiple
      servers per workspace (one per server and project root; several per
      language). `patina-rpc` got string/null request ids and a lenient
      reader that skips malformed bodies
- [x] Server configuration per language (`patina_lsp::config`): built-in
      list (rust-analyzer, clangd, gopls, pyright, typescript-language-
      server, bash-language-server, taplo, vscode-json-language-server,
      yaml-language-server, marksman) overridden or extended by
      `patina.lsp.servers` (command, languages, enabled, rootMarkers,
      initializationOptions, settings, env); `patina.lsp.enabled`,
      `--no-lsp`. **No automatic downloads** (D4): servers are looked up
      on `PATH`; a missing one is reported once (status bar + Output) with
      the setting to fix it. Servers start lazily with the first document
      of their language; crashed servers restart (not after 5 crashes in
      3 minutes); `Language Servers: Restart`
- [x] Diagnostics: squiggles (error/warning/info; hints not drawn) that
      follow edits until the next publish, Problems panel (tree by file,
      Enter/double click opens at the range), status bar counts, F8 /
      Shift+F8 / Alt+F8 navigation with the message in a hover.
      Completion: quick suggestions while typing and trigger characters,
      Ctrl+Space, local fuzzy filtering, re-request for incomplete lists,
      insert/replace ranges extended over typed text, snippets (tab stops,
      placeholders, choices; Tab/Escape), `completionItem/resolve`
      (documentation, auto-import edits applied after accepting).
      Hover (pointer rest, `editor.hover.delay`, or Ctrl+K Ctrl+I; with
      the diagnostics at that spot), Go to Definition (F12; opens other
      files), Go to Symbol in Editor (Ctrl+Shift+O), Output panel (server
      logs and stderr)
- [x] Latency check: every server call is asynchronous; see `docs/perf.md`
      "M8" for keystroke → GPU done with rust-analyzer attached
- Toolkit: non-modal popups (`Popup::non_modal`, `Widget::pointer_transparent`),
  `Anchor::Line` (below/above a text line), `ActionKind::PointerRested` /
  `HoverEnded`, `VirtualList::style_mut`; editor markers (`Marker`,
  squiggles), tracked ranges, the sync edit log (`track_edits` /
  `take_sync_edits`), `caret_rect`
- Left for later: semantic tokens (the theme side is ready), signature
  help, code actions / quick fixes, rename, references, formatting,
  workspace symbols, `workspace/applyEdit` (answered "not applied"),
  pull diagnostics (`textDocument/diagnostic`), commit characters,
  Ctrl+click navigation, a peek view for several definitions, sticky
  hovers (the pointer cannot move into a hover yet), icons in the
  Problems panel and completion list, untitled documents, related
  information, mirrors of snippet placeholders (they start empty),
  snippet variables (`$TM_FILENAME`: their default)

#### M9: Integrated terminal (`patina-terminal`)
- [x] `alacritty_terminal` 0.26 (Apache-2.0) for VT parsing, grid state,
      scrollback, selection **and the PTY** (its `tty` module; `portable-pty`
      was not needed: one fewer dependency tree, same licenses);
      rendering through `patina-ui` (`TerminalView`: rows as colored text
      runs split after wide characters, merged background runs,
      underline/strike lines, cursor shapes, theme ANSI palette with
      bold-as-bright, dim, inverse, 256 colors and truecolor; answers
      OSC 4/10/11 color queries)
- [x] Panel integration: multiple terminals (tab bar), the user's shell
      or `terminal.integrated.profiles.<os>` + `defaultProfile`, cwd =
      workspace (`terminal.integrated.cwd`), `env.<os>`, `scrollback`,
      `fontSize`; copy/paste (Ctrl+Shift+C/V, bracketed paste, primary
      selection on Linux), scrollback (wheel, Shift+PageUp/PageDown,
      Ctrl+Shift+Up/Down, Ctrl+Home/End), selection (drag, double/triple
      click, Alt for block, Shift to extend), links (Ctrl+click
      `path:line:col` and URLs), mouse reporting (X10/SGR), alternate
      scroll, focus reporting, OSC 52 copy, titles; Ctrl+` / Ctrl+Shift+`;
      Kill, Clear, Select All, Focus Next/Previous, Run Selected Text,
      Send Sequence. Keys go to the shell unless their command is in the
      skip list (`terminal.integrated.commandsToSkipShell`)
- [x] Measurements: `docs/perf.md` "M9" (startup with a terminal, idle,
      paging a full terminal screen, parse and row building)
- Left for later: terminal find (Ctrl+F), split terminals, persistent
  sessions/reconnect, shell integration (command decorations, cwd
  detection via OSC 7), kitty keyboard protocol, IME pre-edit drawn in
  the terminal (commits work), cursor blinking, a bell, `copyOnSelection`,
  right-click menu, links that wrap across lines, the accessibility value
  following output live (it updates on layout), Windows (ConPTY is in
  alacritty_terminal but untested)

#### M10: Hardening and the exit review
- [x] Every budget re-measured on reference machine A with the startup
      harness and benches (`docs/perf.md` "M10"; all four met). CI runs
      the non-GPU criterion benches in quick mode (job `benches`: `main`
      baseline cached, PRs compared; informational, never fails)
- [ ] Manual test matrix recorded (IME, Orca, Wayland/X11, HiDPI and
      fractional scaling). Only startup under X11 (XWayland) checked so
      far (works, 91 ms p50); the hand-run rows need the maintainer
- [x] Generated third-party license bundle for release builds
      (`scripts/third-party-licenses.py`: 275 crates linked into
      `patina`, own license files or the standard MIT/Apache text with
      the crate's authors, plus `THIRD_PARTY_NOTICES`; CI job `licenses`
      checks every crate has text and uploads the bundle)
- [x] Re-check the advisory ignores in `deny.toml`: all six still match,
      also with the newest semver-compatible AccessKit/zbus (lockfile not
      changed)
- [x] Retire `spikes/ui-spike` and `spikes/gpui-hello` (deleted; in git
      history). `exthost-spike` stays (CI runs it)
- [x] Phase 1 summary for the maintainer (`docs/handoff.md`); Phase 2
      planning is the next session
- [ ] Moved from M3: verify the AccessKit tree with Orca (manual);
      partial present using damage regions (not needed: every budget is
      met without it); [x] re-check D5 on this machine (GL holds; NVIDIA
      dGPU falls back to Vulkan, `docs/perf.md` "M10"), other GPUs still
      open; [x] re-measure Patina vs VS Code and update the README
      (VSCodium not installed, not measured)

#### Releases (ADR 0005)
- [x] `release.yml`: a version tag builds on Ubuntu 22.04 and creates a
      draft release (archive from `scripts/package-linux.sh`, SHA-256)
- [x] Desktop launcher (`assets/linux/patina.desktop`, app id `patina`),
      `install.sh` for the archive, `nix/package.nix` for Nix/NixOS
- [x] Opt-in update check (`patina.update.checkAutomatically`, "Patina:
      Check for Updates"): daily at most, status bar link, notify only
- [ ] First tagged release; manual rows in `docs/manual-tests.md`
- [ ] Later: macOS/Windows packages, signed archives and self-update,
      AppImage or Flatpak if wanted

### Open decisions for Phase 1 (maintainer)

| # | Decision | Needed by | Proposed default |
|---|---|---|---|
| D1 | Icon set, and mapping extension codicon *names* to our glyphs | M3 | **Decided:** Lucide (ISC), subset bundled; name mapping allowed |
| D2 | Fuzzy matcher license: `nucleo` is MPL-2.0 (file-level copyleft), not in `deny.toml`'s allow-list | M5/M6 | **Assumed in M5:** our own (`patina-workbench::fuzzy`); revisit for M6's file picker if it is too slow on large trees |
| D3 | Bundled coding font, or system monospace only | M3 | Bundle one OFL font (e.g. JetBrains Mono) as a fallback; the system font stays the default |
| D4 | Language servers are never downloaded automatically, only found on `PATH` or configured | M8 | **Assumed in M8:** yes (follows the network rule) |
| D5 | Default GPU backend on Linux: Vulkan (198 ms to first frame here) or GL (81 ms) | M3/M10 | **Decided:** GL first, Vulkan as the fallback. Revisit in M10 if GL frame times or driver bugs disappoint |

### Risks

- **Widget toolkit scope (M3):** the biggest cost of ADR 0001. Mitigation:
  ADR 0003 first, build widgets only as the workbench needs them, borrow
  layout from `taffy`.
- **Startup budget:** driver-dominated (see `docs/perf.md`). It may need
  GL-first or a CPU first frame. Decide with data in M3.
- **TextMate vs. tree-sitter:** affects Phase 2 compatibility. Settle it in
  ADR 0004 before the highlighting code hardens.
- **Transitive advisories** (zbus stack, quick-xml, ttf-parser): re-check
  at M3 and M10.

## Phase 2: extension compatibility (outline)

- [ ] Protocol v1 between core and host (document sync, provider registration, cancellation)
- [ ] `vscode.*` namespaces: commands, workspace, window, languages providers, diagnostics, status bar, tree views, configuration
- [ ] TextMate grammar support for extension-contributed languages (per ADR 0004)
- [ ] Port MIT modules from microsoft/vscode where cheaper (`extHostTypes`, URI, type converters), with headers and notices
- [ ] Open VSX client: search, install, update (user-initiated only), signature verification
- [ ] Top 30 open extensions tracked in `docs/compat.md`
- [ ] Webview bridge via wry
- [ ] Node runtime packaging (pending maintainer decision)

## Phase 3: breadth (outline)

- [ ] DAP UI, git UI (`gix`), tasks, remote development, settings UI, keybinding compatibility, wider API coverage driven by `docs/compat.md`
