# Patina

A fast, lightweight, native code editor that runs VS Code extensions.

- Native Rust app with a GPU-rendered UI (winit + wgpu + glyphon). Not
  Electron, no browser engine.
- Your VS Code habits carry over: the same command names, default
  keybindings, `settings.json` / `keybindings.json` format and color
  themes.
- Runs VS Code extensions (`.vsix`, from [Open VSX](https://open-vsx.org))
  in a separate Node extension host that starts only when an extension
  needs it (Phase 2, in progress next).
- No telemetry, no Microsoft services, no proprietary extensions.
- Dual-licensed under MIT or Apache-2.0.

> **Status: Phase 1 is done: Patina is a usable everyday editor.** File
> tree, fuzzy file open, tabs and split groups, multicursor editing,
> find/replace and project search, syntax highlighting, language servers
> (diagnostics, completion, hover, go to definition) and an integrated
> terminal all work. **Extensions do not run yet**; that is Phase 2. Linux
> only for now. See [what works today](#what-works-today) and
> [the roadmap](#roadmap).

## Why switch

VS Code set the standard for what an editor can do. Patina keeps what you
know from it (layout, commands, keybindings, settings, themes, and in
Phase 2 the extensions) and changes what is underneath.

**Measured on the same laptop, same day, same folder, no extensions**
(details and fine print [below](#the-numbers)):

| | Patina | VS Code 1.119 | Difference |
|---|---|---|---|
| Window ready after launch | **77 ms** | **1.39 s** (median) | ~18× faster |
| Memory with a folder open (PSS, all processes) | **72 MiB** | **837–847 MiB** | ~12× less |
| Memory with a 3,500-line file open | **81 MiB** | **849–870 MiB** | ~10× less |
| Memory the app itself allocates (anonymous) | **29 MiB** | **667–678 MiB** | ~23× less |
| CPU time spent starting up | **0.1–0.2 s** | **~10 s** (all processes, first 15 s) | ~50× less |
| CPU used while idle, 10 s, no input | **0** in every run | 0.02–0.47 s | Patina sleeps |
| Processes | **1** (+1 per terminal) | 12 | |
| Download / install size | **33 MB** (one binary) | 638 MB | ~19× smaller |

What that means day to day:

- **It opens before you notice.** 77 ms from launch to a drawn, usable
  window, with GPU and font setup running on background threads, so
  opening a quick file from the terminal costs no waiting.
- **It stays out of the way.** With no input, Patina draws nothing and
  uses no CPU at all; this is measured and covered by a test. Good for
  battery life and for the other things your machine is doing.
- **It leaves your RAM to your build.** A tenth of the memory means more
  room for `cargo`, `node`, containers and your browser.
- **Typing stays fast with a language server attached.** 3.8 ms p99 from
  key press to the frame being finished on the GPU, in a 10,000-line Rust
  file (5.5–5.8 ms with rust-analyzer running). Every language server
  call is asynchronous; the UI thread never waits for one.
- **Big files don't freeze it.** A 100 MB file loads on a background
  thread while the window stays responsive, and page-jumping through it
  takes 7.8–8.1 ms per frame (p99).
- **Big folders don't either.** File watching follows what you look at
  (the root, expanded folders, folders of open files) instead of
  recursively watching `target/` or `node_modules/`; Quick Open and search
  walk the tree when you use them, with ripgrep's libraries and
  `.gitignore` respected.

And the parts that aren't about speed:

- **Private by construction.** There is no telemetry code to turn off.
  Patina makes no network requests of its own; the only planned ones are
  extension installs you start and an opt-in update check. Language
  servers are used if they are on your `PATH` (or configured), never
  downloaded behind your back.
- **Open all the way down.** The source *and* the binaries are MIT OR
  Apache-2.0, and every dependency's license is checked in CI
  (`cargo deny`) and bundled with release builds. The default extension
  registry is Open VSX.
- **Easy to move over.** Patina reads VS Code's `settings.json` and
  `keybindings.json` format and can import your existing VS Code /
  VSCodium / Code - OSS settings and keybindings in one command. VS Code
  color themes (JSON/JSONC, TextMate and semantic token rules) import
  directly.
- **Accessible from the start.** Every widget, including the full text of
  the editor, is exposed to screen readers through
  [AccessKit](https://accesskit.dev).
- **Its own look.** "Verdigris" dark and light themes with an original
  palette (oxidised copper on warm neutrals), checked against WCAG AA
  contrast by unit tests, and [Lucide](https://lucide.dev) icons.

## What works today

- **Workbench:** activity bar, explorer, editor groups side by side with
  tabs (drag within and between groups), bottom panel (Problems, Output,
  Terminal), status bar, command palette with fuzzy matching. The layout
  and open files are restored per folder.
- **Editing:** multiple carets and selections (Alt+click, Ctrl+D, column
  selection), undo/redo, soft wrap, clipboard and the Linux primary
  selection, input methods (IME) with inline pre-edit, encodings and line
  endings detected and kept.
- **Navigation and search:** file tree honouring `.gitignore`, Quick Open
  (Ctrl+P), find/replace in a file with regex, case and whole-word
  options, search across the folder (Ctrl+Shift+F).
- **Syntax highlighting** with tree-sitter for Rust, TOML, JSON/JSONC,
  Markdown, JavaScript/JSX, TypeScript/TSX, Python, C, Go, YAML and shell,
  including embedded languages (for example code blocks in Markdown).
- **Language servers (LSP):** diagnostics with squiggles and a Problems
  panel, completion with snippets, hover, go to definition, F8 to jump
  between problems. Built-in settings for rust-analyzer, clangd, gopls,
  pyright, typescript-language-server, bash-language-server, taplo,
  vscode-json-language-server, yaml-language-server and marksman; add
  others in `patina.lsp.servers`.
- **Integrated terminal:** several terminals in the panel, your shell on a
  real PTY, 256 colors and truecolor, mouse support (`htop`, `vim`),
  scrollback, Ctrl+click links to files (`path:line:col`) and URLs, the
  usual `workbench.action.terminal.*` commands and keys.
- **Settings and keybindings** in VS Code's JSONC format, user and
  workspace (`.vscode/settings.json`), reloaded on save; keybindings with
  chords and `when` clauses.

Not there yet: extensions (Phase 2), a git UI, debugging, remote
development, a settings UI (Phase 3), and macOS/Windows builds.

## How it compares

| | Patina | VS Code | VSCodium |
|---|---|---|---|
| UI technology | Native Rust, GPU-rendered | Electron (Chromium + Node) | Electron (Chromium + Node) |
| Startup, memory, idle CPU | See [the numbers](#the-numbers) | Baseline | Same codebase as VS Code (not measured separately) |
| Telemetry | None in the code | On by default, can be turned off | Disabled in the build |
| Default extension registry | Open VSX | Microsoft Marketplace | Open VSX |
| License of the binaries | MIT OR Apache-2.0 | Microsoft product license (source is MIT) | MIT |
| Extension host | Starts when an extension activates | Starts with every window | Starts with every window |
| Language servers | Yours, from `PATH` or settings | Usually bundled in extensions | Usually bundled in extensions |
| Settings, keybindings, themes | VS Code format, import built in | Native | Native |
| Runs VS Code extensions | Phase 2, via its own extension host | Yes | Yes (Open VSX) |
| Microsoft-only extensions (Pylance, Remote-SSH, C# Dev Kit, Live Share) | Not available | Available | Not available |
| Debugging, git UI, remote development | Phase 3 | Yes | Yes (no Microsoft remote extensions) |
| Platforms | Linux | Linux, macOS, Windows, web | Linux, macOS, Windows |
| Maturity | New | Mature | Mature |

Where VS Code and VSCodium are clearly ahead today: extensions, debugging,
git integration, remote development, a settings UI, other platforms, and
years of polish. If you depend on a specific extension, Patina is not
ready for you yet; watch Phase 2.

## The numbers

Machine A: Ryzen 7 5800H (16 threads), AMD Renoir iGPU (Mesa, GL),
NixOS, Wayland (KDE), 2026-11-30, at the end of Phase 1. Both editors
opened this repository, with no extensions and nothing else changed.
The desktop was in use during the runs (load average ~4), which costs
both sides a little. Methods, commands and raw data:
[docs/perf.md](docs/perf.md), section "M10".

| | Patina 0.0.1 | VS Code 1.119.0 |
|---|---|---|
| Startup | 77 ms p50, 81 ms p90 (n=19 warm; 329 ms on the first run after a rebuild) | 0.95–1.69 s, median 1.39 s (n=7) |
| Memory, folder open: PSS / anonymous / RSS sum | 72 / 29 / 132 MiB | 837–847 / 667–678 / 1,528–1,537 MiB |
| Memory, folder + 3,500-line Rust file | 81 / 36 / 141 MiB | 849–870 / 678–700 / 1,537–1,560 MiB |
| Memory, + one terminal (Patina only) | 86 / 39 / 150 MiB (2 processes) | not measured |
| CPU ticks (10 ms) while starting | 10–20 in the first 3 s | 963–1,006 in the first 15 s |
| CPU ticks while idle, 10 s | 0 in 5 of 5 runs | 2, 21, 47, 23 |
| Processes | 1 | 12 |
| Keystroke → frame done on the GPU, 10k-line Rust file, p99 | 3.8 ms (5.5–5.8 ms with rust-analyzer) | not measured |
| Page-jump scrolling a 100 MB file, p99 per frame | 7.8–8.1 ms | not measured |
| Size on disk | 33 MB (stripped binary) | 638 MB (package) |

Read these fairly:

- **Startup uses different definitions.** Patina: from just before
  `exec` to the first frame presented and finished by the GPU, timed
  from outside the process (`scripts/bench-startup.sh`). VS Code: its own
  "workbench ready" timer (`--prof-append-timers`), measured from process
  start.
- **PSS** shares out pages used by several processes fairly, so it is the
  best single "how much RAM does this cost" number; summing RSS over
  VS Code's 12 processes double-counts shared pages. Of Patina's 72 MiB,
  43 MiB is file-backed code (its binary, system libraries and the GPU
  driver); the memory it allocates itself is the anonymous column.
- **VS Code is configured to be quiet:** a throwaway profile with
  telemetry, updates, experiments, the startup editor and AI features
  turned off, and `--disable-extensions`. It still starts its extension
  host process.
- We did not measure VS Code's keystroke latency or large-file scrolling;
  we have no harness for it that is comparable to Patina's.
- **VSCodium** is built from the same source as VS Code; we expect very
  similar numbers but have not measured it.
- Patina has fewer features than VS Code, so some of the gap is work
  Patina doesn't do yet. Its budgets keep it honest as it grows: cold
  start < 150 ms, idle memory < 150 MB, keystroke-to-pixel < 8 ms p99 on
  a 10,000-line file, and no freeze on a 100 MB file. All four are met
  today.

## Roadmap

| Phase | Scope | Status |
|---|---|---|
| 0: spikes | UI and extension host prototypes; ADRs 0001 and 0002 | ✅ Done |
| 1: usable editor | A native editor good enough to develop Patina in for a day | ✅ Done (hand-run test matrix still being recorded) |
| 2: extension compatibility | `vscode.*` API, Open VSX installs, the 30 most popular extensions, webviews, TextMate grammars | Next |
| 3: breadth | Debugging UI, git UI, tasks, remote development, settings UI | Planned |

Phase 1 milestones:

- [x] M1: foundations (crates, `patina` binary, paths, logging, startup benchmark)
- [x] M2: text model (rope buffer, multicursor, undo tree, file I/O)
- [x] M3: UI toolkit (GPU renderer, widgets, layout, focus, accessibility, themes, icons)
- [x] M4: editor view
- [x] M5: workbench (layout, tabs, command palette, keybindings, settings)
- [x] M6: workspace (file tree, fuzzy open, search)
- [x] M7: syntax highlighting and theme import
- [x] M8: language servers (LSP)
- [x] M9: integrated terminal
- [x] M10: hardening and the Phase 1 review (budgets re-measured, license
      bundle, CI benches; the manual matrix for IME, screen reader, X11
      and HiDPI is still being run by hand)

Details and checkboxes: [docs/roadmap.md](docs/roadmap.md).

## Building and running

On Nix/NixOS, everything runs inside the provided shell:

```bash
nix-shell --run "cargo run -p patina-app --release -- ."
```

```bash
nix-shell --run "cargo test --workspace"
```

Elsewhere you need stable Rust (≥ 1.95), Node ≥ 20, your distribution's
Wayland, xkbcommon, X11, fontconfig and freetype development packages (see
`.github/workflows/ci.yml` for the Debian/Ubuntu list), and working OpenGL
(EGL) or Vulkan drivers at runtime.

For language features, install the servers you want (for example
`rust-analyzer`) so they are on your `PATH`.

The license bundle for a release build:

```bash
nix-shell --run "scripts/third-party-licenses.py"
```

Useful options and environment variables:

| | |
|---|---|
| `patina [PATH]` | Open a file or a folder |
| `--command 'ID [JSON args]'` | Run a command after startup (repeatable), e.g. `workbench.action.terminal.toggleTerminal` |
| `--no-lsp` | Start no language servers |
| `--startup-report` | Print startup timings after the first frame and exit (`scripts/bench-startup.sh` uses it) |
| `--bench-type N`, `--bench-scroll N`, `--bench-terminal-scroll N` | Built-in latency benchmarks (see `docs/perf.md`) |
| `PATINA_HOME=<dir>` | Keep config, data, cache and logs under one directory |
| `PATINA_LOG=<filter>` | Log filter, e.g. `info` or `patina_ui=debug` |
| `WGPU_BACKEND=gl\|vulkan` | Force a GPU backend (the Linux default is GL, with Vulkan as the fallback) |
| `~/.config/patina/settings.json` | User settings, VS Code keys (`workbench.colorTheme`, `editor.tabSize`, `terminal.integrated.*`, …); workspace settings in `.vscode/settings.json` |
| `~/.config/patina/keybindings.json` | Keybindings in VS Code's format (rules override the defaults; `-command` removes one) |
| `~/.config/patina/themes/*.json` | VS Code color themes |

## Repository layout

| Path | What it is |
|---|---|
| `crates/patina-app` | The `patina` binary: CLI, startup, paths, logging, benches |
| `crates/patina-workbench` | The workbench: layout, commands, keybindings, settings, panels |
| `crates/patina-editor` | The editor view: rendering, input, IME, accessibility |
| `crates/patina-workspace` | File tree, watching, Quick Open, project search |
| `crates/patina-syntax` | Languages, tree-sitter parsing and highlighting on a worker thread |
| `crates/patina-lsp` | Language server client |
| `crates/patina-terminal` | Integrated terminal: PTY sessions, emulation, terminal view |
| `crates/patina-ui` | UI toolkit: GPU bring-up, renderer, widget tree, layout, input, accessibility |
| `crates/patina-theme` | Theme tokens, the Verdigris themes, VS Code theme import |
| `crates/patina-text` | Text model: rope buffer, edits, multicursor, undo, find |
| `crates/patina-rpc`, `crates/patina-exthost`, `exthost/` | JSON-RPC and the Node extension host (Phase 2) |
| `assets/` | Lucide icon subset, our brand assets |
| `scripts/` | Startup and idle measurements, license bundle |
| `spikes/exthost-spike` | Phase 0 extension host prototype (not shipped) |
| `docs/` | ADRs, roadmap, performance log, design notes, manual tests |

## Documentation

- [CLAUDE.md](CLAUDE.md): goals, architecture, budgets and project rules
- [docs/adr/](docs/adr/): architecture decisions
- [docs/roadmap.md](docs/roadmap.md): phases, milestones and open decisions
- [docs/perf.md](docs/perf.md): every performance measurement, with commands
- [docs/manual-tests.md](docs/manual-tests.md): hand-run checks (IME, screen readers, display servers)
- [docs/design-notes.md](docs/design-notes.md): visual identity and open design questions

Patina is not affiliated with or endorsed by Microsoft. "VS Code" is used
only to describe compatibility and to compare.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. Unless you explicitly state
otherwise, any contribution you intentionally submit for inclusion in the
work, as defined in the Apache-2.0 license, shall be dual licensed as
above, without any additional terms or conditions.

Third-party notices: [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES); the full
license bundle is generated by `scripts/third-party-licenses.py`.
