//! A virtualised tree with fixed-height rows. The model is the flat list
//! of *visible* rows (the application inserts or removes children when a
//! row expands or collapses), so cost per frame is proportional to the
//! rows on screen, not the tree size.
//!
//! Emits [`ActionKind::SelectionChanged`] on click or arrow keys,
//! [`ActionKind::Expanded`] when a row should open or close (click on an
//! expandable row, Right/Left, Enter on a folder) and
//! [`ActionKind::Activated`] for leaves (click, Enter, double click).

use super::TextRole;
use super::button::ICON_SIZE;
use super::scroll_view::{ScrollbarDrag, paint_scrollbar};
use crate::event::{Event, Key, NamedKey, PointerButton};
use crate::geom::{Point, Rect};
use crate::icons::Icon;
use crate::scroll::Scroller;
use crate::widget::{A11yCx, ActionKind, EventCx, LayoutInfo, PaintCx, Widget};
use patina_theme::Theme;
use std::borrow::Cow;
use std::time::Instant;

/// The visible rows of a tree, in display order.
pub trait TreeModel {
    fn len(&self) -> usize;
    fn label(&self, row: usize) -> Cow<'_, str>;
    /// Nesting level (0 for top-level rows).
    fn depth(&self, row: usize) -> usize;
    fn expandable(&self, row: usize) -> bool;
    fn expanded(&self, row: usize) -> bool;
    fn icon(&self, _row: usize) -> Option<Icon> {
        None
    }
    /// Draw the label dimmed (e.g. git-ignored files).
    fn muted(&self, _row: usize) -> bool {
        false
    }
    /// Char indices of the label to mark (search matches).
    fn highlights(&self, _row: usize) -> &[usize] {
        &[]
    }
    /// Secondary text drawn dimmed after the label.
    fn detail(&self, _row: usize) -> Option<Cow<'_, str>> {
        None
    }
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Indent per level.
const INDENT: f32 = 12.0;

pub struct Tree {
    model: Box<dyn TreeModel>,
    label: String,
    selected: Option<usize>,
    hover_row: Option<usize>,
    scroll: Scroller,
    view_h: f32,
    row_h: f32,
    drag: Option<ScrollbarDrag>,
}

impl Tree {
    pub fn new(label: impl Into<String>, model: impl TreeModel + 'static) -> Self {
        Self {
            model: Box::new(model),
            label: label.into(),
            selected: None,
            hover_row: None,
            scroll: Scroller::default(),
            view_h: 0.0,
            row_h: 22.0,
            drag: None,
        }
    }

    /// Replaces the rows, keeping the scroll offset and selecting `selected`
    /// (e.g. the same row after its children were inserted below it).
    pub fn set_model(&mut self, model: impl TreeModel + 'static, selected: Option<usize>) {
        self.model = Box::new(model);
        self.selected = selected.filter(|&s| s < self.model.len());
        self.hover_row = None;
        self.update_range();
    }

    pub fn len(&self) -> usize {
        self.model.len()
    }

    pub fn is_empty(&self) -> bool {
        self.model.is_empty()
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn offset(&self) -> f32 {
        self.scroll.offset()
    }

    fn row_h_for(theme: &Theme) -> f32 {
        theme.type_scale.body.line_height + theme.spacing.xs
    }

    fn update_range(&mut self) {
        self.scroll
            .set_max(self.model.len() as f32 * self.row_h - self.view_h);
    }

    /// Selects `i` (clamped) and scrolls it into view.
    pub fn select(&mut self, i: usize) -> bool {
        if self.model.is_empty() {
            return false;
        }
        let i = i.min(self.model.len() - 1);
        let top = i as f32 * self.row_h;
        self.scroll
            .ensure_visible(top, top + self.row_h, self.view_h);
        let changed = self.selected != Some(i);
        self.selected = Some(i);
        changed
    }

    fn row_at(&self, rect: Rect, pos: Point) -> Option<usize> {
        if !rect.contains(pos) {
            return None;
        }
        let i = ((pos.y - rect.y + self.scroll.offset()) / self.row_h).floor() as usize;
        (i < self.model.len()).then_some(i)
    }

    pub fn visible_rows(&self) -> std::ops::Range<usize> {
        let first = (self.scroll.offset() / self.row_h).floor() as usize;
        let last = ((self.scroll.offset() + self.view_h) / self.row_h).ceil() as usize;
        first.min(self.model.len())..last.min(self.model.len())
    }

    /// The parent row of `i` (the nearest row above with a smaller depth).
    fn parent(&self, i: usize) -> Option<usize> {
        let d = self.model.depth(i);
        (0..i).rev().find(|&p| self.model.depth(p) < d)
    }

    fn select_and_emit(&mut self, cx: &mut EventCx, i: usize) {
        if self.select(i) {
            cx.emit(ActionKind::SelectionChanged(self.selected.unwrap_or(0)));
        }
        cx.request_paint();
    }

    /// Click / Enter on a row: toggle folders, activate leaves.
    fn open(&mut self, cx: &mut EventCx, i: usize) {
        if self.model.expandable(i) {
            cx.emit(ActionKind::Expanded(i, !self.model.expanded(i)));
        } else {
            cx.emit(ActionKind::Activated(i));
        }
    }
}

impl Widget for Tree {
    fn style(&self, _theme: &Theme) -> taffy::Style {
        taffy::Style {
            flex_grow: 1.0,
            flex_basis: taffy::Dimension::length(0.0),
            min_size: taffy::Size {
                width: taffy::LengthPercentageAuto::length(0.0),
                height: taffy::LengthPercentageAuto::length(0.0),
            },
            ..Default::default()
        }
    }

    fn layout(&mut self, info: &LayoutInfo) {
        self.view_h = info.size.h;
        self.update_range();
    }

    fn focusable(&self) -> bool {
        true
    }

    fn clips_children(&self) -> bool {
        true
    }

    fn tooltip(&self, pos: Point, rect: Rect) -> Option<String> {
        // Labels that may be cut off.
        let i = self.row_at(rect, pos)?;
        let l = self.model.label(i);
        (l.chars().count() > 24).then(|| l.into_owned())
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        self.row_h = Self::row_h_for(cx.theme());
        self.update_range();
        let rect = cx.rect();
        match event {
            Event::Wheel { dy, phase, .. } => {
                if self.scroll.max() <= 0.0 {
                    return false;
                }
                let reduced = cx.theme().motion.reduced;
                if self.scroll.wheel(*dy, *phase, Instant::now(), reduced) {
                    cx.request_anim_frame();
                }
                cx.request_paint();
                true
            }
            Event::AnimFrame { now } => {
                if self.scroll.tick(*now) {
                    cx.request_anim_frame();
                }
                cx.request_paint();
                true
            }
            Event::PointerMove { pos, .. } if self.drag.is_some() && cx.has_capture() => {
                let d = self.drag.expect("checked");
                self.scroll
                    .scroll_to(d.offset_for(rect, self.scroll.max(), *pos));
                cx.request_paint();
                true
            }
            Event::PointerUp { .. } if self.drag.is_some() => {
                self.drag = None;
                true
            }
            Event::PointerMove { pos, .. } => {
                let row = self.row_at(rect, *pos);
                if row != self.hover_row {
                    self.hover_row = row;
                    cx.request_paint();
                }
                false
            }
            Event::PointerLeave => {
                self.hover_row = None;
                cx.request_paint();
                false
            }
            Event::PointerDown {
                pos,
                button: PointerButton::Primary,
                clicks,
                ..
            } => {
                if let Some((d, off)) =
                    ScrollbarDrag::begin(rect, true, self.scroll.offset(), self.scroll.max(), *pos)
                {
                    self.scroll.scroll_to(off);
                    self.drag = Some(d);
                    cx.request_paint();
                    return true;
                }
                if let Some(i) = self.row_at(rect, *pos) {
                    self.select_and_emit(cx, i);
                    // Folders toggle on a single click; files open on a
                    // single click too (no preview mode yet).
                    if *clicks == 1 || !self.model.expandable(i) {
                        self.open(cx, i);
                    }
                }
                true
            }
            Event::PointerDown {
                pos,
                button: PointerButton::Secondary,
                ..
            } => {
                if let Some(i) = self.row_at(rect, *pos) {
                    self.select_and_emit(cx, i);
                    cx.emit(ActionKind::ContextMenu(i));
                }
                true
            }
            Event::Key(k)
                if k.modifiers.shift
                    && matches!(k.key, Key::Named(NamedKey::F(10)))
                    && self.selected.is_some() =>
            {
                cx.emit(ActionKind::ContextMenu(self.selected.unwrap_or(0)));
                true
            }
            Event::Key(k) => {
                let len = self.model.len();
                if len == 0 {
                    return false;
                }
                let page = ((self.view_h / self.row_h).floor() as usize).max(1);
                let cur = self.selected;
                let Key::Named(n) = &k.key else {
                    return false;
                };
                let next = match n {
                    NamedKey::ArrowDown => cur.map_or(0, |c| (c + 1).min(len - 1)),
                    NamedKey::ArrowUp => cur.map_or(0, |c| c.saturating_sub(1)),
                    NamedKey::Home => 0,
                    NamedKey::End => len - 1,
                    NamedKey::PageDown => cur.map_or(0, |c| (c + page).min(len - 1)),
                    NamedKey::PageUp => cur.map_or(0, |c| c.saturating_sub(page)),
                    NamedKey::ArrowRight => {
                        let Some(c) = cur else { return true };
                        if self.model.expandable(c) && !self.model.expanded(c) {
                            cx.emit(ActionKind::Expanded(c, true));
                            return true;
                        }
                        if self.model.expanded(c) && c + 1 < len {
                            c + 1
                        } else {
                            c
                        }
                    }
                    NamedKey::ArrowLeft => {
                        let Some(c) = cur else { return true };
                        if self.model.expandable(c) && self.model.expanded(c) {
                            cx.emit(ActionKind::Expanded(c, false));
                            return true;
                        }
                        self.parent(c).unwrap_or(c)
                    }
                    NamedKey::Enter | NamedKey::Space => {
                        if let Some(c) = cur {
                            self.open(cx, c);
                        }
                        return true;
                    }
                    _ => return false,
                };
                self.select_and_emit(cx, next);
                true
            }
            Event::A11yAction {
                action,
                item: Some(i),
                ..
            } => {
                let i = *i as usize;
                if i >= self.model.len() {
                    return false;
                }
                match action {
                    accesskit::Action::Click => {
                        self.select_and_emit(cx, i);
                        self.open(cx, i);
                    }
                    accesskit::Action::Expand => cx.emit(ActionKind::Expanded(i, true)),
                    accesskit::Action::Collapse => cx.emit(ActionKind::Expanded(i, false)),
                    _ => return false,
                }
                true
            }
            Event::FocusGained | Event::FocusLost => {
                cx.request_paint();
                false
            }
            _ => false,
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        self.row_h = Self::row_h_for(cx.theme());
        self.update_range();
        let r = cx.rect();
        let focused = cx.is_focused();
        let theme = cx.theme().clone();
        let style = TextRole::Body.style(&theme);
        let pad_x = theme.spacing.sm;
        let c = &theme.colors;
        let gap = theme.spacing.xs;
        let off = self.scroll.offset().round();
        let text_dy = ((self.row_h - style.line_height) / 2.0).max(0.0);
        let rows = self.visible_rows();
        let mark = c.find_match;
        // Label widths (for the detail) and highlight runs, measured before
        // borrowing the scene.
        let detail_gap = theme.spacing.sm;
        // (label width, highlight runs as (x, width)).
        let mut extra: Vec<(f32, Vec<(f32, f32)>)> = Vec::new();
        for i in rows.clone() {
            let label = self.model.label(i);
            let lw = if self.model.detail(i).is_some() {
                cx.text().width(&label, &style)
            } else {
                0.0
            };
            let hl = self.model.highlights(i);
            let mut runs = Vec::new();
            if !hl.is_empty() {
                let idx: Vec<(usize, usize)> = label
                    .char_indices()
                    .map(|(b, ch)| (b, b + ch.len_utf8()))
                    .collect();
                for &k in hl {
                    if let Some(&(b0, b1)) = idx.get(k) {
                        let x0 = cx.text().x_for_index(&label, &style, b0);
                        let x1 = cx.text().x_for_index(&label, &style, b1);
                        runs.push((x0, (x1 - x0).max(1.0)));
                    }
                }
            }
            extra.push((lw, runs));
        }
        let (active, inactive, hover, text, icon_color, ring) = (
            c.list_active,
            c.list_hover,
            c.list_hover,
            c.text,
            c.text_muted,
            c.focus_ring,
        );
        let scene = cx.scene();
        let prev = scene.push_clip(r);
        for (k, i) in rows.enumerate() {
            let y = r.y + i as f32 * self.row_h - off;
            let row = Rect::new(r.x, y, r.w, self.row_h);
            if self.selected == Some(i) {
                scene.fill(row, if focused { active } else { inactive });
                if focused {
                    scene.bordered(row, 0.0, patina_theme::Color::TRANSPARENT, 1.0, ring);
                }
            } else if self.hover_row == Some(i) {
                scene.fill(row, hover);
            }
            let depth = self.model.depth(i);
            let mut x = r.x + pad_x + depth as f32 * INDENT;
            let iy = y + ((self.row_h - ICON_SIZE) / 2.0).max(0.0);
            if self.model.expandable(i) {
                let tw = if self.model.expanded(i) {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                scene.icon(Rect::new(x, iy, ICON_SIZE, ICON_SIZE), tw, icon_color);
            }
            x += ICON_SIZE + gap;
            if let Some(icon) = self.model.icon(i) {
                scene.icon(Rect::new(x, iy, ICON_SIZE, ICON_SIZE), icon, icon_color);
                x += ICON_SIZE + gap;
            }
            let (lw, hl) = &extra[k];
            for (hx, hw) in hl {
                scene.fill(Rect::new(x + hx, y + text_dy, *hw, style.line_height), mark);
            }
            let label = self.model.label(i);
            let color = if self.model.muted(i) {
                icon_color
            } else {
                text
            };
            scene.text(
                Point::new(x, y + text_dy),
                &label,
                style,
                color,
                r.right() - x,
            );
            if let Some(d) = self.model.detail(i) {
                let dx0 = x + lw + detail_gap;
                if dx0 < r.right() {
                    scene.text(
                        Point::new(dx0, y + text_dy),
                        &d,
                        style,
                        icon_color,
                        r.right() - dx0,
                    );
                }
            }
        }
        scene.set_clip(prev);
    }

    fn paint_over(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let hover = cx.is_hovered();
        paint_scrollbar(cx, r, self.scroll.offset(), self.scroll.max(), hover);
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::Tree
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        cx.node().set_label(self.label.as_str());
        let rows = self.visible_rows();
        let off = self.scroll.offset().round();
        let r = cx.rect();
        for i in rows.clone() {
            let mut n = accesskit::Node::new(accesskit::Role::TreeItem);
            n.set_label(self.model.label(i).as_ref());
            n.set_level(self.model.depth(i) + 1);
            n.set_selected(self.selected == Some(i));
            if self.model.expandable(i) {
                n.set_expanded(self.model.expanded(i));
                n.add_action(if self.model.expanded(i) {
                    accesskit::Action::Collapse
                } else {
                    accesskit::Action::Expand
                });
            }
            n.add_action(accesskit::Action::Click);
            let row = Rect::new(r.x, r.y + i as f32 * self.row_h - off, r.w, self.row_h);
            n.set_bounds(cx.bounds(row));
            cx.push_child(i as u32, n);
        }
        if let Some(s) = self.selected.filter(|s| rows.contains(s)) {
            cx.set_focus_item(s as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (label, depth, expandable, expanded)
    struct M(Vec<(&'static str, usize, bool, bool)>);

    impl TreeModel for M {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn label(&self, i: usize) -> Cow<'_, str> {
            Cow::Borrowed(self.0[i].0)
        }
        fn depth(&self, i: usize) -> usize {
            self.0[i].1
        }
        fn expandable(&self, i: usize) -> bool {
            self.0[i].2
        }
        fn expanded(&self, i: usize) -> bool {
            self.0[i].3
        }
    }

    #[test]
    fn parents_and_selection() {
        let mut t = Tree::new(
            "Files",
            M(vec![
                ("src", 0, true, true),
                ("main.rs", 1, false, false),
                ("ui", 1, true, true),
                ("mod.rs", 2, false, false),
                ("Cargo.toml", 0, false, false),
            ]),
        );
        assert_eq!(t.parent(3), Some(2));
        assert_eq!(t.parent(2), Some(0));
        assert_eq!(t.parent(4), None);
        t.view_h = 1000.0;
        assert!(t.select(3));
        t.set_model(
            M(vec![
                ("src", 0, true, false),
                ("Cargo.toml", 0, false, false),
            ]),
            Some(0),
        );
        assert_eq!(t.selected(), Some(0));
        assert_eq!(t.len(), 2);
    }
}
