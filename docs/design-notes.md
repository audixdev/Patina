# Design notes

Patina's visual identity, and anything that might be too close to VS Code
branding or assets. Items marked **ASK** need a maintainer decision before
they ship.

## Identity

- Name: **Patina**, after the green-blue film on aged copper and bronze.
  The visual language follows from it: oxidised-copper accents on warm,
  dark, slightly green neutrals.
- Logo, app icon and wordmark: see `docs/brand.md` and `assets/brand/`
  (a caret-stemmed `P` whose bowl is copper-to-verdigris strata).

## Verdigris themes (`crates/patina-theme`, M3)

Original palettes, not derived from Dark+/Light+ or any VS Code theme.
The source of truth is `crates/patina-theme/src/verdigris.rs`; WCAG AA is
enforced by unit tests (text and muted text ≥ 4.5:1 on every surface they
sit on, accent text ≥ 4.5:1, focus ring, caret and input borders ≥ 3:1).

| Token | Dark | Light | Notes |
|---|---|---|---|
| `window_bg` | `#111413` | `#E9E4D8` | Warm near-black / parchment |
| `surface` (side bar, panels) | `#151817` | `#F1EDE4` | |
| `editor_bg` | `#171A19` | `#FAF7F0` | Dark value from the spike |
| `text` | `#D9D3C4` | `#232D29` | Parchment / deep green-black |
| `text_muted` | `#9BA49F` | `#505B56` | AA on every surface |
| `accent` | `#5FC4A8` | `#1D7562` | Verdigris |
| `focus_ring` | `#D39A5E` | `#A85F22` | Copper: focus is the one warm accent |
| `selection` | `#2B4B43` | `#BEE0D5` | |
| `input_border` | `#5E6A65` | `#8A8577` | ≥ 3:1 against the input background |
| `status_bar` | `#0F1211` | `#E2DCCE` | |

Other tokens:

- Spacing (px): 2, 4, 6, 8, 12, 16, 24.
- Radii (px): 3 (inputs), 5 (buttons), 9 (cards and popups). Slightly
  rounder than VS Code's square-ish chrome.
- Type scale (system UI font): caption 11/16 medium, body 13/18,
  body-strong 13/18 semibold, title 15/20 semibold, heading 22/28
  semibold; code 14/20 in the system monospace font.
- Motion: 90 ms (hover, press), 160 ms (panels, popups); smooth scrolling
  eases exponentially (~170 ms to 95 %); `reduced` turns it off.
- Focus is shown only after keyboard navigation (a 2-px copper ring
  outside the widget); pointer interaction hides it.

### Syntax colors (M7)

Also original, chosen around the copper / verdigris pair; written as
TextMate scope rules in `verdigris.rs` (the same engine as imported VS
Code themes). Every color is AA (4.5:1) on the editor background and the
current line, and at least 3:1 on the selection (unit-tested).

| Role | Dark | Light | Scopes (abridged) |
|---|---|---|---|
| Comments (italic) | `#8A968F` | `#636D68` | `comment` |
| Keywords | `#D9A06A` copper | `#95501A` | `keyword`, `storage`, `entity.name.tag` |
| Strings | `#A9C98C` lichen | `#4A6828` | `string`, `markup.inline.raw` |
| Escapes, regexps | `#E2C46E` brass | `#765900` | `constant.character.escape`, `string.regexp` |
| Numbers, constants | `#E79A8A` rose clay | `#A23D30` | `constant.numeric`, `constant.language` |
| Functions, headings (bold) | `#6FCDB2` verdigris | `#12685A` | `entity.name.function`, `markup.heading` |
| Types | `#86BEDB` patina blue | `#1D5C84` | `entity.name.type`, `support.type` |
| Parameters | `#E0CFA6` sand | `#6A5525` | `variable.parameter` |
| Properties | `#B9D2C7` pale mint | `#3D5A4F` | `variable.other.property` |
| Attributes, macros | `#BFA6DA` lavender | `#6C4A92` | `entity.other.attribute-name`, `entity.name.function.macro` |
| Operators / punctuation | `#AAB8B1` / `#949F99` | `#4F5A55` / `#5A6560` | `keyword.operator` / `punctuation` |

`self`/`this` (`variable.language`) are keyword-colored italics. Plain
identifiers keep the text color, so code does not turn into confetti.

### Imported VS Code themes (M7)

`patina_theme::vscode` maps a VS Code theme's `colors` onto Patina's
tokens; the full table is `COLOR_KEYS` in that file (first key present
wins, e.g. `surface` ← `sideBar.background`, then `panel.background`,
then `editor.background`). Tokens with none of their keys keep the
Verdigris value of the same kind, so sparse themes stay coherent.
Translucent colors are flattened onto the surface they sit on (selection
and line highlight over the editor background), except scrollbar thumbs.
Imported themes keep Patina's spacing, radii, type scale and icons: only
colors change, so the UI stays recognisably Patina.

## Layout and conventions

- Layout and terminology follow VS Code's functional conventions (activity
  bar, side bar, editor groups, panel, status bar, command palette), as the
  brief requires. Spacing, radii, typography and motion will be our own and
  are to be specified in Phase 1.
- Command IDs (`workbench.action.*`, `editor.action.*`) and settings keys
  are kept compatible because extensions and keybinding files reference
  them. This is functional compatibility, not branding.

- M5 workbench: activity bar 48 px wide with 24-px Lucide icons and a
  2-px copper marker on the active item; tabs with a 2-px copper top line
  on the active tab of the focused group; sashes are 4-px gaps with a
  1-px border line that turns copper on hover. Colours come from the
  existing Verdigris tokens; no new tokens were needed.
- Command palette: 620 px wide, top-centred, matched characters in the
  accent colour with an underline (the renderer has no bold run yet).
- Activity bar order (Explorer, Search, Source Control, Extensions, then
  Manage at the bottom) follows VS Code's functional convention so users
  find things; the icons are Lucide's `files`, `search`, `git-branch`,
  `blocks` and `settings`, not codicons.

- Find bar (M6): docked as a full-width row at the top of the editor
  group, under the tabs, pushing the text down (VS Code floats a box over
  the top-right of the editor; ours is closer to Zed/Sublime). Toggles
  are compact text buttons `Aa`, `ab`, `.*` with an accent border when
  on; arrows are the text glyphs ↑ ↓ until Lucide `arrow-up`/
  `arrow-down`, `case-sensitive`, `whole-word`, `regex`, `replace`,
  `replace-all` are bundled (not added: needs a download of
  `lucide-static`; follow-up). Matches are amber (`find_match`,
  `find_match_current`), apart from the verdigris selection; both meet
  AA with the text on top.
- Search view (M6): inputs stacked in the side bar (search + toggles,
  replace + Replace All, include, exclude), a one-line summary, then the
  results tree (file name, dimmed folder and count; matching lines with
  amber marks). Explorer: git-ignored entries use `text_muted`.

## Icons

- **Lucide** (ISC; some icons derived from Feather, MIT), decision D1.
  Only the icons the UI uses are bundled, unmodified, in
  `assets/icons/lucide/` (from `lucide-static` 1.72.0), listed in
  `THIRD_PARTY_NOTICES`. They are rasterised with resvg into the glyph
  atlas and tinted with the theme's text colors.
- Codicon references from extensions (`$(gear)`, `$(sync~spin)`): map the
  codicon *names* to our own glyphs (approved with D1), and render a
  neutral placeholder for unknown names. Codicon artwork is never shipped.

## Fonts

- `patina` uses the system UI font (`Family::SansSerif`) and the system
  monospace font via fontconfig. Nothing is bundled yet: no machine so
  far lacked a usable font (decision D3: add one OFL fallback only when
  needed).
- Phase 1 candidate for a bundled default: an OFL-licensed coding font
  (e.g. JetBrains Mono, Fira Code, Source Code Pro). OFL is not in
  `deny.toml` because it does not apply to crates. Fonts are tracked in
  `THIRD_PARTY_NOTICES`.

## Language features (M8)

- **Squiggles:** a 1 px zig-zag (2 px steps, 1 px amplitude) in the
  theme's `error` / `warning` / `info` colors, 3 px above the row's
  bottom. Hints are not drawn (VS Code shows faint dots; ours may come
  with the "unnecessary" fade). Empty ranges get at least 0.8 of a
  character so they stay visible.
- **Completion list:** a non-modal raised surface (`surface_raised`,
  `radii.sm`, hairline border) 440 px wide, at most 10 rows, below the
  word being completed (above when it does not fit). Rows show the label
  with the matched characters marked and, dimmed, the item's detail or
  its kind in words. The selected item's detail and documentation show
  underneath (plain text; Markdown is flattened). No kind icons yet:
  Lucide has no direct set for completion kinds; to be designed.
- **Hover:** the same surface, monospace text (code role), at most
  560 × 320 px, above the hovered line when it fits. Diagnostics at the
  spot come first, then the server's text.
- **Problems panel:** a tree of files (name, folder and count dimmed)
  and their problems (message; severity word, source and code,
  `[Ln, Col]` dimmed). Severity icons are missing (Lucide's `circle-x`,
  `triangle-alert` and `info` would fit; not added this session).
- **Status bar:** problem counts in words ("2 errors, 1 warning") on the
  left; language server progress ("rust-analyzer: Indexing 40%") or
  "starting"/"stopped" on the right, nothing while idle.

## Integrated terminal (M9)

- **Surface:** the panel background (`terminal.background`, defaulting to
  the panel's surface), 6 px inner padding, the editor's monospace font
  and code size (`terminal.integrated.fontSize` overrides it). A terminal
  tab bar sits above the terminals (same tabs as editor groups, closable)
  and only shows when a terminal exists.
- **ANSI palette:** our own 16 colors per Verdigris theme
  (`TerminalColors` in `patina-theme`), built from the syntax palette's
  hues (rose clay, lichen, brass, patina blue, lavender, verdigris). The
  six hues and their bright variants are WCAG AA text on the terminal
  background, bright black at least 3:1 (a unit test). Imported VS Code
  themes map `terminal.ansi*`, `terminal.background/foreground`,
  `terminal.selectionBackground` and `terminalCursor.foreground`.
- **Cursor:** a filled block in the accent (its character in the
  background color) while focused, a 1 px outline when not; bar and
  underline shapes when the application asks. No blinking (as the
  editor).
- **Scrollbar:** a 6 px thumb at the right edge only while scrolled back
  or hovered. **Links:** underlined while Ctrl is held over them.
- **Exit note:** a shell that fails keeps its output with a one-line band
  at the bottom ("…exited with code N. Press any key to close it.").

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

## Comparisons with other editors

The README compares Patina with VS Code and VSCodium by name, with numbers
measured on the same machine (`docs/perf.md`). That is a factual
comparison, not branding: no logos, screenshots or product icons of other
editors are used, and the README states that Patina is not affiliated with
Microsoft.
