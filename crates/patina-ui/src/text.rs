//! Text styles, measurement, and the shaped-line cache.
//!
//! Layout and widgets only see [`TextMeasure`], so they can be tested with
//! [`MonoMeasure`] (no fonts needed). [`TextSystem`] is the real
//! implementation on cosmic-text (via glyphon) and also feeds the renderer.

use glyphon::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight, Wrap};
use patina_theme::{FontRole, TypeStep};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::mpsc;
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

/// A colored (and maybe bold or italic) run of a line: bytes
/// `start..end`. Bytes outside every span use the text's own color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextSpan {
    pub start: u32,
    pub end: u32,
    pub color: patina_theme::Color,
    pub bold: bool,
    pub italic: bool,
}

/// Measures single lines of text. Positions are byte offsets into `text`,
/// x values are logical pixels from the start of the line.
pub trait TextMeasure {
    fn width(&mut self, text: &str, style: &TextStyle) -> f32;
    /// x of the caret before byte `index` (clamped to the text).
    fn x_for_index(&mut self, text: &str, style: &TextStyle, index: usize) -> f32;
    /// The grapheme boundary closest to `x`.
    fn index_for_x(&mut self, text: &str, style: &TextStyle, x: f32) -> usize;
    /// Hint: these lines are likely to be painted soon (e.g. the next page
    /// in the scroll direction). Implementations may shape them off the UI
    /// thread. The default does nothing.
    fn prefetch(&mut self, _lines: &[String], _style: &TextStyle) {}
    /// Like [`TextMeasure::prefetch`], for lines with colored spans (empty
    /// spans: a plain line).
    fn prefetch_rich(&mut self, _lines: &[(String, Vec<TextSpan>)], _style: &TextStyle) {}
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
    // Bold monospace: shell prompts and syntax themes use it, and a cold
    // face cost the first frame ~9 ms with a terminal open (M9).
    for (family, weight) in [
        (Family::SansSerif, 400),
        (Family::SansSerif, 500),
        (Family::SansSerif, 600),
        (Family::Monospace, 400),
        (Family::Monospace, 700),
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
pub(crate) struct ShapedLines<'a>(
    &'a HashMap<TextStyle, HashMap<String, Entry>>,
    &'a HashMap<RichKey, Entry>,
);

impl<'a> ShapedLines<'a> {
    pub(crate) fn get(&self, text: &str, style: &TextStyle) -> Option<&'a Buffer> {
        self.0.get(style)?.get(text).map(|e| &e.buffer)
    }

    pub(crate) fn get_rich(&self, key: &RichKey) -> Option<&'a Buffer> {
        self.1.get(key).map(|e| &e.buffer)
    }
}

/// A line shaped with colored spans.
pub(crate) type RichKey = (TextStyle, String, Vec<TextSpan>);

/// The attributes of the base style (the font role and weight).
fn base_attrs(style: &TextStyle) -> Attrs<'static> {
    let family = match style.font {
        FontRole::Ui => Family::SansSerif,
        FontRole::Mono => Family::Monospace,
    };
    Attrs::new().family(family).weight(Weight(style.weight))
}

/// Shapes a line with per-span colors and styles. Same geometry as
/// [`shape`] for regular spans (color does not affect shaping).
fn shape_rich(
    fonts: &mut FontSystem,
    text: &str,
    style: &TextStyle,
    spans: &[TextSpan],
) -> (Buffer, f32) {
    let mut b = Buffer::new(fonts, Metrics::new(style.size, style.line_height));
    b.set_wrap(Wrap::None);
    b.set_size(None, Some(style.line_height));
    let base = base_attrs(style);
    let mut runs: Vec<(&str, Attrs)> = Vec::with_capacity(spans.len() * 2 + 1);
    let mut at = 0usize;
    for sp in spans {
        let (s, e) = (sp.start as usize, (sp.end as usize).min(text.len()));
        if s < at || s >= e || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            continue;
        }
        if s > at {
            runs.push((&text[at..s], base.clone()));
        }
        let mut a = base.clone().color(glyphon::Color::rgba(
            sp.color.r, sp.color.g, sp.color.b, sp.color.a,
        ));
        if sp.bold {
            a = a.weight(Weight(style.weight.saturating_add(300).min(900)));
        }
        if sp.italic {
            a = a.style(glyphon::Style::Italic);
        }
        runs.push((&text[s..e], a));
        at = e;
    }
    if at < text.len() {
        runs.push((&text[at..], base.clone()));
    }
    b.set_rich_text(runs, &base, Shaping::Advanced, None);
    b.shape_until_scroll(fonts, false);
    let width = b.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
    (b, width)
}

/// Shapes one line the way the cache stores it.
fn shape(fonts: &mut FontSystem, text: &str, style: &TextStyle) -> (Buffer, f32) {
    let mut b = Buffer::new(fonts, Metrics::new(style.size, style.line_height));
    b.set_wrap(Wrap::None);
    b.set_size(None, Some(style.line_height));
    b.set_text(text, &base_attrs(style), Shaping::Advanced, None);
    b.shape_until_scroll(fonts, false);
    let width = b.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
    (b, width)
}

type Shaped = (TextStyle, String, Vec<TextSpan>, Buffer, f32);
/// A prefetch request: lines and their colored spans, in one style.
type PrefetchRequest = (TextStyle, Vec<(String, Vec<TextSpan>)>);

/// Shapes lines ahead of need on a worker thread with its own
/// [`FontSystem`] over a clone of the font database (so font ids match and
/// the shaped buffers render with the UI thread's fonts). Only the newest
/// request is worked on; older ones are dropped.
struct Prefetcher {
    tx: mpsc::Sender<PrefetchRequest>,
    rx: mpsc::Receiver<Vec<Shaped>>,
    /// Requested and not yet received.
    in_flight: HashSet<RichKey>,
}

impl Prefetcher {
    fn spawn(fonts: &FontSystem) -> Option<Self> {
        let locale = fonts.locale().to_owned();
        let db = fonts.db().clone();
        let (tx, req_rx) = mpsc::channel::<PrefetchRequest>();
        let (res_tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("patina-shaping".into())
            .spawn(move || {
                let mut fonts = FontSystem::new_with_locale_and_db(locale, db);
                while let Ok(mut req) = req_rx.recv() {
                    // Skip to the newest request.
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    let (style, lines) = req;
                    let out: Vec<Shaped> = lines
                        .into_iter()
                        .map(|(t, spans)| {
                            let (b, w) = if spans.is_empty() {
                                shape(&mut fonts, &t, &style)
                            } else {
                                shape_rich(&mut fonts, &t, &style, &spans)
                            };
                            (style, t, spans, b, w)
                        })
                        .collect();
                    if res_tx.send(out).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            tx,
            rx,
            in_flight: HashSet::new(),
        })
    }
}

/// Shaped lines keyed by (style, text). Content-addressed, so a line that
/// moves (scrolling, edits above it) is not shaped again. Entries unused
/// for more than one frame are evicted at the end of each frame. Lines
/// hinted with [`TextMeasure::prefetch`] are shaped on a worker thread.
pub struct TextSystem {
    fonts: FontSystem,
    cache: HashMap<TextStyle, HashMap<String, Entry>>,
    rich: HashMap<RichKey, Entry>,
    frame: u64,
    /// Lines shaped on the UI thread since the last [`TextSystem::begin_frame`].
    pub shaped_this_frame: usize,
    /// Lines received from the worker at the last [`TextSystem::begin_frame`].
    pub prefetched_this_frame: usize,
    prefetcher: Option<Prefetcher>,
    prefetch_enabled: bool,
}

impl TextSystem {
    pub fn new(fonts: FontSystem) -> Self {
        Self {
            fonts,
            cache: HashMap::new(),
            rich: HashMap::new(),
            frame: 0,
            shaped_this_frame: 0,
            prefetched_this_frame: 0,
            prefetcher: None,
            prefetch_enabled: std::env::var_os("PATINA_NO_PREFETCH").is_none(),
        }
    }

    /// The font system and a read-only view of shaped lines, borrowed
    /// together (the renderer needs both at once).
    pub(crate) fn split(&mut self) -> (&mut FontSystem, ShapedLines<'_>) {
        (&mut self.fonts, ShapedLines(&self.cache, &self.rich))
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
        self.shaped_this_frame = 0;
        self.prefetched_this_frame = 0;
        let Some(p) = self.prefetcher.as_mut() else {
            return;
        };
        while let Ok(batch) = p.rx.try_recv() {
            for (style, text, spans, buffer, width) in batch {
                let key: RichKey = (style, text, spans);
                p.in_flight.remove(&key);
                let entry = Entry {
                    buffer,
                    width,
                    used: self.frame,
                };
                let (style, text, spans) = key;
                let fresh = if spans.is_empty() {
                    let map = self.cache.entry(style).or_default();
                    match map.entry(text) {
                        std::collections::hash_map::Entry::Vacant(v) => {
                            v.insert(entry);
                            true
                        }
                        _ => false,
                    }
                } else {
                    match self.rich.entry((style, text, spans)) {
                        std::collections::hash_map::Entry::Vacant(v) => {
                            v.insert(entry);
                            true
                        }
                        _ => false,
                    }
                };
                if fresh {
                    self.prefetched_this_frame += 1;
                }
            }
        }
    }

    pub fn end_frame(&mut self) {
        let f = self.frame;
        for map in self.cache.values_mut() {
            // One frame of slack keeps scrolling back by a page cheap.
            map.retain(|_, e| e.used + 1 >= f);
        }
        self.cache.retain(|_, m| !m.is_empty());
        self.rich.retain(|_, e| e.used + 1 >= f);
    }

    pub fn cached_lines(&self) -> usize {
        self.cache.values().map(|m| m.len()).sum::<usize>() + self.rich.len()
    }

    /// Shapes `text` with colored spans if needed (marking it used this
    /// frame). Plain text (no spans) uses the plain cache.
    pub fn ensure_rich(&mut self, text: &str, style: &TextStyle, spans: &[TextSpan]) {
        if spans.is_empty() {
            self.entry(text, style);
            return;
        }
        let key: RichKey = (*style, text.to_owned(), spans.to_vec());
        let frame = self.frame;
        if let Some(e) = self.rich.get_mut(&key) {
            e.used = frame;
            return;
        }
        let (buffer, width) = shape_rich(&mut self.fonts, text, style, spans);
        self.shaped_this_frame += 1;
        self.rich.insert(
            key,
            Entry {
                buffer,
                width,
                used: frame,
            },
        );
    }

    fn entry(&mut self, text: &str, style: &TextStyle) -> &mut Entry {
        let frame = self.frame;
        let map = self.cache.entry(*style).or_default();
        if !map.contains_key(text) {
            let (buffer, width) = shape(&mut self.fonts, text, style);
            self.shaped_this_frame += 1;
            map.insert(
                text.to_owned(),
                Entry {
                    buffer,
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

    fn prefetch(&mut self, lines: &[String], style: &TextStyle) {
        let lines: Vec<(String, Vec<TextSpan>)> =
            lines.iter().map(|t| (t.clone(), Vec::new())).collect();
        self.prefetch_rich(&lines, style);
    }

    fn prefetch_rich(&mut self, lines: &[(String, Vec<TextSpan>)], style: &TextStyle) {
        if !self.prefetch_enabled {
            return;
        }
        let frame = self.frame;
        let mut want: Vec<RichKey> = Vec::new();
        for (t, spans) in lines {
            // Keep lines shaped ahead alive while they stay ahead.
            let cached = if spans.is_empty() {
                self.cache.entry(*style).or_default().get_mut(t.as_str())
            } else {
                self.rich.get_mut(&(*style, t.clone(), spans.clone()))
            };
            match cached {
                Some(e) => e.used = e.used.max(frame),
                None => want.push((*style, t.clone(), spans.clone())),
            }
        }
        if want.is_empty() {
            return;
        }
        if self.prefetcher.is_none() {
            self.prefetcher = Prefetcher::spawn(&self.fonts);
            if self.prefetcher.is_none() {
                self.prefetch_enabled = false;
                return;
            }
        }
        let p = self.prefetcher.as_mut().expect("spawned");
        let new: Vec<RichKey> = want
            .into_iter()
            .filter(|k| !p.in_flight.contains(k))
            .collect();
        if new.is_empty() {
            return;
        }
        // Requests not answered yet are superseded by this one.
        p.in_flight.clear();
        p.in_flight.extend(new.iter().cloned());
        let req = new.into_iter().map(|(_, t, sp)| (t, sp)).collect();
        if p.tx.send((*style, req)).is_err() {
            self.prefetcher = None;
            self.prefetch_enabled = false;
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
