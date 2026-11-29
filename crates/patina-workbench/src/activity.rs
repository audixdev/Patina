//! Activity bar items: an icon with an "active" marker and a tooltip.

use patina_ui::accesskit;
use patina_ui::event::{Event, NamedKey, PointerButton};
use patina_ui::geom::{Point, Rect, Size};
use patina_ui::theme::Theme;
use patina_ui::{A11yCx, ActionKind, EventCx, Icon, MeasureCx, PaintCx, Widget, taffy};

pub const ACTIVITY_W: f32 = 48.0;
const ICON: f32 = 24.0;

pub struct ActivityButton {
    pub icon: Icon,
    pub label: String,
    pub active: bool,
    pressed: bool,
}

impl ActivityButton {
    pub fn new(icon: Icon, label: impl Into<String>) -> Self {
        Self {
            icon,
            label: label.into(),
            active: false,
            pressed: false,
        }
    }
}

impl Widget for ActivityButton {
    fn style(&self, _theme: &Theme) -> taffy::Style {
        taffy::Style {
            flex_shrink: 0.0,
            size: taffy::Size {
                width: taffy::Dimension::length(ACTIVITY_W),
                height: taffy::Dimension::length(ACTIVITY_W),
            },
            ..Default::default()
        }
    }

    fn measures(&self) -> bool {
        true
    }

    fn measure(
        &mut self,
        _cx: &mut MeasureCx,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
    ) -> Size {
        Size::new(ACTIVITY_W, ACTIVITY_W)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn tooltip(&self, _pos: Point, _rect: Rect) -> Option<String> {
        Some(self.label.clone())
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        match event {
            Event::PointerDown {
                button: PointerButton::Primary,
                ..
            } => {
                self.pressed = true;
                cx.request_paint();
                true
            }
            Event::PointerUp { pos, .. } => {
                if std::mem::take(&mut self.pressed) && cx.rect().contains(*pos) {
                    cx.emit(ActionKind::Clicked);
                }
                cx.request_paint();
                true
            }
            Event::PointerEnter | Event::PointerLeave => {
                cx.request_paint();
                false
            }
            Event::Key(k) if k.is(NamedKey::Enter) || k.is(NamedKey::Space) => {
                cx.emit(ActionKind::Clicked);
                true
            }
            Event::A11yAction {
                action: accesskit::Action::Click,
                ..
            } => {
                cx.emit(ActionKind::Clicked);
                true
            }
            _ => false,
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let hovered = cx.is_hovered();
        let c = &cx.theme().colors;
        let (fg, marker) = if self.active || hovered {
            (c.text, c.accent)
        } else {
            (c.text_muted, c.accent)
        };
        let scene = cx.scene();
        if self.active {
            scene.fill(Rect::new(r.x, r.y + 4.0, 2.0, r.h - 8.0), marker);
        }
        let ir = Rect::new(
            r.x + (r.w - ICON) / 2.0,
            r.y + (r.h - ICON) / 2.0,
            ICON,
            ICON,
        );
        scene.icon(ir, self.icon, fg);
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::Tab
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        let n = cx.node();
        n.set_label(self.label.as_str());
        n.set_selected(self.active);
        n.add_action(accesskit::Action::Click);
    }
}
