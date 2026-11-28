use crate::event::Event;
use crate::geom::{Point, Rect};
use crate::scene::layers;
use crate::scroll::Scroller;
use crate::widget::{A11yCx, EventCx, LayoutInfo, PaintCx, Widget};
use patina_theme::Theme;
use std::time::Instant;

pub const SCROLLBAR_W: f32 = 8.0;

/// Paints a vertical scrollbar thumb at the right edge of `view`.
pub fn paint_scrollbar(cx: &mut PaintCx, view: Rect, offset: f32, max: f32, hover: bool) {
    if max <= 0.0 || view.h <= 0.0 {
        return;
    }
    let content = view.h + max;
    let thumb_h = (view.h * view.h / content).max(24.0).min(view.h);
    let y = view.y + (offset / max) * (view.h - thumb_h);
    let c = &cx.theme().colors;
    let color = if hover {
        c.scrollbar_thumb_hover
    } else {
        c.scrollbar_thumb
    };
    let scene = cx.scene();
    let prev = scene.set_layer(layers::OVERLAY);
    scene.rounded(
        Rect::new(
            view.right() - SCROLLBAR_W - 1.0,
            y,
            SCROLLBAR_W - 2.0,
            thumb_h,
        ),
        3.0,
        color,
    );
    scene.set_layer(prev);
}

/// Paints a horizontal scrollbar thumb at the bottom edge of `view`.
pub fn paint_hscrollbar(cx: &mut PaintCx, view: Rect, offset: f32, max: f32, hover: bool) {
    if max <= 0.0 || view.w <= 0.0 {
        return;
    }
    let content = view.w + max;
    let thumb_w = (view.w * view.w / content).max(24.0).min(view.w);
    let x = view.x + (offset / max) * (view.w - thumb_w);
    let c = &cx.theme().colors;
    let color = if hover {
        c.scrollbar_thumb_hover
    } else {
        c.scrollbar_thumb
    };
    let scene = cx.scene();
    let prev = scene.set_layer(layers::OVERLAY);
    scene.rounded(
        Rect::new(
            x,
            view.bottom() - SCROLLBAR_W - 1.0,
            thumb_w,
            SCROLLBAR_W - 2.0,
        ),
        3.0,
        color,
    );
    scene.set_layer(prev);
}

/// A vertical scroll container. Its children are laid out at their natural
/// height (give them `flex_shrink: 0.0`) and clipped to the view.
pub struct ScrollView {
    style: taffy::Style,
    y: Scroller,
}

impl ScrollView {
    pub fn new(style: taffy::Style) -> Self {
        Self {
            style,
            y: Scroller::default(),
        }
    }

    pub fn offset(&self) -> f32 {
        self.y.offset()
    }

    pub fn max_offset(&self) -> f32 {
        self.y.max()
    }

    pub fn scroll_to(&mut self, y: f32) {
        self.y.scroll_to(y);
    }
}

impl Widget for ScrollView {
    fn style(&self, _theme: &Theme) -> taffy::Style {
        let mut s = self.style.clone();
        s.overflow = taffy::Point {
            x: taffy::Overflow::Hidden,
            y: taffy::Overflow::Scroll,
        };
        s.scrollbar_width = 0.0;
        if s.display == taffy::Display::Flex && self.style.flex_direction == Default::default() {
            s.flex_direction = taffy::FlexDirection::Column;
        }
        s
    }

    fn layout(&mut self, info: &LayoutInfo) {
        self.y.set_max(info.content.h - info.size.h);
    }

    fn scroll_offset(&self) -> Point {
        Point::new(0.0, self.y.offset().round())
    }

    fn clips_children(&self) -> bool {
        true
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        match *event {
            Event::Wheel { dy, phase, .. } if self.y.max() > 0.0 => {
                let reduced = cx.theme().motion.reduced;
                if self.y.wheel(dy, phase, Instant::now(), reduced) {
                    cx.request_anim_frame();
                }
                cx.request_paint();
                true
            }
            Event::AnimFrame { now } => {
                if self.y.tick(now) {
                    cx.request_anim_frame();
                }
                cx.request_paint();
                true
            }
            Event::PointerEnter | Event::PointerLeave => {
                cx.request_paint();
                false
            }
            _ => false,
        }
    }

    fn paint_over(&mut self, cx: &mut PaintCx) {
        let r = cx.rect();
        let hover = cx.is_hovered();
        paint_scrollbar(cx, r, self.y.offset(), self.y.max(), hover);
    }

    fn role(&self) -> accesskit::Role {
        accesskit::Role::ScrollView
    }

    fn accessibility(&self, cx: &mut A11yCx) {
        let n = cx.node();
        n.set_scroll_y(self.y.offset() as f64);
        n.set_scroll_y_min(0.0);
        n.set_scroll_y_max(self.y.max() as f64);
    }
}
