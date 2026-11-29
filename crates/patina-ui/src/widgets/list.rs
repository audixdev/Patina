use super::TextRole;
use super::button::ICON_SIZE;
use super::scroll_view::{ScrollbarDrag, paint_scrollbar};
use crate::event::{Event, NamedKey, PointerButton};
use crate::geom::{Point, Rect};
use crate::icons::Icon;
use crate::scroll::Scroller;
use crate::widget::{A11yCx, ActionKind, EventCx, LayoutInfo, PaintCx, Widget};
use patina_theme::Theme;
use std::borrow::Cow;
use std::time::Instant;

/// Rows for a [`VirtualList`]. Only visible rows are ever asked for.
pub trait ListModel {
    fn len(&self) -> usize;
    fn label(&self, index: usize) -> Cow<'_, str>;
    /// Optional icon before the label.
    fn icon(&self, _index: usize) -> Option<Icon> {
        None
    }
    /// Optional muted text at the right end of the row (a keybinding).
    fn detail(&self, _index: usize) -> Option<Cow<'_, str>> {
        None
    }
    /// Char indices of the label to highlight (fuzzy-match positions).
    fn highlights(&self, _index: usize) -> &[usize] {
        &[]
    }
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl ListModel for Vec<String> {
    fn len(&self) -> usize {
        self.as_slice().len()
    }

    fn label(&self, index: usize) -> Cow<'_, str> {
        Cow::Borrowed(self[index].as_str())
    }
}

/// A virtualised single-selection list with fixed-height rows. Cost per
/// frame is proportional to the visible rows, not the model size.
pub struct VirtualList {
    model: Box<dyn ListModel>,
    label: String,
    selected: Option<usize>,
    hover_row: Option<usize>,
    scroll: Scroller,
    view_h: f32,
    row_h: f32,
    drag: Option<ScrollbarDrag>,
    style: taffy::Style,
}

impl VirtualList {
    pub fn new(label: impl Into<String>, model: impl ListModel + 'static) -> Self {
        Self {
            model: Box::new(model),
            label: label.into(),
            selected: None,
            hover_row: None,
            scroll: Scroller::default(),
            view_h: 0.0,
            row_h: 22.0,
            drag: None,
            style: taffy::Style {
                flex_grow: 1.0,
                flex_basis: taffy::Dimension::length(0.0),
                min_size: taffy::Size {
                    width: taffy::LengthPercentageAuto::length(0.0),
                    height: taffy::LengthPercentageAuto::length(0.0),
                },
                ..Default::default()
            },
        }
    }

    /// Changes the flexbox style (the default grows to fill its parent).
    pub fn with_style(mut self, f: impl FnOnce(&mut taffy::Style)) -> Self {
        f(&mut self.style);
        self
    }

    /// The flexbox style (apply with `Ui::update`, which restyles).
    pub fn style_mut(&mut self) -> &mut taffy::Style {
        &mut self.style
    }

    pub fn set_model(&mut self, model: impl ListModel + 'static) {
        self.model = Box::new(model);
        self.selected = None;
        self.hover_row = None;
        self.scroll.scroll_to(0.0);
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

    pub fn label_of(&self, i: usize) -> Option<Cow<'_, str>> {
        (i < self.model.len()).then(|| self.model.label(i))
    }

    pub fn offset(&self) -> f32 {
        self.scroll.offset()
    }

    pub fn row_height(&self) -> f32 {
        self.row_h
    }

    fn row_h_for(theme: &Theme) -> f32 {
        theme.type_scale.body.line_height + theme.spacing.xs
    }

    fn update_range(&mut self) {
        let content = self.model.len() as f32 * self.row_h;
        self.scroll.set_max(content - self.view_h);
    }

    /// Selects row `i` (clamped) and scrolls it into view.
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

    /// Visible row range for the current offset and view height.
    pub fn visible_rows(&self) -> std::ops::Range<usize> {
        let first = (self.scroll.offset() / self.row_h).floor() as usize;
        let last = ((self.scroll.offset() + self.view_h) / self.row_h).ceil() as usize;
        first.min(self.model.len())..last.min(self.model.len())
    }

    fn select_and_emit(&mut self, cx: &mut EventCx, i: usize) {
        if self.select(i) {
            cx.emit(ActionKind::SelectionChanged(self.selected.unwrap_or(0)));
        }
        cx.request_paint();
    }
}

impl Widget for VirtualList {
    fn style(&self, _theme: &Theme) -> taffy::Style {
        self.style.clone()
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
                    if *clicks >= 2 {
                        cx.emit(ActionKind::Activated(i));
                    }
                }
                true
            }
            Event::Key(k) => {
                let len = self.model.len();
                if len == 0 {
                    return false;
                }
                let page = ((self.view_h / self.row_h).floor() as usize).max(1);
                let cur = self.selected;
                let next = match &k.key {
                    crate::event::Key::Named(n) => match n {
                        NamedKey::ArrowDown => cur.map_or(0, |c| (c + 1).min(len - 1)),
                        NamedKey::ArrowUp => cur.map_or(0, |c| c.saturating_sub(1)),
                        NamedKey::Home => 0,
                        NamedKey::End => len - 1,
                        NamedKey::PageDown => cur.map_or(0, |c| (c + page).min(len - 1)),
                        NamedKey::PageUp => cur.map_or(0, |c| c.saturating_sub(page)),
                        NamedKey::Enter | NamedKey::Space => {
                            if let Some(c) = cur {
                                cx.emit(ActionKind::Activated(c));
                            }
                            return true;
                        }
                        _ => return false,
                    },
                    _ => return false,
                };
                self.select_and_emit(cx, next);
                true
            }
            Event::A11yAction {
                action: accesskit::Action::Click,
                item: Some(i),
                ..
            } => {
                self.select_and_emit(cx, *i as usize);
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
        let theme = cx.theme();
        let style = TextRole::Body.style(theme);
        let pad_x = theme.spacing.lg;
        let (active, hover, text, icon_color, accent) = (
            theme.colors.list_active,
            theme.colors.list_hover,
            theme.colors.text,
            theme.colors.text_muted,
            theme.colors.accent,
        );
        let icon_gap = theme.spacing.sm;
        let off = self.scroll.offset().round();
        let text_dy = ((self.row_h - style.line_height) / 2.0).max(0.0);
        let rows = self.visible_rows();
        // Measure details and highlight runs before borrowing the scene.
        let mut extra: Vec<(f32, Vec<(f32, String)>)> = Vec::new();
        for i in rows.clone() {
            let dw = self
                .model
                .detail(i)
                .map(|d| cx.text().width(&d, &style))
                .unwrap_or(0.0);
            let hl = self.model.highlights(i);
            let mut runs = Vec::new();
            if !hl.is_empty() {
                let label = self.model.label(i);
                for (k, (b, ch)) in label.char_indices().enumerate() {
                    if hl.contains(&k) {
                        let x = cx.text().x_for_index(&label, &style, b);
                        runs.push((x, ch.to_string()));
                    }
                }
            }
            extra.push((dw, runs));
        }
        let scene = cx.scene();
        let prev = scene.push_clip(r);
        for (k, i) in rows.enumerate() {
            let y = r.y + i as f32 * self.row_h - off;
            let row = Rect::new(r.x, y, r.w, self.row_h);
            if self.selected == Some(i) {
                scene.fill(row, active);
            } else if self.hover_row == Some(i) {
                scene.fill(row, hover);
            }
            let label = self.model.label(i);
            let mut x = r.x + pad_x;
            if let Some(icon) = self.model.icon(i) {
                let iy = y + ((self.row_h - ICON_SIZE) / 2.0).max(0.0);
                scene.icon(Rect::new(x, iy, ICON_SIZE, ICON_SIZE), icon, icon_color);
                x += ICON_SIZE + icon_gap;
            }
            let (dw, runs) = &extra[k];
            let label_w =
                (r.right() - pad_x - x - if *dw > 0.0 { dw + pad_x } else { 0.0 }).max(0.0);
            let lp = scene.push_clip(Rect::new(x, y, label_w, self.row_h));
            scene.text(Point::new(x, y + text_dy), &label, style, text, label_w);
            // Highlighted characters: drawn again in the accent colour, on
            // top (same positions, so the plain glyph is covered).
            for (hx, ch) in runs {
                let under = Rect::new(
                    x + hx,
                    y + text_dy + style.line_height - 2.0,
                    style.size * 0.6,
                    1.0,
                );
                scene.fill(under, accent);
                scene.text(
                    Point::new(x + hx, y + text_dy),
                    ch,
                    style,
                    accent,
                    style.size,
                );
            }
            scene.set_clip(lp);
            if *dw > 0.0
                && let Some(d) = self.model.detail(i)
            {
                let dx = r.right() - pad_x - dw;
                scene.text(Point::new(dx, y + text_dy), &d, style, icon_color, *dw);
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
        accesskit::Role::List
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        let len = self.model.len();
        cx.node().set_label(self.label.as_str());
        cx.node().set_size_of_set(len);
        // Only visible rows are exposed; the set size tells the screen
        // reader how many exist.
        let rows = self.visible_rows();
        let off = self.scroll.offset().round();
        let r = cx.rect();
        for i in rows.clone() {
            let mut n = accesskit::Node::new(accesskit::Role::ListItem);
            n.set_label(self.model.label(i).as_ref());
            n.set_position_in_set(i + 1);
            n.set_size_of_set(len);
            n.set_selected(self.selected == Some(i));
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
