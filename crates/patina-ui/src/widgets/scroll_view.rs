use crate::event::{Event, PointerButton, ScrollPhase};
use crate::geom::{Point, Rect};
use crate::scene::layers;
use crate::scroll::Scroller;
use crate::widget::{A11yCx, EventCx, LayoutInfo, PaintCx, Widget};
use patina_theme::Theme;
use std::time::Instant;

pub const SCROLLBAR_W: f32 = 8.0;

/// The vertical thumb for `view` (right edge), if there is anything to
/// scroll.
pub fn vthumb(view: Rect, offset: f32, max: f32) -> Option<Rect> {
    if max <= 0.0 || view.h <= 0.0 {
        return None;
    }
    let content = view.h + max;
    let thumb_h = (view.h * view.h / content).max(24.0).min(view.h);
    let y = view.y + (offset / max).clamp(0.0, 1.0) * (view.h - thumb_h);
    Some(Rect::new(
        view.right() - SCROLLBAR_W,
        y,
        SCROLLBAR_W,
        thumb_h,
    ))
}

/// The horizontal thumb for `view` (bottom edge).
pub fn hthumb(view: Rect, offset: f32, max: f32) -> Option<Rect> {
    if max <= 0.0 || view.w <= 0.0 {
        return None;
    }
    let content = view.w + max;
    let thumb_w = (view.w * view.w / content).max(24.0).min(view.w);
    let x = view.x + (offset / max).clamp(0.0, 1.0) * (view.w - thumb_w);
    Some(Rect::new(
        x,
        view.bottom() - SCROLLBAR_W,
        thumb_w,
        SCROLLBAR_W,
    ))
}

/// Dragging a scrollbar thumb. Start it with [`ScrollbarDrag::begin`] on
/// a press; a press on the track (not the thumb) jumps there first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarDrag {
    vertical: bool,
    /// Pointer offset from the thumb's start.
    grab: f32,
}

impl ScrollbarDrag {
    /// If `pos` is on the scrollbar of `view`, starts a drag and returns it
    /// with the offset to scroll to now.
    pub fn begin(
        view: Rect,
        vertical: bool,
        offset: f32,
        max: f32,
        pos: Point,
    ) -> Option<(ScrollbarDrag, f32)> {
        let thumb = if vertical {
            vthumb(view, offset, max)?
        } else {
            hthumb(view, offset, max)?
        };
        let track = if vertical {
            Rect::new(
                view.right() - SCROLLBAR_W - 2.0,
                view.y,
                SCROLLBAR_W + 2.0,
                view.h,
            )
        } else {
            Rect::new(
                view.x,
                view.bottom() - SCROLLBAR_W - 2.0,
                view.w,
                SCROLLBAR_W + 2.0,
            )
        };
        if !track.contains(pos) {
            return None;
        }
        let (p, t0, len) = if vertical {
            (pos.y, thumb.y, thumb.h)
        } else {
            (pos.x, thumb.x, thumb.w)
        };
        let grab = if p >= t0 && p <= t0 + len {
            p - t0
        } else {
            len / 2.0
        };
        let d = ScrollbarDrag { vertical, grab };
        let off = d.offset_for(view, max, pos);
        Some((d, off))
    }

    pub fn is_vertical(&self) -> bool {
        self.vertical
    }

    /// The scroll offset for the pointer at `pos`.
    pub fn offset_for(&self, view: Rect, max: f32, pos: Point) -> f32 {
        let thumb = if self.vertical {
            vthumb(view, 0.0, max)
        } else {
            hthumb(view, 0.0, max)
        };
        let Some(thumb) = thumb else { return 0.0 };
        let (p, start, len, span) = if self.vertical {
            (pos.y, view.y, thumb.h, view.h)
        } else {
            (pos.x, view.x, thumb.w, view.w)
        };
        let room = (span - len).max(1.0);
        ((p - self.grab - start) / room).clamp(0.0, 1.0) * max
    }
}

/// Paints a vertical scrollbar thumb at the right edge of `view`.
pub fn paint_scrollbar(cx: &mut PaintCx, view: Rect, offset: f32, max: f32, hover: bool) {
    let Some(t) = vthumb(view, offset, max) else {
        return;
    };
    let (y, thumb_h) = (t.y, t.h);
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
    let Some(t) = hthumb(view, offset, max) else {
        return;
    };
    let (x, thumb_w) = (t.x, t.w);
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

/// A scroll container (vertical; horizontal too with
/// [`ScrollView::horizontal`]). Its children are laid out at their
/// natural size (give them `flex_shrink: 0.0`) and clipped to the view.
/// Shift+wheel scrolls horizontally; scrollbar thumbs can be dragged; Tab
/// scrolls the newly focused descendant into view.
pub struct ScrollView {
    style: taffy::Style,
    y: Scroller,
    x: Scroller,
    horizontal: bool,
    drag: Option<ScrollbarDrag>,
}

impl ScrollView {
    pub fn new(style: taffy::Style) -> Self {
        Self {
            style,
            y: Scroller::default(),
            x: Scroller::default(),
            horizontal: false,
            drag: None,
        }
    }

    /// Also scroll horizontally (children keep their natural width).
    pub fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }

    pub fn offset_x(&self) -> f32 {
        self.x.offset()
    }

    pub fn max_offset_x(&self) -> f32 {
        self.x.max()
    }

    pub fn scroll_to_x(&mut self, x: f32) {
        self.x.scroll_to(x);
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
            x: if self.horizontal {
                taffy::Overflow::Scroll
            } else {
                taffy::Overflow::Hidden
            },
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
        self.x.set_max(if self.horizontal {
            info.content.w - info.size.w
        } else {
            0.0
        });
    }

    fn scroll_offset(&self) -> Point {
        Point::new(self.x.offset().round(), self.y.offset().round())
    }

    fn scroll_into_view(&mut self, target: Rect, own: Rect) -> bool {
        let (oy, ox) = (self.y.offset(), self.x.offset());
        // Content coordinates of the target.
        let top = target.y - own.y + oy;
        self.y.ensure_visible(top, top + target.h, own.h);
        if self.horizontal {
            let left = target.x - own.x + ox;
            self.x.ensure_visible(left, left + target.w, own.w);
        }
        self.y.offset() != oy || self.x.offset() != ox
    }

    fn clips_children(&self) -> bool {
        true
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> bool {
        let r = cx.rect();
        match *event {
            Event::Wheel {
                dx,
                dy,
                phase,
                modifiers,
                ..
            } if self.y.max() > 0.0 || self.x.max() > 0.0 => {
                let (mut dx, mut dy) = (dx, dy);
                if modifiers.shift && dx == 0.0 {
                    std::mem::swap(&mut dx, &mut dy);
                }
                let reduced = cx.theme().motion.reduced;
                let now = Instant::now();
                let mut anim = false;
                let mut used = false;
                if self.y.max() > 0.0 && (dy != 0.0 || phase == ScrollPhase::Ended) {
                    anim |= self.y.wheel(dy, phase, now, reduced);
                    used = true;
                }
                if self.x.max() > 0.0 && (dx != 0.0 || phase == ScrollPhase::Ended) {
                    anim |= self.x.wheel(dx, phase, now, reduced);
                    used = true;
                }
                if anim {
                    cx.request_anim_frame();
                }
                cx.request_paint();
                used
            }
            Event::AnimFrame { now } => {
                let a = self.y.tick(now);
                if a | self.x.tick(now) {
                    cx.request_anim_frame();
                }
                cx.request_paint();
                true
            }
            Event::PointerDown {
                pos,
                button: PointerButton::Primary,
                ..
            } => {
                let v = ScrollbarDrag::begin(r, true, self.y.offset(), self.y.max(), pos);
                let h = || ScrollbarDrag::begin(r, false, self.x.offset(), self.x.max(), pos);
                match v.map(|v| (v, true)).or_else(|| h().map(|h| (h, false))) {
                    Some(((d, off), vertical)) => {
                        if vertical {
                            self.y.scroll_to(off);
                        } else {
                            self.x.scroll_to(off);
                        }
                        self.drag = Some(d);
                        cx.request_paint();
                        true
                    }
                    None => false,
                }
            }
            Event::PointerMove { pos, .. } if self.drag.is_some() && cx.has_capture() => {
                let d = self.drag.expect("checked");
                if d.is_vertical() {
                    self.y.scroll_to(d.offset_for(r, self.y.max(), pos));
                } else {
                    self.x.scroll_to(d.offset_for(r, self.x.max(), pos));
                }
                cx.request_paint();
                true
            }
            Event::PointerUp { .. } if self.drag.is_some() => {
                self.drag = None;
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
        paint_hscrollbar(cx, r, self.x.offset(), self.x.max(), hover);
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
