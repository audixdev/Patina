# Manual test matrix

Things automated tests cannot cover: real input methods, screen readers,
display servers and scaling. Record the date, commit, machine and result
for every run. M10 needs every row run at least once.

Run Patina with a scratch home so your real config stays untouched:

```bash
PATINA_HOME=/tmp/patina-test target/release/patina path/to/file.rs
```

## IME (M4)

Inline pre-edit: the composition appears at the primary caret, underlined
in the copper pre-edit colour, and the text after the caret moves right
while composing. The candidate window opens at the caret (the IME cursor
area is set from the primary caret each frame). Keys go to the IME while
composing; Enter/Space commit through the IME, not the editor.

For each cell: type Japanese (Mozc or Anthy: `nihongo` → 日本語), Chinese
pinyin (`zhongwen` → 中文) and a dead-key/compose sequence (`'` + `e` →
é). Check: pre-edit inline, candidate window at the caret (also after
scrolling and with soft wrap on), commit inserts at every caret with
multiple carets, Escape cancels composition, focus loss drops the
pre-edit, undo removes the committed text in one step.

| Input method | Wayland (KDE) | Wayland (GNOME) | X11 / XWayland |
|---|---|---|---|
| fcitx5 | not run | not run | not run |
| IBus | not run | not run | not run |

Known limitations (M4): the text after the pre-edit on the *same row* is
shifted for the primary caret only; other carets on that row are drawn at
their unshifted positions while composing.

## Clipboard (M4)

| Case | Wayland | X11 |
|---|---|---|
| Ctrl+C / Ctrl+V within Patina | not run | not run |
| Copy in Patina, paste in another app (and back) | not run | not run |
| Select text, middle-click paste in another app (primary selection) | not run | not run |
| Middle-click in Patina pastes another app's selection | not run | not run |
| Copy with no selection copies the line; paste inserts it above | not run | not run |

Wayland uses the data-control protocol (`wl-clipboard-rs` through
`arboard`). Compositors without it fall back to X11 (XWayland) and, if
that fails too, to an in-memory clipboard (logged once as a warning).

## Mouse and touchpad (M4)

| Case | Result |
|---|---|
| Click, double click (word), triple click (line), drag; drag past the edges autoscrolls | not run |
| Shift+click extends; Alt+click adds/removes a caret; Alt+drag adds a selection | not run |
| Shift+Alt+click/drag and middle-drag make a box selection | not run |
| Gutter click selects a line, drag selects lines | not run |
| Wheel (smooth), touchpad (direct, momentum), Shift+wheel horizontal | not run |

## Screen reader (M10)

Orca on GNOME and KDE: the editor reads as a multi-line text field; arrow
keys read characters, words and lines; say-all reads through the document
past the viewport (the exposed window follows the caret, see
`crates/patina-editor/src/a11y.rs`); selection changes are announced.

| Case | GNOME | KDE |
|---|---|---|
| Orca reads widgets of the shell | not run | not run |
| Orca caret navigation in the editor | not run | not run |
| Orca say-all over more than 400 lines | not run | not run |

## Scaling (M10)

| Case | Result |
|---|---|
| 1× and 2× | not run |
| Fractional (1.25×, 1.5×) on Wayland | not run |
| Moving the window between monitors with different scales | not run |
