# Handoff: project state for the next session

## Latest session summary (2026-11-28, M4: editor view)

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

Next after the manual checks: M5 (workbench shell). The older sections
below describe M1–M3 and are still accurate, except where this summary
says otherwise.

---

Updated 2026-11-28, after milestone M3. Read this first, then `CLAUDE.md`
(the rules), then `docs/roadmap.md` (the detailed task list). Update this
file when it goes stale.

## Where we are: M1–M3 are done, the work left in Phase 1 is M4–M10

| Phase | Scope | Status |
|---|---|---|
| 0: spikes | UI spike, extension host spike, ADRs 0001/0002 | ✅ Done |
| 1: usable editor | A native editor good enough to develop Patina in for a day | **M1, M2, M3 done. Next: M4. Remaining: M4–M10** |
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
- **Workbench** (`crates/patina-workbench`): only a *preview shell*
  (file list, text input, buttons, scroll view, theme toggle in the status
  bar). M5 replaces it. `PATINA_THEME=light|dark` is a stop-gap until
  settings exist.

## Next: M4, editor view (`crates/patina-editor`)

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
| D2 | Fuzzy matcher: `nucleo` is MPL-2.0, which `deny.toml` doesn't allow | M5/M6 | Proposed: `frizbee` (MIT) or our own |
| D3 | Bundle a coding font, or system monospace only | M4 | Assumed in M4: system monospace only; one OFL fallback only when needed |
| D4 | Never auto-download language servers | M8 | Proposed: yes (network rule) |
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
