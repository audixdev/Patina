//! The display list a frame paints into: layers of quads and text runs, all
//! in logical pixels with a clip rectangle each. Plain data, so painting is
//! testable without a GPU; `render` turns it into draw calls.

use crate::geom::{Point, Rect};
use crate::icons::Icon;
use crate::text::{TextSpan, TextStyle};
use patina_theme::Color;

/// A rectangle with optional rounded corners and an inner border.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadPrim {
    pub rect: Rect,
    pub color: Color,
    /// Uniform corner radius (clamped to half the shorter side).
    pub radius: f32,
    /// Border width, drawn inside `rect`. Zero for none.
    pub border_width: f32,
    pub border_color: Color,
    pub clip: Rect,
}

/// One line of text. `origin` is the top-left corner of its line box.
#[derive(Clone, Debug, PartialEq)]
pub struct TextPrim {
    pub text: String,
    pub style: TextStyle,
    pub origin: Point,
    pub color: Color,
    pub clip: Rect,
    /// Colored runs (syntax highlighting); empty for plain text.
    pub spans: Vec<TextSpan>,
}

/// An icon tinted with `color`, scaled to `rect`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconPrim {
    pub icon: Icon,
    pub rect: Rect,
    pub color: Color,
    pub clip: Rect,
}

/// Within a layer, quads draw before text and icons. Later layers draw on top of
/// earlier ones (popups, tooltips, drag images).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub quads: Vec<QuadPrim>,
    pub texts: Vec<TextPrim>,
    pub icons: Vec<IconPrim>,
}

/// Layer indices with a fixed meaning.
pub mod layers {
    /// Regular widget content.
    pub const BASE: usize = 0;
    /// Things that float above content within a widget (scrollbars, focus
    /// rings, IME pre-edit text).
    pub const OVERLAY: usize = 1;
    /// Popups, menus and tooltips.
    pub const POPUP: usize = 2;
    /// Layers per stacking level. Floating widgets (`Widget::floats`)
    /// paint their subtree one level up, so their own overlays (scroll
    /// bars, focus rings) stay above their background.
    pub const PER_LEVEL: usize = 3;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub layers: Vec<Layer>,
    clip: Rect,
    /// Absolute layer index.
    layer: usize,
    /// Absolute index of the current stacking level's `BASE` layer.
    base: usize,
    /// Primitives skipped because they were entirely clipped.
    pub culled: usize,
}

impl Scene {
    pub fn new(viewport: Rect) -> Self {
        Self {
            layers: vec![Layer::default()],
            clip: viewport,
            layer: 0,
            base: 0,
            culled: 0,
        }
    }

    pub fn clip(&self) -> Rect {
        self.clip
    }

    /// Replaces the clip rectangle; returns the previous one.
    pub fn set_clip(&mut self, clip: Rect) -> Rect {
        std::mem::replace(&mut self.clip, clip)
    }

    /// Intersects the clip with `r`; returns the previous clip for
    /// [`Scene::set_clip`].
    pub fn push_clip(&mut self, r: Rect) -> Rect {
        let next = self.clip.intersect(&r);
        self.set_clip(next)
    }

    /// Selects the layer (relative to the current stacking level) later
    /// primitives go to; returns the previous one.
    pub fn set_layer(&mut self, layer: usize) -> usize {
        let abs = self.base + layer;
        if self.layers.len() <= abs {
            self.layers.resize_with(abs + 1, Layer::default);
        }
        std::mem::replace(&mut self.layer, abs) - self.base
    }

    /// The current layer, relative to the stacking level.
    pub fn layer(&self) -> usize {
        self.layer - self.base
    }

    /// Enters stacking level `level` (0 = normal content) at its `BASE`
    /// layer; returns the previous `(level, relative layer)` for
    /// [`Scene::restore_level`].
    pub fn enter_level(&mut self, level: usize) -> (usize, usize) {
        let prev = (self.base / layers::PER_LEVEL, self.layer());
        self.base = level * layers::PER_LEVEL;
        self.layer = self.base;
        self.ensure_layer();
        prev
    }

    pub fn restore_level(&mut self, prev: (usize, usize)) {
        self.base = prev.0 * layers::PER_LEVEL;
        self.layer = self.base + prev.1;
        self.ensure_layer();
    }

    fn ensure_layer(&mut self) {
        if self.layers.len() <= self.layer {
            self.layers.resize_with(self.layer + 1, Layer::default);
        }
    }

    /// The current stacking level.
    pub fn level(&self) -> usize {
        self.base / layers::PER_LEVEL
    }

    pub fn quad(&mut self, q: QuadPrim) {
        if q.clip.intersect(&q.rect).is_empty()
            || (q.color.is_transparent()
                && (q.border_width <= 0.0 || q.border_color.is_transparent()))
        {
            self.culled += 1;
            return;
        }
        self.layers[self.layer].quads.push(q);
    }

    pub fn fill(&mut self, rect: Rect, color: Color) {
        self.rounded(rect, 0.0, color);
    }

    pub fn rounded(&mut self, rect: Rect, radius: f32, color: Color) {
        self.quad(QuadPrim {
            rect,
            color,
            radius,
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
            clip: self.clip,
        });
    }

    /// Filled rounded rectangle with a border inside its edge.
    pub fn bordered(&mut self, rect: Rect, radius: f32, fill: Color, width: f32, border: Color) {
        self.quad(QuadPrim {
            rect,
            color: fill,
            radius,
            border_width: width,
            border_color: border,
            clip: self.clip,
        });
    }

    /// A text run whose line box is `line_height` tall. Culled if its line
    /// box (with the given width estimate) is entirely clipped.
    pub fn text(&mut self, origin: Point, text: &str, style: TextStyle, color: Color, width: f32) {
        self.push_text(origin, text, style, color, width, Vec::new());
    }

    /// Like [`Scene::text`], with colored runs over `color`.
    pub fn rich_text(
        &mut self,
        origin: Point,
        text: &str,
        style: TextStyle,
        color: Color,
        width: f32,
        spans: Vec<TextSpan>,
    ) {
        self.push_text(origin, text, style, color, width, spans);
    }

    fn push_text(
        &mut self,
        origin: Point,
        text: &str,
        style: TextStyle,
        color: Color,
        width: f32,
        spans: Vec<TextSpan>,
    ) {
        let line = Rect::new(origin.x, origin.y, width.max(1.0), style.line_height);
        if text.is_empty() || self.clip.intersect(&line).is_empty() {
            self.culled += 1;
            return;
        }
        self.layers[self.layer].texts.push(TextPrim {
            text: text.to_owned(),
            style,
            origin,
            color,
            clip: self.clip,
            spans,
        });
    }

    pub fn icon(&mut self, rect: Rect, icon: Icon, color: Color) {
        if self.clip.intersect(&rect).is_empty() || color.is_transparent() {
            self.culled += 1;
            return;
        }
        self.layers[self.layer].icons.push(IconPrim {
            icon,
            rect,
            color,
            clip: self.clip,
        });
    }

    pub fn icon_count(&self) -> usize {
        self.layers.iter().map(|l| l.icons.len()).sum()
    }

    pub fn quad_count(&self) -> usize {
        self.layers.iter().map(|l| l.quads.len()).sum()
    }

    pub fn text_count(&self) -> usize {
        self.layers.iter().map(|l| l.texts.len()).sum()
    }

    /// All text runs, in paint order (handy in tests).
    pub fn texts(&self) -> impl Iterator<Item = &TextPrim> {
        self.layers.iter().flat_map(|l| l.texts.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_theme::FontRole;

    fn style() -> TextStyle {
        TextStyle::new(FontRole::Ui, 13.0, 18.0)
    }

    #[test]
    fn culls_clipped_and_invisible_prims() {
        let mut s = Scene::new(Rect::new(0.0, 0.0, 100.0, 100.0));
        s.fill(Rect::new(10.0, 10.0, 5.0, 5.0), Color::hex(0xff0000));
        s.fill(Rect::new(200.0, 10.0, 5.0, 5.0), Color::hex(0xff0000));
        s.fill(Rect::new(10.0, 10.0, 5.0, 5.0), Color::TRANSPARENT);
        s.text(
            Point::new(0.0, 500.0),
            "hidden",
            style(),
            Color::hex(0),
            50.0,
        );
        s.text(Point::new(0.0, 0.0), "shown", style(), Color::hex(0), 50.0);
        assert_eq!(s.quad_count(), 1);
        assert_eq!(s.text_count(), 1);
        s.icon(Rect::new(1.0, 1.0, 16.0, 16.0), Icon::Folder, Color::hex(0));
        s.icon(
            Rect::new(500.0, 1.0, 16.0, 16.0),
            Icon::Folder,
            Color::hex(0),
        );
        assert_eq!(s.icon_count(), 1);
        assert_eq!(s.culled, 4);
    }

    #[test]
    fn clip_stack_and_layers() {
        let mut s = Scene::new(Rect::new(0.0, 0.0, 100.0, 100.0));
        let prev = s.push_clip(Rect::new(50.0, 50.0, 100.0, 100.0));
        assert_eq!(s.clip(), Rect::new(50.0, 50.0, 50.0, 50.0));
        s.fill(Rect::new(0.0, 0.0, 60.0, 60.0), Color::hex(1));
        assert_eq!(s.layers[0].quads[0].clip, Rect::new(50.0, 50.0, 50.0, 50.0));
        s.set_clip(prev);
        let old = s.set_layer(layers::POPUP);
        assert_eq!(old, layers::BASE);
        s.fill(Rect::new(0.0, 0.0, 1.0, 1.0), Color::hex(1));
        assert_eq!(s.layers.len(), 3);
        assert_eq!(s.layers[2].quads.len(), 1);
    }
}
