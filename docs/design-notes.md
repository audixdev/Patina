# Design notes

Patina's visual identity, and anything that might be too close to VS Code
branding or assets. Items marked **ASK** need a maintainer decision before
they ship.

## Identity

- Name: **Patina**, after the green-blue film on aged copper and bronze.
  The visual language follows from it: oxidised-copper accents on warm,
  dark, slightly green neutrals.
- No logo, app icon or wordmark yet. To be designed in Phase 1 (original
  artwork).

## Spike palette: "Verdigris dark" (spikes/ui-spike)

An original palette, not derived from Dark+/Light+ or any VS Code theme.

| Role | Hex | Notes |
|---|---|---|
| Editor background | `#171A19` | Warm near-black with a green cast |
| Gutter background | `#131615` | One step darker than the editor |
| Current line | `#1E2321` | |
| Text | `#D9D3C4` | Parchment, warm |
| Line numbers | `#5A6863` / active `#A8B5AE` | |
| Caret | `#5FC4A8` | Verdigris |
| Selection | `#2B4B43` | Deep verdigris |
| IME pre-edit underline | `#C98A4B` | Copper |

Contrast must be checked against WCAG AA in Phase 1, when the full themes
are defined (light theme included).

## Layout and conventions

- Layout and terminology follow VS Code's functional conventions (activity
  bar, side bar, editor groups, panel, status bar, command palette), as the
  brief requires. Spacing, radii, typography and motion will be our own and
  are to be specified in Phase 1.
- Command IDs (`workbench.action.*`, `editor.action.*`) and settings keys
  are kept compatible because extensions and keybinding files reference
  them. This is functional compatibility, not branding.

## Icons

- No icons yet. Candidates with permissive licenses: Lucide (ISC),
  Phosphor (MIT), Tabler (MIT). Each needs a license check and an entry in
  `THIRD_PARTY_NOTICES` before use.
- **ASK — codicon references from extensions.** Extensions reference icons
  in contributions and in UI strings using codicon names (`$(gear)`,
  `$(sync~spin)`). Codicons are VS Code's product icons, so we must not
  ship them. Proposal: map codicon *names* to equivalent glyphs from our
  own set (names are identifiers, not artwork), and render a neutral
  placeholder for unknown names. Is mapping the names acceptable?

## Fonts

- The spike uses the system monospace font via fontconfig (cosmic-text's
  `Family::Monospace`). Nothing is bundled.
- Phase 1 candidate for a bundled default: an OFL-licensed coding font
  (e.g. JetBrains Mono, Fira Code, Source Code Pro). OFL is not in
  `deny.toml` because it does not apply to crates. Fonts are tracked in
  `THIRD_PARTY_NOTICES`.

## Things that may look close to VS Code: flagged for review

- **ASK — extension API version string.** The `vscode` shim reports
  `vscode.version = "1.96.0"` so extensions' `engines.vscode` checks pass.
  This is a factual compatibility statement, not branding, but it is
  visible to extensions.
- **ASK — `env.machineId`.** The shim returns `someValue.machineId`, the
  value VS Code itself documents for "telemetry disabled". It is chosen for
  compatibility with extensions that check for it. Alternative: a random
  per-install id (better privacy semantics, but extensions might treat it
  as telemetry-enabled).
- **ASK — product name check.** "Patina" is used by other software
  projects. A trademark and name-collision check is advisable before a
  public release.
