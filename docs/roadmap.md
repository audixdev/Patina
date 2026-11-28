# Roadmap

Task list per phase. Check items off as they land; add new items as they
come up. Plan each phase before coding it.

## Phase 0: spikes ✅ (pending maintainer review)

- [x] Project guide (`CLAUDE.md`), license files, `deny.toml`, CI workflow
- [x] Nix dev shell (`shell.nix`), including a fix for host `NIX_LDFLAGS` pointing at FHS `/usr`
- [x] `patina-text`: rope buffer, selection, motions, CRLF-safe carets, unit + property tests, criterion benches
- [x] UI spike (`spikes/ui-spike`): winit + wgpu + glyphon editor surface, IME wiring, selection, scrolling, gutter, large-file loading, AccessKit tree, bench modes
- [x] GPUI comparison build (`spikes/gpui-hello`)
- [x] ADR 0001 (UI stack)
- [x] Extension host spike: `.vsix` install, lazy Node host, `vscode` shim, bidirectional JSON-RPC, benchmarks
- [x] ADR 0002 (extension host)
- [x] `docs/perf.md` with first measurements
- [ ] **Maintainer decisions** (see the Phase 0 summary): accept ADR 0001/0002; Node runtime packaging; icon set; the open items in `docs/design-notes.md`

## Phase 1: usable editor (draft plan, to be refined before starting)

### Workspace layout
- [ ] Crates: `patina-text`, `patina-syntax`, `patina-ui`, `patina-lsp`, `patina-workspace`, `patina-theme`, `patina-app`
- [ ] Promote the spike's renderer code into `patina-ui` (quad + text pipelines, line cache); retire `spikes/ui-spike`

### Startup and GPU bring-up (budget: < 150 ms)
- [ ] Single-backend bring-up with fallback (Vulkan → GL), early-thread init, remember the last good adapter/backend
- [ ] Evaluate GL-first or a CPU-drawn first frame on Linux; measure both
- [ ] Startup benchmark in CI (headless where possible) plus a manual script for reference machines

### Text model
- [ ] Multicursor (selection set with merge/normalise), property-tested
- [ ] Undo tree with grouping (typing runs, multi-cursor edits as one step)
- [ ] Grapheme-aware motions (`unicode-segmentation`), word motions
- [ ] Line-ending and encoding detection; save preserves them

### Editor surface
- [ ] Horizontal scroll, soft wrap, IME cursor rect for multiple carets
- [ ] Background shaping ahead of the scroll direction; style-aware line cache
- [ ] Damage tracking: redraw only changed regions or skip idle frames
- [ ] Manual IME verification: fcitx5 and IBus on Wayland and X11 (CJK input)
- [ ] Clipboard (Wayland/X11, primary selection)

### Accessibility
- [ ] Verify the AccessKit tree with Orca. Design full-document exposure for a virtualised editor
- [ ] Re-check the transitive advisories (zbus stack, quick-xml, ttf-parser) ignored in `deny.toml`

### Workbench
- [ ] Layout: activity bar, side bar, editor groups with tabs, panel, status bar
- [ ] Widget toolkit basics: focus, hit testing, lists/trees (virtualised), scroll containers, popups, menus
- [ ] Command registry with VS Code-compatible command IDs; command palette (fuzzy)
- [ ] Keybinding engine with VS Code `when`-clause semantics; default keymap
- [ ] Settings (JSON with comments), VS Code `settings.json`/`keybindings.json` import

### Features
- [ ] Open folder, file tree (`ignore` crate, `notify` watcher)
- [ ] Fuzzy file open, workspace search (ripgrep-style, `grep-*` crates)
- [ ] Find/replace in buffer (regex, multi-cursor "select all matches")
- [ ] tree-sitter highlighting with incremental reparse; grammar loading strategy
- [ ] Themes: own default dark/light themes; VS Code theme import (colors, TextMate scopes, semantic tokens)
- [ ] LSP client: diagnostics, completion, hover, go-to-definition (`lsp-types`; reuse `patina-exthost::rpc` framing)
- [ ] Integrated terminal (`alacritty_terminal`, license check first)

### Quality
- [ ] Criterion benches for each budgeted metric; numbers in `docs/perf.md`
- [ ] Generated third-party license bundle (`cargo-about` or similar) for releases

## Phase 2: extension compatibility (outline)

- [ ] Protocol v1 between core and host (document sync, provider registration, cancellation)
- [ ] `vscode.*` namespaces: commands, workspace, window, languages providers, diagnostics, status bar, tree views, configuration
- [ ] Port MIT modules from microsoft/vscode where cheaper (`extHostTypes`, URI, type converters), with headers and notices
- [ ] Open VSX client: search, install, update (user-initiated only), signature verification
- [ ] Top 30 open extensions tracked in `docs/compat.md`
- [ ] Webview bridge via wry
- [ ] Node runtime packaging (pending maintainer decision)

## Phase 3: breadth (outline)

- [ ] DAP UI, git UI (`gix`), tasks, remote development, settings UI, keybinding compatibility, wider API coverage driven by `docs/compat.md`
