//! A tab strip (editor tabs, panel views). Emits [`ActionKind::TabSelected`]
//! on press, [`ActionKind::TabClosed`] from the close button or a middle
//! click, [`ActionKind::TabMoved`] when a tab is dragged within the strip
//! and [`ActionKind::TabDropped`] when it is released outside it. Scrolls
//! horizontally with the wheel when the tabs do not fit.

use super::TextRole;
use super::button::ICON_SIZE;
use crate::event::{Event, PointerButton};
use crate::geom::{Point, Rect, Size};
use crate::icons::Icon;
use crate::widget::{A11yCx, ActionKind, EventCx, MeasureCx, PaintCx, Widget};
use patina_theme::Theme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub label: String,
    /// Unsaved changes: a dot replaces the close button until hovered.
    pub dirty: bool,
    pub icon: Option<Icon>,
    /// Extra text for assistive technology and tooltips (a path).
    pub description: String,
}

impl Tab {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            dirty: false,
            icon: None,
            description: String::new(),
        }
    }
}

/// Distance the pointer must travel before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 6.0;

struct TabDrag {
    index: usize,
    start: Point,
    current: Point,
    active: bool,
}

pub struct TabBar {
    tabs: Vec<Tab>,
    active: Option<usize>,
    /// Draw the active tab's accent line (its group has focus).
    pub emphasized: bool,
    /// Whether tabs have close buttons.
    pub closable: bool,
    label: String,
    hover: Option<usize>,
    hover_close: Option<usize>,
    drag: Option<TabDrag>,
    pressed_close: Option<usize>,
    scroll: f32,
    /// Tab widths from the last paint (text widths need the measurer).
    widths: Vec<f32>,
}

impl TabBar {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            emphasized: false,
            closable: true,
            label: label.into(),
            hover: None,
            hover_close: None,
            drag: None,
            pressed_close: None,
            scroll: 0.0,
            widths: Vec::new(),
        }
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// Replaces the tabs; call through `Ui::update`.
    pub fn set_tabs(&mut self, tabs: Vec<Tab>, active: Option<usize>) {
        self.tabs = tabs;
        self.active = active.filter(|&a| a < self.tabs.len());
        self.hover = None;
        self.hover_close = None;
        self.drag = None;
    }

    pub fn set_active(&mut self, active: Option<usize>) {
        self.active = active.filter(|&a| a < self.tabs.len());
    }

    fn height(theme: &Theme) -> f32 {
        theme.type_scale.body.line_height + theme.spacing.md * 2.0
    }

    fn pad(theme: &Theme) -> f32 {
        theme.spacing.md
    }

    fn tab_width(&self, text: &mut dyn crate::text::TextMeasure, theme: &Theme, t: &Tab) -> f32 {
        let style = TextRole::Body.style(theme);
        let p = Self::pad(theme);
        let mut w = p + text.width(&t.label, &style) + p;
        if t.icon.is_some() {
            w += ICON_SIZE + theme.spacing.sm;
        }
        if self.closable {
            w += ICON_SIZE + theme.spacing.xs;
        }
        w.clamp(60.0, 320.0).round()
    }

    fn layout_tabs(&mut self, text: &mut dyn crate::text::TextMeasure, theme: &Theme) {
        let widths: Vec<f32> = self
            .tabs
            .iter()
            .map(|t| self.tab_width(text, theme, t))
            .collect();
        self.widths = widths;
    }

    fn content_w(&self) -> f32 {
        self.widths.iter().sum()
    }

    fn clamp_scroll(&mut self, view_w: f32) {
        self.scroll = self.scroll.clamp(0.0, (self.content_w() - view_w).max(0.0));
    }

    /// Tab rectangles in window coordinates.
    fn tab_rects(&self, r: Rect) -> Vec<Rect> {
        let mut x = r.x - self.scroll;
        self.widths
            .iter()
            .map(|w| {
                let t = Rect::new(x, r.y, *w, r.h);
                x += w;
                t
            })
            .collect()
    }

    fn close_rect(tab: Rect, theme: &Theme) -> Rect {
        let p = Self::pad(theme);
        Rect::new(
            tab.right() - p - ICON_SIZE + 2.0,
            tab.y + (tab.h - ICON_SIZE) / 2.0,
            ICON_SIZE,
            ICON_SIZE,
        )
    }

    fn tab_at(&self, r: Rect, p: Point) -> Option<usize> {
        if !r.contains(p) {
            return None;
        }
        self.tab_rects(r).iter().position(|t| t.contains(p))
    }

    /// Where a dragged tab would land for pointer x.
    fn drop_index(&self, r: Rect, x: f32) -> usize {
        let rects = self.tab_rects(r);
        rects
            .iter()
            .position(|t| x < t.x + t.w / 2.0)
            .unwrap_or(rects.len())
    }

    /// Keeps the active tab visible (call after `set_active`).
    pub fn reveal_active(&mut self, view_w: f32) {
        let Some(a) = self.active else { return };
        if a >= self.widths.len() {
            return;
        }
        let x: f32 = self.widths[..a].iter().sum();
        let w = self.widths[a];
        if x < self.scroll {
            self.scroll = x;
        } else if x + w > self.scroll + view_w {
            self.scroll = x + w - view_w;
        }
        self.clamp_scroll(view_w);
    }
}

impl Widget for TabBar {
    fn style(&self, theme: &Theme) -> taffy::Style {
        taffy::Style {
            flex_shrink: 0.0,
            size: taffy::Size {
                width: taffy::Dimension::auto(),
                height: taffy::Dimension::length(Self::height(theme)),
            },
            min_size: taffy::Size {
                width: taffy::LengthPercentageAuto::length(0.0),
                height: taffy::LengthPercentageAuto::auto(),
            },
            ..Default::default()
        }
    }

    fn measures(&self) -> bool {
        true
    }

    fn measure(
        &mut self,
        cx: &mut MeasureCx,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
    ) -> Size {
        let theme = cx.theme().clone();
        self.layout_tabs(cx.text(), &theme);
        Size::new(0.0, Self::height(&theme))
    }

    fn clips_children(&self) -> bool {
        true
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        let theme = cx.theme().clone();
        self.layout_tabs(cx.text(), &theme);
        let r = cx.rect();
        match event {
            Event::PointerMove { pos, .. } => {
                if let Some(d) = &mut self.drag
                    && cx.has_capture()
                {
                    if !d.active && d.start.distance(*pos) > DRAG_THRESHOLD {
                        d.active = true;
                    }
                    d.current = *pos;
                    cx.request_paint();
                    return true;
                }
                let h = self.tab_at(r, *pos);
                let hc = h.filter(|&i| {
                    self.closable && Self::close_rect(self.tab_rects(r)[i], &theme).contains(*pos)
                });
                if h != self.hover || hc != self.hover_close {
                    self.hover = h;
                    self.hover_close = hc;
                    cx.request_paint();
                }
                false
            }
            Event::PointerLeave => {
                self.hover = None;
                self.hover_close = None;
                cx.request_paint();
                false
            }
            Event::PointerDown { pos, button, .. } => {
                let Some(i) = self.tab_at(r, *pos) else {
                    return false;
                };
                match button {
                    PointerButton::Primary => {
                        if self.closable
                            && Self::close_rect(self.tab_rects(r)[i], &theme).contains(*pos)
                        {
                            self.pressed_close = Some(i);
                        } else {
                            if self.active != Some(i) {
                                self.active = Some(i);
                                cx.emit(ActionKind::TabSelected(i));
                            }
                            self.drag = Some(TabDrag {
                                index: i,
                                start: *pos,
                                current: *pos,
                                active: false,
                            });
                        }
                        cx.request_paint();
                        true
                    }
                    PointerButton::Middle if self.closable => {
                        self.pressed_close = Some(i);
                        true
                    }
                    _ => false,
                }
            }
            Event::PointerUp { pos, .. } => {
                if let Some(i) = self.pressed_close.take() {
                    if self.tab_at(r, *pos) == Some(i) {
                        cx.emit(ActionKind::TabClosed(i));
                    }
                    cx.request_paint();
                    return true;
                }
                let Some(d) = self.drag.take() else {
                    return false;
                };
                if d.active {
                    if r.contains(*pos) {
                        let mut to = self.drop_index(r, pos.x);
                        if to > d.index {
                            to -= 1;
                        }
                        if to != d.index {
                            cx.emit(ActionKind::TabMoved { from: d.index, to });
                        }
                    } else {
                        cx.emit(ActionKind::TabDropped(d.index));
                    }
                }
                cx.request_paint();
                true
            }
            Event::Wheel { dx, dy, .. } => {
                let before = self.scroll;
                self.scroll += if dx.abs() > dy.abs() { *dx } else { *dy };
                self.clamp_scroll(r.w);
                if self.scroll != before {
                    cx.request_paint();
                    return true;
                }
                false
            }
            Event::A11yAction {
                action: accesskit::Action::Click,
                item: Some(i),
                ..
            } => {
                let i = *i as usize;
                if i < self.tabs.len() {
                    self.active = Some(i);
                    cx.emit(ActionKind::TabSelected(i));
                    cx.request_paint();
                }
                true
            }
            _ => false,
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let theme = cx.theme().clone();
        self.layout_tabs(cx.text(), &theme);
        let r = cx.rect();
        self.clamp_scroll(r.w);
        let c = &theme.colors;
        let style = TextRole::Body.style(&theme);
        let p = Self::pad(&theme);
        let rects = self.tab_rects(r);
        let drag = self.drag.as_ref().filter(|d| d.active).map(|d| d.index);
        // Insertion marker while dragging inside the strip.
        let marker = self
            .drag
            .as_ref()
            .filter(|d| d.active && r.contains(d.current))
            .map(|d| {
                let i = self.drop_index(r, d.current.x);
                rects
                    .get(i)
                    .map(|t| t.x)
                    .unwrap_or_else(|| rects.last().map(|t| t.right()).unwrap_or(r.x))
            });
        let scene = cx.scene();
        scene.fill(r, c.surface);
        scene.fill(Rect::new(r.x, r.bottom() - 1.0, r.w, 1.0), c.border);
        for (i, (t, tr)) in self.tabs.iter().zip(&rects).enumerate() {
            if tr.right() < r.x || tr.x > r.right() {
                continue;
            }
            let active = self.active == Some(i);
            let bg = if active {
                c.editor_bg
            } else if self.hover == Some(i) {
                c.list_hover
            } else {
                c.surface
            };
            scene.fill(*tr, bg);
            scene.fill(Rect::new(tr.right() - 1.0, tr.y, 1.0, tr.h), c.border);
            if active && self.emphasized {
                scene.fill(Rect::new(tr.x, tr.y, tr.w - 1.0, 2.0), c.accent);
            }
            let fg = if active { c.text } else { c.text_muted };
            let mut x = tr.x + p;
            if let Some(icon) = t.icon {
                scene.icon(
                    Rect::new(x, tr.y + (tr.h - ICON_SIZE) / 2.0, ICON_SIZE, ICON_SIZE),
                    icon,
                    fg,
                );
                x += ICON_SIZE + theme.spacing.sm;
            }
            let text_w = tr.right() - x - if self.closable { ICON_SIZE + p } else { p };
            let prev = scene.push_clip(Rect::new(x, tr.y, text_w.max(0.0), tr.h));
            scene.text(
                Point::new(x, tr.y + (tr.h - style.line_height) / 2.0),
                &t.label,
                style,
                fg,
                text_w,
            );
            scene.set_clip(prev);
            if self.closable {
                let cr = Self::close_rect(*tr, &theme);
                let hovered = self.hover == Some(i);
                if self.hover_close == Some(i) {
                    scene.rounded(cr.inset(-2.0), theme.radii.sm, c.button_bg_hover);
                }
                if t.dirty && !hovered {
                    let d = 8.0;
                    scene.rounded(
                        Rect::new(cr.x + (cr.w - d) / 2.0, cr.y + (cr.h - d) / 2.0, d, d),
                        d / 2.0,
                        fg,
                    );
                } else if active || hovered {
                    scene.icon(cr, Icon::X, fg);
                }
            }
            if drag == Some(i) {
                scene.bordered(
                    *tr,
                    0.0,
                    patina_theme::Color::TRANSPARENT,
                    1.0,
                    c.focus_ring,
                );
            }
        }
        if let Some(x) = marker {
            scene.fill(Rect::new(x - 1.0, r.y, 2.0, r.h), c.focus_ring);
        }
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::TabList
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        cx.node().set_label(self.label.as_str());
        let r = cx.rect();
        let rects = self.tab_rects(r);
        for (i, t) in self.tabs.iter().enumerate() {
            let mut n = accesskit::Node::new(accesskit::Role::Tab);
            let mut label = t.label.clone();
            if t.dirty {
                label.push_str(", modified");
            }
            n.set_label(label);
            if !t.description.is_empty() {
                n.set_description(t.description.as_str());
            }
            n.set_selected(self.active == Some(i));
            n.set_position_in_set(i + 1);
            n.set_size_of_set(self.tabs.len());
            n.add_action(accesskit::Action::Click);
            if let Some(tr) = rects.get(i) {
                n.set_bounds(cx.bounds(*tr));
            }
            cx.push_child(i as u32, n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::MonoMeasure;

    fn bar(n: usize) -> TabBar {
        let mut b = TabBar::new("Tabs");
        b.set_tabs(
            (0..n).map(|i| Tab::new(format!("file{i}.rs"))).collect(),
            Some(0),
        );
        b.layout_tabs(&mut MonoMeasure, &Theme::default());
        b
    }

    #[test]
    fn hit_and_drop_positions() {
        let b = bar(3);
        let r = Rect::new(0.0, 0.0, 2000.0, 30.0);
        let rects = b.tab_rects(r);
        assert_eq!(rects.len(), 3);
        assert_eq!(b.tab_at(r, rects[1].center()), Some(1));
        assert_eq!(b.drop_index(r, rects[2].x + 1.0), 2);
        assert_eq!(b.drop_index(r, rects[2].right() - 1.0), 3);
        assert_eq!(b.drop_index(r, 0.0), 0);
    }

    #[test]
    fn reveal_scrolls_to_the_active_tab() {
        let mut b = bar(20);
        let w = b.widths[0] * 3.0;
        b.set_active(Some(10));
        b.reveal_active(w);
        let x: f32 = b.widths[..10].iter().sum();
        assert!(b.scroll <= x && x + b.widths[10] <= b.scroll + w + 0.01);
        b.set_active(Some(0));
        b.reveal_active(w);
        assert_eq!(b.scroll, 0.0);
    }
}
