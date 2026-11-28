# Patina

A fast, lightweight, native code editor that runs VS Code extensions.

- Native Rust app with a GPU-rendered UI (winit + wgpu). Not Electron.
- Runs VS Code extensions (`.vsix`, from [Open VSX](https://open-vsx.org))
  in a separate Node extension host that starts only when an extension
  needs it.
- No telemetry, no Microsoft services, no proprietary extensions.
- Dual-licensed under MIT or Apache-2.0.

**Status: Phase 0 (technical spikes).** Nothing here is usable as an editor
yet. See [docs/roadmap.md](docs/roadmap.md).

## Building

On Nix/NixOS:

```bash
nix-shell --run "cargo test --workspace"
nix-shell --run "cargo run -p ui-spike --release -- path/to/file"
nix-shell --run "cargo run -p exthost-spike --release"
```

Elsewhere you need stable Rust (≥ 1.85), Node ≥ 20, and your
distribution's Wayland, xkbcommon, X11 and Vulkan development packages
(see `.github/workflows/ci.yml` for the Debian/Ubuntu list).

## Documentation

- [CLAUDE.md](CLAUDE.md): goals, architecture, budgets and project rules
- [docs/adr/](docs/adr/): architecture decisions
- [docs/perf.md](docs/perf.md): performance measurements
- [docs/design-notes.md](docs/design-notes.md): visual identity and open design questions

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. Unless you explicitly state
otherwise, any contribution you intentionally submit for inclusion in the
work, as defined in the Apache-2.0 license, shall be dual licensed as
above, without any additional terms or conditions.

Third-party notices: [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).
