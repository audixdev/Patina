//! The retained widget tree (ADR 0003): node arena, taffy layout, geometry,
//! hit testing, event routing, focus, hover, pointer capture, invalidation
//! and painting. Everything here is GPU-free and unit-tested.

use crate::clipboard::{Clipboard, MemoryClipboard};
use crate::event::{Event, KeyEvent, NamedKey, PointerButton};
use crate::geom::{Point, Rect, Size};
use crate::scene::{Scene, layers};
use crate::text::TextMeasure;
use crate::widget::{
    Action, CursorIcon, EventCx, LayoutInfo, MeasureCx, PaintCx, Requests, Widget, WidgetId,
    WidgetState, downcast_mut, downcast_ref,
};
use patina_theme::Theme;
use std::time::{Duration, Instant};
use taffy::{AvailableSpace, TaffyTree};

struct Node {
    widget: Box<dyn Widget>,
    taffy: taffy::NodeId,
    parent: Option<WidgetId>,
    children: Vec<WidgetId>,
    /// Border box in window coordinates (after ancestors' scroll offsets).
    rect: Rect,
    /// The clip that applies to this node (from its ancestors).
    clip: Rect,
    /// Laid out with `display: none` (see [`Ui::set_hidden`]).
    hidden: bool,
}

struct Slot {
    generation: u32,
    node: Option<Node>,
}

/// Double-click detection.
const MULTI_CLICK_TIME: Duration = Duration::from_millis(500);
const MULTI_CLICK_DIST: f32 = 4.0;
/// How long the pointer rests before a tooltip shows.
const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

pub struct Ui {
    slots: Vec<Slot>,
    free: Vec<u32>,
    taffy: TaffyTree<WidgetId>,
    root: Option<WidgetId>,
    theme: Theme,
    viewport: Size,
    layout_dirty: bool,
    geometry_dirty: bool,
    paint_dirty: bool,
    a11y_dirty: bool,
    damage: Rect,
    focused: Option<WidgetId>,
    focus_visible: bool,
    /// Root → deepest hovered widget.
    hover_path: Vec<WidgetId>,
    captured: Option<WidgetId>,
    pointer: Option<Point>,
    last_click: Option<(Instant, Point, PointerButton, u8)>,
    anim: Vec<WidgetId>,
    last_anim: Option<Instant>,
    frame_interval: Duration,
    actions: Vec<Action>,
    ime_area: Option<Rect>,
    cursor: CursorIcon,
    clipboard: Box<dyn Clipboard>,
    /// Events posted by the application, delivered by [`Ui::flush_posted`].
    posted: Vec<(WidgetId, Event)>,
    timers: Vec<(WidgetId, Instant)>,
    /// App timers: `ActionKind::Timer` from the widget when due.
    action_timers: Vec<(WidgetId, Instant)>,
    exit_requested: bool,
    title: Option<String>,
    /// Focus requested by the application, applied by `flush_posted`.
    focus_request: Option<Option<WidgetId>>,
    tooltip_due: Option<Instant>,
    /// The visible tooltip: its text and the pointer position it is for.
    tooltip: Option<(String, Point)>,
}

impl Ui {
    pub fn new(theme: Theme) -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            taffy: TaffyTree::new(),
            root: None,
            theme,
            viewport: Size::new(800.0, 600.0),
            layout_dirty: true,
            geometry_dirty: true,
            paint_dirty: true,
            a11y_dirty: true,
            damage: Rect::ZERO,
            focused: None,
            focus_visible: false,
            hover_path: Vec::new(),
            captured: None,
            pointer: None,
            last_click: None,
            anim: Vec::new(),
            last_anim: None,
            frame_interval: Duration::from_micros(16_667),
            actions: Vec::new(),
            ime_area: None,
            cursor: CursorIcon::Default,
            clipboard: Box::new(MemoryClipboard::default()),
            posted: Vec::new(),
            timers: Vec::new(),
            action_timers: Vec::new(),
            exit_requested: false,
            title: None,
            focus_request: None,
            tooltip_due: None,
            tooltip: None,
        }
    }

    // ----- tree construction -------------------------------------------------

    /// Adds a detached widget; attach it with [`Ui::add_child`] or
    /// [`Ui::set_root`].
    pub fn add<W: Widget>(&mut self, widget: W) -> WidgetId {
        self.add_boxed(Box::new(widget))
    }

    pub fn add_boxed(&mut self, widget: Box<dyn Widget>) -> WidgetId {
        let index = match self.free.pop() {
            Some(i) => i,
            None => {
                self.slots.push(Slot {
                    generation: 0,
                    node: None,
                });
                (self.slots.len() - 1) as u32
            }
        };
        let id = WidgetId {
            index,
            generation: self.slots[index as usize].generation,
        };
        let style = widget.style(&self.theme);
        let taffy = if widget.measures() {
            self.taffy.new_leaf_with_context(style, id)
        } else {
            self.taffy.new_leaf(style)
        }
        .expect("taffy leaf");
        self.slots[index as usize].node = Some(Node {
            widget,
            taffy,
            parent: None,
            children: Vec::new(),
            rect: Rect::ZERO,
            clip: Rect::ZERO,
            hidden: false,
        });
        self.mark_layout();
        id
    }

    /// Adds `widget` as the last child of `parent`.
    pub fn add_to<W: Widget>(&mut self, parent: WidgetId, widget: W) -> WidgetId {
        let id = self.add(widget);
        self.add_child(parent, id);
        id
    }

    pub fn contains(&self, id: WidgetId) -> bool {
        self.node(id).is_some()
    }

    fn node(&self, id: WidgetId) -> Option<&Node> {
        let s = self.slots.get(id.index as usize)?;
        (s.generation == id.generation)
            .then_some(s.node.as_ref())
            .flatten()
    }

    fn node_mut(&mut self, id: WidgetId) -> Option<&mut Node> {
        let s = self.slots.get_mut(id.index as usize)?;
        if s.generation != id.generation {
            return None;
        }
        s.node.as_mut()
    }

    pub fn set_root(&mut self, id: WidgetId) {
        self.root = Some(id);
        self.restyle(id);
        self.mark_layout();
    }

    pub fn root(&self) -> Option<WidgetId> {
        self.root
    }

    /// Appends `child` to `parent`, detaching it from any previous parent.
    pub fn add_child(&mut self, parent: WidgetId, child: WidgetId) {
        let len = self.node(parent).map(|n| n.children.len()).unwrap_or(0);
        self.insert_child(parent, len, child);
    }

    pub fn insert_child(&mut self, parent: WidgetId, index: usize, child: WidgetId) {
        assert!(parent != child, "a widget cannot be its own child");
        if !self.contains(parent) || !self.contains(child) {
            return;
        }
        self.detach(child);
        let ct = self.node(child).expect("checked").taffy;
        let p = self.node_mut(parent).expect("checked");
        let index = index.min(p.children.len());
        p.children.insert(index, child);
        let pt = p.taffy;
        self.taffy
            .insert_child_at_index(pt, index, ct)
            .expect("taffy insert");
        self.node_mut(child).expect("checked").parent = Some(parent);
        self.mark_layout();
    }

    /// Detaches `child` (and its subtree) from its parent without
    /// removing it; re-attach it with [`Ui::add_child`] or
    /// [`Ui::insert_child`].
    pub fn detach(&mut self, child: WidgetId) {
        let Some(parent) = self.node(child).and_then(|n| n.parent) else {
            return;
        };
        let ct = self.node(child).expect("child").taffy;
        if let Some(p) = self.node_mut(parent) {
            p.children.retain(|&c| c != child);
            let pt = p.taffy;
            let _ = self.taffy.remove_child(pt, ct);
        }
        self.node_mut(child).expect("child").parent = None;
        self.mark_layout();
    }

    /// Removes `id` and its whole subtree.
    pub fn remove(&mut self, id: WidgetId) {
        if !self.contains(id) {
            return;
        }
        self.detach(id);
        let mut stack = vec![id];
        while let Some(w) = stack.pop() {
            let slot = &mut self.slots[w.index as usize];
            let node = slot.node.take().expect("live node");
            slot.generation = slot.generation.wrapping_add(1);
            self.free.push(w.index);
            let _ = self.taffy.remove(node.taffy);
            stack.extend(node.children);
            if self.focused == Some(w) {
                self.focused = None;
            }
            if self.captured == Some(w) {
                self.captured = None;
            }
            self.anim.retain(|&a| a != w);
            self.timers.retain(|&(t, _)| t != w);
            self.action_timers.retain(|&(t, _)| t != w);
            if self.root == Some(w) {
                self.root = None;
            }
        }
        let mut path = std::mem::take(&mut self.hover_path);
        path.retain(|&h| self.contains(h));
        self.hover_path = path;
        self.mark_layout();
    }

    pub fn children(&self, id: WidgetId) -> &[WidgetId] {
        self.node(id).map(|n| n.children.as_slice()).unwrap_or(&[])
    }

    pub fn parent(&self, id: WidgetId) -> Option<WidgetId> {
        self.node(id)?.parent
    }

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.node.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Typed read access.
    pub fn widget<T: Widget>(&self, id: WidgetId) -> Option<&T> {
        downcast_ref::<T>(self.node(id)?.widget.as_ref())
    }

    /// Typed mutation. Conservatively re-styles, re-lays-out and repaints
    /// the widget afterwards.
    pub fn update<T: Widget, R>(&mut self, id: WidgetId, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let r = f(downcast_mut::<T>(self.node_mut(id)?.widget.as_mut())?);
        self.restyle(id);
        self.request_paint(id);
        self.a11y_dirty = true;
        Some(r)
    }

    /// Like [`Ui::update`] for state that only changes painting (no new
    /// style, layout or accessibility), e.g. editor highlights.
    pub fn update_paint<T: Widget, R>(
        &mut self,
        id: WidgetId,
        f: impl FnOnce(&mut T) -> R,
    ) -> Option<R> {
        let r = f(downcast_mut::<T>(self.node_mut(id)?.widget.as_mut())?);
        self.request_paint(id);
        Some(r)
    }

    /// Re-reads the widget's style and marks layout dirty.
    pub fn request_layout(&mut self, id: WidgetId) {
        self.restyle(id);
    }

    pub fn request_paint(&mut self, id: WidgetId) {
        if let Some(n) = self.node(id) {
            self.damage = self.damage.union(&n.rect.intersect(&n.clip));
        }
        self.paint_dirty = true;
        self.geometry_dirty = true;
    }

    /// Hides `id` and its subtree (`display: none`: no space, no paint, no
    /// hits, skipped by Tab) or shows it again.
    pub fn set_hidden(&mut self, id: WidgetId, hidden: bool) {
        let Some(n) = self.node_mut(id) else { return };
        if n.hidden == hidden {
            return;
        }
        n.hidden = hidden;
        self.restyle(id);
        if hidden {
            // Focus and capture must not stay in a hidden subtree.
            if let Some(f) = self.focused
                && self.ancestors(f).any(|a| a == id)
            {
                self.focused = None;
            }
            if let Some(c) = self.captured
                && self.ancestors(c).any(|a| a == id)
            {
                self.captured = None;
            }
        }
    }

    pub fn is_hidden(&self, id: WidgetId) -> bool {
        self.node(id).is_some_and(|n| n.hidden)
    }

    /// The last known pointer position (window coordinates).
    pub fn pointer(&self) -> Option<Point> {
        self.pointer
    }

    fn restyle(&mut self, id: WidgetId) {
        let is_root = self.root == Some(id);
        let Some(n) = self.node(id) else { return };
        let mut style = n.widget.style(&self.theme);
        if n.hidden {
            style.display = taffy::Display::None;
        }
        if is_root {
            // The root always fills the window.
            style.size = taffy::Size {
                width: taffy::Dimension::percent(1.0),
                height: taffy::Dimension::percent(1.0),
            };
        }
        let t = n.taffy;
        let _ = self.taffy.set_style(t, style);
        self.mark_layout();
    }

    fn mark_layout(&mut self) {
        self.layout_dirty = true;
        self.geometry_dirty = true;
        self.paint_dirty = true;
        self.a11y_dirty = true;
        self.damage = Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h);
    }

    // ----- theme, viewport, frame state --------------------------------------

    /// Replaces the clipboard widgets see (the event loop installs the
    /// system one).
    pub fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>) {
        self.clipboard = clipboard;
    }

    pub fn clipboard(&mut self) -> &mut dyn Clipboard {
        &mut *self.clipboard
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        let ids: Vec<WidgetId> = self.ids().collect();
        for id in ids {
            self.restyle(id);
        }
    }

    fn ids(&self) -> impl Iterator<Item = WidgetId> + '_ {
        self.slots.iter().enumerate().filter_map(|(i, s)| {
            s.node.as_ref().map(|_| WidgetId {
                index: i as u32,
                generation: s.generation,
            })
        })
    }

    pub fn viewport(&self) -> Size {
        self.viewport
    }

    pub fn set_viewport(&mut self, size: Size) {
        if size != self.viewport {
            self.viewport = size;
            self.mark_layout();
        }
    }

    /// Animation frame pacing (e.g. from the monitor's refresh rate).
    pub fn set_frame_interval(&mut self, d: Duration) {
        self.frame_interval = d.max(Duration::from_millis(4));
    }

    pub fn needs_layout(&self) -> bool {
        self.layout_dirty
    }

    /// True if something changed since the last [`Ui::paint`].
    pub fn needs_paint(&self) -> bool {
        self.paint_dirty || self.layout_dirty
    }

    /// True if the accessibility tree should be re-sent.
    pub fn needs_a11y_update(&self) -> bool {
        self.a11y_dirty
    }

    /// When the event loop should wake up next without input (animations).
    /// `None` means sleep until the next event: idle costs no CPU.
    pub fn next_wakeup(&self) -> Option<Instant> {
        let anim = (!self.anim.is_empty()).then(|| {
            self.last_anim
                .map(|t| t + self.frame_interval)
                .unwrap_or_else(Instant::now)
        });
        let timer = self
            .timers
            .iter()
            .chain(&self.action_timers)
            .map(|&(_, t)| t)
            .chain(self.tooltip_due)
            .min();
        match (anim, timer) {
            (Some(a), Some(t)) => Some(a.min(t)),
            (a, t) => a.or(t),
        }
    }

    // ----- application requests ------------------------------------------------

    /// Queues `ev` for widget `id` (bubbling to its ancestors). Delivered
    /// by [`Ui::flush_posted`], which the event loop calls after every
    /// application callback, so the application can send commands without
    /// a text measurer at hand.
    pub fn post(&mut self, id: WidgetId, ev: Event) {
        self.posted.push((id, ev));
        self.paint_dirty = true;
    }

    pub fn has_posted(&self) -> bool {
        !self.posted.is_empty() || self.focus_request.is_some()
    }

    /// Moves focus at the next [`Ui::flush_posted`], where widgets get a
    /// real text measurer for their `FocusGained` handling. Later calls
    /// replace earlier ones.
    pub fn focus_later(&mut self, id: Option<WidgetId>) {
        self.focus_request = Some(id);
        self.paint_dirty = true;
    }

    /// The focus the next flush will apply, else the current focus.
    pub fn focus_target(&self) -> Option<WidgetId> {
        self.focus_request.unwrap_or(self.focused)
    }

    /// Delivers posted events (and a requested focus change) in order.
    pub fn flush_posted(&mut self, text: &mut dyn TextMeasure) {
        if let Some(f) = self.focus_request.take() {
            self.layout(text);
            self.set_focus_inner(f, text);
        }
        while !self.posted.is_empty() {
            let batch = std::mem::take(&mut self.posted);
            self.layout(text);
            for (id, ev) in batch {
                self.send_event(id, &ev, text);
            }
        }
    }

    /// Delivers `ev` to `id` and then its ancestors until one handles it.
    /// Returns the widget that handled it.
    pub fn send_event(
        &mut self,
        id: WidgetId,
        ev: &Event,
        text: &mut dyn TextMeasure,
    ) -> Option<WidgetId> {
        self.layout(text);
        self.bubble(id, ev, text)
    }

    /// Asks the event loop to close the window and exit.
    pub fn request_exit(&mut self) {
        self.exit_requested = true;
    }

    pub fn exit_requested(&self) -> bool {
        self.exit_requested
    }

    /// Sets the window title (applied by the event loop).
    pub fn set_window_title(&mut self, title: impl Into<String>) {
        self.title = Some(title.into());
    }

    /// The title set since the last call, if any.
    pub fn take_window_title(&mut self) -> Option<String> {
        self.title.take()
    }

    /// The union of regions that changed since the last paint.
    pub fn damage(&self) -> Rect {
        self.damage
    }

    /// An app-level timer: an [`ActionKind::Timer`] action from `id` after
    /// `after` (replacing an earlier one for `id`). For debouncing work in
    /// the app (the event loop wakes for it; nothing runs while idle).
    pub fn request_action_timer(&mut self, id: WidgetId, after: std::time::Duration) {
        self.action_timers.retain(|&(t, _)| t != id);
        self.action_timers.push((id, Instant::now() + after));
    }

    /// Fires due app timers now (tests, and [`Ui::tick`]).
    pub fn fire_action_timers(&mut self, now: Instant) {
        let due: Vec<WidgetId> = self
            .action_timers
            .iter()
            .filter(|&&(_, t)| t <= now)
            .map(|&(id, _)| id)
            .collect();
        if due.is_empty() {
            return;
        }
        self.action_timers.retain(|&(_, t)| t > now);
        for id in due {
            self.actions.push(Action {
                source: id,
                kind: crate::widget::ActionKind::Timer,
            });
        }
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    pub fn cursor(&self) -> CursorIcon {
        self.cursor
    }

    /// The caret rectangle of the focused text widget, if it accepts IME.
    pub fn ime_area(&self) -> Option<Rect> {
        self.ime_area.filter(|_| self.ime_allowed())
    }

    pub fn ime_allowed(&self) -> bool {
        self.focused
            .and_then(|f| self.node(f))
            .is_some_and(|n| n.widget.accepts_text_input())
    }

    pub fn focused(&self) -> Option<WidgetId> {
        self.focused
    }

    pub fn focus_visible(&self) -> bool {
        self.focus_visible
    }

    pub fn hovered(&self) -> Option<WidgetId> {
        self.hover_path.last().copied()
    }

    pub fn captured(&self) -> Option<WidgetId> {
        self.captured
    }

    /// Border box of `id` in window coordinates (valid after layout).
    pub fn rect(&self, id: WidgetId) -> Option<Rect> {
        self.node(id).map(|n| n.rect)
    }

    // ----- layout and geometry ------------------------------------------------

    /// Runs taffy (if needed) and recomputes window-space geometry.
    pub fn layout(&mut self, text: &mut dyn TextMeasure) {
        if self.layout_dirty {
            self.compute_layout(text);
            // One more pass for widgets whose style depends on the result.
            let again: Vec<WidgetId> = self
                .ids()
                .filter(|&id| self.node(id).is_some_and(|n| n.widget.wants_restyle()))
                .collect();
            if !again.is_empty() {
                for id in again {
                    self.restyle(id);
                }
                self.compute_layout(text);
            }
            self.layout_dirty = false;
            self.geometry_dirty = true;
        }
        if self.geometry_dirty {
            self.update_geometry();
        }
    }

    fn compute_layout(&mut self, text: &mut dyn TextMeasure) {
        let Some(root) = self.root else { return };
        let Some(rt) = self.node(root).map(|n| n.taffy) else {
            return;
        };
        let Ui {
            taffy,
            slots,
            theme,
            viewport,
            ..
        } = self;
        let avail = taffy::Size {
            width: AvailableSpace::Definite(viewport.w),
            height: AvailableSpace::Definite(viewport.h),
        };
        let res = taffy.compute_layout_with_measure(rt, avail, |inputs, _nid, ctx, style| {
            let node = ctx.and_then(|id| slots.get_mut(id.index as usize)?.node.as_mut());
            taffy::compute_leaf_layout(
                inputs,
                style,
                |_, _| 0.0,
                |known, available| match node {
                    Some(n) => {
                        let mut cx = MeasureCx {
                            theme,
                            text: &mut *text,
                        };
                        let s = n.widget.measure(&mut cx, known, available);
                        taffy::Size {
                            width: s.w,
                            height: s.h,
                        }
                    }
                    None => taffy::Size::ZERO,
                },
            )
        });
        if let Err(e) = res {
            tracing::error!("layout failed: {e}");
        }
        // Tell widgets their sizes (scroll containers need content size).
        for slot in self.slots.iter_mut() {
            let Some(n) = slot.node.as_mut() else {
                continue;
            };
            let l = self.taffy.layout(n.taffy).expect("laid out");
            let mut content = Size::ZERO;
            if let Ok(kids) = self.taffy.children(n.taffy) {
                for k in kids {
                    let kl = self.taffy.layout(k).expect("laid out");
                    content.w = content
                        .w
                        .max(kl.location.x + kl.size.width + kl.margin.right);
                    content.h = content
                        .h
                        .max(kl.location.y + kl.size.height + kl.margin.bottom);
                }
            }
            content.w += l.padding.right + l.border.right;
            content.h += l.padding.bottom + l.border.bottom;
            let info = LayoutInfo {
                size: Size::new(l.size.width, l.size.height),
                content,
            };
            n.widget.layout(&info);
        }
    }

    fn update_geometry(&mut self) {
        if let Some(root) = self.root {
            let vp = Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h);
            self.geom(root, Point::ZERO, vp);
        }
        self.geometry_dirty = false;
    }

    fn geom(&mut self, id: WidgetId, origin: Point, clip: Rect) {
        let Ui { slots, taffy, .. } = self;
        let Some(n) = slots[id.index as usize].node.as_mut() else {
            return;
        };
        let l = taffy.layout(n.taffy).expect("laid out");
        let rect = Rect::new(
            origin.x + l.location.x,
            origin.y + l.location.y,
            l.size.width,
            l.size.height,
        );
        n.rect = rect;
        // Floating widgets escape their ancestors' clips.
        let clip = if n.widget.floats() {
            Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h)
        } else {
            clip
        };
        n.clip = clip;
        let child_clip = if n.widget.clips_children() {
            clip.intersect(&rect)
        } else {
            clip
        };
        let off = n.widget.scroll_offset();
        let child_origin = Point::new(rect.x - off.x, rect.y - off.y);
        for i in 0..self.children(id).len() {
            let c = self.children(id)[i];
            self.geom(c, child_origin, child_clip);
        }
    }

    // ----- hit testing ---------------------------------------------------------

    /// The deepest widget under `pos` (topmost child wins).
    pub fn hit_test(&self, pos: Point) -> Option<WidgetId> {
        self.hit(self.root?, pos)
    }

    fn hit(&self, id: WidgetId, pos: Point) -> Option<WidgetId> {
        let n = self.node(id)?;
        let inside = n.rect.contains(pos) && n.clip.contains(pos);
        if !inside && n.widget.clips_children() {
            return None;
        }
        for &c in n.children.iter().rev() {
            if let Some(h) = self.hit(c, pos) {
                return Some(h);
            }
        }
        (inside && !n.widget.pointer_transparent()).then_some(id)
    }

    /// `id`, its parent, …, the root.
    pub fn ancestors(&self, id: WidgetId) -> impl Iterator<Item = WidgetId> + '_ {
        std::iter::successors(Some(id).filter(|&i| self.contains(i)), |&i| self.parent(i))
    }

    // ----- events --------------------------------------------------------------

    fn state_of(&self, id: WidgetId) -> WidgetState {
        WidgetState {
            focused: self.focused == Some(id),
            hovered: self.hover_path.contains(&id),
            captured: self.captured == Some(id),
            focus_visible: self.focus_visible,
        }
    }

    /// Delivers `ev` to one widget (no bubbling). Returns whether handled.
    fn send(&mut self, id: WidgetId, ev: &Event, text: &mut dyn TextMeasure) -> bool {
        let state = self.state_of(id);
        let mut req = Requests::default();
        let handled = {
            let Ui {
                slots,
                theme,
                clipboard,
                ..
            } = self;
            let Some(n) = slots.get_mut(id.index as usize).and_then(|s| {
                (s.generation == id.generation)
                    .then_some(s.node.as_mut())
                    .flatten()
            }) else {
                return false;
            };
            let mut cx = EventCx {
                id,
                rect: n.rect,
                state,
                theme,
                text: &mut *text,
                req: &mut req,
                clipboard: &mut **clipboard,
            };
            n.widget.event(&mut cx, ev)
        };
        self.apply(id, req, text);
        handled
    }

    /// Delivers `ev` to `from` and then its ancestors until handled.
    fn bubble(
        &mut self,
        from: WidgetId,
        ev: &Event,
        text: &mut dyn TextMeasure,
    ) -> Option<WidgetId> {
        let path: Vec<WidgetId> = self.ancestors(from).collect();
        path.into_iter().find(|&id| self.send(id, ev, text))
    }

    fn apply(&mut self, id: WidgetId, req: Requests, text: &mut dyn TextMeasure) {
        if req.layout {
            self.restyle(id);
        }
        if req.paint {
            self.request_paint(id);
            self.a11y_dirty = true;
        }
        if req.anim && !self.anim.contains(&id) {
            if self.anim.is_empty() {
                self.last_anim = None;
            }
            self.anim.push(id);
        }
        if let Some(after) = req.timer {
            self.timers.retain(|&(t, _)| t != id);
            self.timers.push((id, Instant::now() + after));
        }
        if req.release_pointer && self.captured == Some(id) {
            self.captured = None;
        }
        for kind in req.actions {
            self.actions.push(Action { source: id, kind });
        }
        if req.resign_focus && self.focused == Some(id) {
            self.set_focus_inner(None, text);
        }
        if req.focus {
            self.set_focus_inner(Some(id), text);
        }
    }

    /// Moves keyboard focus (programmatically; no focus ring).
    pub fn set_focus(&mut self, id: Option<WidgetId>, text: &mut dyn TextMeasure) {
        self.set_focus_inner(id, text);
    }

    fn set_focus_inner(&mut self, id: Option<WidgetId>, text: &mut dyn TextMeasure) {
        let id = id.filter(|&i| self.contains(i));
        if id == self.focused {
            return;
        }
        if let Some(old) = self.focused.take() {
            self.request_paint(old);
            self.send(old, &Event::FocusLost, text);
        }
        self.focused = id;
        self.ime_area = None;
        if let Some(new) = id {
            self.request_paint(new);
            self.send(new, &Event::FocusGained, text);
            self.actions.push(Action {
                source: new,
                kind: crate::widget::ActionKind::Focused,
            });
        }
        self.a11y_dirty = true;
    }

    /// Focusable widgets in tree (Tab) order, skipping zero-size ones.
    pub fn focus_order(&self) -> Vec<WidgetId> {
        let mut out = Vec::new();
        let mut stack: Vec<WidgetId> = self.root.into_iter().collect();
        while let Some(id) = stack.pop() {
            let Some(n) = self.node(id) else { continue };
            if n.widget.focusable() && !n.rect.is_empty() {
                out.push(id);
            }
            stack.extend(n.children.iter().rev());
        }
        out
    }

    /// Tab / Shift+Tab. Wraps around.
    pub fn focus_next(&mut self, forward: bool, text: &mut dyn TextMeasure) {
        let order = self.focus_order();
        if order.is_empty() {
            return;
        }
        let pos = self
            .focused
            .and_then(|f| order.iter().position(|&o| o == f));
        let next = match (pos, forward) {
            (None, true) => 0,
            (None, false) => order.len() - 1,
            (Some(i), true) => (i + 1) % order.len(),
            (Some(i), false) => (i + order.len() - 1) % order.len(),
        };
        self.focus_visible = true;
        self.set_focus_inner(Some(order[next]), text);
        self.reveal(order[next]);
        self.paint_dirty = true;
    }

    /// Scrolls the ancestors of `id` so that it is visible.
    pub fn reveal(&mut self, id: WidgetId) {
        let Some(mut target) = self.rect(id) else {
            return;
        };
        let ancestors: Vec<WidgetId> = self.ancestors(id).skip(1).collect();
        for a in ancestors {
            let Some(own) = self.rect(a) else { continue };
            let changed = self
                .node_mut(a)
                .is_some_and(|n| n.widget.scroll_into_view(target, own));
            if changed {
                // Recompute geometry so outer containers see the new rect.
                self.update_geometry();
                self.request_paint(a);
                target = self.rect(id).unwrap_or(target);
            }
        }
    }

    fn update_hover(&mut self, text: &mut dyn TextMeasure) {
        let target = self.pointer.and_then(|p| self.hit_test(p));
        let mut path: Vec<WidgetId> = target
            .map(|t| self.ancestors(t).collect())
            .unwrap_or_default();
        path.reverse();
        if path == self.hover_path {
            return;
        }
        let old = std::mem::replace(&mut self.hover_path, path.clone());
        for &id in old.iter().filter(|id| !path.contains(id)) {
            self.send(id, &Event::PointerLeave, text);
        }
        for &id in path.iter().filter(|id| !old.contains(id)) {
            self.send(id, &Event::PointerEnter, text);
        }
        self.cursor = path
            .iter()
            .rev()
            .filter_map(|&id| self.node(id))
            .map(|n| n.widget.cursor())
            .find(|c| *c != CursorIcon::Default)
            .unwrap_or_default();
    }

    /// Routes one input event through the tree.
    pub fn dispatch(&mut self, ev: Event, text: &mut dyn TextMeasure) {
        self.layout(text);
        match ev {
            Event::PointerMove { pos, .. } => {
                self.pointer = Some(pos);
                self.update_hover(text);
                let same = self
                    .tooltip
                    .as_ref()
                    .is_some_and(|(t, _)| self.tooltip_at(pos).as_ref() == Some(t));
                if !same {
                    self.hide_tooltip();
                    self.tooltip_due = Some(Instant::now() + TOOLTIP_DELAY);
                }
                if let Some(c) = self.captured {
                    self.send(c, &ev, text);
                } else if let Some(t) = self.hovered() {
                    self.bubble(t, &ev, text);
                }
            }
            Event::PointerDown {
                pos,
                button,
                modifiers,
                ..
            } => {
                self.pointer = Some(pos);
                self.update_hover(text);
                let now = Instant::now();
                let clicks = match self.last_click {
                    Some((t, p, b, n))
                        if b == button
                            && now.duration_since(t) < MULTI_CLICK_TIME
                            && p.distance(pos) <= MULTI_CLICK_DIST =>
                    {
                        n.saturating_add(1)
                    }
                    _ => 1,
                };
                self.last_click = Some((now, pos, button, clicks));
                self.hide_tooltip();
                let ev = Event::PointerDown {
                    pos,
                    button,
                    modifiers,
                    clicks,
                };
                if self.focus_visible {
                    self.focus_visible = false;
                    self.paint_dirty = true;
                }
                let target = self.hit_test(pos);
                if let Some(t) = target {
                    // Focus the nearest focusable ancestor; clicking on
                    // non-focusable chrome keeps the current focus.
                    let f = self
                        .ancestors(t)
                        .find(|&a| self.node(a).is_some_and(|n| n.widget.focusable()));
                    if f.is_some() {
                        self.set_focus_inner(f, text);
                    }
                    self.captured = self.bubble(t, &ev, text);
                }
            }
            Event::PointerUp { pos, .. } => {
                self.pointer = Some(pos);
                match self.captured.take() {
                    Some(c) => {
                        self.send(c, &ev, text);
                    }
                    None => {
                        if let Some(t) = self.hit_test(pos) {
                            self.bubble(t, &ev, text);
                        }
                    }
                }
                self.update_hover(text);
            }
            Event::Wheel { pos, .. } => {
                self.pointer = Some(pos);
                self.hide_tooltip();
                if let Some(t) = self.hit_test(pos) {
                    self.bubble(t, &ev, text);
                }
                self.layout(text);
                self.update_hover(text);
            }
            Event::Key(ref k) => {
                self.hide_tooltip();
                let handled = match self.focused {
                    Some(f) => self.bubble(f, &ev, text).is_some(),
                    None => false,
                };
                if !handled {
                    self.default_key(k, text);
                }
            }
            Event::Ime(_) => {
                if let Some(f) = self.focused {
                    self.send(f, &ev, text);
                }
            }
            // Internal events are not dispatched from outside.
            _ => {}
        }
    }

    fn default_key(&mut self, k: &KeyEvent, text: &mut dyn TextMeasure) {
        if k.is(NamedKey::Tab) && !k.modifiers.ctrl && !k.modifiers.alt {
            self.focus_next(!k.modifiers.shift, text);
        }
    }

    /// The pointer left the window.
    pub fn pointer_left(&mut self, text: &mut dyn TextMeasure) {
        self.pointer = None;
        self.hide_tooltip();
        self.update_hover(text);
    }

    /// Advances animations; call when [`Ui::next_wakeup`] is reached.
    /// The tooltip on screen, if any.
    pub fn tooltip(&self) -> Option<&str> {
        self.tooltip.as_ref().map(|(t, _)| t.as_str())
    }

    fn hide_tooltip(&mut self) {
        self.tooltip_due = None;
        if self.tooltip.take().is_some() {
            self.paint_dirty = true;
        }
    }

    fn tooltip_at(&self, pos: Point) -> Option<String> {
        self.hover_path.iter().rev().find_map(|&id| {
            let n = self.node(id)?;
            n.widget.tooltip(pos, n.rect)
        })
    }

    pub fn tick(&mut self, now: Instant, text: &mut dyn TextMeasure) {
        if self.tooltip_due.is_some_and(|t| t <= now) {
            self.tooltip_due = None;
            if let Some(p) = self.pointer
                && self.captured.is_none()
                && let Some(t) = self.tooltip_at(p)
            {
                self.tooltip = Some((t, p));
                self.paint_dirty = true;
            }
        }
        let due: Vec<WidgetId> = self
            .timers
            .iter()
            .filter(|&&(_, t)| t <= now)
            .map(|&(id, _)| id)
            .collect();
        if !due.is_empty() {
            self.timers.retain(|&(_, t)| t > now);
            self.layout(text);
            for id in due {
                self.send(id, &Event::Timer, text);
            }
        }
        self.fire_action_timers(now);
        if self.anim.is_empty() {
            return;
        }
        self.last_anim = Some(now);
        let ids = std::mem::take(&mut self.anim);
        let ev = Event::AnimFrame { now };
        for id in ids {
            self.send(id, &ev, text);
        }
        if self.anim.is_empty() {
            self.last_anim = None;
        }
    }

    // ----- painting -------------------------------------------------------------

    /// Lays out if needed and paints the whole tree.
    pub fn paint(&mut self, text: &mut dyn TextMeasure) -> Scene {
        self.layout(text);
        let vp = Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h);
        let mut scene = Scene::new(vp);
        self.ime_area = None;
        if let Some(root) = self.root {
            self.paint_node(root, &mut scene, text);
        }
        self.paint_tooltip(&mut scene, text);
        self.paint_dirty = false;
        self.damage = Rect::ZERO;
        scene
    }

    fn paint_tooltip(&self, scene: &mut Scene, text: &mut dyn TextMeasure) {
        let Some((t, p)) = &self.tooltip else { return };
        let th = &self.theme;
        let style = crate::widgets::TextRole::Caption.style(th);
        let pad = th.spacing.sm;
        let max_w = (self.viewport.w * 0.5).max(200.0);
        let w = text.width(t, &style).min(max_w) + 2.0 * pad;
        let h = style.line_height + 2.0 * th.spacing.xs;
        let mut x = p.x + 4.0;
        let mut y = p.y + 20.0;
        if x + w > self.viewport.w - 4.0 {
            x = (self.viewport.w - 4.0 - w).max(0.0);
        }
        if y + h > self.viewport.h - 4.0 {
            y = (p.y - h - 8.0).max(0.0);
        }
        let r = Rect::new(x.round(), y.round(), w.ceil(), h);
        let prev = scene.enter_level(8);
        let prev_clip = scene.set_clip(Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h));
        scene.bordered(
            r,
            th.radii.sm,
            th.colors.surface_raised,
            1.0,
            th.colors.border,
        );
        scene.push_clip(r.inset(pad / 2.0));
        scene.text(
            Point::new(r.x + pad, r.y + th.spacing.xs),
            t,
            style,
            th.colors.text,
            w - 2.0 * pad,
        );
        scene.set_clip(prev_clip);
        scene.restore_level(prev);
    }

    fn paint_node(&mut self, id: WidgetId, scene: &mut Scene, text: &mut dyn TextMeasure) {
        let state = self.state_of(id);
        let (rect, clip, clips, floats) = {
            let Some(n) = self.node(id) else { return };
            (n.rect, n.clip, n.widget.clips_children(), n.widget.floats())
        };
        let visible = !clip.intersect(&rect).is_empty();
        if !visible && (clips || self.children(id).is_empty()) {
            return;
        }
        let level = floats.then(|| {
            let l = scene.level() + 1;
            scene.enter_level(l)
        });
        let run = |ui: &mut Ui, scene: &mut Scene, text: &mut dyn TextMeasure, over: bool| {
            let mut req = Requests::default();
            {
                let Ui { slots, theme, .. } = ui;
                let n = slots[id.index as usize].node.as_mut().expect("live");
                // A widget that clips its children also clips its own
                // painting (rows partly below its edge, e.g. the editor).
                scene.set_clip(if clips { clip.intersect(&rect) } else { clip });
                let mut cx = PaintCx {
                    id,
                    rect,
                    state,
                    theme,
                    text: &mut *text,
                    req: &mut req,
                    scene: &mut *scene,
                };
                if over {
                    n.widget.paint_over(&mut cx);
                } else {
                    n.widget.paint(&mut cx);
                }
            }
            if req.anim && !ui.anim.contains(&id) {
                ui.anim.push(id);
            }
            if let Some(a) = req.ime_area
                && state.focused
            {
                ui.ime_area = Some(a);
            }
        };
        if visible {
            run(self, scene, text, false);
        }
        for i in 0..self.children(id).len() {
            let c = self.children(id)[i];
            self.paint_node(c, scene, text);
        }
        if visible {
            run(self, scene, text, true);
            if state.focused && state.focus_visible {
                let prev_layer = scene.set_layer(layers::OVERLAY);
                let prev_clip = scene.set_clip(clip);
                let t = &self.theme;
                scene.bordered(
                    rect.inset(-2.0),
                    t.radii.md + 2.0,
                    patina_theme::Color::TRANSPARENT,
                    2.0,
                    t.colors.focus_ring,
                );
                scene.set_clip(prev_clip);
                scene.set_layer(prev_layer);
            }
        }
        if let Some(prev) = level {
            scene.restore_level(prev);
        }
    }

    // ----- accessibility --------------------------------------------------------

    /// Builds the full AccessKit tree. Only call while an assistive
    /// technology is connected; it is O(widgets).
    pub fn accessibility(&mut self, scale: f64, window_label: &str) -> accesskit::TreeUpdate {
        self.a11y_dirty = false;
        crate::a11y::build(self, scale, window_label)
    }

    /// Handles an action request from an assistive technology.
    pub fn a11y_action(&mut self, req: &accesskit::ActionRequest, text: &mut dyn TextMeasure) {
        let Some((index, item)) = crate::a11y::decode(req.target_node) else {
            return;
        };
        let Some(slot) = self.slots.get(index as usize) else {
            return;
        };
        let id = WidgetId {
            index,
            generation: slot.generation,
        };
        if !self.contains(id) {
            return;
        }
        match req.action {
            accesskit::Action::Focus => {
                self.focus_visible = true;
                self.set_focus_inner(Some(id), text);
            }
            action => {
                let ev = Event::A11yAction {
                    action,
                    item,
                    data: req.data.clone(),
                };
                self.send(id, &ev, text);
            }
        }
    }

    // Accessors for the a11y builder.
    pub(crate) fn a11y_parts(&self, id: WidgetId) -> Option<(&dyn Widget, Rect, &[WidgetId])> {
        let n = self.node(id)?;
        Some((n.widget.as_ref(), n.rect, &n.children))
    }
}

#[cfg(test)]
mod tests;
