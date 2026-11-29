//! Scene → GPU: instanced quads per layer, then glyphon text per layer.

mod quad;

pub use quad::QuadInstance;
use quad::QuadRenderer;

use crate::geom::Rect;
use crate::scene::Scene;
use crate::text::TextSystem;
use glyphon::{
    Buffer, Cache, ColorMode, ContentType, CustomGlyph, Metrics, RasterizeCustomGlyphRequest,
    RasterizedCustomGlyph, Resolution, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer,
    Viewport,
};
use patina_theme::Color;
use std::ops::Range;

/// Converts the scene's quads to physical-pixel instances. Returns the
/// instances and, per layer, the range of instances belonging to it.
pub fn build_instances(
    scene: &Scene,
    scale: f32,
    srgb_target: bool,
) -> (Vec<QuadInstance>, Vec<Range<u32>>) {
    let conv = |c: Color| {
        if srgb_target {
            c.to_linear()
        } else {
            c.to_srgb_f32()
        }
    };
    let phys = |r: Rect| [r.x * scale, r.y * scale, r.w * scale, r.h * scale];
    let mut out = Vec::with_capacity(scene.quad_count());
    let mut ranges = Vec::with_capacity(scene.layers.len());
    for layer in &scene.layers {
        let start = out.len() as u32;
        for q in &layer.quads {
            out.push(QuadInstance {
                rect: phys(q.rect),
                color: conv(q.color),
                border_color: conv(q.border_color),
                params: [q.radius * scale, q.border_width * scale, 0.0, 0.0],
                clip: phys(q.clip),
            });
        }
        ranges.push(start..out.len() as u32);
    }
    (out, ranges)
}

fn text_bounds(clip: Rect, scale: f32) -> TextBounds {
    TextBounds {
        left: (clip.x * scale).floor() as i32,
        top: (clip.y * scale).floor() as i32,
        right: (clip.right() * scale).ceil() as i32,
        bottom: (clip.bottom() * scale).ceil() as i32,
    }
}

pub struct Renderer {
    quads: QuadRenderer,
    viewport: Viewport,
    atlas: TextAtlas,
    /// One per layer (glyphon prepares all areas of a renderer at once).
    texts: Vec<TextRenderer>,
    swash: SwashCache,
    srgb: bool,
    /// Icons are custom glyphs, which glyphon attaches to a text area; this
    /// empty buffer is that area's (unused) text.
    empty: Option<Buffer>,
}

fn glyph_color(c: Color) -> glyphon::Color {
    glyphon::Color::rgba(c.r, c.g, c.b, c.a)
}

fn rasterize_icon(req: RasterizeCustomGlyphRequest) -> Option<RasterizedCustomGlyph> {
    let icon = crate::icons::Icon::from_id(req.id)?;
    Some(RasterizedCustomGlyph {
        data: crate::icons::rasterize(icon, req.width, req.height)?,
        content_type: ContentType::Mask,
    })
}

impl Renderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        let srgb = format.is_srgb();
        let mode = if srgb {
            ColorMode::Accurate
        } else {
            ColorMode::Web
        };
        let atlas = TextAtlas::with_color_mode(device, queue, &cache, format, mode);
        Self {
            quads: QuadRenderer::new(device, format),
            viewport,
            atlas,
            texts: Vec::new(),
            swash: SwashCache::new(),
            srgb,
            empty: None,
        }
    }

    /// Encodes one frame into `view`.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        scale: f32,
        scene: &Scene,
        text: &mut TextSystem,
        clear: Color,
    ) {
        // Pass 1: shape everything (mutable cache access).
        for layer in &scene.layers {
            for t in &layer.texts {
                text.ensure_rich(&t.text, &t.style, &t.spans);
            }
        }
        let (instances, ranges) = build_instances(scene, scale, self.srgb);
        self.quads.prepare(device, queue, size, &instances);
        self.viewport.update(
            queue,
            Resolution {
                width: size.0,
                height: size.1,
            },
        );
        while self.texts.len() < scene.layers.len() {
            self.texts.push(TextRenderer::new(
                &mut self.atlas,
                device,
                wgpu::MultisampleState::default(),
                None,
            ));
        }
        // Pass 2: text areas borrow the shaped buffers.
        let (fonts, lines) = text.split();
        let empty = self
            .empty
            .get_or_insert_with(|| Buffer::new(fonts, Metrics::new(1.0, 1.0)));
        for (i, layer) in scene.layers.iter().enumerate() {
            let glyphs: Vec<CustomGlyph> = layer
                .icons
                .iter()
                .map(|ic| CustomGlyph {
                    id: ic.icon.id(),
                    left: ic.rect.x,
                    top: ic.rect.y,
                    width: ic.rect.w,
                    height: ic.rect.h,
                    color: Some(glyph_color(ic.color)),
                    snap_to_physical_pixel: true,
                    metadata: 0,
                })
                .collect();
            let texts = layer.texts.iter().filter_map(|t| {
                let buffer = if t.spans.is_empty() {
                    lines.get(&t.text, &t.style)?
                } else {
                    // The key is rebuilt per frame; ~one allocation per
                    // highlighted row.
                    lines.get_rich(&(t.style, t.text.clone(), t.spans.clone()))?
                };
                Some(TextArea {
                    buffer,
                    left: t.origin.x * scale,
                    top: t.origin.y * scale,
                    scale,
                    bounds: text_bounds(t.clip, scale),
                    default_color: glyph_color(t.color),
                    custom_glyphs: &[],
                })
            });
            let icons = layer
                .icons
                .iter()
                .zip(glyphs.chunks(1))
                .map(|(ic, g)| TextArea {
                    buffer: &*empty,
                    left: 0.0,
                    top: 0.0,
                    scale,
                    bounds: text_bounds(ic.clip, scale),
                    default_color: glyph_color(ic.color),
                    custom_glyphs: g,
                });
            if let Err(e) = self.texts[i].prepare_with_custom(
                device,
                queue,
                fonts,
                &mut self.atlas,
                &self.viewport,
                texts.chain(icons),
                &mut self.swash,
                rasterize_icon,
            ) {
                tracing::warn!("text prepare failed: {e:?}");
            }
        }

        let c = if self.srgb {
            clear.to_linear()
        } else {
            clear.to_srgb_f32()
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("patina frame"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: c[0] as f64,
                        g: c[1] as f64,
                        b: c[2] as f64,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for (i, range) in ranges.into_iter().enumerate() {
            self.quads.render(&mut pass, range);
            let l = &scene.layers[i];
            if (!l.texts.is_empty() || !l.icons.is_empty())
                && let Err(e) = self.texts[i].render(&self.atlas, &self.viewport, &mut pass)
            {
                tracing::warn!("text render failed: {e:?}");
            }
        }
    }

    /// Frees atlas space for glyphs not used in the last frame.
    pub fn trim(&mut self) {
        self.atlas.trim();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::layers;

    #[test]
    fn instances_are_physical_and_grouped_by_layer() {
        let mut s = Scene::new(Rect::new(0.0, 0.0, 100.0, 100.0));
        s.bordered(
            Rect::new(1.0, 2.0, 3.0, 4.0),
            2.0,
            Color::hex(0xffffff),
            1.0,
            Color::hex(0),
        );
        s.set_layer(layers::POPUP);
        s.fill(Rect::new(10.0, 10.0, 5.0, 5.0), Color::hex(0xff0000));
        let (inst, ranges) = build_instances(&s, 2.0, true);
        assert_eq!(inst.len(), 2);
        assert_eq!(ranges, vec![0..1, 1..1, 1..2]);
        assert_eq!(inst[0].rect, [2.0, 4.0, 6.0, 8.0]);
        assert_eq!(inst[0].params[..2], [4.0, 2.0]);
        assert_eq!(inst[0].clip, [0.0, 0.0, 200.0, 200.0]);
        assert_eq!(inst[1].color, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn text_bounds_round_outwards() {
        let b = text_bounds(Rect::new(0.4, 0.6, 10.2, 10.2), 1.5);
        assert_eq!((b.left, b.top, b.right, b.bottom), (0, 0, 16, 17));
    }
}
