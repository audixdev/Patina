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
