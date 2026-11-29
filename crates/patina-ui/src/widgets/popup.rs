//! Popups and menus.
//!
//! [`Popup`] is a transparent layer over the whole window that floats
//! above everything (`Widget::floats`). Its child is the popup's content,
//! placed by the [`Anchor`]. A press on the backdrop (outside the content)
//! or Escape emits [`ActionKind::Dismissed`]; the application removes or
//! hides the popup. Add popups as children of the root so nothing clips
//! their hit testing.
//!
//! [`Menu`] is a list of commands with keybinding hints and separators,
//! for context menus.

use super::TextRole;
use crate::event::{Event, Key, NamedKey, PointerButton};
use crate::geom::{Point, Rect, Size};
use crate::widget::{A11yCx, ActionKind, EventCx, LayoutInfo, MeasureCx, PaintCx, Widget};
use patina_theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// Horizontally centred, `y` below the top (the command palette).
    TopCenter { y: f32 },
    /// The content's top-left corner at this point, moved left/up if it
    /// would leave the window (context menus).
    At(Point),
    /// Next to a text line spanning `top..bottom` at `x`: below it (or
    /// above with `prefer_above`), on the other side when it does not fit
    /// (completion lists, hovers).
    Line {
        x: f32,
        top: f32,
        bottom: f32,
        prefer_above: bool,
    },
}

pub struct Popup {
    anchor: Anchor,
    label: String,
    viewport: Size,
    /// The content's own size (from the last layout).
    content: Size,
    /// Padding the last `style` used to place the content.
    pad: std::cell::Cell<(f32, f32)>,
    restyle: bool,
    modal: bool,
}

impl Popup {
    pub fn new(label: impl Into<String>, anchor: Anchor) -> Self {
        Self {
            anchor,
            label: label.into(),
            viewport: Size::ZERO,
            content: Size::ZERO,
            pad: std::cell::Cell::new((0.0, 0.0)),
            restyle: false,
            modal: true,
        }
    }

    /// A popup whose backdrop lets the pointer through (hovers, the
    /// completion list): only its content is hit, and it never dismisses
    /// itself.
    pub fn non_modal(label: impl Into<String>, anchor: Anchor) -> Self {
        Self {
            modal: false,
            ..Self::new(label, anchor)
        }
    }

    pub fn set_anchor(&mut self, a: Anchor) {
        self.anchor = a;
    }

    /// Padding that places the content for the current anchor.
    fn placement(&self) -> (f32, f32) {
        match self.anchor {
            Anchor::TopCenter { y } => (0.0, y),
            Anchor::At(p) => {
                let x = if self.viewport.w > 0.0 {
                    p.x.min(self.viewport.w - self.content.w - 4.0).max(0.0)
                } else {
                    p.x
                };
                let y = if self.viewport.h > 0.0 && p.y + self.content.h > self.viewport.h {
                    (p.y - self.content.h).max(0.0)
                } else {
                    p.y
                };
                (x, y)
            }
            Anchor::Line {
                x,
                top,
                bottom,
                prefer_above,
            } => {
                let x = if self.viewport.w > 0.0 {
                    x.min(self.viewport.w - self.content.w - 4.0).max(0.0)
                } else {
                    x
                };
                let h = self.content.h;
                let fits_below = self.viewport.h <= 0.0 || bottom + h <= self.viewport.h;
                let fits_above = top - h >= 0.0;
                let above = if prefer_above {
                    fits_above || !fits_below
                } else {
                    !fits_below && fits_above
                };
                let y = if above { (top - h).max(0.0) } else { bottom };
                (x, y)
            }
        }
    }
}

impl Widget for Popup {
    fn style(&self, _theme: &Theme) -> taffy::Style {
        use taffy::LengthPercentage as LP;
        use taffy::LengthPercentageAuto as LPA;
        let (left, top) = self.placement();
        self.pad.set((left, top));
        let align = match self.anchor {
            Anchor::TopCenter { .. } => taffy::AlignItems::CENTER,
            Anchor::At(_) | Anchor::Line { .. } => taffy::AlignItems::FLEX_START,
        };
        taffy::Style {
            position: taffy::Position::Absolute,
            inset: taffy::Rect {
                left: LPA::length(0.0),
                top: LPA::length(0.0),
                right: LPA::length(0.0),
                bottom: LPA::length(0.0),
            },
            flex_direction: taffy::FlexDirection::Column,
            align_items: align,
            padding: taffy::Rect {
                left: LP::length(left),
                top: LP::length(top),
                right: LP::length(0.0),
                bottom: LP::length(0.0),
            },
            ..Default::default()
        }
    }

    fn layout(&mut self, info: &LayoutInfo) {
        self.viewport = info.size;
        // `content` includes the padding; keep only the child's extent.
        let (left, top) = self.pad.get();
        self.content = Size::new(info.content.w - left, info.content.h - top);
        // Moved inside the window now that the size is known?
        self.restyle = self.placement() != (left, top);
    }

    fn wants_restyle(&self) -> bool {
        self.restyle
    }

    fn floats(&self) -> bool {
        true
    }

    fn pointer_transparent(&self) -> bool {
        !self.modal
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        match event {
            // Events reach the popup itself only outside its content (or
            // bubbling from the content, unhandled).
            Event::PointerDown { .. } => {
                cx.emit(ActionKind::Dismissed);
                true
            }
            Event::Wheel { .. } | Event::PointerUp { .. } => true,
            Event::Key(k) if k.is(NamedKey::Escape) => {
                cx.emit(ActionKind::Dismissed);
                true
            }
            _ => false,
        }
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::Dialog
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        cx.node().set_label(self.label.as_str());
    }
}

/// One menu entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Command {
        label: String,
        /// Keybinding hint (`Ctrl+W`).
        hint: String,
        enabled: bool,
    },
    Separator,
}

impl MenuItem {
    pub fn command(label: impl Into<String>, hint: impl Into<String>) -> Self {
        MenuItem::Command {
            label: label.into(),
            hint: hint.into(),
            enabled: true,
        }
    }

    fn enabled(&self) -> bool {
        matches!(self, MenuItem::Command { enabled: true, .. })
    }
}

/// A vertical menu. Emits [`ActionKind::Activated`] with the item index
/// (separators count) on click, Enter or Space; Escape bubbles to the
/// [`Popup`].
pub struct Menu {
    items: Vec<MenuItem>,
    selected: Option<usize>,
    label: String,
    pressed: Option<usize>,
}

const SEPARATOR_H: f32 = 9.0;
const MIN_W: f32 = 180.0;

impl Menu {
    pub fn new(label: impl Into<String>, items: Vec<MenuItem>) -> Self {
        Self {
            items,
            selected: None,
            label: label.into(),
            pressed: None,
        }
    }

    pub fn items(&self) -> &[MenuItem] {
        &self.items
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    fn row_h(theme: &Theme) -> f32 {
        theme.type_scale.body.line_height + theme.spacing.sm * 2.0
    }

    fn rows(&self, r: Rect, theme: &Theme) -> Vec<Rect> {
        let pad = theme.spacing.xs;
        let mut y = r.y + pad;
        self.items
            .iter()
            .map(|it| {
                let h = match it {
                    MenuItem::Separator => SEPARATOR_H,
                    _ => Self::row_h(theme),
                };
                let row = Rect::new(r.x + pad, y, r.w - 2.0 * pad, h);
                y += h;
                row
            })
            .collect()
    }

    fn item_at(&self, r: Rect, theme: &Theme, p: Point) -> Option<usize> {
        self.rows(r, theme)
            .iter()
            .position(|row| row.contains(p))
            .filter(|&i| self.items[i].enabled())
    }

    fn step(&mut self, down: bool) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        let mut i = self.selected.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if self.items[i].enabled() {
                self.selected = Some(i);
                return;
            }
        }
    }
}

impl Widget for Menu {
    fn style(&self, theme: &Theme) -> taffy::Style {
        taffy::Style {
            padding: super::pad(0.0, theme.spacing.xs),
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
        let style = TextRole::Body.style(&theme);
        let s = &theme.spacing;
        let mut w: f32 = MIN_W;
        let mut h = 0.0;
        for it in &self.items {
            match it {
                MenuItem::Separator => h += SEPARATOR_H,
                MenuItem::Command { label, hint, .. } => {
                    let lw = cx.text().width(label, &style);
                    let hw = if hint.is_empty() {
                        0.0
                    } else {
                        cx.text().width(hint, &style) + s.xxl
                    };
                    w = w.max(s.lg * 2.0 + lw + hw + s.xs * 2.0);
                    h += Self::row_h(&theme);
                }
            }
        }
        Size::new(w.ceil(), h)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        let theme = cx.theme().clone();
        let r = cx.rect();
        match event {
            Event::PointerMove { pos, .. } => {
                let i = self.item_at(r, &theme, *pos);
                if i.is_some() && i != self.selected {
                    self.selected = i;
                    cx.request_paint();
                }
                true
            }
            Event::PointerDown {
                pos,
                button: PointerButton::Primary | PointerButton::Secondary,
                ..
            } => {
                self.pressed = self.item_at(r, &theme, *pos);
                true
            }
            Event::PointerUp { pos, .. } => {
                let pressed = self.pressed.take();
                if let Some(i) = self.item_at(r, &theme, *pos)
                    && pressed == Some(i)
                {
                    cx.emit(ActionKind::Activated(i));
                }
                true
            }
            Event::Key(k) => match &k.key {
                Key::Named(NamedKey::ArrowDown) => {
                    self.step(true);
                    cx.request_paint();
                    true
                }
                Key::Named(NamedKey::ArrowUp) => {
                    self.step(false);
                    cx.request_paint();
                    true
                }
                Key::Named(NamedKey::Enter | NamedKey::Space) => {
                    if let Some(i) = self.selected {
                        cx.emit(ActionKind::Activated(i));
                    }
                    true
                }
                _ => false,
            },
            Event::A11yAction {
                action: accesskit::Action::Click,
                item: Some(i),
                ..
            } => {
                let i = *i as usize;
                if self.items.get(i).is_some_and(MenuItem::enabled) {
                    cx.emit(ActionKind::Activated(i));
                }
                true
            }
            _ => false,
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let theme = cx.theme().clone();
        let r = cx.rect();
        let c = &theme.colors;
        let style = TextRole::Body.style(&theme);
        let s = theme.spacing;
        let rows = self.rows(r, &theme);
        let mut hints = Vec::new();
        for it in &self.items {
            if let MenuItem::Command { hint, .. } = it {
                hints.push(cx.text().width(hint, &style));
            } else {
                hints.push(0.0);
            }
        }
        let scene = cx.scene();
        scene.bordered(r, theme.radii.md, c.surface_raised, 1.0, c.border);
        for (i, (it, row)) in self.items.iter().zip(&rows).enumerate() {
            match it {
                MenuItem::Separator => {
                    scene.fill(
                        Rect::new(
                            row.x + s.sm,
                            row.y + (row.h / 2.0).floor(),
                            row.w - 2.0 * s.sm,
                            1.0,
                        ),
                        c.border,
                    );
                }
                MenuItem::Command {
                    label,
                    hint,
                    enabled,
                } => {
                    let sel = self.selected == Some(i);
                    if sel {
                        scene.rounded(*row, theme.radii.sm, c.accent);
                    }
                    let fg = if !enabled {
                        c.text_disabled
                    } else if sel {
                        c.text_on_accent
                    } else {
                        c.text
                    };
                    let ty = row.y + (row.h - style.line_height) / 2.0;
                    scene.text(Point::new(row.x + s.lg, ty), label, style, fg, row.w);
                    if !hint.is_empty() {
                        let hw = hints[i];
                        let hc = if sel { c.text_on_accent } else { c.text_muted };
                        scene.text(Point::new(row.right() - s.lg - hw, ty), hint, style, hc, hw);
                    }
                }
            }
        }
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::Menu
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        cx.node().set_label(self.label.as_str());
        let mut k = 0;
        let n = self
            .items
            .iter()
            .filter(|i| !matches!(i, MenuItem::Separator))
            .count();
        for (i, it) in self.items.iter().enumerate() {
            if let MenuItem::Command {
                label,
                hint,
                enabled,
            } = it
            {
                k += 1;
                let mut node = accesskit::Node::new(accesskit::Role::MenuItem);
                node.set_label(label.as_str());
                if !hint.is_empty() {
                    node.set_keyboard_shortcut(hint.as_str());
                }
                if !enabled {
                    node.set_disabled();
                } else {
                    node.add_action(accesskit::Action::Click);
                }
                node.set_position_in_set(k);
                node.set_size_of_set(n);
                cx.push_child(i as u32, node);
            }
        }
        if let Some(s) = self.selected {
            cx.set_focus_item(s as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_skips_separators_and_disabled() {
        let mut m = Menu::new(
            "Menu",
            vec![
                MenuItem::command("A", ""),
                MenuItem::Separator,
                MenuItem::Command {
                    label: "B".into(),
                    hint: String::new(),
                    enabled: false,
                },
                MenuItem::command("C", "Ctrl+C"),
            ],
        );
        m.step(true);
        assert_eq!(m.selected, Some(0));
        m.step(true);
        assert_eq!(m.selected, Some(3));
        m.step(true);
        assert_eq!(m.selected, Some(0));
        m.step(false);
        assert_eq!(m.selected, Some(3));
        let t = Theme::default();
        let r = Rect::new(0.0, 0.0, 200.0, 200.0);
        let rows = m.rows(r, &t);
        assert_eq!(m.item_at(r, &t, rows[1].center()), None);
        assert_eq!(m.item_at(r, &t, rows[3].center()), Some(3));
    }
}
