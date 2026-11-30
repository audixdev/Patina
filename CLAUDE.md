# Patina — project guide for contributors and AI agents

Patina is an open-source, fast, lightweight **native** GUI code editor that runs
VS Code extensions through a VS Code-compatible extension host.

Keep this file current: when a goal, budget, rule or architectural decision
changes, update it in the same change.

## Goals

- Native GUI app (not Electron). GPU-rendered editor, low memory, instant startup.
- Runs VS Code extensions (.vsix, from Open VSX) through a VS Code-compatible
  extension host.
- No Microsoft services: no telemetry, no Microsoft Marketplace, no proprietary
  Microsoft extensions. Default extension registry is Open VSX.
- Licensed `MIT OR Apache-2.0` (dual, Rust-ecosystem convention).
- Linux first, then macOS and Windows.

## UI and design direction

Familiar to VS Code/VSCodium users, visibly its own product.

Match (functional conventions): activity bar, side bar, editor groups with
tabs, bottom panel (terminal, problems, output), status bar, command palette;
default keybindings, command names and settings concepts so extension
contributions (commands, views, keybindings, configuration) map across;
import of VS Code color themes (TextMate + semantic token rules), keybinding
and settings files.

Differentiate (own visual identity): own name, logo, icon, wordmark; never
use "Visual Studio Code"/"VS Code"/"VSCodium" branding in the UI except
factual compatibility statements ("runs VS Code extensions"). Own default
themes with an original palette, own spacing, radii, typography, animation and
iconography. Icons: openly licensed (attribution in THIRD_PARTY_NOTICES) or
our own — never VS Code's product icons/logo. Fonts: system UI fonts and
bundled open fonts only. Do not copy VS Code CSS, layout code or pixel assets.

When unsure whether an element is too close to VS Code branding/assets: note
it in `docs/design-notes.md` and ask the maintainer.

## Architecture

```
Rust core (native GUI)                  Node extension host (separate process)
- rope buffer, undo tree, multicursor <-- RPC -->  - vscode.* API shim
- tree-sitter highlighting                         - loads .vsix extensions
- wgpu text rendering                              - started lazily
- file tree, search, git, terminal
- LSP and DAP clients                   System webview (wry): extension
                                        webviews only, never the main UI
```

Accepted decisions (see `docs/adr/`):
- ADR 0001 — UI: custom renderer on winit + wgpu + glyphon/cosmic-text,
  AccessKit for accessibility (GPUI evaluated and not chosen).
- ADR 0002 — Extension host: own Node host, own `vscode` shim, JSON-RPC over
  stdio (LSP-style framing); selectively port MIT extHost code later.
- ADR 0003 — Widgets: retained tree with taffy flexbox, events bubble from
  the hit/focused widget, widgets report through an action queue, explicit
  invalidation, painting into a plain `Scene` (GPU-free tests).
- ADR 0005 — Releases: CI builds a draft GitHub release from
  a version tag (`.github/workflows/release.yml`); desktop launcher with
  app id `patina`; opt-in daily update check through the system `curl`,
  notify-only (status bar link), off by default.
- ADR 0004 — Highlighting: tree-sitter with
  statically linked grammars, parsed on the `patina-syntax` worker thread;
  tokens named by TextMate scopes so VS Code themes, Phase 2 TextMate
  grammars and LSP semantic tokens share one theme engine.

Known pitfalls:
- GPU bring-up dominates startup. Never let wgpu initialise all backends;
  see `docs/perf.md`. On Linux GL starts first (80 ms to first frame),
  Vulkan is the fallback (~200 ms, mostly the loader); decision D5.
  `WGPU_BACKEND=gl|vulkan` forces one backend.
- Fonts load on their own thread (`FontInit`) and are warmed there; never
  shape the first frame's text with cold font faces on the UI thread.
- Some hosts export `NIX_LDFLAGS=-L/usr/lib` (FHS glibc). `shell.nix`
  strips it; without that, binaries link against the wrong glibc.
- Keys reach the workbench's keybinding engine first (`App::key`); widgets
  only see keys no rule claims. Editors in the workbench run with
  `builtin_keymap = false` and get `Event::Command`s. Application code
  that changes focus or sends commands uses `Ui::focus_later` /
  `Ui::post`, so widgets get the real text measurer, not `MonoMeasure`.
- `Ui::update` restyles the widget (layout + accessibility pass); for
  paint-only state (highlights) use `Ui::update_paint`. App-level
  debouncing uses `Ui::request_action_timer` (`ActionKind::Timer`).
- File watching is non-recursive on purpose (root, expanded folders,
  folders of open files; `patina_workspace::watch`): recursive inotify
  on `target/`/`node_modules/` is slow and hits `max_user_watches`.
  Quick Open and search walk the tree when they run.
- Release binaries come from CI only: a binary built in `nix-shell` uses
  the `/nix/store` loader and needs the shell's `LD_LIBRARY_PATH`, so it
  does not run from a launcher or on other machines. Locally use
  `nix-build` (wrapped) or the release archive.
- The update check (`crate::update`, `shell/update.rs`) is the only
  network call besides extension installs: opt-in
  (`patina.update.checkAutomatically`) or the "Check for Updates"
  command, never before the first frame, at most daily per machine.
- `patina --command 'ID [JSON args]'` runs commands after startup
  (manual tests, screenshots, benches with the find bar open).
- Syntax: the UI thread never parses. `EditorView::prepare` hands buffer
  edits (`take_text_edits`) to `Syntax::edit` (edits the trees, queues a
  reparse); the worker wakes the shell (`ShellMsg::Syntax`), painting
  polls and queries only the visible lines. Grammar queries compile on
  the worker on first use (~5–30 ms each). Injections are reused unless
  an edit touches them; the injection query runs over changed ranges
  only (`crates/patina-syntax/src/worker.rs`).
- LSP: the UI thread never waits for a server. `patina_lsp::Client`
  queues commands to a per-server protocol thread that keeps the text
  the server has seen and converts positions both ways; the editor deals
  in byte offsets only. Editors keep an edit log for the client
  (`EditorView::track_edits` / `take_sync_edits`); the workbench flushes
  it on every text change and before every request
  (`crates/patina-workbench/src/shell/lsp.rs`). Servers are never
  downloaded (D4): found on `PATH` or set in `patina.lsp.servers`.
  Tests and benches that open source files pass `no_lsp` / `--no-lsp`
  unless they are about LSP (rust-analyzer is on `PATH` in `nix-shell`).
- Terminal (`patina-terminal`): `alacritty_terminal` owns the PTY and
  parses on its own I/O thread under a fair mutex; the UI locks the grid
  only to paint. Wakeups are coalesced (one outstanding until the view
  paints). Keys in a focused terminal go to the shell unless their
  command is in the skip list (`crates/patina-workbench/src/shell/
  terminal.rs`, `terminal.integrated.commandsToSkipShell`). The PTY is
  dropped (SIGHUP + wait) on a join thread, never on the UI thread.
  Tests spawn `sh` with a fixed `PS1`.

Repository layout:
- `crates/` — Rust workspace crates. Dependency direction (see
  `docs/roadmap.md`, Phase 1 crate layout): `patina-app` (the `patina`
  binary) → `patina-workbench` → `patina-editor`/`patina-workspace`/
  `patina-lsp`/`patina-terminal` → `patina-ui` → `patina-theme`;
  `patina-text`, `patina-syntax` (languages, tree-sitter, highlights),
  `patina-rpc` (shared JSON-RPC framing),
  `patina-exthost`.
- `assets/` — bundled assets (`icons/lucide`: Lucide subset, ISC; listed in
  `THIRD_PARTY_NOTICES`; `brand/`: our logo, icon and wordmark, see
  `docs/brand.md`).
- `scripts/` — `bench-startup.sh` (the external startup timer used for every
  startup number in `docs/perf.md`), `measure-idle.sh` (idle CPU and
  memory), `third-party-licenses.py` (license bundle for release builds;
  `--check` in CI), `package-linux.sh` (release archive; run by
  `release.yml`).
- `assets/linux/` — `patina.desktop` and `install.sh` (shipped in the
  release archive). `nix/package.nix` + `default.nix` — Nix package with
  the launcher (`nix-env -if .`).
- `exthost/` — Node extension host (plain JS, no build step yet).
- `spikes/` — throwaway Phase 0 experiments; not shipped. Only
  `exthost-spike` is left (CI runs it end to end); `ui-spike` and
  `gpui-hello` were retired in M10 (see git history).
- `docs/` — ADRs, roadmap, perf, compat, design notes, manual test matrix
  (`manual-tests.md`).

Runtime directories: XDG on Linux (`~/.config/patina`, `~/.local/state/patina/logs`, …).
Settings and keybindings: `<config>/settings.json` and `keybindings.json`
(VS Code format, JSONC); color themes in `<config>/themes/*.json` (VS Code
format); workspace settings in `<folder>/.vscode/settings.json`;
the layout per workspace in `<state>/workspaces/`.
Set `PATINA_HOME=<dir>` to keep everything under one directory; use it in
tests and when running the binary from agents, so real user dirs stay
untouched.

Dev environment: `nix-shell` (see `shell.nix`) provides Rust, cargo-deny,
Node and the Wayland/X11/Vulkan libraries. Outside Nix: stable Rust ≥ 1.95,
Node ≥ 20, and your distro's wayland/xkbcommon/vulkan dev packages.

## Performance budgets

Targets; verify with benchmarks and record results in `docs/perf.md`.
Never claim a budget is met without a measurement.

| Metric | Budget |
|---|---|
| Cold start to interactive window | < 150 ms |
| Idle RAM, no extensions active | < 150 MB |
| Keystroke-to-pixel latency, 10k-line file | < 8 ms p99 |
| Open + scroll a 100 MB text file | smooth, no UI freeze |
| Extension host start | lazy, only when an extension activates |

## Licensing and clean-room rules

- microsoft/vscode source is MIT. We MAY study and reuse its extension host
  code (`src/vs/workbench/api/`, the RPC protocol) — preserve the MIT notice
  in `THIRD_PARTY_NOTICES` and add per-file headers on any ported file.
- Do NOT copy or depend on Microsoft proprietary code or binaries (Pylance,
  Remote-SSH, C# Dev Kit, Live Share, VS Code branding, product.json with
  Microsoft endpoints, the Microsoft Marketplace).
- Check the license of every dependency; `deny.toml` is enforced in CI.
- UI similarity is limited to functional conventions. Visual identity,
  branding, icons and themes are our own or openly licensed with attribution.

## Process rules

- Plan before coding in each phase; the task list lives in `docs/roadmap.md`.
- Small, focused commits with clear messages. **The maintainer makes all
  commits — agents leave changes uncommitted.**
- Tests for core crates (property tests for the buffer). CI: fmt, clippy,
  test, cargo-deny.
- Criterion benchmarks for budgeted metrics; numbers go in `docs/perf.md`.
- Significant decisions become ADRs in `docs/adr/`. If a decision is hard to
  reverse, or a license/API detail is uncertain, stop and ask.
- No telemetry. No network calls other than user-initiated extension installs
  and (opt-in) update checks.

## Commands

```bash
nix-shell --run "cargo test --workspace"
nix-shell --run "cargo clippy --workspace --all-targets -- -D warnings"
nix-shell --run "cargo deny check"
nix-shell --run "scripts/third-party-licenses.py [--check]"   # license bundle -> target/
nix-shell --run "cargo run -p patina-app -- PATH"      # the patina binary
nix-shell --run "scripts/bench-startup.sh -n 20"       # startup benchmark (build --release first)
nix-shell --run "target/release/patina --bench-type 1000 FILE"   # keystroke -> GPU done
nix-shell --run "target/release/patina --bench-scroll 500 FILE"  # page-jump scrolling
nix-shell --run "cargo bench -p patina-workspace"      # Quick Open matcher (100k paths)
nix-shell --run "cargo bench -p patina-text --bench find"        # in-buffer find
nix-shell --run "cargo bench -p patina-syntax --bench highlight" # parse/highlight, 10k-line Rust
nix-shell --run "cargo bench -p patina-ui --bench shaping"       # plain vs colored line shaping
nix-shell --run "cargo bench -p patina-terminal"                # terminal parse + row building
nix-shell --run "target/release/patina --bench-terminal-scroll 500 ."  # full terminal screen per frame
nix-shell --run "cargo run -p patina-lsp --example lsp-probe -- FILE rust NEEDLE"  # a real server's latency
nix-shell --run "PATINA_LSP_BENCH=crate/src/main.rs cargo test --release -p patina-workbench lsp_keystroke_cost -- --ignored --nocapture"
nix-shell --run "cargo run -p exthost-spike"           # Phase 0 ext host spike
nix-build && nix-env -if .                             # install with launcher (Nix/NixOS)
git tag 0.1.0 && git push origin 0.1.0                 # draft release (version must match Cargo.toml)
```
