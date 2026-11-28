//! Phase 0 UI spike: a single editor surface on winit + wgpu + glyphon over
//! `patina-text`. Evaluates the custom-renderer option for ADR 0001.
//!
//! Usage:
//!   ui-spike [FILE] [--exit-after-first-frame] [--bench-type N] [--bench-scroll N]
//!
//! Bench modes print machine-readable `key=value` lines and exit.

mod quad;

use glyphon::{
    Attrs, Buffer as TextBuffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport, Wrap,
};
use patina_text::{Buffer, Editor, Motion};
use quad::{Quad, QuadRenderer};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

/// Spike palette ("Verdigris dark"): warm charcoal + oxidised-copper accents.
/// Original to Patina; see docs/design-notes.md.
mod palette {
    pub const BG: u32 = 0x17_1a_19;
    pub const GUTTER_BG: u32 = 0x13_16_15;
    pub const CURRENT_LINE: u32 = 0x1e_23_21;
    pub const TEXT: u32 = 0xd9_d3_c4;
    pub const LINE_NUMBER: u32 = 0x5a_68_63;
    pub const LINE_NUMBER_ACTIVE: u32 = 0xa8_b5_ae;
    pub const CARET: u32 = 0x5f_c4_a8;
    pub const SELECTION: u32 = 0x2b_4b_43;
    pub const PREEDIT_UNDERLINE: u32 = 0xc9_8a_4b;
}

const FONT_SIZE: f32 = 14.0;
const LINE_HEIGHT: f32 = 20.0;
const GUTTER_PAD: f32 = 12.0;
const TEXT_PAD: f32 = 8.0;
const LARGE_FILE: u64 = 4 * 1024 * 1024;

fn glyph_color(rgb: u32) -> Color {
    Color::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn epoch_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn rss_kib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

#[derive(Default, Clone)]
struct Args {
    file: Option<String>,
    exit_after_first_frame: bool,
    bench_type: Option<usize>,
    bench_scroll: Option<usize>,
}

fn parse_args() -> Args {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--exit-after-first-frame" => a.exit_after_first_frame = true,
            "--bench-type" => a.bench_type = it.next().and_then(|n| n.parse().ok()),
            "--bench-scroll" => a.bench_scroll = it.next().and_then(|n| n.parse().ok()),
            _ => a.file = Some(arg),
        }
    }
    a
}

enum UserEvent {
    Loaded(Box<Buffer>, Duration),
    LoadFailed(String),
    A11y(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(e: accesskit_winit::Event) -> Self {
        UserEvent::A11y(e)
    }
}

/// Accessibility tree: window -> editor (multiline text input) -> one
/// TextRun per *visible* line. Exposing a virtualised document to screen
/// readers properly (whole-document navigation) is Phase 1 work.
mod a11y {
    use accesskit::{
        Node, NodeId, Rect, Role, TextPosition, TextSelection, TreeId, TreeInfo, TreeUpdate,
    };

    pub const ROOT: NodeId = NodeId(1);
    pub const EDITOR: NodeId = NodeId(2);
    const LINE_BASE: u64 = 1_000;

    pub fn line_id(line: usize) -> NodeId {
        NodeId(LINE_BASE + line as u64)
    }

    pub struct VisibleLine<'a> {
        pub line: usize,
        pub text: &'a str,
        pub bounds: Rect,
    }

    /// `sel` is ((anchor_line, anchor_col), (focus_line, focus_col)) in chars,
    /// already clamped to the visible lines.
    pub fn tree(
        lines: &[VisibleLine<'_>],
        sel: Option<((usize, usize), (usize, usize))>,
        size: (f64, f64),
    ) -> TreeUpdate {
        let mut nodes = Vec::with_capacity(lines.len() + 2);
        let mut root = Node::new(Role::Window);
        root.set_label("Patina UI spike");
        root.set_children(vec![EDITOR]);
        nodes.push((ROOT, root));

        let mut editor = Node::new(Role::MultilineTextInput);
        editor.set_label("Editor");
        editor.set_bounds(Rect::new(0.0, 0.0, size.0, size.1));
        editor.set_children(lines.iter().map(|l| line_id(l.line)).collect::<Vec<_>>());
        if let Some((a, f)) = sel {
            editor.set_text_selection(TextSelection {
                anchor: TextPosition {
                    node: line_id(a.0),
                    character_index: a.1,
                },
                focus: TextPosition {
                    node: line_id(f.0),
                    character_index: f.1,
                },
            });
        }
        nodes.push((EDITOR, editor));

        for l in lines {
            let mut run = Node::new(Role::TextRun);
            run.set_value(l.text);
            // Lengths are in UTF-8 code units per character.
            run.set_character_lengths(
                l.text
                    .chars()
                    .map(|c| c.len_utf8() as u8)
                    .collect::<Vec<_>>(),
            );
            run.set_bounds(l.bounds);
            nodes.push((line_id(l.line), run));
        }
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(ROOT)),
            tree_id: TreeId::ROOT,
            focus: EDITOR,
        }
    }
}

/// Shaped lines keyed by their text. Content-addressed, so edits that shift
/// lines up/down reuse existing shaping; unused entries are evicted per frame.
#[derive(Default)]
struct LineCache {
    map: HashMap<String, (TextBuffer, u64)>,
    frame: u64,
    shaped_this_frame: usize,
}

impl LineCache {
    fn get(&mut self, fs: &mut FontSystem, text: &str) -> &TextBuffer {
        let frame = self.frame;
        if !self.map.contains_key(text) {
            let mut b = TextBuffer::new(fs, Metrics::new(FONT_SIZE, LINE_HEIGHT));
            b.set_wrap(Wrap::None);
            b.set_size(None, Some(LINE_HEIGHT));
            b.set_text(
                text,
                &Attrs::new().family(Family::Monospace),
                Shaping::Advanced,
                None,
            );
            b.shape_until_scroll(fs, false);
            self.shaped_this_frame += 1;
            self.map.insert(text.to_owned(), (b, frame));
        }
        let entry = self.map.get_mut(text).expect("just inserted");
        entry.1 = frame;
        &entry.0
    }

    fn begin_frame(&mut self) {
        self.frame += 1;
        self.shaped_this_frame = 0;
    }

    fn end_frame(&mut self) {
        let f = self.frame;
        // Keep one frame of slack so scrolling back by a page is cheap.
        self.map.retain(|_, (_, used)| *used + 1 >= f);
    }
}

/// x offset (relative to line start) of char column `col` in a shaped line.
fn x_for_col(buf: &TextBuffer, text: &str, col: usize) -> f32 {
    let byte = text
        .char_indices()
        .nth(col)
        .map(|(b, _)| b)
        .unwrap_or(text.len());
    let Some(run) = buf.layout_runs().next() else {
        return 0.0;
    };
    for g in run.glyphs {
        if byte <= g.start {
            return g.x;
        }
        if byte < g.end {
            // Inside a cluster (ligature/combining): interpolate.
            let frac = (byte - g.start) as f32 / (g.end - g.start) as f32;
            return g.x + g.w * frac;
        }
    }
    run.line_w
}

struct Gpu {
    // Field order matters: the surface must drop before the window.
    surface: wgpu::Surface<'static>,
    _instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    viewport: Viewport,
    atlas: TextAtlas,
    text: TextRenderer,
    quads: QuadRenderer,
    swash: SwashCache,
    window: Arc<Window>,
}

fn trace(label: &str, t: Instant) {
    if std::env::var_os("SPIKE_TRACE").is_some() {
        eprintln!("  {label}: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
}

struct EarlyGpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// Vulkan only (no display handle needed), started before the window exists.
/// Initialising every backend (wgpu's default) costs ~0.5 s extra on Linux
/// because the GL/EGL and Vulkan loaders both run; see docs/perf.md.
fn init_gpu_early() -> Option<EarlyGpu> {
    let t = Instant::now();
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::VULKAN;
    let desc = desc.with_env(); // WGPU_BACKEND overrides for experiments
    if desc.backends == wgpu::Backends::GL {
        return None; // GL needs the display handle: use the fallback path
    }
    let instance = wgpu::Instance::new(desc);
    trace("early instance", t);
    let t = Instant::now();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    trace("early adapter", t);
    let t = Instant::now();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    trace("early device", t);
    Some(EarlyGpu {
        instance,
        adapter,
        device,
        queue,
    })
}

/// GL (or whatever the environment selects) with the display handle.
fn init_gpu_fallback(
    event_loop: &ActiveEventLoop,
    window: &Arc<Window>,
) -> (
    wgpu::Instance,
    wgpu::Surface<'static>,
    wgpu::Adapter,
    wgpu::Device,
    wgpu::Queue,
) {
    let mut desc = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
        event_loop.owned_display_handle(),
    ));
    desc.backends = wgpu::Backends::GL;
    let instance = wgpu::Instance::new(desc.with_env());
    let surface = instance
        .create_surface(window.clone())
        .expect("create surface");
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(&surface),
        ..Default::default()
    }))
    .expect("no suitable GPU adapter");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("request device");
    (instance, surface, adapter, device, queue)
}

struct Timings {
    t_main: Instant,
    main_epoch_ns: u128,
    event_loop_ready: Duration,
    window_created: Duration,
    gpu_ready: Duration,
    fonts_ready: Duration,
    first_frame: Option<Duration>,
}

#[derive(Default)]
struct Bench {
    remaining_type: usize,
    remaining_scroll: usize,
    present_us: Vec<f64>,
    gpu_done_us: Vec<f64>,
    frame_us: Vec<f64>,
    max_shaped: usize,
}

struct App {
    args: Args,
    proxy: EventLoopProxy<UserEvent>,
    a11y: Option<accesskit_winit::Adapter>,
    a11y_active: bool,
    gpu: Option<Gpu>,
    fonts_thread: Option<std::thread::JoinHandle<FontSystem>>,
    gpu_thread: Option<std::thread::JoinHandle<Option<EarlyGpu>>>,
    fonts: Option<FontSystem>,
    lines: LineCache,
    editor: Editor,
    loading: bool,
    load_time: Option<Duration>,
    scroll_y: f32,
    char_w: f32,
    modifiers: ModifiersState,
    mouse: PhysicalPosition<f64>,
    dragging: bool,
    preedit: Option<(String, Option<(usize, usize)>)>,
    timings: Timings,
    bench: Bench,
    present_mode: wgpu::PresentMode,
}

impl App {
    fn scale(&self) -> f32 {
        self.gpu
            .as_ref()
            .map(|g| g.window.scale_factor() as f32)
            .unwrap_or(1.0)
    }

    fn line_h(&self) -> f32 {
        LINE_HEIGHT * self.scale()
    }

    fn gutter_w(&self) -> f32 {
        let digits = self.editor.buffer().len_lines().to_string().len().max(3) as f32;
        (digits * self.char_w + 2.0 * GUTTER_PAD) * self.scale()
    }

    fn text_left(&self) -> f32 {
        self.gutter_w() + TEXT_PAD * self.scale()
    }

    fn viewport_h(&self) -> f32 {
        self.gpu
            .as_ref()
            .map(|g| g.config.height as f32)
            .unwrap_or(600.0)
    }

    fn visible_lines(&self) -> usize {
        (self.viewport_h() / self.line_h()).floor().max(1.0) as usize
    }

    fn max_scroll(&self) -> f32 {
        let content = self.editor.buffer().len_lines() as f32 * self.line_h();
        (content - self.viewport_h() + self.line_h() * 3.0).max(0.0)
    }

    fn scroll_by(&mut self, dy: f32) {
        self.scroll_y = (self.scroll_y + dy).clamp(0.0, self.max_scroll());
    }

    fn ensure_caret_visible(&mut self) {
        let lh = self.line_h();
        let (line, _) = self.editor.caret_line_col();
        let top = line as f32 * lh;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if top + lh > self.scroll_y + self.viewport_h() {
            self.scroll_y = top + lh - self.viewport_h();
        }
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
    }

    /// Char index under a physical-pixel position.
    fn hit_test(&mut self, pos: PhysicalPosition<f64>) -> usize {
        let lh = self.line_h();
        let last = self.editor.buffer().len_lines() - 1;
        let line = (((pos.y as f32 + self.scroll_y) / lh).floor().max(0.0) as usize).min(last);
        let x = (pos.x as f32 - self.text_left()) / self.scale();
        let text = self.editor.buffer().line_text(line);
        let fs = self.fonts.as_mut().expect("fonts ready");
        let buf = self.lines.get(fs, &text);
        let col = if x <= 0.0 {
            0
        } else {
            match buf.hit(x, LINE_HEIGHT / 2.0) {
                Some(c) => text[..c.index.min(text.len())].chars().count(),
                None => text.chars().count(),
            }
        };
        self.editor.buffer().line_col_to_char(line, col)
    }

    fn handle_key(&mut self, key: &Key, text: Option<&str>) -> bool {
        let shift = self.modifiers.shift_key();
        let ctrl = self.modifiers.control_key();
        let page = self.visible_lines().saturating_sub(1);
        let e = &mut self.editor;
        match key {
            Key::Named(n) => match n {
                NamedKey::ArrowLeft if ctrl => e.move_caret(Motion::WordLeft, shift),
                NamedKey::ArrowRight if ctrl => e.move_caret(Motion::WordRight, shift),
                NamedKey::ArrowLeft => e.move_caret(Motion::Left, shift),
                NamedKey::ArrowRight => e.move_caret(Motion::Right, shift),
                NamedKey::ArrowUp => e.move_caret(Motion::Up, shift),
                NamedKey::ArrowDown => e.move_caret(Motion::Down, shift),
                NamedKey::Home if ctrl => e.move_caret(Motion::BufferStart, shift),
                NamedKey::End if ctrl => e.move_caret(Motion::BufferEnd, shift),
                NamedKey::Home => e.move_caret(Motion::LineStart, shift),
                NamedKey::End => e.move_caret(Motion::LineEnd, shift),
                NamedKey::PageUp => e.move_caret(Motion::PageUp(page), shift),
                NamedKey::PageDown => e.move_caret(Motion::PageDown(page), shift),
                NamedKey::Backspace if ctrl => e.delete_word_left(),
                NamedKey::Delete if ctrl => e.delete_word_right(),
                NamedKey::Backspace => e.backspace(),
                NamedKey::Delete => e.delete_forward(),
                NamedKey::Enter => e.insert_newline(),
                NamedKey::Tab if shift => e.outdent_lines(),
                NamedKey::Tab => e.tab(),
                NamedKey::Escape => e.collapse_selections(),
                NamedKey::Space if !ctrl => e.insert(" "),
                _ => return false,
            },
            Key::Character(c) if ctrl => match c.as_str() {
                "a" | "A" => e.select_all(),
                "z" if !shift => {
                    e.undo();
                }
                "Z" | "z" | "y" | "Y" => {
                    e.redo();
                }
                _ => return false,
            },
            _ => match text {
                Some(t) if !t.chars().any(char::is_control) => e.insert(t),
                _ => return false,
            },
        }
        self.ensure_caret_visible();
        true
    }

    /// Builds and submits one frame. Returns (CPU time to present, submission).
    fn render(&mut self) -> Option<Duration> {
        let t0 = Instant::now();
        let scale = self.scale();
        let lh = self.line_h();
        let text_left = self.text_left();
        let gutter_w = self.gutter_w();
        let first = (self.scroll_y / lh).floor() as usize;
        let y_off = first as f32 * lh - self.scroll_y;
        let n_lines = self.editor.buffer().len_lines();
        let last = (first + self.visible_lines() + 2).min(n_lines);
        let (caret_line, caret_col) = self.editor.caret_line_col();
        let sel = self.editor.primary().range();

        let gpu = self.gpu.as_mut()?;
        let fs = self.fonts.as_mut()?;
        let (w, h) = (gpu.config.width, gpu.config.height);
        let mut quads = vec![
            Quad::new(0.0, 0.0, w as f32, h as f32, palette::BG),
            Quad::new(0.0, 0.0, gutter_w, h as f32, palette::GUTTER_BG),
        ];

        self.lines.begin_frame();
        // Pass 1: shape everything (mutable cache access).
        let line_texts: Vec<String> = (first..last)
            .map(|l| self.editor.buffer().line_text(l))
            .collect();
        let numbers: Vec<String> = (first..last).map(|l| (l + 1).to_string()).collect();
        for t in line_texts.iter().chain(numbers.iter()) {
            self.lines.get(fs, t);
        }
        let preedit_text = self.preedit.as_ref().map(|p| p.0.clone());
        if let Some(p) = &preedit_text {
            self.lines.get(fs, p);
        }

        // Pass 2: geometry + text areas (shared cache access).
        let mut areas = Vec::with_capacity(line_texts.len() * 2 + 1);
        let mut caret_rect = None;
        for (i, line) in (first..last).enumerate() {
            let y = y_off + i as f32 * lh;
            let text = &line_texts[i];
            let buf = &self.lines.map[text.as_str()].0;
            if line == caret_line && sel.is_empty() {
                quads.push(Quad::new(gutter_w, y, w as f32, lh, palette::CURRENT_LINE));
            }
            // Selection highlight for the part of `sel` on this line.
            let line_start = self.editor.buffer().line_to_char(line);
            let line_len = text.chars().count();
            let line_end = line_start + line_len;
            if !sel.is_empty() && sel.start <= line_end && sel.end >= line_start {
                let c0 = sel.start.saturating_sub(line_start).min(line_len);
                let c1 = sel.end.saturating_sub(line_start).min(line_len);
                let x0 = x_for_col(buf, text, c0) * scale;
                let mut x1 = x_for_col(buf, text, c1) * scale;
                if sel.end > line_end {
                    x1 += self.char_w * 0.5 * scale; // show the selected newline
                }
                quads.push(Quad::new(
                    text_left + x0,
                    y,
                    x1 - x0,
                    lh,
                    palette::SELECTION,
                ));
            }
            if line == caret_line {
                let cx = text_left + x_for_col(buf, text, caret_col) * scale;
                caret_rect = Some((cx, y));
            }
            let bounds = TextBounds {
                left: gutter_w as i32,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            areas.push(TextArea {
                buffer: buf,
                left: text_left,
                top: y,
                scale,
                bounds,
                default_color: glyph_color(palette::TEXT),
                custom_glyphs: &[],
            });
            let nbuf = &self.lines.map[numbers[i].as_str()].0;
            let nw = nbuf.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0) * scale;
            areas.push(TextArea {
                buffer: nbuf,
                left: gutter_w - GUTTER_PAD * scale - nw,
                top: y,
                scale,
                bounds: TextBounds {
                    left: 0,
                    top: 0,
                    right: gutter_w as i32,
                    bottom: h as i32,
                },
                default_color: glyph_color(if line == caret_line {
                    palette::LINE_NUMBER_ACTIVE
                } else {
                    palette::LINE_NUMBER
                }),
                custom_glyphs: &[],
            });
        }
        if let Some((cx, cy)) = caret_rect {
            if let Some(p) = &preedit_text {
                let pbuf = &self.lines.map[p.as_str()].0;
                let pw = pbuf.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0) * scale;
                quads.push(Quad::new(cx, cy, pw, lh, palette::BG));
                quads.push(Quad::new(
                    cx,
                    cy + lh - 2.0 * scale,
                    pw,
                    scale,
                    palette::PREEDIT_UNDERLINE,
                ));
                areas.push(TextArea {
                    buffer: pbuf,
                    left: cx,
                    top: cy,
                    scale,
                    bounds: TextBounds {
                        left: 0,
                        top: 0,
                        right: w as i32,
                        bottom: h as i32,
                    },
                    default_color: glyph_color(palette::TEXT),
                    custom_glyphs: &[],
                });
            }
            quads.push(Quad::new(
                cx,
                cy + scale,
                2.0 * scale,
                lh - 2.0 * scale,
                palette::CARET,
            ));
            gpu.window.set_ime_cursor_area(
                PhysicalPosition::new(cx as f64, cy as f64),
                PhysicalSize::new(2.0, lh as f64),
            );
        }

        gpu.viewport.update(
            &gpu.queue,
            Resolution {
                width: w,
                height: h,
            },
        );
        gpu.quads.prepare(&gpu.device, &gpu.queue, (w, h), &quads);
        if let Err(e) = gpu.text.prepare(
            &gpu.device,
            &gpu.queue,
            fs,
            &mut gpu.atlas,
            &gpu.viewport,
            areas,
            &mut gpu.swash,
        ) {
            eprintln!("text prepare failed: {e:?}");
        }

        let frame = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                // Present this one and reconfigure afterwards.
                gpu.surface.configure(&gpu.device, &gpu.config);
                f
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gpu.surface.configure(&gpu.device, &gpu.config);
                gpu.window.request_redraw();
                return None;
            }
            _ => {
                gpu.window.request_redraw();
                return None;
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("editor"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            gpu.quads.render(&mut pass);
            if let Err(e) = gpu.text.render(&gpu.atlas, &gpu.viewport, &mut pass) {
                eprintln!("text render failed: {e:?}");
            }
        }
        gpu.queue.submit(Some(enc.finish()));
        gpu.window.pre_present_notify();
        gpu.queue.present(frame);
        let cpu = t0.elapsed();
        gpu.atlas.trim();
        self.bench.max_shaped = self.bench.max_shaped.max(self.lines.shaped_this_frame);
        self.lines.end_frame();
        if self.a11y_active {
            self.push_a11y_tree();
        }
        Some(cpu)
    }

    /// Rebuilds the accessibility tree for the visible lines (only called
    /// while an assistive technology is connected, so it costs nothing
    /// otherwise).
    fn push_a11y_tree(&mut self) {
        let lh = self.line_h() as f64;
        let first = (self.scroll_y as f64 / lh).floor() as usize;
        let last = (first + self.visible_lines() + 1).min(self.editor.buffer().len_lines());
        let texts: Vec<String> = (first..last)
            .map(|l| self.editor.buffer().line_text(l))
            .collect();
        let left = self.text_left() as f64;
        let w = self
            .gpu
            .as_ref()
            .map(|g| g.config.width as f64)
            .unwrap_or(0.0);
        let h = self.viewport_h() as f64;
        let lines: Vec<a11y::VisibleLine<'_>> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let line = first + i;
                let y = line as f64 * lh - self.scroll_y as f64;
                a11y::VisibleLine {
                    line,
                    text: t,
                    bounds: accesskit::Rect::new(left, y, w, y + lh),
                }
            })
            .collect();
        let clamp = |pos: usize| {
            let (l, c) = self.editor.buffer().char_to_line_col(pos);
            (l >= first && l < last).then_some((l, c))
        };
        let sel = self.editor.primary();
        let sel = clamp(sel.anchor).zip(clamp(sel.head));
        let update = a11y::tree(&lines, sel, (w, h));
        if let Some(a) = self.a11y.as_mut() {
            a.update_if_active(|| update);
        }
    }

    fn wait_gpu_idle(&self) {
        if let Some(g) = &self.gpu {
            let _ = g.device.poll(wgpu::PollType::wait_indefinitely());
        }
    }

    fn update_title(&self) {
        if let Some(g) = &self.gpu {
            let name = self.args.file.as_deref().unwrap_or("untitled");
            let state = if self.loading { " (loading…)" } else { "" };
            g.window
                .set_title(&format!("{name}{state} — Patina UI spike"));
        }
    }

    fn print_startup(&self) {
        let t = &self.timings;
        println!("startup_main_epoch_ns={}", t.main_epoch_ns);
        println!("startup_first_frame_epoch_ns={}", epoch_ns());
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        println!("startup_event_loop_ms={:.2}", ms(t.event_loop_ready));
        println!("startup_window_ms={:.2}", ms(t.window_created));
        println!("startup_gpu_ms={:.2}", ms(t.gpu_ready));
        println!("startup_fonts_joined_ms={:.2}", ms(t.fonts_ready));
        if let Some(f) = t.first_frame {
            println!("startup_first_frame_ms={:.2}", ms(f));
        }
        println!("present_mode={:?}", self.present_mode);
        if let Some(r) = rss_kib() {
            println!("rss_after_first_frame_kib={r}");
        }
    }

    fn finish_bench(&self, event_loop: &ActiveEventLoop) {
        fn stats(name: &str, v: &[f64]) {
            if v.is_empty() {
                return;
            }
            let mut s = v.to_vec();
            s.sort_by(|a, b| a.total_cmp(b));
            let pct = |p: f64| s[((s.len() as f64 - 1.0) * p).round() as usize];
            println!(
                "{name}: n={} p50={:.0}us p99={:.0}us max={:.0}us",
                s.len(),
                pct(0.5),
                pct(0.99),
                s[s.len() - 1]
            );
        }
        stats("type_cpu_to_present", &self.bench.present_us);
        stats("type_to_gpu_done", &self.bench.gpu_done_us);
        stats("scroll_frame_to_gpu_done", &self.bench.frame_us);
        println!("max_lines_shaped_in_one_frame={}", self.bench.max_shaped);
        println!("buffer_lines={}", self.editor.buffer().len_lines());
        if let Some(r) = rss_kib() {
            println!("rss_end_kib={r}");
        }
        event_loop.exit();
    }

    /// Drives bench modes, one synthetic step per frame.
    fn bench_step(&mut self, event_loop: &ActiveEventLoop) {
        if self.loading {
            return;
        }
        if self.bench.remaining_type > 0 {
            self.bench.remaining_type -= 1;
            let t0 = Instant::now();
            // Alternate typing and deleting so the buffer stays stable.
            if self.bench.remaining_type.is_multiple_of(2) {
                self.editor.backspace();
            } else {
                self.editor.insert("x");
            }
            self.ensure_caret_visible();
            if let Some(_cpu) = self.render() {
                self.bench.present_us.push(t0.elapsed().as_secs_f64() * 1e6);
                self.wait_gpu_idle();
                self.bench
                    .gpu_done_us
                    .push(t0.elapsed().as_secs_f64() * 1e6);
            }
        } else if self.bench.remaining_scroll > 0 {
            self.bench.remaining_scroll -= 1;
            let t0 = Instant::now();
            // Jump a full page plus a bit each frame: worst case, every
            // visible line is new and must be shaped.
            let page = self.viewport_h() * 1.37;
            if self.scroll_y + page >= self.max_scroll() {
                self.scroll_y = 0.0;
            } else {
                self.scroll_by(page);
            }
            if self.render().is_some() {
                self.wait_gpu_idle();
                self.bench.frame_us.push(t0.elapsed().as_secs_f64() * 1e6);
            }
        } else {
            return self.finish_bench(event_loop);
        }
        if let Some(g) = &self.gpu {
            g.window.request_redraw();
        }
    }

    fn benchmarking(&self) -> bool {
        self.args.bench_type.is_some() || self.args.bench_scroll.is_some()
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Patina UI spike")
            .with_inner_size(LogicalSize::new(1000.0, 700.0));
        // AccessKit's adapter must be created before the window is shown.
        let window = Arc::new(
            event_loop
                .create_window(attrs.with_visible(false))
                .expect("create window"),
        );
        let t = Instant::now();
        self.a11y = Some(accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        ));
        trace("accesskit adapter", t);
        window.set_visible(true);
        window.set_ime_allowed(true);
        self.timings.window_created = self.timings.t_main.elapsed();

        let t = Instant::now();
        // Preferred path: the Vulkan device was created on a thread started
        // at main(), overlapping event-loop and window creation.
        let early = self.gpu_thread.take().and_then(|h| h.join().ok()).flatten();
        trace("gpu thread joined (wait)", t);
        let t = Instant::now();
        let (instance, surface, adapter, device, queue) = match early {
            Some(g) => {
                let surface = g
                    .instance
                    .create_surface(window.clone())
                    .expect("create surface");
                if g.adapter.is_surface_supported(&surface) {
                    (g.instance, surface, g.adapter, g.device, g.queue)
                } else {
                    drop(surface);
                    init_gpu_fallback(event_loop, &window)
                }
            }
            None => init_gpu_fallback(event_loop, &window),
        };
        trace("surface", t);
        if std::env::var_os("SPIKE_TRACE").is_some() {
            let i = adapter.get_info();
            eprintln!("  adapter: {} ({:?}, {})", i.name, i.backend, i.driver_info);
        }
        let _ = &instance;
        let t = Instant::now();
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);
        // Bench: avoid vsync so we measure our own work, not the display.
        // Interactive: Mailbox if available (low latency, no tearing).
        let wanted = if self.benchmarking() {
            [wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox]
        } else {
            [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Fifo]
        };
        self.present_mode = wanted
            .into_iter()
            .find(|m| caps.present_modes.contains(m))
            .unwrap_or(wgpu::PresentMode::Fifo);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: self.present_mode,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);
        let cache = Cache::new(&device);
        let viewport = Viewport::new(&device, &cache);
        let mut atlas = TextAtlas::new(&device, &queue, &cache, format);
        let text = TextRenderer::new(&mut atlas, &device, wgpu::MultisampleState::default(), None);
        let quads = QuadRenderer::new(&device, format);
        trace("configure+pipelines", t);
        self.timings.gpu_ready = self.timings.t_main.elapsed();

        // Font discovery ran on a thread in parallel with GPU init.
        let mut fs = self
            .fonts_thread
            .take()
            .expect("fonts thread")
            .join()
            .expect("font thread panicked");
        self.timings.fonts_ready = self.timings.t_main.elapsed();
        // Measure the monospace advance once.
        let mut probe = TextBuffer::new(&mut fs, Metrics::new(FONT_SIZE, LINE_HEIGHT));
        probe.set_text(
            "0000000000",
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        probe.shape_until_scroll(&mut fs, false);
        self.char_w = probe
            .layout_runs()
            .next()
            .map(|r| r.line_w / 10.0)
            .unwrap_or(8.0);
        self.fonts = Some(fs);

        self.gpu = Some(Gpu {
            surface,
            _instance: instance,
            device,
            queue,
            config,
            viewport,
            atlas,
            text,
            quads,
            swash: SwashCache::new(),
            window: window.clone(),
        });
        self.update_title();
        window.request_redraw();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Loaded(buf, took) => {
                self.editor = Editor::new(*buf);
                self.loading = false;
                self.load_time = Some(took);
                println!("load_ms={:.1}", took.as_secs_f64() * 1e3);
                if let Some(r) = rss_kib() {
                    println!("rss_after_load_kib={r}");
                }
                if self.benchmarking() {
                    // Start typing benches mid-file.
                    let mid = self.editor.buffer().len_lines() / 2;
                    let pos = self.editor.buffer().line_col_to_char(mid, 10);
                    self.editor.set_caret(pos);
                    self.ensure_caret_visible();
                }
            }
            UserEvent::LoadFailed(e) => {
                eprintln!("failed to open file: {e}");
                event_loop.exit();
            }
            UserEvent::A11y(ev) => match ev.window_event {
                accesskit_winit::WindowEvent::InitialTreeRequested => {
                    eprintln!("a11y: assistive technology connected, sending tree");
                    self.a11y_active = true;
                    self.push_a11y_tree();
                    return;
                }
                accesskit_winit::WindowEvent::ActionRequested(req) => {
                    eprintln!("a11y: action requested: {:?}", req.action);
                    return;
                }
                accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                    self.a11y_active = false;
                    return;
                }
            },
        }
        self.update_title();
        if let Some(g) = &self.gpu {
            g.window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let (Some(a), Some(g)) = (self.a11y.as_mut(), self.gpu.as_ref()) {
            a.process_event(&g.window, &event);
        }
        let mut redraw = false;
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(g) = &mut self.gpu {
                    g.config.width = size.width.max(1);
                    g.config.height = size.height.max(1);
                    g.surface.configure(&g.device, &g.config);
                }
                self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
                redraw = true;
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.lines = LineCache::default();
                redraw = true;
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            // While composing, the IME owns the keyboard.
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && self.preedit.is_none()
                    && !self.loading =>
            {
                redraw = self.handle_key(&event.logical_key, event.text.as_deref());
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Preedit(text, cursor) => {
                    self.preedit = (!text.is_empty()).then_some((text, cursor));
                    redraw = true;
                }
                Ime::Commit(text) => {
                    self.preedit = None;
                    self.editor.insert(&text);
                    self.ensure_caret_visible();
                    redraw = true;
                }
                Ime::Disabled => {
                    self.preedit = None;
                    redraw = true;
                }
                Ime::Enabled => {}
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 3.0 * self.line_h(),
                    MouseScrollDelta::PixelDelta(p) => -p.y as f32,
                };
                self.scroll_by(dy);
                redraw = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = position;
                if self.dragging && self.fonts.is_some() {
                    let pos = self.hit_test(position);
                    self.editor.extend_to(pos);
                    redraw = true;
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if state == ElementState::Pressed && self.fonts.is_some() && !self.loading {
                    let pos = self.hit_test(self.mouse);
                    if self.modifiers.shift_key() {
                        self.editor.extend_to(pos);
                    } else {
                        self.editor.set_caret(pos);
                    }
                    self.dragging = true;
                    redraw = true;
                } else {
                    self.dragging = false;
                }
            }
            WindowEvent::RedrawRequested => {
                if self.timings.first_frame.is_none() {
                    if self.render().is_some() {
                        self.wait_gpu_idle();
                        self.timings.first_frame = Some(self.timings.t_main.elapsed());
                        self.print_startup();
                        if self.args.exit_after_first_frame {
                            event_loop.exit();
                        }
                    }
                } else if self.benchmarking() {
                    self.bench_step(event_loop);
                    if self.loading {
                        self.render();
                    }
                } else {
                    self.render();
                }
                if self.benchmarking()
                    && !self.loading
                    && let Some(g) = &self.gpu
                {
                    g.window.request_redraw();
                }
            }
            _ => {}
        }
        if redraw && let Some(g) = &self.gpu {
            g.window.request_redraw();
        }
    }
}

fn main() {
    let t_main = Instant::now();
    let main_epoch_ns = epoch_ns();
    let args = parse_args();

    // System font discovery is the slowest part of startup; overlap it with
    // window + GPU creation.
    let gpu_thread = std::thread::spawn(init_gpu_early);
    let fonts_thread = std::thread::spawn(move || {
        let t = Instant::now();
        let fs = FontSystem::new();
        if std::env::var_os("SPIKE_TRACE").is_some() {
            eprintln!(
                "  fonts (thread): {:.1} ms, {} faces",
                t.elapsed().as_secs_f64() * 1e3,
                fs.db().len()
            );
        }
        fs
    });

    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .expect("event loop");
    let event_loop_ready = t_main.elapsed();
    let proxy = event_loop.create_proxy();

    let mut editor = Editor::new(Buffer::from_str(
        "Patina UI spike\n\nType, click, drag to select, scroll.\nPass a file path to open it.\n",
    ));
    let mut loading = false;
    if let Some(path) = args.file.clone() {
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let load = move || -> std::io::Result<Buffer> {
            // Encoding detection + streaming decode (patina-text M2).
            patina_text::io::load(std::path::Path::new(&path), &Default::default())
                .map(|f| f.decoded.buffer)
                .map_err(std::io::Error::other)
        };
        if size >= LARGE_FILE {
            // Large files load off the UI thread; the window shows meanwhile.
            loading = true;
            let proxy = proxy.clone();
            std::thread::spawn(move || {
                let t = Instant::now();
                let ev = match load() {
                    Ok(b) => UserEvent::Loaded(Box::new(b), t.elapsed()),
                    Err(e) => UserEvent::LoadFailed(e.to_string()),
                };
                let _ = proxy.send_event(ev);
            });
        } else {
            let t = Instant::now();
            match load() {
                Ok(b) => {
                    editor = Editor::new(b);
                    println!("load_ms={:.1}", t.elapsed().as_secs_f64() * 1e3);
                }
                Err(e) => {
                    eprintln!("failed to open file: {e}");
                    std::process::exit(1);
                }
            }
        }
    }
    let mut bench = Bench {
        remaining_type: args.bench_type.unwrap_or(0),
        remaining_scroll: args.bench_scroll.unwrap_or(0),
        ..Bench::default()
    };
    if bench.remaining_type % 2 == 1 {
        bench.remaining_type += 1; // keep insert/delete balanced
    }
    if args.bench_type.is_some() && !loading {
        let mid = editor.buffer().len_lines() / 2;
        let pos = editor.buffer().line_col_to_char(mid, 10);
        editor.set_caret(pos);
    }

    let mut app = App {
        args,
        proxy,
        a11y: None,
        a11y_active: false,
        gpu: None,
        fonts_thread: Some(fonts_thread),
        gpu_thread: Some(gpu_thread),
        fonts: None,
        lines: LineCache::default(),
        editor,
        loading,
        load_time: None,
        scroll_y: 0.0,
        char_w: 8.0,
        modifiers: ModifiersState::empty(),
        mouse: PhysicalPosition::new(0.0, 0.0),
        dragging: false,
        preedit: None,
        timings: Timings {
            t_main,
            main_epoch_ns,
            event_loop_ready,
            window_created: Duration::ZERO,
            gpu_ready: Duration::ZERO,
            fonts_ready: Duration::ZERO,
            first_frame: None,
        },
        bench,
        present_mode: wgpu::PresentMode::Fifo,
    };
    // Bench typing on a small file: put the caret mid-file before the first
    // frame so the first measured keystroke is representative.
    if app.args.bench_type.is_some() && !app.loading {
        app.ensure_caret_visible();
    }
    event_loop.run_app(&mut app).expect("event loop");
}
