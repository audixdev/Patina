# Patina

A fast, lightweight, native code editor that runs VS Code extensions.

- Native Rust app with a GPU-rendered UI (winit + wgpu + glyphon). Not
  Electron, no browser engine.
- Runs VS Code extensions (`.vsix`, from [Open VSX](https://open-vsx.org))
  in a separate Node extension host that starts only when an extension
  needs it.
- No telemetry, no Microsoft services, no proprietary extensions.
- Dual-licensed under MIT or Apache-2.0.

> **Status: Phase 1, milestone M3 of 10 done.** The UI toolkit works and
> `patina` opens a window (a preview shell with a file list, text input,
> buttons and themes), but **it is not an editor yet**: the editor view
> arrives in M4. See [the roadmap](#roadmap). This README will be updated
> again when Phase 1 (a usable editor) is finished.

## Why Patina

VS Code set the standard for what an editor can do with extensions. Patina
keeps that ecosystem (the same extensions, commands, keybindings and
settings concepts) and changes what is underneath:

- **Native instead of a browser.** VS Code and VSCodium are Electron apps:
  a bundled Chromium plus Node, split over several processes. Patina is one
  native process that draws its UI on the GPU.
- **Fast to open.** The window is on screen in about 80 ms on our test
  laptop. GPU and font setup run on background threads while the window is
  created.
- **Light on memory.** About a seventh of VS Code's memory at idle, on the
  same machine (numbers below).
- **Quiet when idle.** Patina draws a frame only on input, animation or a
  finished background task. With no input it uses no CPU at all; this is
  measured and also covered by a test.
- **Extensions only when needed.** The extension host process does not
  exist until an extension activates.
- **Private by construction.** There is no telemetry code to turn off. The
  only network access will be extension installs you start yourself and an
  opt-in update check. The default registry is Open VSX.
- **Permissively licensed throughout.** The source and the binaries are
  MIT OR Apache-2.0, and every dependency is checked for a compatible
  license in CI (`cargo deny`).
- **Accessible from the start.** Every widget is exposed to screen readers
  through [AccessKit](https://accesskit.dev).
- **Its own look.** "Verdigris" dark and light themes with an original
  palette (oxidised copper on warm neutrals), checked against WCAG AA
  contrast by unit tests, and [Lucide](https://lucide.dev) icons.

## Numbers

Measured on one machine (Ryzen 7 5800H, AMD Renoir iGPU, NixOS, Wayland,
KDE), 2026-11-28. Both apps opened the same folder with no extensions.
Methods and raw data are in [docs/perf.md](docs/perf.md).

| | Patina (M3 preview) | VS Code 1.119 |
|---|---|---|
| Startup | **81 ms** to first frame presented (p50, measured from outside the process) | **~840 ms** to workbench ready (its own `--prof-append-timers`, warm; 1.45 s on the first run) |
| Memory at idle, PSS (all processes) | **107 MiB** | **774 MiB** |
| Private (anonymous) memory | **29 MiB** | **574 MiB** |
| Processes at idle | 1 | 10 |
| CPU over 10 s idle | 0 ticks | 0 ticks |
| Extension host | starts when an extension activates | started with the window |
| Installed size | 16 MB (one stripped binary) | 632 MB |

Read these numbers fairly:

- **Patina is not a full editor yet.** It has much less to load than VS
  Code's workbench, so today's gap is larger than the final one will be.
  The budgets Patina holds itself to as it grows are: cold start
  < 150 ms, idle memory < 150 MB, keystroke-to-pixel < 8 ms p99 on a
  10,000-line file, and no freeze when opening a 100 MB file. We will
  re-measure both apps when Phase 1 is done and update this table.
- The startup numbers use different definitions (Patina: first frame
  presented and finished by the GPU; VS Code: its own "workbench ready"
  timer).
- About 80 MiB of Patina's memory is shared GPU driver code that any GPU
  app on the system maps; the memory Patina itself allocates is the
  29 MiB of anonymous memory.
- VS Code is also idle-quiet: both used no CPU in the 10-second sample.
- VSCodium is built from the same source as VS Code, so its resource use
  should be very close to VS Code's. We have not measured it separately.

## How it compares

| | Patina | VS Code | VSCodium |
|---|---|---|---|
| UI technology | Native Rust, GPU-rendered | Electron (Chromium + Node) | Electron (Chromium + Node) |
| Telemetry | None in the code | On by default, can be turned off | Disabled in the build |
| Default extension registry | Open VSX | Microsoft Marketplace | Open VSX |
| License of the binaries | MIT OR Apache-2.0 | Microsoft product license (source is MIT) | MIT |
| Microsoft-only extensions (Pylance, Remote-SSH, C# Dev Kit, Live Share) | Not available | Available | Not available |
| Runs VS Code extensions | Planned (Phase 2), via its own extension host | Yes | Yes |
| Maturity | Early development | Mature | Mature |

Where VS Code and VSCodium are ahead today, and will stay ahead for a
while: everything an editor actually does (editing, debugging, git,
terminal, remote development, settings UI), full extension compatibility,
and years of polish. Patina's plan is to reach "good enough to work in
every day" in Phase 1, extension compatibility in Phase 2, and breadth in
Phase 3.

## Roadmap

| Phase | Scope | Status |
|---|---|---|
| 0: spikes | UI and extension host prototypes; ADRs 0001 and 0002 | ✅ Done |
| 1: usable editor | A native editor good enough to develop Patina in for a day | **In progress** |
| 2: extension compatibility | `vscode.*` API, Open VSX installs, the 30 most popular extensions, webviews, TextMate grammars | Planned |
| 3: breadth | Debugging UI, git UI, tasks, remote development, settings UI | Planned |

Phase 1 milestones:

- [x] M1: foundations (crates, `patina` binary, paths, logging, startup benchmark)
- [x] M2: text model (rope buffer, multicursor, undo tree, file I/O)
- [x] M3: UI toolkit (GPU renderer, widgets, layout, focus, accessibility, themes, icons)
- [x] M4: editor view
- [ ] M5: workbench (layout, tabs, command palette, keybindings, settings)
- [ ] M6: workspace (file tree, fuzzy open, search)
- [ ] M7: syntax highlighting and theme import
- [ ] M8: language servers (LSP)
- [ ] M9: integrated terminal
- [ ] M10: hardening and the Phase 1 review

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

Useful options and environment variables:

| | |
|---|---|
| `patina [PATH]` | Open a file or a folder |
| `--startup-report` | Print startup timings after the first frame and exit (`scripts/bench-startup.sh` uses it) |
| `PATINA_HOME=<dir>` | Keep config, data, cache and logs under one directory |
| `PATINA_LOG=<filter>` | Log filter, e.g. `info` or `patina_ui=debug` |
| `WGPU_BACKEND=gl\|vulkan` | Force a GPU backend (the Linux default is GL, with Vulkan as the fallback) |
| `~/.config/patina/settings.json` | User settings, VS Code keys (`workbench.colorTheme`, `editor.tabSize`, …); workspace settings in `.vscode/settings.json` |
| `~/.config/patina/keybindings.json` | Keybindings in VS Code's format (rules override the defaults; `-command` removes one) |

## Repository layout

| Path | What it is |
|---|---|
| `crates/patina-app` | The `patina` binary: CLI, startup, paths, logging |
| `crates/patina-ui` | UI toolkit: GPU bring-up, renderer, widget tree, layout, input, accessibility |
| `crates/patina-theme` | Theme tokens and the Verdigris themes |
| `crates/patina-text` | Text model: rope buffer, edits, multicursor, undo |
| `crates/patina-workbench` | The workbench (today: the preview shell) |
| `crates/patina-editor`, `-workspace`, `-syntax`, `-lsp`, `-terminal` | Later Phase 1 milestones |
| `crates/patina-rpc`, `crates/patina-exthost`, `exthost/` | JSON-RPC and the Node extension host |
| `assets/icons/lucide` | The bundled subset of Lucide icons |
| `spikes/` | Phase 0 prototypes (not shipped) |
| `docs/` | ADRs, roadmap, performance log, design notes |

## Documentation

- [CLAUDE.md](CLAUDE.md): goals, architecture, budgets and project rules
- [docs/adr/](docs/adr/): architecture decisions
- [docs/roadmap.md](docs/roadmap.md): phases, milestones and open decisions
- [docs/perf.md](docs/perf.md): every performance measurement, with commands
- [docs/design-notes.md](docs/design-notes.md): visual identity and open design questions

Patina is not affiliated with or endorsed by Microsoft. "VS Code" is used
only to describe compatibility and to compare.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. Unless you explicitly state
otherwise, any contribution you intentionally submit for inclusion in the
work, as defined in the Apache-2.0 license, shall be dual licensed as
above, without any additional terms or conditions.

Third-party notices: [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).
