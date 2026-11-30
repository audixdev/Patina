# Handoff: project state for the next session

## Latest session summary (2026-11-30, M10: Phase 1 exit + README)

**M10 is done except the hand-run manual matrix.** All uncommitted, on
top of `cb16c5e` (M9 is committed). fmt, clippy `-D warnings`,
`cargo test --workspace` (`PROPTEST_CASES=4096`, 327 passed) and
`cargo deny check` pass after the changes. No Rust code paths changed
(only a doc comment), so the measured binary is M9's.

### Done
- **Budgets re-measured** on machine A (`docs/perf.md` "M10"), desktop in
  use (load ~4): startup 77 ms p50 with a folder; idle RSS 132 MiB
  (folder) / 141 MiB (3.5k-line file), 0 CPU ticks in 5/5 runs;
  keystroke → GPU done p99 3.8 ms (10k-line Rust); 100 MB page-jump
  scroll p99 7.8–8.1 ms, worst 9.7 ms. **All four budgets met.**
- **VS Code 1.119 re-measured** the same way, same session: startup
  median 1.39 s (0.95–1.69 s), PSS 837–870 MiB over 12 processes, ~10 s
  of CPU to start, 0.02–0.47 s CPU per idle 10 s, 638 MB package.
  VSCodium not measured (not installed; would need a download).
- **README rewritten** for the end of Phase 1: "Why switch" table with
  ratios (startup ~18×, memory ~10–12×, CPU to start ~50×, size ~19×),
  what that means day to day, privacy/licensing/migration points, "What
  works today", an updated comparison table (incl. where VS Code is
  ahead), full numbers with caveats, roadmap with M1–M10 ticked, new CLI
  options and layout.
- **D5 re-checked:** GL 77 ms vs Vulkan 171 ms vs XWayland-GL 91 ms. With
  NVIDIA PRIME offload, GL did not come up and Patina fell back to Vulkan
  on the RTX 3050 Ti (309 ms). Fallback works; cause not investigated.
- **License bundle:** `scripts/third-party-licenses.py` (no new deps;
  `cargo metadata` + each crate's own license files, else the standard
  MIT/Apache text with the crate's authors; appends
  `THIRD_PARTY_NOTICES`). 275 crates, all with text. `--check` mode.
- **CI:** new `benches` job (all 6 criterion benches, `--quick`; `main`
  baseline saved on push, PRs compared; informational) and `licenses`
  job (check + upload bundle). Not run on GitHub yet.
- **Advisory ignores** re-checked: all six still match, even after a
  trial `cargo update` to accesskit_winit 0.34.2 / zbus 5.19 (reverted;
  `deny.toml` comment updated).
- **Spikes retired:** `spikes/ui-spike` and `spikes/gpui-hello` deleted
  (workspace members, `Cargo.lock`, CLAUDE.md, `quad.rs` comment updated).

### Assumptions made
- Phase 1 counts as done for the README ("Phase 1 is done", with the
  hand-run matrix noted as still being recorded), as you said.
- VS Code comparison uses PSS summed over the process tree as the
  headline memory number, `--prof-append-timers` for its startup (as in
  M3), and the same throwaway, quiet profile.
- Ratios in the README are rounded from the medians in `docs/perf.md`.
- The license bundle covers the Rust crates linked into `patina` for
  x86_64 Linux; Node and extension-host code arrive in Phase 2.
- CI bench regressions are reported, never fatal.

### Questions for you
1. Read the README's "Why switch" section; it is now marketing-facing.
   OK to lead with the ratio column, or prefer raw numbers only?
2. Manual matrix (`docs/manual-tests.md`): every row is still "not run"
   (IME, Orca, X11 clipboard, HiDPI, terminal apps). This is the only
   M10 item left.
3. Install VSCodium for a measured comparison (needs a download)?
4. NVIDIA offload: GL fails, Vulkan fallback costs 309 ms. Worth a look
   in Phase 2, or fine as is?
5. Still open from M9: chords in the terminal, Ctrl+P/E/B in the
   terminal; from M8/M7: icons for Problems/completion kinds, VS Code
   built-in themes import, optional grammars.

### Suggested commit split
1. `Retire the Phase 0 UI and GPUI spikes`: `spikes/ui-spike`,
   `spikes/gpui-hello`, root `Cargo.toml`, `Cargo.lock`,
   `crates/patina-ui/src/render/quad.rs`, the CLAUDE.md spikes lines.
2. `Third-party license bundle and CI bench/license jobs`:
   `scripts/third-party-licenses.py`, `.github/workflows/ci.yml`,
   `deny.toml` (advisory re-check comment), the CLAUDE.md scripts/commands
   lines.
3. `M10: Phase 1 exit measurements and README`: `README.md`,
   `docs/perf.md`, `docs/roadmap.md`, `docs/handoff.md`.

Independent of each other; CLAUDE.md has hunks for 1 and 2 (or commit it
with 3).

Next: run the manual matrix, then plan Phase 2 (protocol v1, `vscode.*`
shim, Open VSX client) in `docs/roadmap.md`.

---

## Previous session summary (2026-11-30, M9: integrated terminal)

**M9 is implemented and measured in the GUI** (the desktop was unlocked
this time; someone was using it, so some numbers are noisy). All
uncommitted, on top of `bae7820` (M8 is committed). fmt, clippy
`-D warnings`, `cargo test --workspace` (`PROPTEST_CASES=4096`) and
`cargo deny check` pass. The terminal was exercised end to end
headlessly (real `sh` on a PTY through the workbench) and by the GUI
bench; I did not look at it on screen.

### Done
- **`patina-terminal`** (was empty): `Session` (shell on a PTY via
  `alacritty_terminal`'s `tty` + `EventLoop`; coalesced wakeups; exit
  codes; OSC 52 copy; titles; answers OSC 4/10/11 color queries and
  size requests; the PTY is dropped on a join thread), `TerminalView`
  (rows as colored runs split after wide chars, merged backgrounds,
  underline/strike, cursor shapes, bold-as-bright, dim, inverse,
  256/truecolor; keys, IME commits, paste with brackets, mouse selection
  incl. word/line/block and Shift-extend, primary selection, X10/SGR
  mouse reporting, alternate scroll, focus reporting, wheel scrollback,
  thin scrollbar, Ctrl+hover/click links, exit note), `input` (xterm key
  encodings incl. DECCKM and modifier parameters, Ctrl on non-Latin
  layouts via the physical key), `links` (URLs and `path:line:col`,
  `path(line,col)`). Criterion bench `emulate`.
- **Theme:** `Theme::terminal` (`TerminalColors`: 16 ANSI, fg, bg,
  selection, cursor). Own Verdigris palettes (AA-tested); VS Code import
  maps `terminal.*` keys.
- **Workbench** (`shell/terminal.rs`): Terminal panel view with a tab bar,
  terminals spawned when the view is shown, `workbench.action.terminal.*`
  commands (toggle Ctrl+`, new Ctrl+Shift+`, focus, kill, kill all,
  focus next/previous, copy Ctrl+Shift+C, paste Ctrl+Shift+V, select all,
  clear, scroll line/page/top/bottom, run selected text, send sequence),
  `terminalFocus` / `terminalTextSelected` / `terminalIsOpen` /
  `terminalCount` contexts, keys to the shell unless the command skips
  it, links open files at line:col (relative to the shell's current
  directory via `/proc`, then the workspace) or the browser. Settings:
  `terminal.integrated.{profiles,defaultProfile,env}.<os>`, `cwd`,
  `scrollback`, `fontSize`, `commandsToSkipShell`,
  `sendKeybindingsToShell`, `allowChords`.
- **Startup fix:** `FontInit` also warms bold monospace (a bold shell
  prompt cost the first frame ~9 ms).
- **Bench:** `patina --bench-terminal-scroll N`. **Script:**
  `scripts/measure-idle.sh`.
- **Test fixes:** the workbench test pump now waits for every folder
  being read, not only the root (`explorer_expands_and_opens` was racy
  under load — exposed by the terminal tests, not caused by them);
  `search_ranks_and_remembers` accepts the top 3 for `tsb` ("Terminal:
  Scroll to Bottom" is a fair acronym match).
- Docs: `docs/perf.md` "M9", roadmap M9, manual-test rows "Integrated
  terminal (M9)", design notes "Integrated terminal (M9)", CLAUDE.md
  (pitfall, commands, scripts).

### Measurements (machine A; `docs/perf.md` "M9")
- Keystroke → GPU done, 10k-line Rust file: p99 **3.3–3.6 ms** without
  LSP, **5.5–5.8 ms with rust-analyzer** (met for our share; the first
  end-to-end confirmation since M6, so M7 and M8 are covered too).
- Startup: 112 ms p50 with a panel, 115 ms with a terminal spawned before
  the first frame (interleaved, n=20; met). Today's baseline is slower
  than M6's 84 ms on the same machine (load from the desktop session;
  Mesa 26.1.8) — worth re-checking on a quiet machine in M10.
- Idle: RSS 132 MiB without, 134 MiB with a terminal (met); 0 CPU ticks
  in 10 s with and without a terminal (one run with the pointer moving
  over the window gave 3 ticks, all from input).
- Paging a full terminal screen per frame: 2.8 ms p50 / 6.3 ms p99 to
  GPU done. Parsing SGR-heavy output 25 MiB/s; building a 200×50 screen
  235 µs.

### Assumptions made (proposed defaults taken)
- **No `portable-pty`:** `alacritty_terminal` already contains the PTY
  (`tty`, with `rustix-openpty`, `signal-hook`; all MIT/Apache) and its
  I/O loop; adding `portable-pty` would only duplicate it. Roadmap text
  updated. `cargo deny` passes (no new duplicate-version warnings beyond
  the existing ones).
- A shell that exits with 0 (or a signal) closes its terminal; a non-zero
  exit keeps the output with a note until a key. Killing the last
  terminal hides the panel.
- Keys in a focused terminal go to the shell unless their command is in
  a skip list modelled on VS Code's (palette, Quick Open, panel/side bar
  toggles, focus groups, settings, quit, all `workbench.action.terminal.*`).
  This keeps VS Code's behaviour that Ctrl+P / Ctrl+E / Ctrl+B open Quick
  Open / toggle the side bar inside the terminal.
- **Chords are off inside a terminal** (`terminal.integrated.allowChords`
  defaults to false here; VS Code's default is true) so Ctrl+K reaches
  the shell (kill-line).
- `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=patina`.
  Scrollback default 1000 (VS Code's). Bold text in bright colors for the
  first 8 colors (VS Code's default). No cursor blinking, no bell.
- OSC 52: applications may write the clipboard, never read it.
- Ctrl+click on a URL runs `xdg-open` (user-initiated; no network from
  Patina itself).
- On Linux, a finished mouse selection goes to the primary selection;
  middle click pastes it (as the editor does).
- Terminals are not restored after a restart (the layout still remembers
  that the Terminal view was open, and a fresh shell starts there).
- The shell spawns synchronously on the UI thread (1.2–2.3 ms); not moved
  to a thread.

### Questions for you
1. Please look at the terminal (rows "Integrated terminal (M9)" in
   `docs/manual-tests.md`), especially colors in both themes, `htop` /
   `vim`, IME, and the keys that should reach the shell. M4–M8 manual
   rows are still open too.
2. Chords off in the terminal (Ctrl+K to the shell): keep, or follow VS
   Code (on)?
3. Ctrl+P / Ctrl+E / Ctrl+B are taken by the workbench in the terminal
   (as in VS Code), which costs bash/emacs users history and cursor keys.
   Keep VS Code's behaviour, or send them to the shell by default?
4. Still open from M8/M7: icons for Problems/completion kinds,
   `workspace/applyEdit` timing, VS Code built-in themes import,
   optional grammars.

### Suggested commit split
1. `patina-theme: terminal ANSI palettes and VS Code terminal colors`:
   `crates/patina-theme/`.
2. `patina-ui: warm bold monospace on the font thread`:
   `crates/patina-ui/src/text.rs`.
3. `patina-terminal: PTY sessions, emulation, terminal view, links`:
   `crates/patina-terminal/`, root `Cargo.toml`, `Cargo.lock`.
4. `Integrated terminal in the workbench (M9)`: `crates/patina-workbench/`,
   `crates/patina-app/`, `scripts/measure-idle.sh`, `CLAUDE.md`, `docs/`.
   (The test-harness fix in `shell_tests.rs`/`explorer.rs` could be its
   own commit, `patina-workbench: test pump waits for every folder load`,
   but it shares `shell_tests.rs` with the terminal tests.)

Commit 3 needs 1; 4 needs 3. Each builds in this order.

Next: the M9 manual rows, then M10 (hardening and the exit review).

---

## Previous session summary (2026-11-29, M8: language servers)

**M8 is implemented; GUI benches and manual checks were not run** (the
desktop session was locked: `patina --bench-type` got no frames). All
uncommitted, on top of `54491d9` (M7 is committed). fmt, clippy
`-D warnings`, `cargo test --workspace` (all pass; `PROPTEST_CASES=4096`)
and `cargo deny check` pass. Checked against the real rust-analyzer
through the client (`lsp-probe`) and through the workbench headlessly
(`lsp_keystroke_cost`); the UI was not looked at.

### Done
- **`patina-lsp`** (was empty): `client` (process + reader + stderr
  threads, one protocol thread per server that owns the synced texts;
  lifecycle, shutdown/exit/kill, crash reports with the stderr tail,
  queued commands until `initialize` returns, `$/cancelRequest`,
  `$/progress`, server requests: configuration, workspaceFolders,
  progress create, registrations, showMessageRequest; `applyEdit`
  answered "not applied"); `sync` (buffer byte edits → disjoint changed
  regions → incremental `didChange`, property-tested by replaying them
  server-side); `position` (UTF-8/16/32, LSP line breaks vs ropey's
  extra ones); `config` (built-in servers, `patina.lsp.servers`
  overrides, `PATH` lookup, project roots, `workspace/configuration`
  from flat VS Code-style settings); `convert` (completion, hover with
  Markdown flattened, definition/links, document symbols, diagnostics);
  `snippet` (tab stops, placeholders, choices, escapes); `uri`. Example
  `lsp-probe` (timings against a real server). `lsp-types` 0.97 (MIT;
  pulls `fluent-uri` MIT/Apache-2.0 and a second `bitflags` 1.x, a
  `multiple-versions` warning only).
- **`patina-rpc`**: string and null request ids (`Id`),
  `read_message_lenient` (skips malformed bodies and junk header lines),
  `write_body`.
- **Toolkit**: non-modal popups (`Popup::non_modal`,
  `Widget::pointer_transparent`), `Anchor::Line`, `ActionKind::
  PointerRested` / `HoverEnded`, `VirtualList::style_mut`.
- **Editor**: diagnostic markers drawn as squiggles, moved through edits
  (`set_markers`, binary-searched per frame), tracked ranges (snippet
  stops), the language client's edit log (`track_edits` /
  `take_sync_edits`), `caret_rect`, pointer-rest hover detection
  (`hover_delay`), `line_height` / `char_width`.
- **Workbench** (`shell/lsp.rs`): servers start lazily per (server,
  project root) when a document of their language opens; a reconcile
  pass keeps open/close/language/rename in sync (split copies: the first
  view of a path is synced, all show its diagnostics); Problems panel,
  status bar counts and server progress, F8/Shift+F8/Alt+F8; completion
  (quick suggestions, trigger characters, Ctrl+Space, local filtering,
  incomplete lists, snippets with Tab/Escape, resolve + auto-import
  edits), hover (pointer and Ctrl+K Ctrl+I, with diagnostics), F12, Go to
  Symbol (Ctrl+Shift+O), Output panel, `Language Servers: Restart` /
  `Show Output`, crash restarts (stop after 5 in 3 minutes), missing
  servers reported once. Settings: `patina.lsp.enabled`,
  `patina.lsp.servers`, `editor.hover.enabled`/`delay`,
  `editor.suggestOnTriggerCharacters`, `editor.suggest.insertMode`,
  `editor.acceptSuggestionOnEnter`, `editor.quickSuggestions` (read, VS
  Code's object or a bool). `--no-lsp` / `ShellConfig::no_lsp`.
- **Fixed an M7 bug** found while measuring: the syntax worker cancelled
  the first full parse for every newer edit, so typing quickly right
  after opening a big file kept it uncolored indefinitely
  (`worker.rs`; regression test fails without the fix).
- Tests: client against an in-process fake server (sync with non-ASCII
  edits in three encodings, requests, cancel, shutdown, crash, missing
  program); workbench end to end with a fake server process (the test
  binary re-runs itself as the server): diagnostics, Problems, status,
  completion + snippet + resolve import, hover, definition, symbols,
  restart; editor markers/sync log/pointer rest.
- Docs: `docs/perf.md` "M8", roadmap M8, manual-test rows "Language
  servers (M8)", design notes "Language features (M8)", CLAUDE.md
  (pitfall, commands).

### Measurements (machine A, headless; `docs/perf.md` "M8")
- UI thread per keystroke with rust-analyzer: p50 0.033 → 0.035 ms (sync
  + request); paint unchanged apart from rust-analyzer using other cores.
- 10,229-item completion reply: 3.7 ms worst case on the UI thread (was
  7.4 ms before capping rows at 500); filtering 0.14 ms p50.
- rust-analyzer: initialize 25 ms; warm hover 59 ms, completion 128 ms,
  definition 3 ms, symbols 20 ms.
- **Not measured:** keystroke → GPU p99 with LSP, startup, idle with a
  server running. The keystroke budget is not re-confirmed end to end
  for M7 or M8.

### Assumptions made (proposed defaults taken)
- D4 as proposed: never download servers; built-in list of common
  open-source servers found on `PATH` (none bundled).
- One server process per (server name, project root); the root is the
  open folder when the file is inside it, else the nearest ancestor with
  a root marker (`Cargo.toml`, `go.mod`, …), else the file's folder.
- UTF-8 positions preferred, UTF-16 fallback. Documents over 32 MB are
  not sent to servers. Untitled documents are not sent.
- `workspace/configuration` answers from settings.json keys with the
  section prefix (`"rust-analyzer.check.command": "clippy"`) merged
  with `patina.lsp.servers.<name>.settings`.
- Command IDs follow VS Code (`editor.action.triggerSuggest`,
  `acceptSelectedSuggestion`, `editor.action.revealDefinition`,
  `editor.action.marker.nextInFiles`, `workbench.action.gotoSymbol`, …);
  `editor.action.hideHover` and `leaveSnippet` are used for Escape
  (I was not sure of VS Code's exact IDs for hiding a hover); our own:
  `patina.lsp.restart`, `patina.lsp.showOutput`.
- Completion: insert mode by default; the list keeps the best 500
  matches; resolve runs for the selected item and again after accepting
  one that was not resolved (auto-imports land a moment later).
- Hovers end when the pointer leaves the hovered word (no "sticky"
  hover you can move into yet). Hints are not drawn.
- No icons for severities or completion kinds (Lucide has candidates;
  not added without checking the set).
- Crash policy: restart, but not after 5 crashes in 3 minutes (as VS
  Code's client).
- On quit, servers get `shutdown`/`exit` without waiting (a busy server
  is killed by its own EOF handling or our thread's kill timer only if
  the process lives long enough).

### Questions for you
1. Please run the M8 rows of `docs/manual-tests.md` and the GUI benches
   (`--bench-type 1000` on a 10k-line file in a Cargo project, with and
   without `--no-lsp`; startup; idle) — none could run this session.
   Still open: M4–M7 manual rows and the M7 GUI benches.
2. `assets/brand/`, `docs/brand.md` and the `brand/` line in CLAUDE.md
   appeared during this session and are not mine; I left them as they
   are (not in the commit split below).
3. Icons: add Lucide `circle-x`, `triangle-alert`, `info` (Problems,
   hover) and pick glyphs for completion kinds?
4. Should `workspace/applyEdit` (needed by code actions/rename, not in
   M8) be implemented before M9, or with Phase 2?
5. Still open from M7: VS Code built-in themes import, optional
   grammars for binary size.

### Suggested commit split
1. `patina-rpc: string and null request ids, lenient reader`:
   `crates/patina-rpc/`, `crates/patina-exthost/src/lib.rs`.
2. `patina-syntax: never cancel a first parse`: `crates/patina-syntax/`.
3. `patina-lsp: client, incremental sync, positions, server config,
   snippets`: `crates/patina-lsp/`, root `Cargo.toml`, `Cargo.lock`.
4. `patina-ui: non-modal popups, line anchors, pointer-rest actions`:
   `crates/patina-ui/`.
5. `patina-editor: diagnostic markers, sync edit log, hover detection`:
   `crates/patina-editor/`.
6. `Language servers in the workbench (M8)`: `crates/patina-workbench/`,
   `crates/patina-app/`, `CLAUDE.md` (my hunks), `docs/` (except
   `docs/brand.md`).

(Commits 5 and 6 need 4; 6 needs 3. Each builds in this order.)

Next: the manual rows and GUI benches above, then M9 (terminal).

---

## Earlier session summary (2026-11-29, M7: syntax and themes)

**M7 is implemented (ADR 0004 accepted); the GUI benches
and manual checks were not run.** All uncommitted, on top of `74bf467`
(M6 is committed). fmt, clippy `-D warnings`, `cargo test --workspace`
(all pass; `patina-text` at `PROPTEST_CASES=4096`) and `cargo deny check`
pass. Midway through the session the desktop was in use, so after two
early screenshots (Rust and Markdown highlighting in the real window,
both fine) **no windows were opened**: no `--bench-type`, no startup or
idle runs. Everything after that was measured headless.

### Done
- **ADR 0004** (`docs/adr/0004-highlighting.md`, accepted): tree-sitter
  core, statically linked grammars, TextMate scopes as the common token
  language (themes, Phase 2 TextMate grammars, LSP semantic tokens),
  worker-thread parsing; runtime grammar loading deferred to Phase 2.
- **`patina-syntax`** (was empty): language registry (`languages.rs`: VS
  Code IDs, extensions, file names, `#!`, `files.associations` globs,
  comment tokens, root scopes); 12 bundled grammars from crates.io (Rust,
  TOML, JSON/JSONC, Markdown + inline, JS/JSX, TS/TSX, Python, C, Go,
  YAML, bash; all MIT, their own queries); capture → TextMate scope table
  (`highlights.rs`); the worker (`worker.rs`: merged jobs, cancellation,
  incremental reparse, injections with reuse and changed-range queries);
  `Syntax` (UI side: edits trees at once, adopts parses, queries visible
  lines). Benches in `benches/highlight.rs`.
- **`patina-theme`**: `tokens.rs` (`TokenTheme`: VS Code selector matching
  and precedence, font styles; `SemanticTheme`: `semanticTokenColors`
  plus VS Code's standard fallbacks, ready for M8); `vscode.rs` (theme
  import: `colors` mapped via `COLOR_KEYS` with Verdigris fallbacks,
  `tokenColors`, `semanticHighlighting`, `semanticTokenColors`,
  `include`, `flatten`); Verdigris syntax palettes (dark and light, AA
  tested). `Theme::name` is now a `String`; `Theme::syntax` is an `Arc`.
- **`patina-text`**: `TextEdits` / `TextEdit` / `BytePoint` (byte edits in
  tree-sitter's shape) next to the line-edit log.
- **`patina-ui`**: colored text runs (`TextSpan`, `Scene::rich_text`, a
  rich-line cache in `TextSystem`; bold via weight +300, italic);
  the shaping worker also shapes colored rows ahead
  (`TextMeasure::prefetch_rich`).
  Shaping bench in `benches/shaping.rs`.
- **`patina-editor`**: `EditorView::set_language` / `language` /
  `syntax` / `poll_syntax` / `wait_syntax`; edits go to the syntax in
  `prepare`; paint maps highlight spans onto display rows (tabs, wraps,
  IME pre-edit) and caches resolved styles per theme.
- **Workbench**: language per document (detected after load, kept on
  rename/Save As, `files.associations` re-applied on settings reload),
  `ShellMsg::Syntax` wake-ups, status bar language, `editorLangId` /
  `resourceLangId`, Change Language Mode (Ctrl+K M, with Auto Detect);
  `themes.rs`: themes in `<config>/themes/*.json`, the picker lists them,
  `workbench.colorTheme` resolves imported themes by name (cached),
  `Preferences: Import Color Themes from VS Code` (copies themes
  contributed by extensions in `~/.vscode-oss/extensions` and
  `~/.vscode/extensions`, includes merged). The comment-prefix table
  moved into the language registry.
- Docs: ADR 0004, `docs/perf.md` "M7", roadmap M7, design notes (syntax
  palette, theme import mapping), manual-test rows "Syntax and themes
  (M7)", CLAUDE.md (ADR list, syntax pitfall, bench commands, themes
  folder).

### Measurements (machine A, headless, `docs/perf.md` "M7")
- UI thread per keystroke, 12k-line Rust file: **0.19 ms** (tree edits +
  highlight query for 60 lines). Scrolling to a new page: 0.16 ms query.
- Worker: incremental reparse **0.35 ms** after one keystroke (was
  21–30 ms before reusing injections and querying only changed ranges);
  full parse on open 110 ms; query compilation 6–26 ms per language on
  first use.
- Shaping one 70-char line: 150 µs plain, 177 µs with 12 colored spans.
  Rows ahead are now shaped *with their colors* on the shaping worker
  (`prefetch_rich`), so scrolling keeps M4's prefetching.
- Stripped binary 29.6 MiB; grammars ~7.6 MiB of it (estimate from rlib
  sizes).
- **Not re-measured:** keystroke → GPU p99, startup, idle RSS/CPU with
  highlighting on. The budgets are not re-confirmed for M7. Commands:
  `scripts/bench-startup.sh -n 20 -- target/release/patina
  --startup-report $PWD/crates/patina-workbench/src/shell.rs` and
  `target/release/patina --bench-type 1000 <10k-line .rs file>`.

### Assumptions made (proposed defaults taken)
- ADR 0004 as written (option 3). Grammars statically linked; nothing
  vendored, so nothing added to `THIRD_PARTY_NOTICES` (the crates are
  covered by `cargo deny` and the M10 license bundle).
- Bundled set is exactly the roadmap's list; JSONC uses the JSON grammar
  (it accepts comments). No HTML/CSS grammar: their injections (and
  regex/jsdoc) are skipped.
- Same-node precedence: the later query pattern wins, inner nodes over
  outer (tree-sitter-highlight's and Neovim's behaviour). Injections
  exclude only *named* children (Neovim's rule; Markdown needs it).
- Limits: no parsing above 10 MB; no highlighting when the visible lines
  span > 1 MB; injections ≤ 3 deep, ≤ 4,000 per document; > 64 edits in
  one batch → plain text until the reparse (multi-cursor typing).
- Imported themes change colors only (Patina's spacing, radii, fonts and
  icons stay). Missing VS Code keys fall back to Verdigris of the same
  kind. Semantic highlighting is off unless the theme sets
  `semanticHighlighting: true` (VS Code's default for themes).
- Theme files live in `<config>/themes/`; the import writes one
  standalone file per theme (`<label-slug>.json`), replacing earlier
  copies. Unknown `workbench.colorTheme` names still fall back to dark or
  light Verdigris by name (no error), so imported VS Code settings work.
- Verdigris syntax colors: AA on the editor background and current line,
  3:1 on the selection (the test's threshold for the selection is lower
  than for text; flag if you want AA there too).
- JSON gets `//` as its line comment (as VS Code's JSON configuration).
- Highlights are queried for the visible rows plus one page ahead (for
  prefetching colored rows): 0.16 ms more per keystroke on a cache miss
  than querying only the visible rows (estimate from `screen_query`).

### Questions for you
1. ~~Sign off ADR 0004~~: accepted 2026-11-29.
2. VS Code's **built-in themes** (Default Dark Modern, etc.) ship inside
   the VS Code/VSCodium app (`resources/app/extensions/theme-*`), not in
   the user's extensions folder, so the import does not see them. They
   are MIT (microsoft/vscode). Import them from the app folder too when
   found? (We would not bundle them.)
3. Binary size: grammars add ~7.6 MiB (TypeScript/TSX alone 2.7 MiB).
   Acceptable, or should rarely used grammars become optional features
   (or wait for runtime loading)?
4. Please run the M7 GUI benches and the "Syntax and themes (M7)" rows
   of `docs/manual-tests.md`; also still open: M4–M6 manual rows.
5. Still open from M6: Lucide icons for the find bar, conflicts on save
   for externally changed files, Quick Open on a worker.

### Suggested commit split
1. `patina-text: byte edit log for syntax trees`: `crates/patina-text/`.
2. `patina-theme: token colors, semantic token rules, VS Code theme
   import, Verdigris syntax palettes`: `crates/patina-theme/`.
3. `patina-ui: colored text runs`: `crates/patina-ui/` (incl.
   `benches/shaping.rs`).
4. `patina-syntax: languages, tree-sitter grammars, worker, highlights;
   ADR 0004`: `crates/patina-syntax/`, `docs/adr/0004-highlighting.md`,
   `Cargo.toml`, `Cargo.lock`.
5. `Syntax highlighting and color themes in the editor and workbench
   (M7)`: `crates/patina-editor/`, `crates/patina-workbench/`,
   `CLAUDE.md`, the rest of `docs/`.

(Order 1 → 5. `Cargo.lock` changes for both commit 2 (`patina-theme`
now uses `jsonc-parser`/`serde_json`) and commit 4 (tree-sitter); put
`Cargo.lock` and the root `Cargo.toml` in commit 2 if every commit must
build on its own, otherwise in 4.)

Next: the GUI measurements and manual rows above, then M8 (LSP; the
semantic token theme side is ready).

---

## Earlier session summary (2026-11-29, M6: workspace)


**M6 is implemented; the manual checks are not run.** All uncommitted, on
top of `090205d` (M5 is committed). fmt, clippy `-D warnings`,
`cargo test --workspace` (238 tests, `PROPTEST_CASES=4096`) and
`cargo deny check` pass. The real window was checked by screenshots
(find bar, match highlights, Search view, dimmed `target/`), not by hand.

### Done
- **`patina-workspace`** (was empty): `ignores` (`.gitignore`/`.ignore`/
  global excludes per listing, VS Code's default excludes), `files`
  (parallel walk with globs), `fuzzy` (moved here from the workbench, now
  with a reusable `Scorer`), `quick_open` (100k-path matcher: char-bag
  prefilter, banded ASCII scorer, narrowing), `search` (ripgrep's
  `grep-searcher`/`grep-regex`, streaming, cancel, result cap; replace in
  files keeping encodings), `watch` (`notify`, non-recursive, debounced),
  `fileops` (create, rename, freedesktop trash, delete). Benchmark in
  `benches/workspace.rs`.
- **`patina-text::find`**: literal/regex, case, whole word, all matches
  (capped at 19,999), next/previous with wrap, `$1` replacements; searched
  in 64 KB blocks with a per-line fallback (property-tested). `Editor`:
  `add_next_occurrence` (Ctrl+D), `move_to_next_occurrence`,
  `select_all_occurrences`, `select_ranges`, `edit`.
- **Workbench** (`crates/patina-workbench/src/shell/`):
  - `find_bar.rs`: find/replace bar docked per editor group, VS Code keys
    and command IDs, highlights + "k of n", `editor.actions.findWithArgs`.
  - `quick_open.rs`: Ctrl+P / Ctrl+E (fresh walk per open, recent files,
    `file:line:col`), Ctrl+G go to line.
  - `search_view.rs`: Search side bar view (Ctrl+Shift+F / Ctrl+Shift+H),
    include/exclude, toggles, streamed results tree, Replace All with a
    prompt; `workbench.action.findInFiles` with VS Code's arguments.
  - `files.rs`: explorer context menu, New File/Folder, Rename (open
    editors follow), Delete (trash or permanent, with prompts), Copy
    (Relative) Path, Reveal Active File, Refresh; the watcher (tree
    updates, reloading clean open files, skipping our own saves by mtime).
  - Settings: `files.exclude`, `search.exclude`, `search.useIgnoreFiles`,
    `explorer.excludeGitIgnore`, `editor.find.seedSearchStringFromSelection`.
- **Toolkit**: `Button` toggle/short/compact, `TreeModel::{muted,
  highlights, detail}`, `ActionKind::{ContextMenu, Timer}`,
  `Ui::request_action_timer`, `Ui::update_paint`, `TextInput::select_all`;
  editor find highlights (`EditorView::set_find_matches`); theme tokens
  `find_match` / `find_match_current` (AA-tested).
- `patina --command 'ID [JSON]'` (runs commands after startup; used for
  screenshots and the find-bar keystroke bench).
- Docs: `docs/perf.md` "M6", roadmap M6, manual-test rows "Workspace
  (M6)", design notes (find bar, search view), CLAUDE.md (pitfalls,
  bench commands).

### Measurements (machine A, `docs/perf.md` "M6")
- Startup with a folder (watcher on) 84 ms p50: met. Idle 0 CPU ticks,
  RSS 127 MiB: met.
- Keystroke → GPU done p99: 2.5–2.6 ms baseline, 3.4 ms with the find bar
  open, 6.0 ms with 10,000 matches in a 10k-line file: met for our share.
- Find in 100 MB: 21 ms without a match (was 198 ms per line).
- Quick Open over 100k paths: 7–15 ms per query (was 31–44 ms).
- 40k-file tree: walk 27 ms, search `fn main` 92 ms (worker threads).

### Assumptions made (proposed defaults taken)
- Watching is non-recursive (root, expanded folders, folders of open
  files); Quick Open walks the folder on every Ctrl+P instead of keeping a
  recursive watch. Clean open files reload silently on external changes;
  modified ones are left alone (no conflict prompt yet).
- Explorer shows git-ignored entries dimmed (VS Code's default), not
  hidden; `.gitignore` applies even outside a git repository
  (`require_git(false)`).
- Find bar: one per editor group, docked under the tabs (not floating);
  query and toggles shared by all groups; text toggles `Aa`/`ab`/`.*` and
  ↑/↓ instead of icons (Lucide icons need a download; follow-up). Ctrl+F
  on a caret selects the word under it (so Enter goes to the next one).
- Match highlights update on every edit (no debounce); within budget.
- Delete uses the freedesktop home trash; across file systems (and on
  macOS/Windows) it offers permanent deletion instead. `DeletionDate` is
  written in UTC (no time zone crate).
- Search Replace All edits open files in their buffers (unsaved, undoable)
  and other files on disk; non-UTF-8-lossy files are skipped with an error.
- Search-on-type debounce 300 ms (VS Code's default); Enter searches at
  once.
- `--command` is a permanent, documented CLI flag (not a test-only hook).

### Questions for you
1. Icons: OK to add Lucide `arrow-up`, `arrow-down`, `case-sensitive`,
   `whole-word`, `regex`, `replace`, `replace-all` (ISC, from
   `lucide-static`) for the find bar and search view?
2. External changes to a file with unsaved edits: VS Code shows a
   conflict on save. Want that now (M6 follow-up) or with M10?
3. Quick Open runs on the UI thread (7–15 ms at 100k files). Move it to a
   worker now, or wait for a real repository where it matters?
4. Still open from M4/M5: manual rows (IME, clipboard, workbench, and now
   workspace), shared documents across groups, `.vscode/` vs `.patina/`.

### Suggested commit split
1. `patina-text: find and replace, next-occurrence selection`:
   `crates/patina-text/` (`src/find.rs`, `benches/find.rs`, `editor.rs`,
   `lib.rs`, `tests.rs`, `Cargo.toml`).
2. `patina-workspace: ignore rules, walking, Quick Open matcher, search,
   watching, file operations`: `crates/patina-workspace/`, the
   `crates/patina-workbench/src/fuzzy.rs` deletion, `Cargo.toml`,
   `Cargo.lock`.
3. `patina-theme, patina-ui, patina-editor: find highlights, toggle
   buttons, tree marks, context menus, app timers`:
   `crates/patina-theme/`, `crates/patina-ui/`, `crates/patina-editor/`.
4. `Workspace in the workbench: find bar, Quick Open, search view,
   explorer file operations (M6)`: `crates/patina-workbench/`,
   `crates/patina-app/`, `CLAUDE.md`, `docs/`.

(Commit 4 depends on 1–3; commit 2 depends on 1 for `patina_text::find`.)

Next: the manual rows in `docs/manual-tests.md` (M4–M6), then M7 (write
ADR 0004 on highlighting first).

---

## Previous session summary (2026-11-29, M5: workbench shell)

**M5 is implemented; the manual checks are not run.** All uncommitted
(on top of `818aea0`). fmt, clippy `-D warnings`, `cargo test --workspace`
(204 tests, `PROPTEST_CASES=4096`) and `cargo deny check` pass.

### Done
- **Workbench** (`crates/patina-workbench`, replaces the preview shell):
  activity bar, side bar with a lazy explorer tree (folders read off the
  UI thread, VS Code's default `files.exclude`), editor groups side by
  side with tabs (Split Editor, Ctrl+1/2/3, focus/move between groups,
  drag tabs within and between groups, dirty dots, middle-click close),
  bottom panel (Problems/Output/Terminal placeholders), status bar
  (Ln/Col, indentation, encoding, EOL, messages and chord hints), window
  title. Save (background thread), Save All, Save As (path typed in the
  palette), New Untitled, Revert, unsaved-changes prompts on close and
  quit. Layout and open files restored per workspace.
- **Commands:** registry with VS Code IDs; command palette (Ctrl+Shift+P,
  F1) with our own fuzzy matcher (D2), recently used, keybinding hints and
  highlighted matches; also a theme picker (Ctrl+K Ctrl+T), the VS Code
  import and Save As.
- **Keybindings:** VS Code notation and chords, a full `when`-clause
  parser/evaluator, context keys, VS Code's resolution order, user
  `keybindings.json` with `-command` removal, the Linux default keymap.
  Physical keys are matched (`ctrl+shift+/` works on any layout).
- **Settings:** `settings.json` (user) and `.vscode/settings.json`
  (workspace), JSONC via `jsonc-parser` (MIT), a schema for the settings
  Patina applies (theme, font size/line height, tab size, insert spaces,
  word wrap, selection clipboard, status/activity bar, EOL, palette
  history); reload when saved in Patina; `Preferences: Import VS Code
  Settings and Keybindings` (VSCodium, Code - OSS, Code). `PATINA_THEME`
  is gone.
- **Toolkit** (`patina-ui`): `Split` (grid tracks + sashes), `TabBar`,
  `Popup` + `Menu`, tooltips, `Tree`, wrapping labels, Tab scrolls the
  focused widget into view, horizontal `ScrollView`, scrollbar dragging
  (also in the editor). Plumbing: `App::key` / `close_requested` /
  `exiting`, `Ui::post` + `Event::Command`, `Ui::focus_later`, widget
  timers, `Ui::set_hidden`, floating stacking levels, `wants_restyle`,
  `ActionKind::Focused`, `KeyEvent::physical`, window title / exit
  requests. Clipping widgets now clip their own painting too (the editor
  drew rows over the panel).
- Docs: `docs/perf.md` "M5", roadmap M5, manual-test rows for the
  workbench, design notes, CLAUDE.md (key routing, file locations),
  README, `--help`.

### Measurements (machine A, GL, `docs/perf.md` "M5")
- Startup 89–95 ms p50 (M4: 80 ms): met. The extra ~10 ms is the first
  frame's glyph/icon work for a fuller window (paint itself 0.1 ms).
- Keystroke → GPU done p99 2.7–3.0 ms, now through the keybinding engine:
  met for our share. 100 MB page-jump scroll p99 7.5–7.8 ms.
- Idle: 0 CPU ticks in 10 s, RSS 131 MiB (19 MB under budget).

### Assumptions made (proposed defaults taken)
- D2: our own fuzzy matcher (no `nucleo`, no new crate).
- Workspace settings live in `.vscode/settings.json` (VS Code's place), so
  repositories that carry one work unchanged.
- Split Editor **copies** the document into the new group; there is no
  shared model yet. Saving one copy reloads clean copies and warns about
  modified ones. Opening a file that is open in another group opens a
  second copy in the active group.
- VS Code import: copy if Patina's file is missing or empty; otherwise
  merge (Patina's values win), keep the old file as `*.json.bak`, and
  write plain JSON (comments of Patina's file only survive in the
  backup). `telemetry.*` keys are dropped.
- The theme picker writes `workbench.colorTheme` into `settings.json` with
  a small text edit (comments kept). Imported VS Code theme names choose
  dark or light Verdigris by name until theme import (M7).
- Explorer: single click opens files (no preview tabs); folders expand on
  click.
- `--bench-*` runs use the default layout, never the saved one.
- Split Editor Down splits to the right (vertical groups come later).

### Questions for you
1. Shared documents across groups: worth doing before M6 (split
   `Editor` into a shared document and per-view selections), or keep the
   copy semantics until Phase 2?
2. Workspace settings: is reading (and writing) `.vscode/settings.json`
   fine, or do you want a `.patina/` directory with `.vscode/` as a
   fallback?
3. Startup went from 80 to ~90 ms p50 with the full window. Fine for now,
   or should M10 pre-rasterise icons on the font thread?
4. Still open from M4: the IME/clipboard manual rows, and profiling the
   keystroke path (now 2.7–3.0 ms p99).

### Suggested commit split
1. `patina-ui: split panes, tabs, popups, menus, tooltips, tree`:
   `crates/patina-ui/`, `assets/icons/lucide/`, `THIRD_PARTY_NOTICES`,
   `Cargo.toml` (taffy `grid`), `Cargo.lock`.
2. `patina-editor: commands by ID, scrollbar dragging, indent setting`:
   `crates/patina-editor/`.
3. `patina-workbench: keybindings, when clauses, commands, settings, import`
   (logic modules): `crates/patina-workbench/src/{keys,when,keybindings,
   commands,fuzzy,settings,import,state,explorer}.rs`,
   `crates/patina-workbench/Cargo.toml`, `Cargo.toml` (`jsonc-parser`,
   `regex`), `Cargo.lock`.
4. `Workbench shell: layout, groups, palette, settings (M5)`:
   `crates/patina-workbench/src/{shell,shell_tests,activity,lib}.rs`,
   `crates/patina-app/`, `CLAUDE.md`, `README.md`, `docs/`.

(Cargo.lock and Cargo.toml changes span 1 and 3; committing them with 1
and 3 together, or all in 4, is simplest.)

Next: the manual rows in `docs/manual-tests.md` (M4 and M5), then M6
(workspace: `.gitignore`, file watching, Ctrl+P, find/replace, search).

---

## Previous session summary (2026-11-28, M4: editor view)

**M4 is implemented; the manual checks are not run.** All uncommitted.
fmt, clippy `-D warnings`, `cargo test --workspace` and `cargo deny check`
pass (see the end of this section for the last run).

### Done
- `patina-editor::EditorView` (new): carets and selections (many carets,
  only visible ones painted), current line, gutter, horizontal scroll,
  soft wrap (Alt+Z, row-wise Up/Down/PageUp/PageDown), tab expansion,
  long-line cut-off at 10,000 chars. Mouse: click/double/triple with
  word/line drag, autoscroll, Shift/Alt/Shift+Alt clicks, Alt+drag,
  middle-drag box selection, gutter line selection, middle-click paste.
  IME pre-edit inline with the candidate window at the primary caret.
  VS Code Linux default keys; every command has its VS Code ID
  (`patina_editor::Command`) for M5's registry.
- Clipboard: `patina_ui::Clipboard` service (`EventCx::clipboard`),
  `SystemClipboard` on `arboard` (opened lazily), `MemoryClipboard` for
  tests. Primary selection on Linux. `TextInput` got Ctrl+C/X/V.
- Text model: `Buffer` logs which lines each edit touched (`LineEdits`;
  property-tested at 4096 cases), `Editor::paste_lines` (VS Code
  whole-line paste), `Editor::column_select_visual`.
- Toolkit: shaping-ahead worker in `TextSystem` (`TextMeasure::prefetch`),
  bench mode (`RunOptions::bench`, `App::ready`, `RunOptions::vsync`),
  `Wheel` events carry modifiers, `A11yAction` carries action data,
  `ActionKind::CaretMoved`, public scrollbar painters, `Rect::center`.
- Theme tokens `line_number`, `line_number_active`, `selection_inactive`
  (dark and light, WCAG AA tested).
- Accessibility design + implementation: a 400-line window that follows
  the caret (module docs of `crates/patina-editor/src/a11y.rs`).
- Preview shell: main area is the editor; files load off the UI thread
  (the opened file, or activate a side bar row); status bar shows
  Ln/Col, selection count, wrap and a modified dot. `patina --wrap`.
- `patina --bench-type N` / `--bench-scroll N`; new `docs/manual-tests.md`.

### Measurements (machine A, GL, `docs/perf.md` "M4")
- Keystroke → GPU done: p99 3.0–3.2 ms (10k lines), 3.7 ms (100 MB).
  Budget met for our share, but **slower than the spike** (1.27 ms);
  not profiled yet.
- 100 MB page-jump scroll: p50 3.4–3.7 ms (5.9 ms without the worker),
  p99 7.3–8.4 ms (7.8 ms without). The worker helps the median, not the
  worst case.
- Startup: 80 ms p50, unchanged.

### Assumptions made (proposed defaults taken)
- D3: no bundled font; system monospace.
- Caret blinking stays off (no wakeups while idle).
- Soft wrap off by default (VS Code default), unavailable above 16 MB.
- Line comment prefix by file extension until languages exist (M7).
- Primary selection offered on mouse selection end, non-repeat Shift
  selections and select-all, capped at 4 M chars.
- Tab inserts in the editor (no tab-focus mode yet), so Tab does not
  leave the editor.
- Accessibility: one run per display row, ≤ 200 chars; lines outside the
  window are not exposed.

### Questions for you
1. Run the IME and clipboard rows of `docs/manual-tests.md` (fcitx5 and
   IBus, Wayland and X11). Nothing was tried by hand this session.
2. Keystroke p99 went from 1.3 ms (spike) to ~3 ms. Profile now, or leave
   it to M10 as planned here?
3. GL on this machine only offers Fifo; benches cannot turn vsync off on
   GL. Acceptable, or should benches force Vulkan for comparability?
4. `tree_magic_mini` (via `wl-clipboard-rs`) is MIT, but has an optional
   GPL-data feature. It is off and deny passes; fine to keep?

### Suggested commit split
1. `patina-text: line-edit log, whole-line paste, visual column select`:
   `crates/patina-text/`.
2. `patina-theme: line number and inactive selection tokens`:
   `crates/patina-theme/`.
3. `patina-ui: clipboard service, shaping-ahead worker, bench mode`:
   `crates/patina-ui/`, `Cargo.toml`, `Cargo.lock`.
4. `patina-editor: editor view with carets, wrap, mouse, IME, a11y`:
   `crates/patina-editor/`.
5. `Open files in the editor; bench options; M4 docs`:
   `crates/patina-workbench/`, `crates/patina-app/`, `CLAUDE.md`,
   `docs/perf.md`, `docs/roadmap.md`, `docs/manual-tests.md`,
   `docs/handoff.md`.

The older sections below describe M1–M3 and are still accurate, except
where the summaries above say otherwise.

---

Updated 2026-11-28, after milestone M3. Read this first, then `CLAUDE.md`
(the rules), then `docs/roadmap.md` (the detailed task list). Update this
file when it goes stale.

## Where we are: M1–M9 are done (M4–M9 manual checks pending), the work left in Phase 1 is M10

| Phase | Scope | Status |
|---|---|---|
| 0: spikes | UI spike, extension host spike, ADRs 0001/0002 | ✅ Done |
| 1: usable editor | A native editor good enough to develop Patina in for a day | **M1–M9 done. Next: M10 (hardening)** |
| 2: extension compatibility | `vscode.*` API, Open VSX installs, top-30 extensions, webviews, TextMate grammars | Not started |
| 3: breadth | DAP UI, git UI, tasks, remote dev, settings UI | Not started |

**Do not redo M1–M3.** Small toolkit pieces that were deliberately moved
out of M3 are listed as checkboxes in M4, M5 and M10 of the roadmap; build
them there, when first needed.

## Read in this order

1. `CLAUDE.md`: goals, architecture, budgets, licensing and process rules.
   **The maintainer makes all commits; agents never commit.**
2. `docs/roadmap.md`: every milestone with checkboxes (source of truth).
3. ADRs in `docs/adr/`: 0001 (UI stack), 0002 (extension host), 0003
   (widget architecture). All accepted.
4. `docs/perf.md`: every measurement, with commands to reproduce.
5. `docs/design-notes.md`: visual identity, themes, icons, open ASKs.

## What exists (M1–M3)

- **`patina` binary** (`crates/patina-app`): CLI, XDG paths with a
  `PATINA_HOME` override, logging. GPU and font discovery start on
  threads at the top of `main()`. `--startup-report` prints timings and
  `startup_ready_epoch_ns` after the first presented frame, then exits.
- **Text model** (`crates/patina-text`, M2): rope buffer, `ChangeSet`
  edits, multicursor `Selections`, undo tree, grapheme/word motions, line
  operations, file I/O with encoding detection and atomic save.
- **UI toolkit** (`crates/patina-ui`, M3, ADR 0003). Knows nothing about
  editing.
  - `Ui`: retained widget tree, taffy flexbox layout, hit testing, events
    that bubble, focus and Tab order, keyboard-only focus ring, pointer
    capture, hover, invalidation and damage tracking, painting into a
    plain `Scene`. GPU-free; unit tests use `MonoMeasure`.
  - Widgets (`widgets/`): `Container`, `Label`, `Button` (optional icon),
    `TextInput` (IME), `ScrollView`, `VirtualList`. They report to the app
    through an action queue (`ui.take_actions()`).
  - `run()`: the winit event loop. Frames only on input, animation or
    `Proxy` messages; idle CPU is zero (measured).
  - GPU (`gpu.rs`): **GL first on Linux, Vulkan as the fallback**
    (decision D5). A fallback backend is remembered in
    `$state/gpu-fallback`; `WGPU_BACKEND` forces one.
  - Renderer (`render/`): SDF quads (rounded corners, borders, clipping),
    glyphon text with a shaped-line cache, layers, Lucide icons rasterised
    by resvg into the glyph atlas (`icons.rs`, assets in
    `assets/icons/lucide/`).
  - AccessKit nodes for every widget (`a11y.rs` + `Widget::accessibility`).
- **Themes** (`crates/patina-theme`): tokens and the Verdigris dark/light
  themes; WCAG AA contrast is a unit test.
- **Workbench** (`crates/patina-workbench`): since M5 the real workbench
  (see the M5 summary at the top); the preview shell and `PATINA_THEME`
  are gone.

## Done in M4: editor view (`crates/patina-editor`) — kept for reference

The roadmap has the full list. In short: an editor widget on `patina-ui`
that renders `patina-text` (multiple carets and selections, current line,
gutter, horizontal scroll, soft wrap), mouse gestures, IME with a manual
test matrix (fcitx5/IBus × Wayland/X11), clipboard (`arboard`; check its
license), background shaping ahead of the scroll direction, and the
editor's full-document accessibility design (moved from M3). Port the
editing loop from `spikes/ui-spike/src/main.rs` (its key handling and
caret/selection painting), and re-measure keystroke-to-pixel and 100 MB
scrolling through the real toolkit; record them in `docs/perf.md`.

After M4: M5 workbench (also the toolkit widgets moved from M3: tabs,
split panes, popup/menu, tooltip, tree), M6 workspace, M7 syntax and
themes (write ADR 0004 first), M8 LSP, M9 terminal, M10 hardening (Orca
check, re-measure all budgets, re-measure against VS Code/VSCodium and
update the README).

## Open decisions (maintainer)

| # | Decision | Needed by | Status |
|---|---|---|---|
| D1 | Icon set | M3 | **Decided:** Lucide, subset bundled; codicon names may map to our glyphs |
| D2 | Fuzzy matcher: `nucleo` is MPL-2.0, which `deny.toml` doesn't allow | M5/M6 | **Assumed in M5:** our own (`patina-workbench::fuzzy`) |
| D3 | Bundle a coding font, or system monospace only | M4 | Assumed in M4: system monospace only; one OFL fallback only when needed |
| D4 | Never auto-download language servers | M8 | **Assumed in M8:** yes (network rule) |
| D5 | Default GPU backend on Linux | M3 | **Decided:** GL first, Vulkan fallback; revisit in M10 |
| — | Node runtime packaging for the extension host | Phase 2 | Open |
| — | Design-note ASKs: `vscode.version`, `env.machineId`, "Patina" name check | Before release | See `docs/design-notes.md` |
| — | Caret blinking (costs two wakeups/s while a text field is focused) | M4 | Open; still off after M4 |

## Uncommitted work at the time of writing

M3 was finished on 2026-11-28 and handed to the maintainer to commit,
with this suggested split:

1. `Add ADR 0003 (widget architecture)`: `docs/adr/0003-*`, ADR lines in
   `CLAUDE.md`.
2. `patina-theme: tokens and Verdigris dark/light themes with WCAG AA tests`:
   `crates/patina-theme/`, `docs/design-notes.md`.
3. `patina-ui: GPU bring-up, renderer, widget tree, widgets, icons,
   AccessKit`: `crates/patina-ui/`, `assets/icons/`, `THIRD_PARTY_NOTICES`,
   `Cargo.toml`, `Cargo.lock`, `deny.toml`.
4. `Open a window from patina: preview shell, GL default, startup report`:
   `crates/patina-workbench/`, `crates/patina-app/`,
   `.github/workflows/ci.yml`, the rest of `CLAUDE.md`, `docs/perf.md`,
   `docs/roadmap.md`, `docs/handoff.md`, `README.md`.

If `git status` is clean when you read this, it has been committed.

Not verified by hand yet: interactive input in the window (typing, IME,
wheel, touchpad), Orca, X11, HiDPI/fractional scaling. The new CI step
that opens a window under Xvfb is marked `continue-on-error` until it has
passed once on GitHub.

## Key facts and numbers (machine A: Ryzen 7 5800H, AMD Renoir iGPU, NixOS, Wayland)

- **Startup:** `patina` reaches its first presented frame in 80 ms p50
  (GL). Vulkan takes 198 ms (instance creation ~130 ms: the loader scans
  14 ICDs plus Steam layers). wgpu's default (all backends) costs
  ~720 ms: never use it. Non-UI startup is ~0.5 ms.
- **Fonts:** discovery (~14 ms) plus a warm-up shaping pass run on their
  own thread; the first paint is ~1.5 ms. Never shape the first frame
  with cold font faces on the UI thread.
- **Idle:** 0 frames and 0 CPU ticks in 10 s without input. RSS
  ~129 MiB, PSS ~107 MiB, our own anonymous memory ~29 MiB (the rest is
  driver libraries).
- **Versus VS Code 1.119** (same machine, no extensions): ~840 ms
  startup, 10 processes, PSS 774 MiB, anonymous 574 MiB. See
  `docs/perf.md`.
- **Keystroke → GPU done** (spike, not yet the real editor): p99 1.23 ms
  on a 10k-line file, excluding compositor and scan-out.
- **100 MB file** (spike): loads in 215 ms on a background thread;
  worst-case page-jump scroll p99 7.8 ms/frame, dominated by shaping.
- **Text model:** ~2 µs per keystroke; 10,000 carets 4.8–5.5 ms per
  insert, undo or word move.
- **Extension host** (spike): ~30 ms to start, 25 µs round-trip, ~64 MB
  RSS.

## Environment and conventions

- Always run cargo through `nix-shell --run "…"` (see `shell.nix`). The
  host's `/etc/profile` exports `NIX_LDFLAGS=-L/usr/lib` (glibc 2.44);
  `shell.nix` strips it. Without that, binaries fail with "GLIBC_2.44 not
  found".
- When running `patina`, set `PATINA_HOME` to a scratch dir so the user's
  real config and log dirs stay untouched.
- Before saying anything is done, run all of these:
  - `cargo fmt --all`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `cargo deny check`
- Property tests: set `PROPTEST_CASES=4096` (or more) when touching
  `patina-text`.
- Check the license of every new crate before adding it. `deny.toml`
  allows only permissive licenses (no MPL, no GPL). Copied assets (icons,
  fonts) go in `THIRD_PARTY_NOTICES`.
- Never claim a budget is met without a measurement in `docs/perf.md`. Use
  `scripts/bench-startup.sh` for startup numbers.
- Screenshots on the maintainer's KDE Wayland session:
  `spectacle -b -n -a -o FILE.png` captures the active window.
- `--log-level patina_ui=trace` logs every frame and window event; use it
  to check that frames only follow input.
- Significant or hard-to-reverse decisions need an ADR and maintainer
  sign-off. Ask when unsure, especially about licenses or anything close to
  VS Code branding.
- No telemetry, and no network calls except user-initiated extension
  installs and opt-in update checks.
- The maintainer commits. When a milestone is done, suggest a commit split
  and messages, and leave the tree uncommitted.
- `spikes/` are reference code only. The editing loop in
  `spikes/ui-spike/src/main.rs` (keys, carets, selections, IME pre-edit,
  bench modes) is the starting point for M4.
