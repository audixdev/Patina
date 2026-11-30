# ADR 0005: Release builds, desktop integration and the update check

- Status: **Accepted** (maintainer sign-off, 2026-11-30)
- Date: 2026-11-30
- Related: `CLAUDE.md` (network rule, no telemetry), `docs/perf.md`
  (startup budget), roadmap M10

## Context

Patina needs downloadable builds on the repository's Releases tab, a way
to start it from the desktop (application menu, file manager), and a way
to learn about newer versions. Constraints:

- **Network rule:** no network calls other than user-initiated extension
  installs and *opt-in* update checks. No telemetry.
- `reqwest` is banned in `deny.toml` without an ADR; every dependency
  adds build time, binary size and advisories to track.
- Binaries built in `nix-shell` use the `/nix/store` loader and find the
  windowing libraries only through the shell's `LD_LIBRARY_PATH`, so they
  do not run elsewhere (or from a launcher).

## Decision

1. **Releases are built by CI** (`.github/workflows/release.yml`) on the
   oldest supported Ubuntu runner (glibc 2.35), when a tag `X.Y.Z` or
   `vX.Y.Z` matching `Cargo.toml` is pushed. The job creates a **draft**
   release with generated notes; the maintainer reviews and publishes it.
   Tags with a suffix become pre-releases. The archive
   (`scripts/package-linux.sh`) holds the binary, `patina.desktop`, icons
   rasterized from `assets/brand/`, `install.sh` (per-user install to
   `~/.local`, `--uninstall`), and the license texts, plus a SHA-256 file.
2. **Desktop integration:** `assets/linux/patina.desktop` with
   `StartupWMClass=patina`; the window's Wayland `app_id` / X11
   `WM_CLASS` is `patina` (`RunOptions::app_id`), so shells match the
   window to the launcher. On Nix/NixOS, `nix/package.nix` builds a
   wrapped binary (runtime libraries on `LD_LIBRARY_PATH`) with the same
   launcher and icons.
3. **Update check, notify only:**
   - `patina.update.checkAutomatically` (default **off**) asks
     `https://api.github.com/repos/<owner>/<repo>/releases/latest` at most
     once a day per machine (the last attempt's time lives in
     `<state>/update.json`, shared by all windows), first 10 s after
     startup, never before the first frame.
   - "Patina: Check for Updates" asks once, whatever the setting.
   - A newer version (semver comparison) shows a status bar button
     "Update available: X.Y.Z" that opens the release page. Links that do
     not point at this repository's releases are rejected. Nothing is
     downloaded or installed.
   - The request runs the system **`curl`** (present on Linux distros,
     macOS and Windows 10+), sending only `User-Agent: Patina/<version>`.
     No HTTP or TLS stack is linked into the binary. Without `curl` the
     check reports that and does nothing else.

## Consequences

- No new crates; startup is untouched (the thread sleeps before its
  first request; the cached result is a small file read with the
  settings).
- Self-updating (download, signature check, swap the binary) is left
  for later; it would need signed archives (e.g. minisign, key in the
  binary) and only applies to `install.sh` installs, not Nix or distro
  packages.
- macOS and Windows packaging are not covered yet (Linux first).
- If `curl` proves unreliable on some platform, an in-process client
  (`ureq` + `rustls`) can replace `update::fetch` without changing the
  rest; that would need a `deny.toml` review.
