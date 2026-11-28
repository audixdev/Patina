//! Text styles, measurement, and the shaped-line cache.
//!
//! Layout and widgets only see [`TextMeasure`], so they can be tested with
//! [`MonoMeasure`] (no fonts needed). [`TextSystem`] is the real
//! implementation on cosmic-text (via glyphon) and also feeds the renderer.

use glyphon::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight, Wrap};
use patina_theme::{FontRole, TypeStep};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::thread::JoinHandle;
use std::time::Instant;
use unicode_segmentation::UnicodeSegmentation;

/// How a run of text is set. Single line; no wrapping yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub font: FontRole,
    pub size: f32,
    pub line_height: f32,
    pub weight: u16,
}

impl TextStyle {
    pub fn new(font: FontRole, size: f32, line_height: f32) -> Self {
        Self {
            font,
            size,
            line_height,
            weight: 400,
        }
    }

    pub fn from_step(font: FontRole, step: TypeStep) -> Self {
        Self {
            font,
            size: step.size,
            line_height: step.line_height,
            weight: step.weight,
        }
    }
}

impl Eq for TextStyle {}

impl Hash for TextStyle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.font.hash(state);
        self.size.to_bits().hash(state);
        self.line_height.to_bits().hash(state);
        self.weight.hash(state);
    }
}

/// Measures single lines of text. Positions are byte offsets into `text`,
/// x values are logical pixels from the start of the line.
pub trait TextMeasure {
    fn width(&mut self, text: &str, style: &TextStyle) -> f32;
    /// x of the caret before byte `index` (clamped to the text).
    fn x_for_index(&mut self, text: &str, style: &TextStyle, index: usize) -> f32;
    /// The grapheme boundary closest to `x`.
    fn index_for_x(&mut self, text: &str, style: &TextStyle, x: f32) -> usize;
}

/// Fixed-advance measurement: every grapheme is `0.6 × size` wide. Used by
/// tests and as a stand-in before fonts are loaded.
#[derive(Clone, Copy, Debug, Default)]
pub struct MonoMeasure;

impl MonoMeasure {
    fn advance(style: &TextStyle) -> f32 {
        style.size * 0.6
    }
}

impl TextMeasure for MonoMeasure {
    fn width(&mut self, text: &str, style: &TextStyle) -> f32 {
        text.graphemes(true).count() as f32 * Self::advance(style)
    }

    fn x_for_index(&mut self, text: &str, style: &TextStyle, index: usize) -> f32 {
        let index = index.min(text.len());
        text[..index].graphemes(true).count() as f32 * Self::advance(style)
    }

    fn index_for_x(&mut self, text: &str, style: &TextStyle, x: f32) -> usize {
        let adv = Self::advance(style);
        let n = (x / adv).round().max(0.0) as usize;
        text.grapheme_indices(true)
            .nth(n)
            .map(|(i, _)| i)
            .unwrap_or(text.len())
    }
}

/// System font discovery, started on its own thread at `main()` so it
/// overlaps GPU bring-up (it takes 20–50 ms with ~550 faces).
pub struct FontInit(Option<JoinHandle<FontSystem>>);

impl FontInit {
    pub fn spawn() -> Self {
        let h = std::thread::Builder::new()
            .name("patina-fonts".into())
            .spawn(|| {
                let t = Instant::now();
                let mut fs = FontSystem::new();
                let discovered = t.elapsed();
                warm_up(&mut fs);
                tracing::debug!(
                    discover_ms = discovered.as_secs_f64() * 1e3,
                    total_ms = t.elapsed().as_secs_f64() * 1e3,
                    faces = fs.db().len(),
                    "fonts loaded"
                );
                fs
            })
            .ok();
        Self(h)
    }

    pub(crate) fn join(mut self) -> FontSystem {
        self.0
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_else(FontSystem::new)
    }
}

/// Shapes a sample in the UI and monospace families at the weights the
/// themes use, so the font files are loaded and parsed on the font thread
/// instead of during the first frame.
fn warm_up(fs: &mut FontSystem) {
    for (family, weight) in [
        (Family::SansSerif, 400),
        (Family::SansSerif, 500),
        (Family::SansSerif, 600),
        (Family::Monospace, 400),
    ] {
        let mut b = Buffer::new(fs, Metrics::new(13.0, 18.0));
        b.set_text(
            "Patina 0123456789 abcdefghijklmnopqrstuvwxyz ABCDEFGHIJKLMNOPQRSTUVWXYZ .,;:-+/",
            &Attrs::new().family(family).weight(Weight(weight)),
            Shaping::Advanced,
            None,
        );
        b.shape_until_scroll(fs, false);
    }
}

struct Entry {
    buffer: Buffer,
    width: f32,
    used: u64,
}

/// Read-only access to lines shaped this frame.
pub(crate) struct ShapedLines<'a>(&'a HashMap<TextStyle, HashMap<String, Entry>>);

impl<'a> ShapedLines<'a> {
    pub(crate) fn get(&self, text: &str, style: &TextStyle) -> Option<&'a Buffer> {
        self.0.get(style)?.get(text).map(|e| &e.buffer)
    }
}

/// Shaped lines keyed by (style, text). Content-addressed, so a line that
/// moves (scrolling, edits above it) is not shaped again. Entries unused
/// for more than one frame are evicted at the end of each frame.
pub struct TextSystem {
    fonts: FontSystem,
    cache: HashMap<TextStyle, HashMap<String, Entry>>,
    frame: u64,
    /// Lines shaped since the last [`TextSystem::begin_frame`].
    pub shaped_this_frame: usize,
}

impl TextSystem {
    pub fn new(fonts: FontSystem) -> Self {
        Self {
            fonts,
            cache: HashMap::new(),
            frame: 0,
            shaped_this_frame: 0,
        }
    }

    /// The font system and a read-only view of shaped lines, borrowed
    /// together (the renderer needs both at once).
    pub(crate) fn split(&mut self) -> (&mut FontSystem, ShapedLines<'_>) {
        (&mut self.fonts, ShapedLines(&self.cache))
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
        self.shaped_this_frame = 0;
    }

    pub fn end_frame(&mut self) {
        let f = self.frame;
        for map in self.cache.values_mut() {
            // One frame of slack keeps scrolling back by a page cheap.
            map.retain(|_, e| e.used + 1 >= f);
        }
        self.cache.retain(|_, m| !m.is_empty());
    }

    pub fn cached_lines(&self) -> usize {
        self.cache.values().map(|m| m.len()).sum()
    }

    fn entry(&mut self, text: &str, style: &TextStyle) -> &mut Entry {
        let frame = self.frame;
        let map = self.cache.entry(*style).or_default();
        if !map.contains_key(text) {
            let mut b = Buffer::new(&mut self.fonts, Metrics::new(style.size, style.line_height));
            b.set_wrap(Wrap::None);
            b.set_size(None, Some(style.line_height));
            let family = match style.font {
                FontRole::Ui => Family::SansSerif,
                FontRole::Mono => Family::Monospace,
            };
            b.set_text(
                text,
                &Attrs::new().family(family).weight(Weight(style.weight)),
                Shaping::Advanced,
                None,
            );
            b.shape_until_scroll(&mut self.fonts, false);
            let width = b.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
            self.shaped_this_frame += 1;
            map.insert(
                text.to_owned(),
                Entry {
                    buffer: b,
                    width,
                    used: frame,
                },
            );
        }
        let e = map.get_mut(text).expect("just inserted");
        e.used = frame;
        e
    }

    /// Shapes `text` if needed (marking it used this frame).
    pub fn ensure(&mut self, text: &str, style: &TextStyle) {
        self.entry(text, style);
    }

    /// A line shaped earlier this frame with [`TextSystem::ensure`].
    pub fn get(&self, text: &str, style: &TextStyle) -> Option<&Buffer> {
        self.cache.get(style)?.get(text).map(|e| &e.buffer)
    }
}

impl TextMeasure for TextSystem {
    fn width(&mut self, text: &str, style: &TextStyle) -> f32 {
        self.entry(text, style).width
    }

    fn x_for_index(&mut self, text: &str, style: &TextStyle, index: usize) -> f32 {
        let index = index.min(text.len());
        let e = self.entry(text, style);
        let Some(run) = e.buffer.layout_runs().next() else {
            return 0.0;
        };
        for g in run.glyphs {
            if index <= g.start {
                return g.x;
            }
            if index < g.end {
                // Inside a cluster (ligature, combining marks): interpolate.
                let frac = (index - g.start) as f32 / (g.end - g.start) as f32;
                return g.x + g.w * frac;
            }
        }
        run.line_w
    }

    fn index_for_x(&mut self, text: &str, style: &TextStyle, x: f32) -> usize {
        if x <= 0.0 {
            return 0;
        }
        let lh = style.line_height;
        let e = self.entry(text, style);
        match e.buffer.hit(x, lh / 2.0) {
            Some(c) => snap_to_grapheme(text, c.index.min(text.len())),
            None => text.len(),
        }
    }
}

/// The grapheme boundary at or before `index`.
pub(crate) fn snap_to_grapheme(text: &str, index: usize) -> usize {
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|&i| i <= index)
        .last()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_measure_counts_graphemes() {
        let s = TextStyle::new(FontRole::Ui, 10.0, 14.0);
        let mut m = MonoMeasure;
        assert_eq!(m.width("abc", &s), 18.0);
        // "e" + combining acute is one grapheme.
        assert_eq!(m.width("e\u{301}x", &s), 12.0);
        assert_eq!(m.x_for_index("abc", &s, 2), 12.0);
        assert_eq!(m.index_for_x("abc", &s, 7.0), 1);
        assert_eq!(m.index_for_x("abc", &s, 100.0), 3);
        assert_eq!(m.index_for_x("e\u{301}x", &s, 6.5), 3);
    }

    #[test]
    fn snapping() {
        assert_eq!(snap_to_grapheme("e\u{301}x", 2), 0);
        assert_eq!(snap_to_grapheme("e\u{301}x", 3), 3);
        assert_eq!(snap_to_grapheme("", 5), 0);
    }

    #[test]
    fn style_hash_eq() {
        use std::collections::HashSet;
        let a = TextStyle::new(FontRole::Mono, 14.0, 20.0);
        let mut set = HashSet::new();
        set.insert(a);
        assert!(set.contains(&TextStyle::new(FontRole::Mono, 14.0, 20.0)));
        assert!(!set.contains(&TextStyle::new(FontRole::Ui, 14.0, 20.0)));
    }
}
