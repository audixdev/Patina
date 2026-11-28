# ADR 0003: Widget architecture — retained tree, taffy layout, action queue

- Status: **Accepted** (maintainer sign-off, 2026-11-28)
- Date: 2026-11-28
- Related: ADR 0001 (custom renderer on winit + wgpu + glyphon)

## Context

ADR 0001 left us to build widgets, layout, focus and hit testing ourselves.
The toolkit has to host a few hundred long-lived widgets (workbench chrome,
lists, trees, tabs) plus a handful of very heavy ones (editor views,
terminal) that do their own virtualised painting. Budgets that matter:
idle CPU ≈ 0 (frames only on input, animation or async results), < 8 ms
p99 keystroke-to-pixel, and an AccessKit tree we can keep in sync cheaply.

Options considered:

1. **Retained widget tree.** Widgets are long-lived objects that own their
   state; the toolkit keeps parent/child links, layout results, focus and
   dirty flags between frames.
2. **View function + diffing** (Elm/React/Xilem style). The app rebuilds a
   description each update and the toolkit diffs it against the previous
   one.

## Decision

1. **Retained tree.** `patina_ui::Ui` owns an arena of nodes
   (`WidgetId` = index + generation). Each node holds a `Box<dyn Widget>`,
   its taffy node, children, and dirty flags. Apps build the tree once and
   mutate it (`ui.widget_mut::<T>(id)`, `insert`, `remove`).
   - Heavy widgets (editor, terminal, lists) are single nodes that paint
     only what is visible; we never need one node per text line.
   - No diffing pass, so the cost of a frame is proportional to what
     changed, and the AccessKit tree maps 1:1 to nodes with stable ids.
   - Downside: app state and widget state can drift; mitigated by keeping
     app-facing state in the app and pushing it into widgets explicitly.
2. **Layout with `taffy`** (MIT, flexbox + `taffy_tree` only). Each node
   carries a `taffy::Style`; leaf widgets with intrinsic size (labels,
   inputs) implement `measure`. Writing our own flexbox would cost weeks
   and buy nothing for workbench chrome. Editor-internal layout (lines,
   gutter) does not go through taffy.
3. **Events flow down then bubble up.** Pointer events hit-test the
   deepest node under the cursor (respecting clipping and scroll offsets),
   then bubble to ancestors until handled. Keyboard and IME events go to
   the focused node, then bubble. A press captures the pointer until
   release. Tab / Shift+Tab move focus in tree order.
4. **Widgets talk to the app through an action queue**, not callbacks:
   `cx.emit(Action)`; the app drains `ui.take_actions()` after each event
   batch. No closures capturing app state, no borrow fights, and actions
   are trivially testable.
5. **Invalidation is explicit.** Widgets call `cx.request_paint()` or
   `cx.request_layout()`; flags propagate to the root and the event loop
   asks winit for a redraw only if something is dirty. Animations request
   frames until they settle; timers use `ControlFlow::WaitUntil`. Damage is
   tracked as a union rectangle per frame (today we still repaint the
   whole surface; partial present can come later without API changes).
6. **Painting produces a `Scene`** (layers of rounded/bordered quads and
   text runs with clip rectangles). The scene is plain data; the wgpu
   renderer consumes it. All non-GPU logic is unit-testable with a fake
   text measurer.

## Consequences

- `patina-ui` has no editing knowledge and no dependency on `patina-text`.
- Widgets are Rust types implementing one trait; extensions never create
  native widgets directly (their UI arrives as contributions or webviews).
- If retained state drift becomes painful, a declarative layer can be
  added on top of the retained tree later; the reverse is much harder.
