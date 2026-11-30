# Patina brand

Original artwork, `MIT OR Apache-2.0` like the rest of the repo. Files live in
`assets/brand/`.

## Idea

Patina is the green-blue film that forms on copper as it ages. The mark
says that twice:

- **The stem is a text caret.** A `P` whose stem is an I-beam cursor
  (serifs top and bottom): it reads as "editor" before it reads as a letter.
- **The bowl is strata.** Three concentric arcs, copper outside, verdigris
  in the middle, pale mint at the core: oxidation layers building up, and
  also the way a code editor stacks layers of focus.

Nothing here resembles the VS Code / VSCodium marks (no ribbon, no angle
brackets, no blue).

## Files

| File | Use |
|---|---|
| `icon.svg` | App icon (dark tile, 512 grid, 112 px corner radius). |
| `icon-small.svg` | Same idea simplified (two thicker arcs) for 16–32 px. |
| `symbol.svg` / `symbol-on-light.svg` | The mark without a tile, for dark / light backgrounds. |
| `symbol-mono.svg` | One color (`currentColor`), for stamps, favicons, print. |
| `wordmark.svg` / `wordmark-on-light.svg` | Lowercase `patina`, drawn as strokes (no font needed), copper dot on the `i`. |
| `lockup.svg` | Symbol + wordmark, horizontal. |

## Color

Same tokens as the Verdigris themes (`crates/patina-theme/src/verdigris.rs`),
so the product and its branding look like one thing.

| Role | Dark surfaces | Light surfaces |
|---|---|---|
| Copper (outer arc, `i` dot) | `#D39A5E` | `#A85F22` |
| Verdigris (middle arc) | `#5FC4A8` | `#1D7562` |
| Mint (core arc) | `#B9E3D4` | `#5FAF98` |
| Ink (stem, wordmark) | `#D9D3C4` | `#232D29` |
| Tile | `#1B1F1E` → `#0F1211` | n/a |

## Rules

- Clear space around the mark: the width of the stem (36 units on the 512 grid).
- Minimum size: 16 px using `icon-small.svg`; 24 px for the full icon.
- Never recolor the arcs outside the table above, rotate, outline or add
  effects. Do not put the full-color symbol on a mid-tone background; use
  `symbol-mono.svg`.
- The name is always **Patina** in prose, `patina` in the wordmark.
- Describe compatibility factually ("runs VS Code extensions"); never imply
  affiliation with Microsoft or VSCodium.

## Packaging

- Linux: `scripts/package-linux.sh` and `nix/package.nix` rasterize PNGs
  (16–512 px; `icon-small.svg` below 48 px) with `rsvg-convert` and
  install them as `hicolor/*/apps/patina.png` next to
  `assets/linux/patina.desktop`. The window's app id is `patina`, so
  desktop shells take the icon from the launcher.

## Still to do

- `.ico`/`.icns` for Windows and macOS packages.
- A `winit` window icon for X11 window managers that ignore `.desktop`
  files.
- Maintainer to eyeball the mark against VS Code's logo (see
  `docs/design-notes.md`); we believe the overlap is none.
