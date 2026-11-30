# Performance log

Budgets come from `CLAUDE.md`. A budget counts as **met** only with a
measurement recorded here. Record the machine, the commit and the command
for every number.

## Reference machine A

- Linux 6.18.63, NixOS 26.05, Wayland session
- AMD Renoir iGPU (RADV, Mesa 26.3.1). The Vulkan loader also sees NVIDIA,
  lavapipe and nouveau ICDs plus Steam implicit layers
- Rust 1.95.0 (release profile), Node 24.22.1
- Date: 2026-11-28, Phase 0 spikes (uncommitted working tree on `58b6455`)

## Budget status (Phase 0)

| Budget | Target | Measured | Status |
|---|---|---|---|
| Cold start to interactive window | < 150 ms | 185–200 ms (Vulkan, early-thread init); 71–82 ms (GL backend) | **Not met** with Vulkan; met with GL. See "Startup" |
| Idle RAM, no extensions | < 150 MB | 126–128 MB RSS; ~98 MB PSS; ~22 MB anonymous | Met at RSS level, with little headroom. Most of it is driver code |
| Keystroke-to-pixel, 10k-line file | < 8 ms p99 | 1.26 ms p99 (input → GPU done) | Met **for our share** (excludes compositor and scan-out) |
| Open + scroll 100 MB file | no freeze | Load 173 ms off the UI thread; window shown first. Worst-case page-jump scroll p99 7.8 ms/frame | Met for the spike |
| Lazy extension host | starts only on activation | Verified: no process until the first command; 28–30 ms to ready | Met |

M10 update (end of Phase 1): **all four budgets re-measured and met**
on machine A with the desktop in use (load ~4). Startup 77 ms p50 with a
folder (n=19; **met**); idle RSS 132 MiB with a folder, 141 MiB with a
3,500-line file open, 0 CPU ticks in 10 s in 5 of 5 runs (**met**);
keystroke → GPU done p99 3.8 ms in a 10k-line Rust file (**met** for our
share); 100 MB page-jump scrolling p99 7.8–8.1 ms, worst frame 9.7 ms
(**met**, no freeze). Re-measured against VS Code 1.119 for the README.
See "M10".

M9 update: the integrated terminal. Keystroke → GPU done in a
10k-line Rust file is **3.3–3.6 ms p99** without a language server and
**5.5–5.8 ms p99 with rust-analyzer attached** (**met** for our share;
first end-to-end confirmation since M6, covering M7 and M8 too).
Startup with a terminal opened before the first frame: +3 ms p50 over
a panel-only start (115 vs 112 ms interleaved, n=20; **met**) after
warming bold monospace on the font thread (cold, it cost the first frame
~9 ms). Paging a full terminal screen per frame: 2.8 ms p50, 6.3 ms p99
to GPU done. Idle with a terminal: 0 CPU ticks in 10 s, RSS 134 MiB
(**met**); +1–2 MB RSS and 2 threads per terminal. See "M9".

M8 update: language servers add **~0.005 ms** of UI-thread work per
keystroke (sync + completion request; p50 0.033 → 0.035 ms for key
handling, headless, with rust-analyzer attached to a 10k-line file).
Handling a 10,229-item completion reply costs **3.7 ms worst case** on
the UI thread (was 7.4 ms before capping the list at the best 500 and
scoring each item once); filtering an open list per key 0.14 ms p50,
1.2 ms max. Every server call is asynchronous. The GUI keystroke → GPU
bench could **not** be run (the session was locked: the compositor gave
no frames), so the budget is not re-confirmed end to end. See "M8".

M7 update: syntax highlighting adds **0.19 ms** of UI-thread work per
keystroke in a 12k-line Rust file (tree edits + highlight query over the
visible 60 lines, headless criterion bench; the editor also queries the
page ahead for prefetching, est. +0.16 ms); the worker's incremental
reparse is 0.35 ms. The end-to-end keystroke → GPU bench
(`--bench-type`) and startup/idle were **not re-run** this milestone
(the desktop was in use; no windows were opened): budgets are not
re-confirmed for M7 until those runs. See "M7: syntax and themes".

M6 update: file watching, `.gitignore` handling, Quick Open, find and
search keep startup at 84 ms p50 with a folder (**met**), idle at 0 CPU
ticks and RSS 127 MiB (**met**). Keystroke → GPU done p99 2.6 ms
(baseline), 3.4 ms with the find bar open (no matches) and 6.0 ms with
10,000 matches in a 10k-line file (**met** for our share). See "M6: the
workspace".

M5 update: the full workbench (activity bar, explorer, editor groups,
panel, status bar, keybinding engine) costs ~10 ms of startup: 89–95 ms
p50 (M4: 80 ms), still **met**. Keystroke → GPU done p99 2.7–3.0 ms
(**met** for our share; keys now go through the keybinding engine),
100 MB scroll p99 7.5–7.8 ms, idle RSS 131 MiB (**met**, 19 MB headroom)
and 0 CPU ticks in 10 s. See "M5: the workbench shell".

M4 update: keystroke → GPU done through the real editor widget and
toolkit is 3.0–3.7 ms p99 (met for our share), 100 MB worst-case scroll
p99 7.3–8.4 ms, startup still 80 ms p50. See "M4: the editor view".

M3 update (the real `patina` binary, not the spike): **GL is now the
Linux default (decision D5)**, cold start to first presented frame 81 ms
p50 (**met**; Vulkan, now only a fallback, 198 ms); idle RSS 127–129 MiB
(met), idle CPU 0 ticks in 10 s. Details in "M3: the `patina` binary opens
a window".

## M10: Phase 1 exit measurements (2026-11-30)

Machine A, release build of the M9 tree plus the M10 changes (no code
changes on the measured paths), GL backend, Wayland (KDE). The desktop
was in use (load average 3.7–4.9), so startup numbers are a little
noisy on both sides. Scratch `PATINA_HOME`; `--no-lsp` everywhere unless
stated (VS Code ran with no extensions either).

### Patina

| Measurement | Command | Result |
|---|---|---|
| Startup, folder | `scripts/bench-startup.sh -n 20 -- target/release/patina --startup-report --no-lsp .` | first run 329 ms (after a rebuild); warm n=19: min 74.8, **p50 76.7**, p90 79.6, max 79.7 ms |
| Startup, empty window | `scripts/bench-startup.sh -n 20` | first 78.2; warm min 74.9, **p50 77.3**, p90 81.0 ms |
| Keystroke → GPU done, 10k-line Rust file | `patina --no-lsp --bench-type 1000 <crate>/src/main.rs` | p50 2.08, **p99 3.78**, max 10.7 ms (CPU to present p99 2.87 ms); RSS at end 178 MiB |
| 100 MB scroll, distinct ~78-char lines (1.33M lines; `{i:08d} let value_{i} = compute(…, "item-…") + offset; // line {i}`) | `patina --no-lsp --bench-scroll 500 big.txt`, 2 runs | p50 7.37 / 7.14, **p99 7.84 / 8.14**, max 9.7 / 9.4 ms; 7,927 / 8,337 lines shaped ahead; RSS 255 MiB |
| Stripped binary | `strip` of `target/release/patina` | 33.0 MB (M3: 16.4 MB; grammars, LSP and terminal since) |

A first scroll run on a file of one repeated line gave p99 3.4 ms: every
line hits the shaped-line cache. Not representative; the table uses
distinct lines.

Idle and memory: launched, then sampled at 3 s and 13 s with a
process-tree sum of `smaps_rollup` and `utime+stime` (the same method as
for VS Code below; `scripts/measure-idle.sh` gives the main process
only):

| Scenario | Processes | PSS | Anonymous | RSS sum | CPU ticks at 3 s | Ticks 3–13 s |
|---|---|---|---|---|---|---|
| `patina .` (2 runs) | 1 | 72 MiB | 29 MiB | 132 MiB | 10–11 | **0** |
| `patina crates/patina-workbench/src/shell.rs` (3,467 lines; 2 runs) | 1 | 81–82 MiB | 36 MiB | 141–142 MiB | 18 | **0** |
| same file + `--command workbench.action.terminal.toggleTerminal` | 2 (patina + shell) | 86 MiB | 39 MiB | 150 MiB | 20 | **0** |

### VS Code 1.119.0, same session

Throwaway profile as in "Comparison with VS Code" (telemetry, updates,
experiments, startup editor, tips and AI features off; workspace trust
off), `--disable-extensions`, `--new-window`, this repository as the
folder.

| Measurement | Method | Result |
|---|---|---|
| Startup | `--prof-append-timers` ("workbench ready" from process start), 7 runs | 945, 1241, 1302, **1387**, 1426, 1601, 1685 ms |
| Folder open (2 runs) | process-tree sum at 15 s and 25 s | 12 processes; PSS 837 / 847 MiB; anonymous 667 / 678 MiB; RSS sum 1,528 / 1,537 MiB |
| Folder + the same 3,467-line file (2 runs) | same | 12 processes; PSS 870 / 849 MiB; anonymous 700 / 678 MiB; RSS sum 1,560 / 1,537 MiB |
| CPU while starting | ticks summed over the tree at 15 s | 963–1,006 (~10 s of CPU) |
| CPU while idle | ticks between 15 s and 25 s, no input | 2, 21, 47, 23 |
| Package size | `du -sh` of the store path | 638 MB (closure with dependencies 1.58 GB) |

Not measured on VS Code: keystroke latency and large-file scrolling (no
comparable harness). VSCodium: not installed, not measured; installing it
would have meant a download, so it was skipped.

Compared with 2026-11-28 (M3 preview vs VS Code): Patina's startup is
unchanged (81 → 77 ms); anonymous memory is the same 29 MiB and RSS
about the same (129 → 132 MiB), but PSS went *down* (107 → 72 MiB).
PSS divides shared pages among the processes mapping them, so it moves
with whatever else maps the same libraries and driver; not investigated
further. VS Code
measured slower and larger today (838 ms → 1.39 s median; PSS 774 →
842 MiB), likely the load on the machine and the larger repository.

### D5 re-check: GPU backend and display server

`bench-startup.sh -n 12 -- patina --startup-report --no-lsp .`, same
session:

| Backend / session | First run | Warm p50 (n=11) | p90 |
|---|---|---|---|
| GL (default), Wayland, AMD iGPU | 90.6 ms | **77.1 ms** | 79.6 ms |
| `WGPU_BACKEND=vulkan`, Wayland, AMD iGPU | 1,733 ms (loader cold) | 171.3 ms | 176.2 ms |
| GL, X11 (XWayland; `WAYLAND_DISPLAY` unset) | 81.5 ms | 91.1 ms | 94.8 ms |
| NVIDIA offload (`__NV_PRIME_RENDER_OFFLOAD=1`, NVIDIA EGL vendor) | 556 ms | 308.7 ms (n=5) | 319 ms |

GL stays the right default here (D5 holds): Vulkan is 2.2× slower to the
first frame, X11 works and costs ~14 ms more. With NVIDIA offload, GL
did not come up on the NVIDIA EGL vendor and Patina fell back to Vulkan
on the RTX 3050 Ti (log: `backend="vulkan" adapter=NVIDIA GeForce RTX
3050 Ti Laptop GPU`), 309 ms including waking the dGPU. The fallback
works; why GL fails there was not investigated. Other GPUs/machines:
still not checked (needs hardware).

### CI

The `benches` job runs every criterion bench in `--quick` mode: pushes to
`main` save a `main` baseline (cached), pull requests print the change
against it. It does not fail on regressions (shared runners are too
noisy); budgets stay measured here, on machine A.

## M9: integrated terminal (2026-11-30)

Machine A, uncommitted working tree on `bae7820`, release profile, GL,
Wayland (KDE). The desktop was in use during these runs (pointer
movement over the window), so expect some noise; machine A's baseline
startup measured 100–112 ms p50 today versus 84 ms in M6 (same binary
modes; Mesa 26.1.8 this run).

### Startup with a terminal

`scripts/bench-startup.sh -n 20 -- target/release/patina --startup-report
[--command workbench.action.terminal.focus] .` and an interleaved loop of
the two modes (`startup_first_frame_ms`, 20 runs each, alternating):

| Mode | p50 | p90 |
|---|---|---|
| Problems panel shown (baseline) | 112.0 ms | 122.8 ms |
| Terminal shown, shell spawned before the first frame | 115.3 ms | 121.4 ms |

**Budget (< 150 ms): met.** Spawning the shell takes 1.2–2.3 ms on the
UI thread (`openpty` + fork/exec, logged as `terminal started
spawn_ms`). Before warming bold monospace in `FontInit`, the terminal's
first frame took ~20 ms of CPU instead of ~11 ms: the shell prompt is
bold and the bold face was loaded and parsed on the UI thread. The font
thread now warms monospace 700 as well (it still finishes at 40–60 ms,
well before the GPU at ~85 ms).

### Idle

`PATINA_HOME=<scratch> scripts/measure-idle.sh --no-lsp [--command
workbench.action.terminal.focus] .` (new this milestone; the M6 method:
`/proc/<pid>/stat` utime+stime from 3 s to 13 s):

| | CPU ticks | RSS | Anonymous | PSS | Threads |
|---|---|---|---|---|---|
| no terminal | 0 | 132.4 MiB | 29.6 MiB | 87.1 MiB | 16 |
| one terminal (bash), pointer moving over the window | 3 | 133.5 MiB | 30.6 MiB | 88.2 MiB | 18 |
| one terminal (bash), no input (`scripts/measure-idle.sh`) | **0** | 134.1 MiB | 30.6 MiB | 88.7 MiB | 18 |

**Budget (< 150 MB): met** (RSS); **0 CPU ticks** with a terminal when
nothing touches the window. The 3 ticks of the second row were input: a
trace (`--log-level=patina_ui=trace`) of that setup shows 520
pointer-move events from the desktop user and frames only after
pointer/focus events; after the prompt's frame the terminal caused none.
Per terminal: alacritty's PTY reader thread and our join thread.

### Paging through terminal scrollback (GUI)

`target/release/patina --bench-terminal-scroll 500 .`: a terminal in the
panel (25 rows × ~170 columns at the default size), 10,000 colored lines
fed straight into the emulator (bold, 16/256 colors, dim, backgrounds),
one wheel event of a full page per frame, so every row is new each
frame:

| | p50 | p99 | max |
|---|---|---|---|
| CPU to present | 2.57 ms | 4.78 ms | 8.35 ms |
| to GPU done | 2.76 ms | 6.25 ms | 9.39 ms |

25 rows shaped per frame (no prefetching for terminals yet).

### Emulation cost (criterion, `cargo bench -p patina-terminal`)

| Bench | Time |
|---|---|
| `parse_10k_colored_lines` (1.25 MiB of SGR-heavy output into a 200×50 grid with scrollback; the I/O thread) | 49.9 ms (25 MiB/s) |
| `build_rows_200x50` (a full screen to text runs and backgrounds; UI thread, before shaping) | 235 µs |

alacritty's I/O thread parses at most 64 KiB per lock, so the UI waits at
most a few milliseconds for the grid during an output flood; the UI
gets one wakeup per painted frame, not one per read.

### Keystroke → GPU done (10k-line Rust file)

`target/release/patina [--no-lsp] --bench-type 1000 <generated crate>/src/main.rs`
(9,999 lines, `fn f{i}(x: u32) -> u32 { … }`), two runs each:

| | p50 | p99 | max |
|---|---|---|---|
| `--no-lsp` | 1.95 / 1.96 ms | 3.57 / 3.32 ms | 10.1 / 8.5 ms |
| rust-analyzer attached | 4.44 / 4.35 ms | 5.47 / 5.82 ms | 10.1 / 14.6 ms |

**Budget (< 8 ms p99): met for our share.** With rust-analyzer, CPU to
present is unchanged (p99 3.4–3.5 ms); the extra time is the GPU wait
while the server works on other cores. RSS at the end of the LSP run
was 178–186 MiB (a bench, not idle; rust-analyzer's memory is its own
process).

## M8: language servers (2026-11-29)

Machine A, uncommitted working tree on `54491d9`, release profile,
rust-analyzer 2026-06-01 (from `nix-shell`). **Headless only**: the
desktop session was locked, so `patina --bench-type` opened a window
that never got a frame callback; no GUI numbers this milestone.

### A real server through the client (`lsp-probe`)

`cargo run -p patina-lsp --example lsp-probe -- crates/patina-lsp/src/client.rs rust 'self.lines('`
(debug build of the probe; the server does the work):

| Step | First | Second |
|---|---|---|
| `initialize` → `initialized` | 25 ms | |
| First diagnostics (rust-analyzer loads the workspace, `cargo metadata`, indexing) | 38 s (cold; first run on this tree) | |
| Hover | 687 ms (answered "content modified" while indexing) | 59 ms |
| Completion (238 items) | 995 ms | 128 ms |
| Definition | 8.3 ms | 2.8 ms |
| Document symbols (115) | 69 ms | 20 ms |
| Shutdown | 2.0 s (busy server: waits 1.5 s for the reply, then `exit`) | |

UTF-8 positions were negotiated (no UTF-16 conversion needed).

### UI-thread cost (`lsp_keystroke_cost`, headless)

`PATINA_LSP_BENCH=<crate>/src/main.rs cargo test --release -p
patina-workbench lsp_keystroke_cost -- --ignored --nocapture`. A
generated 10,000-line Rust crate (`fn f{i}(x: u32) -> u32 { … }`).
Real `Ui` on `MonoMeasure` (no shaping, no GPU), the shell's message
loop driven by hand. 400 keys alternating `x` / Backspace at the start
of the file, 25 ms between keys (every `x` asks for completions; the
next key cancels a request still running, so lists rarely open);
highlighting on in both runs.

| | LSP off (`no_lsp`) | rust-analyzer |
|---|---|---|
| Key handling incl. actions (sync, completion request) | p50 0.033 ms, p99 0.12 ms | p50 0.035 ms, p99 0.17 ms |
| Layout + paint (mono, with highlighting) | p50 1.45 ms, p99 3.6 ms | p50 1.52 ms, p99 4.3 ms (rust-analyzer busy on other cores) |

With the list open (20 rounds: Enter, `f`, wait for the list, `1`, `2`):

| | Time |
|---|---|
| Completion reply with 10,229 items (filter, sort, rows) | p99/max **3.7 ms** (7.4 ms before keeping only the best 500 rows and scoring each item once) |
| Filtering key with the list open | p50 0.14 ms, max 1.2 ms |

Position conversion, edit merging and JSON happen on the client thread.
The remaining reply cost is scoring all items and dropping the old list
(each item keeps the server's JSON for `completionItem/resolve`); moving
filtering to a worker is an option if large lists matter.

### Found on the way: first parse starved by typing (M7, fixed)

The first measurements showed paint 4× slower with LSP on. The cause was
the baseline: typing every 25 ms right after opening the file, the
syntax worker cancelled the **first** full parse (110 ms here) for every
newer edit and never finished, so the file stayed uncolored for the
whole 10 s run. Fixed in `crates/patina-syntax/src/worker.rs` (a parse
without a previous tree is never cancelled); regression test
`edits_during_the_first_parse_do_not_starve_it` (fails before the fix).

### Not measured

Keystroke → GPU done p99 with completion lists showing, startup and
idle RSS/CPU with a server running (idle with rust-analyzer: our
process should stay at 0 ticks, the server's own RSS is separate and
large: rust-analyzer is typically hundreds of MB). Commands:
`target/release/patina --bench-type 1000 <10k-line .rs in a Cargo
project>` with and without `--no-lsp`.

## M7: syntax and themes (2026-11-29)

Machine A, uncommitted working tree on `74bf467`, release profile,
criterion median estimates (`--warm-up-time 1 --measurement-time 3–4`).
**Headless only**: no GUI benches were run (the maintainer's desktop was
in use), so startup, idle and keystroke → GPU numbers are from M6 and
are not re-confirmed with highlighting on.

### Highlighting (`cargo bench -p patina-syntax --bench highlight`)

Test file: Patina's `shell.rs` + `view.rs` + `ui.rs`, repeated to 12,191
lines of Rust (125 injected layers: macro token trees).

| Step | Thread | Time |
|---|---|---|
| Keystroke: edit the trees, query highlights for 60 visible lines | UI | **0.19 ms** |
| Query 60 lines, unchanged tree (scrolling to a new page) | UI | 0.16 ms |
| Incremental reparse after one keystroke, until the trees are adopted | worker | **0.35 ms** (was 21–30 ms before injection reuse and changed-range injection queries) |
| Full parse on open (with 125 injections) | worker | 110 ms (82 ms for the first parse in the run) |
| Compile highlight + injection queries, first file of a language | worker | Rust 26 ms, Markdown 7 ms, Markdown inline 6 ms, Bash 13 ms (debug log of a release run) |

The UI thread never parses: until the first parse arrives (one or two
frames after a file opens) the text is plain. Batches of more than 64
edits (thousands of carets) skip tree editing on the UI thread: plain
text until the reparse lands.

### Shaping colored lines (`cargo bench -p patina-ui --bench shaping`)

One 70-char Rust line, system monospace (needs fonts, no GPU), a new
text every iteration:

| Line | Time |
|---|---|
| Plain | 150 µs |
| 12 colored spans, 2 italic | 177 µs (+18 %) |

So a page of ~50 new colored rows would cost ~9 ms if shaped on the UI
thread. They are not: rows ahead in the scroll direction are hinted
*with their colors* to the shaping worker (`TextMeasure::prefetch_rich`;
highlights are queried for the visible rows plus the page ahead in one
query), as plain rows were since M4. The page-jump scroll bench on a
highlighted file was not run (no windows this session).

### Build footprint

Stripped release binary: 29.6 MiB. The 12 grammar crates' code + data
(parse tables) total ~7.6 MiB (`size` of their rlibs; TypeScript + TSX
2.7 MiB, Bash 1.3 MiB, Rust 1.1 MiB). Not compared against an M6 build
of the same toolchain (that would have meant a second full release
build on a desktop in use).

## M6: the workspace (2026-11-29)

Machine A, uncommitted working tree on `090205d`, release build, GL,
Fifo, `PATINA_HOME` in a scratch directory. Criterion numbers are the
median estimate (`cargo bench`, `--warm-up-time 1 --measurement-time
3–4`). Test files as in M5 (generated Rust-like lines of ~50 bytes).

### Startup and idle

| Command (`scripts/bench-startup.sh -n 20`) | First run | Warm p50 / p90 / max |
|---|---|---|
| `-- target/release/patina --startup-report $PWD` (this repository: explorer, watcher) | 78.8 ms | **84.0 / 92.7 / 99.1 ms** |
| empty window | 84.2 ms | **84.0 / 91.7 / 93.0 ms** |

**Budget (< 150 ms): met**; no slower than M5 (89–95 ms; this run's
machine state was a little faster). The watcher starts in `setup` and
watches the root only (non-recursive inotify watches on shown folders,
see `patina_workspace::watch`); folder listings are read off the UI
thread as before.

Idle, `patina <this repository>`, 3 s to 13 s after start, no input:
**0 CPU ticks**, RSS 127 MiB (130,108 kB), anonymous 29 MiB, PSS 59 MiB,
16 threads. **Budget (< 150 MB): met.** The watcher's debounce thread
blocks in `recv_timeout(1 h)` while nothing changes; inotify blocks in
the kernel.

### Keystroke → GPU done with the find bar open (10k lines, 1000 keys)

`patina --bench-type 1000 [--command 'editor.actions.findWithArgs
{"searchString":"…"}'] 10k.rs`. Every edit recomputes the matches of the
whole file (no debounce, so highlights never lag behind the text).

| Find bar | p50 / p99 / max |
|---|---|
| closed (baseline, this run) | 1.39 / 2.49 / 11.1 ms; 1.47 / 2.61 / 11.5 ms |
| `needle` (no match) | 1.68 / 3.37 / 10.0 ms |
| `compute` (10,000 matches, one per line) | 3.64 / 5.97 / 13.5 ms |

**Budget (< 8 ms p99): met for our share**, also in the pathological
10,000-match case. Before two fixes the no-match case was 2.54 / 4.97 ms:
`Ui::update` restyled the editor on every highlight change (now
`Ui::update_paint`), and the count label was re-set (and re-laid out) on
every keystroke even when unchanged. If this ever matters, VS Code's
approach is to debounce match updates by 100 ms and map highlights
through edits.

### In-buffer find (`cargo bench -p patina-text --bench find`)

| Buffer | `find_all` no match | `find_all` 19,999+ (capped) | regex `input\[9\d\]` | `find_next` nearby |
|---|---|---|---|---|
| 10k lines (500 KB) | 53 µs | 1.43 ms | 0.50 ms | 128 µs |
| 2M lines (100 MB) | 21.1 ms | 2.93 ms | 15.4 ms | 130 µs |

Lines are searched in ~64 KB blocks of whole lines (one regex run per
block); a block where a match spans a line break is searched again line
by line, so VS Code's per-line semantics hold (property-tested against a
line-by-line reference with 16-byte blocks). The first version ran the
regex per line: 0.99 ms (10k) and 198 ms (100 MB) for no match. In files
over 16 M chars typing in the find field does not search; Enter does
(~21 ms).

### Quick Open (`cargo bench -p patina-workspace --bench workspace`)

100,000 synthetic paths, 3–6 folders deep (`synthetic()` in the bench),
best 200 shown:

| Query | Time |
|---|---|
| `e` (nearly all match) | 7.2 ms |
| `edr` | 15.0 ms |
| `editor` | 11.8 ms |
| `srcwidgetsview` | 1.3 ms |
| `zzzq` (prefilter rejects all) | 0.17 ms |
| typing `editorview` one char at a time (10 searches, narrowing) | 69.9 ms total, ~7 ms per keystroke |

First version (the palette's matcher per path): 32 / 44 / 31 ms and
231 ms for the typing sequence. Changes: a 64-bit char-bag prefilter, a
byte-level scorer for ASCII paths with precomputed lowercase bytes and
bonuses and a banded two-row DP (same scores as the palette matcher,
unit-tested), sort keys computed once, narrowing on extended queries,
match positions only for the shown rows. Still synchronous on the UI
thread: fine for repositories up to ~100k files; a worker thread is the
next step if needed.

### Walking and searching a real tree

`PATINA_BENCH_TREE=~/.cargo/registry/src` (835 crates, 40,327 files,
warm page cache):

| Operation | Time |
|---|---|
| `list_files` (Quick Open index; `.gitignore` + excludes) | 27.4 ms |
| workspace search `fn main` (literal, all files) | 92.2 ms |

Both run on worker threads; search results stream to the view every
50 ms. Search-on-type waits 300 ms after the last keystroke (VS Code's
`search.searchOnTypeDebouncePeriod`).

## M5: the workbench shell (2026-11-29)

Machine A, uncommitted working tree on `818aea0`, release build, GL,
Fifo. `PATINA_HOME` points at a scratch directory, so settings are the
defaults; benches use the default layout (`--bench-*` ignores the saved
one). Test files are generated Rust-like lines of ~50 bytes (denser than
M4's ~38): 10k lines = 500 KB; 100 MB = 2.35M lines.

### Startup

| Command (`scripts/bench-startup.sh -n 20`) | First run | Warm p50 / p90 / max |
|---|---|---|
| empty window (an untitled editor) | 90.4 ms | 94.7 / 164.6 / 169.3 ms |
| same, second series | 92.9 ms | **91.8 / 97.2 / 99.0 ms** |
| `-- target/release/patina --startup-report $PWD` (this repository, explorer) | 87.2 ms | **89.2 / 94.5 / 94.6 ms** |

**Budget (< 150 ms): met.** The first series had two outliers at
~165 ms (p90); the second had none. Breakdown from
`PATINA_LOG=patina_ui=debug ... --startup-report` (three runs): GPU ready
at 75–85 ms (as before, driver-bound), then the first frame's CPU part is
8.5–8.7 ms, of which painting the tree is 0.1 ms. The rest is glyph and
icon rasterisation and upload for a fuller window (explorer rows,
activity icons, tab, status items). Not profiled further; M10 can look at
pre-rasterising icons on the font thread.

### Keystroke → GPU done (type `x`, then Backspace, alternating)

Keys now pass the keybinding engine first: `x` misses it (a set lookup
on the first key press), Backspace resolves to `deleteLeft` with its
`when` clause and is posted to the editor as a command.

| File | Input → GPU done p50 / p99 / max |
|---|---|
| 10k lines, run 1 | 1.39 / 2.70 / 11.6 ms |
| 10k lines, run 2 | 1.51 / 2.86 / 11.2 ms |
| 100 MB | 1.36 / 3.01 / 8.5 ms |

**Budget (< 8 ms p99): met for our share** (compositor and scan-out not
included). Same range as M4 (p99 3.0–3.7 ms).

### Scrolling a 100 MB file (jump 1.37 viewports per frame)

| Run | Frame → GPU done p50 / p99 / max | Lines shaped ahead |
|---|---|---|
| 1 | 3.20 / 7.55 / 10.3 ms | 15,710 |
| 2 | 3.45 / 7.80 / 10.2 ms | 15,268 |

Same as M4. RSS at the end: 250 MiB.

### Idle

`patina <this repository>`, measured from 3 s to 13 s after start with no
input: **0 CPU ticks**, RSS 131 MiB, PSS 85 MiB, anonymous 29 MiB
(M3: 127–129 / ~107 / ~29). **Budget (< 150 MB): met**, 19 MB headroom
at RSS level. Tooltips use a one-shot wakeup 0.6 s after the pointer
moves, so a resting pointer costs nothing either.

## M4: the editor view in the real toolkit (2026-11-28)

Machine A, uncommitted working tree on `c1a481a`, release build, GL
backend. Present mode is **Fifo**: `--bench-*` asks for Immediate/Mailbox,
but this GL driver only offers Fifo. Timings run from injecting the input
until the GPU has finished the frame (`wait_idle`), as in the spike.
Compositor latency and scan-out are not included.

Files are generated (Rust-like lines, ~38 bytes each). They are a little
denser than the spike's: 10k lines = 344 KB (spike: 497 KB), 100 MB =
2.64M lines (spike: 2.0M).

Commands (with `PATINA_HOME` set to a scratch dir):

```bash
target/release/patina --bench-type 1000 10k.rs
target/release/patina --bench-type 1000 100mb.rs
target/release/patina --bench-scroll 500 100mb.rs
PATINA_NO_PREFETCH=1 target/release/patina --bench-scroll 500 100mb.rs
scripts/bench-startup.sh -n 20
```

### Keystroke → GPU done (type `x`, then Backspace, alternating, line 1)

| File | CPU → present p50 / p99 | Input → GPU done p50 / p99 / max |
|---|---|---|
| 10k lines, run 1 | 1.01 / 2.45 ms | 1.24 / 3.04 / 11.8 ms |
| 10k lines, run 2 | 1.00 / 2.58 ms | 1.24 / 3.22 / 10.2 ms |
| 100 MB, 2.64M lines | 0.95 / 2.46 ms | 1.22 / 3.67 / 9.1 ms |

**Budget (< 8 ms p99): met for our share** (p99 ≤ 3.7 ms). That is slower
than the spike (1.27 ms p99). Likely causes, not yet profiled: the
whole widget tree is laid out and painted per keystroke (the status bar
label changes with the caret position, which requests layout), per-row
width measurement, and Fifo presentation. The max values (9–12 ms) are
single outliers; the frame budget is 8 ms. Profiling is an M10 item.

### Scrolling a 100 MB file (worst case: jump 1.37 viewports per frame)

| Variant | Frame → GPU done p50 / p99 / max | Lines shaped ahead |
|---|---|---|
| Shaping ahead on the worker, run 1 | 3.69 / 8.43 / 10.6 ms | 10,670 |
| Shaping ahead on the worker, run 2 | 3.42 / 7.27 / 10.2 ms | 11,120 |
| `PATINA_NO_PREFETCH=1` | 5.86 / 7.81 / 9.4 ms | 0 |

Loading through `io::load` on the background thread: 212–274 ms; the
window stays responsive meanwhile. The worker lowers the median by ~40 %,
but **not the p99**: with back-to-back page jumps (no idle time between
frames) the UI thread often reaches a page before the worker has shaped
it, and then shapes it itself (up to 64 lines in one frame). Normal
scrolling moves a few rows per frame and gives the worker a page of lead.
"No freeze" holds (worst frame 10.6 ms, nothing blocks on the load). RSS
with the 100 MB file: ~247 MB (spike: ~243 MB).

### Startup with the editor in the shell

`scripts/bench-startup.sh -n 20`, empty window: first run 75.4 ms, warm
p50 80.0 ms, p90 88.0 ms, max 89.2 ms (M3: 81 ms p50). **Still met.** The
shaping worker and the clipboard start lazily, so neither is on the
startup path.

## M3: the `patina` binary opens a window (2026-11-28)

Machine A, uncommitted working tree on `4a77a1d`, release build. `patina`
now shows the preview shell (side bar with a virtualised file list loaded
off the UI thread, text input, buttons, scroll view, status bar).
`--startup-report` prints `startup_ready_epoch_ns` after the first frame
has been presented **and** the GPU has finished it (same definition as the
spike's `--exit-after-first-frame`).

### Startup (external, `scripts/bench-startup.sh`)

| Command | First run | Warm p50 / p90 (n = 19) |
|---|---|---|
| `patina --startup-report` (Vulkan, early thread) | 208 ms | **198 / 203 ms** |
| `WGPU_BACKEND=gl patina --startup-report` | 78 ms | **81 / 89 ms** |
| `patina --startup-report .` (folder, GL remembered from an earlier run; n = 9) | 82 ms | 81 / 83 ms |

In-process breakdown (`--log-level patina_ui=debug`), Vulkan: window
created at 21 ms; Vulkan instance 131 ms, adapter +26 ms, device +23 ms on
the early thread; GPU ready (surface + pipelines) at 183 ms; first frame
CPU work 5.4 ms (layout + paint 1.5 ms); GPU wait 1.2 ms; first frame at
189 ms. GL: GPU ready at ~66 ms, first frame at ~77 ms.

Two fixes found while measuring:

- The first paint spent **18 ms** loading font faces on the UI thread.
  The font thread now shapes a warm-up sample in the UI and monospace
  families (all theme weights) after discovery (discovery 14 ms, warm-up
  +23 ms, both hidden behind GPU init). First paint is now 1.5 ms.
- `RunOptions::new` spawned a second font-discovery thread that ran in
  parallel with the one from `main()`. Removed.

**Budget (< 150 ms): met with GL (81 ms p50), not met with Vulkan
(198 ms p50).** Vulkan's cost is the loader (instance creation 131 ms: 14
ICDs plus Steam layers on this machine).

**Decision D5 (2026-11-28): GL is the Linux default**, Vulkan the
fallback (started synchronously only if GL fails). Re-measured after the
switch, with icons in the shell:

| Command | First run | Warm p50 / p90 (n = 19) |
|---|---|---|
| `patina --startup-report` (GL default) | 82 ms | **80 / 84 ms** |
| `patina --startup-report .` (GL default, folder) | 85 ms | 81 / 85 ms |
| `WGPU_BACKEND=vulkan patina --startup-report` | 200 ms | 198 / 211 ms |

If the default backend fails, `patina` writes the one that worked to
`$state/gpu-fallback` and starts with it next time; when the default
works again the file is removed. A backend forced with `WGPU_BACKEND` is
never remembered.

### Idle

Command: start `patina .`, wait 3 s, sample `/proc/<pid>/stat` and
`status` over 10 s with no input.

| Backend | CPU ticks in 10 s | Voluntary context switches in 10 s | RSS | PSS | Anonymous |
|---|---|---|---|---|---|
| Vulkan | **0** | 0 | 127 MB | 116 MB | 22.2 MB |
| GL | **0** | 0 | 128 MB | 105 MB | 29.0 MB |

Re-checked after the GL switch (with `--log-level patina_ui=trace`,
counting frames and window events): with no input, 0 frames, 0 window
events and 0 CPU ticks in 10 s. When the pointer moves over the window,
frames follow input only (one run: 144 pointer events, 1 frame for a hover
change). GL idle: RSS 129 MiB, PSS 107 MiB, anonymous 29 MiB.

Idle CPU ≈ 0: the loop sleeps in `ControlFlow::Wait`; animations
(smooth scrolling, momentum) schedule `WaitUntil` frames only while they
run (unit test `wheel_scroll_animates_then_goes_idle`).

**Idle RAM budget (< 150 MB): met at the RSS level (127–128 MB)**, still
with little headroom; our own anonymous memory is 22–29 MB.

### Build footprint

| | ui-spike | patina (M3) |
|---|---|---|
| Unique normal dependencies (`cargo tree -e normal --prefix none \| sort -u`) | 279 | 301 (adds taffy, tracing, etcetera, …) |
| Release binary, stripped | 11.9 MB | 15.7 MB; 16.4 MB with resvg and icons |

Not measured yet in M3: keystroke-to-pixel through the toolkit (the editor
view arrives in M4; the spike's numbers still stand), and a softbuffer CPU
first frame (roadmap item; skipped because GL already meets the budget).

## Comparison with VS Code (2026-11-28, for the README)

Same machine, same day. VS Code 1.119.0 (nixpkgs build), throwaway
profile: `code --user-data-dir $TMP/data --extensions-dir $TMP/ext
--disable-extensions --disable-telemetry --disable-workspace-trust
--new-window .`, with `settings.json` turning off telemetry, updates,
experiments, the startup editor and AI features. No extensions installed.
Patina: release build, GL default, `patina .`.

| Metric | Method | Patina | VS Code |
|---|---|---|---|
| Startup | Patina: `bench-startup.sh` (first frame presented + GPU done). VS Code: `--prof-append-timers` (its own "workbench ready" timer, measured from process start), 6 runs | 81 ms p50 | 1446 ms first run; 817–851 ms warm (median ~838 ms) |
| Processes | process tree of the main process, 15 s after launch | 1 | 10 (main, 5 zygote-forked: renderer/GPU/…, network service, and three Node utility processes: shared process, file watcher, **extension host**) |
| Memory | sum over the tree of `smaps_rollup` | PSS 107 MiB, anonymous 29 MiB, RSS 129 MiB | PSS 774 MiB, anonymous 574 MiB, RSS sum 1.33 GiB (double-counts shared pages) |
| Idle CPU | `/proc/<pid>/stat` utime+stime over 10 s, summed | 0 ticks | 0 ticks |
| On disk | stripped binary vs the store path | 16.4 MB | 632 MB |

The extension host was identified by its `VSCODE_ESM_ENTRYPOINT`
(`vs/workbench/api/node/extensionHostProcess`); VS Code starts it even
with `--disable-extensions` and no extensions installed. VSCodium was not
measured (not installed); it is built from the same source.

Caveat: Patina is a preview shell, not a full editor; re-measure both at
the end of Phase 1 (M10) and update the README.

## Startup, measured externally (M1, from 2026-11-28)

Command: `scripts/bench-startup.sh -n N [-- CMD]`. Wall time from just
before `exec` to the program's ready line, measured by the shell
(`$EPOCHREALTIME`), so it includes exec, dynamic loading and runtime setup.
The first run is reported separately. This is the method for all startup
numbers from Phase 1 on.

| Command | First run | Warm p50 / p90 |
|---|---|---|
| `patina --startup-report` (M1: args, paths, logging with file rotation; no window yet; `startup_init_ms` ≈ 0.14 ms in-process) | 1.50 ms | 1.45 / 1.51 ms (n = 19) |
| `ui-spike --exit-after-first-frame` (Vulkan) | 553 ms (after rebuild) | 213 / 224 ms (n = 7) |
| `ui-spike --exit-after-first-frame` (`WGPU_BACKEND=gl`) | 108 ms | 79 / 82 ms (n = 7) |

So the non-UI part of startup costs ~1.5 ms; the budget question is
entirely GPU bring-up (M3).

## Startup, measured in-process (Phase 0)

Command: `cargo run -p ui-spike --release -- --exit-after-first-frame`
(prints a phase breakdown; `SPIKE_TRACE=1` adds per-step timings;
`WGPU_BACKEND=vulkan|gl` selects the backend). "First frame" means the
first frame was presented *and* the GPU had finished it, measured from the
start of `main()`.

| Configuration | First frame (warm, median of 5) |
|---|---|
| wgpu default (all backends: Vulkan + GL initialised) | ~720 ms (first run after boot: 3.1 s) |
| Vulkan only, initialised after the window | ~240 ms (instance ≈ 135 ms, adapter ≈ 35 ms, device ≈ 27 ms) |
| Vulkan only, initialised on a thread started at `main()` | ~185 ms; ~200 ms after adding AccessKit (adapter creation itself 0.3 ms; the ~15 ms delta is unexplained, likely the hidden-then-shown window round-trip) |
| Vulkan, RADV ICD only, implicit layers off (env override) | ~120 ms |
| GL only | ~75 ms (EGL instance ≈ 50 ms) |
| First run after rebuild (cold driver caches) | 1.6–3.1 s, any configuration |

Other phases: event loop 5–30 ms, window 2–6 ms, system font discovery
(559 faces) 22–50 ms on its own thread, fully hidden behind GPU init.

**Takeaway:** startup is dominated by GPU driver/loader initialisation,
which we only partly control. Phase 1 options, in order of promise:

1. Bring up a single backend with fallback (done in the spike).
2. Initialise on a thread from `main()` (done).
3. Show the first frame via GL or a CPU path (softbuffer) while Vulkan
   initialises, then switch, or just use GL on Linux if its frame times
   hold up.
4. Ask the loader for fewer drivers (e.g. pick the ICD for the adapter we
   used last time). This needs care, because it is environment-specific.

## Memory

Command: start `target/release/ui-spike`, wait 2.5 s, read
`/proc/<pid>/status` and `smaps_rollup`.

| Process | RSS | Notes |
|---|---|---|
| ui-spike, idle, small buffer (Vulkan) | 126–128 MB | PSS 98 MB, anonymous 22.6 MB |
| ui-spike, idle (GL) | ~126 MB | |
| gpui-hello (GPUI 0.2.2), idle | ~118 MB | For comparison (ADR 0001) |
| ui-spike with a 100 MB file loaded | ~243 MB | The rope costs ~1.1× file size |

Largest mappings at idle (Vulkan): libLLVM 28.6 MB, NVIDIA
libnvidia-gpucomp 22.6 MB + glcore 10.5 MB + rtcore 7.5 MB, our binary
9.6 MB, Mesa Vulkan drivers ~20 MB (two Mesa versions loaded: the system
one and the dev shell's). Almost all of it is clean, shared, file-backed
pages. "Idle RAM" should be tracked as RSS **and** private anonymous
memory, because driver mappings vary a lot between machines.

## Keystroke latency

Command: `ui-spike FILE --bench-type 1000`. The edit is applied, the frame
is built and presented, then we wait for GPU completion. Present mode is
Immediate/Mailbox, so vsync is not part of the number. This is the part of
keystroke-to-pixel that Patina controls. Compositor latency and scan-out
add 1–2 refresh intervals and need an external measurement (camera or
`wp_presentation` feedback) in Phase 1.

| File | Backend | CPU → present p50 / p99 | Input → GPU done p50 / p99 / max |
|---|---|---|---|
| 10k lines (497 KB) | Vulkan | 0.57 / 0.76 ms | 0.82 / 1.26 / 3.0 ms |
| 10k lines | GL | 0.72 / 0.97 ms | 0.88 / 1.27 / 2.3 ms |
| 100 MB, 2.0M lines (caret mid-file) | Vulkan | 0.60 / 0.81 ms | 0.85 / 1.36 / 9.0 ms |

## Scrolling a 100 MB file

Command: `ui-spike 100mb.txt --bench-scroll 500`. Each frame jumps 1.37
viewports, so every visible line (~74) is new and must be shaped. That is
the worst case; normal scrolling shapes a few lines per frame.

| Metric | Result |
|---|---|
| Load (background thread, `Rope::from_reader`) | 173 ms |
| Frame time, p50 / p99 / max | 6.7 / 7.8 / 9.9 ms |

Shaping dominates the frame. Phase 1: shape lines on a worker ahead of the
scroll direction, and cache by (line text, style) across frames.

## Text model microbenchmarks

Command: `cargo bench -p patina-text --bench edit`. Since M2 (2026-11-28),
every edit goes through a ChangeSet, the selection set and the undo tree.

| Benchmark | Phase 0 | M2 |
|---|---|---|
| insert + backspace, mid 10k-line buffer | 325 ns | 1.9 µs |
| backspace (fresh buffer each iteration) | 371 ns | 2.3 µs |
| caret down, 10k lines | 957 ns | 1.7 µs |
| read 60 visible lines as `String`s | 31.3 µs | 31.5 µs |
| `Buffer::from_reader`, 10 MB | 6.5 ms | 4.3 ms |
| `io::decode`, 10 MB UTF-8 (sniff + decode + line endings) | — | 7.9 ms |
| `io::decode`, 10 MB windows-1252 | — | 13.7 ms |

Multicursor, 20k-line buffer:

| Carets | insert "x" | undo it | word right |
|---|---|---|---|
| 1 | 1.5 µs | 0.7 µs | — |
| 100 | 82 µs | 58 µs | 60 µs |
| 10,000 | 4.8 ms | 5.4 ms | 5.5 ms (8.4 ms before the ASCII grapheme fast path) |

Even 10,000 carets stay under the 8 ms frame budget for the text model's
share.

End-to-end check after M2 (`ui-spike`, Vulkan): keystroke → GPU done on
the 10k-line file p50 0.85 ms / p99 1.23 ms (Phase 0: 1.26 ms). Loading the
100 MB file through `io::load` takes 215 ms on the background thread (Phase
0: 173 ms with unchecked `Rope::from_reader`).

## Extension host

Command: `cargo run -p exthost-spike --release`

| Metric | Result |
|---|---|
| Host start (spawn → `initialize` answered) | 28–30 ms |
| First command incl. start + activation | 30–32 ms |
| Echo round-trip core → host → extension → core | p50 25–30 µs, p99 69–78 µs |
| Host RSS, one extension active | ~64 MB |

## Build footprint (ADR 0001 comparison)

| | ui-spike | gpui-hello |
|---|---|---|
| Normal dependencies (`cargo tree -e normal`) | 183 | 654 |
| Release binary | 11.9 MB stripped | 21.8 MB (no debug info) |
| Clean release build, 16 threads | ~2 min | ~5 min |
