//! The winit event loop. Frames are drawn only when the tree is dirty
//! (input, animation, async messages); otherwise the loop sleeps in
//! `ControlFlow::Wait`, so an idle window costs no CPU.

use crate::bench::Bench;
use crate::event::{
    Event, ImeEvent, Key, KeyEvent, Modifiers, NamedKey, PointerButton, ScrollPhase,
};
use crate::geom::{Point, Size};
use crate::gpu::{BackendPref, FrameOutcome, Gpu, GpuInit, backend_name};
use crate::text::{FontInit, TextSystem};
use crate::ui::Ui;
use crate::widget::{Action, CursorIcon};
use patina_theme::Theme;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{
    ElementState, MouseButton, MouseScrollDelta, StartCause, TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, KeyCode, ModifiersState, NamedKey as WNamed, PhysicalKey};
use winit::window::{Window, WindowId};

/// Pixels scrolled per wheel notch (about three lines of body text).
const WHEEL_STEP: f32 = 54.0;

/// The application on top of the toolkit.
pub trait App: 'static {
    /// Messages sent from other threads through [`Proxy`].
    type Message: Send + 'static;

    /// Builds the initial widget tree (called before the window opens).
    fn build(&mut self, ui: &mut Ui, proxy: Proxy<Self::Message>);

    /// A widget emitted an action.
    fn action(&mut self, _ui: &mut Ui, _action: Action) {}

    /// A message arrived from [`Proxy::send`].
    fn message(&mut self, _ui: &mut Ui, _msg: Self::Message) {}

    /// Whether a [`Bench`] may start (e.g. its file has loaded).
    fn ready(&self, _ui: &Ui) -> bool {
        true
    }

    /// A key was pressed, before it reaches the focused widget. Return
    /// true to consume it (keybindings); commands for widgets go through
    /// [`Ui::post`].
    fn key(&mut self, _ui: &mut Ui, _key: &KeyEvent) -> bool {
        false
    }

    /// The user asked to close the window. Return false to keep it open
    /// (e.g. to ask about unsaved changes, then call [`Ui::request_exit`]).
    fn close_requested(&mut self, _ui: &mut Ui) -> bool {
        true
    }

    /// The window is closing (save state). Not called on a crash.
    fn exiting(&mut self, _ui: &mut Ui) {}
}

pub enum UserEvent<M> {
    A11y(accesskit_winit::Event),
    App(M),
}

impl<M> From<accesskit_winit::Event> for UserEvent<M> {
    fn from(e: accesskit_winit::Event) -> Self {
        UserEvent::A11y(e)
    }
}

/// Wakes the UI thread with a message (async results, file loads, …).
pub struct Proxy<M: 'static>(EventLoopProxy<UserEvent<M>>);

impl<M> Clone for Proxy<M> {
    fn clone(&self) -> Self {
        Proxy(self.0.clone())
    }
}

impl<M: Send + 'static> Proxy<M> {
    /// Returns false if the event loop has exited.
    pub fn send(&self, msg: M) -> bool {
        self.0.send_event(UserEvent::App(msg)).is_ok()
    }
}

/// Startup timings, measured from [`RunOptions::started`].
#[derive(Clone, Debug)]
pub struct FirstFrameReport {
    pub window_created: Duration,
    pub gpu_ready: Duration,
    pub fonts_ready: Duration,
    /// The first frame was presented and the GPU had finished it.
    pub first_frame: Duration,
    pub backend: &'static str,
    /// Whether `backend` should be remembered for the next start (false
    /// when `WGPU_BACKEND` forced it).
    pub remember_backend: bool,
    /// `backend` is the platform default, so nothing needs remembering.
    pub backend_is_default: bool,
    pub adapter: String,
    pub present_mode: String,
}

/// Called once after the first presented frame.
pub type FirstFrameHook = Box<dyn FnOnce(&FirstFrameReport)>;

pub struct RunOptions {
    pub title: String,
    /// The window's application id (Wayland `app_id`, X11 `WM_CLASS`).
    /// Desktop shells match it against the `.desktop` file's name or
    /// `StartupWMClass` to group windows with their launcher and icon.
    pub app_id: Option<String>,
    /// Initial inner size in logical pixels.
    pub size: (f64, f64),
    pub theme: Theme,
    pub gpu: GpuInit,
    /// Font discovery started early; spawned at window creation if `None`.
    pub fonts: Option<FontInit>,
    /// When `main()` started (for startup timings).
    pub started: Instant,
    /// Exit right after the first presented frame (startup benchmark).
    pub exit_after_first_frame: bool,
    /// Called once after the first presented frame.
    pub on_first_frame: Option<FirstFrameHook>,
    /// Present with vsync (Mailbox or Fifo). Off: Immediate if available.
    pub vsync: bool,
    /// Run a benchmark after the first frame, then exit.
    pub bench: Option<Bench>,
}

impl RunOptions {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            app_id: None,
            size: (1100.0, 720.0),
            theme: Theme::default(),
            gpu: GpuInit::deferred(),
            fonts: None,
            started: Instant::now(),
            exit_after_first_frame: false,
            on_first_frame: None,
            vsync: true,
            bench: None,
        }
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
fn with_app_id(
    attrs: winit::window::WindowAttributes,
    app_id: Option<&str>,
) -> winit::window::WindowAttributes {
    use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};
    let Some(id) = app_id else { return attrs };
    let attrs = WindowAttributesExtWayland::with_name(attrs, id, id);
    WindowAttributesExtX11::with_name(attrs, id, id)
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
)))]
fn with_app_id(
    attrs: winit::window::WindowAttributes,
    _app_id: Option<&str>,
) -> winit::window::WindowAttributes {
    attrs
}

/// Opens the window and runs until it is closed.
pub fn run<A: App>(mut app: A, opts: RunOptions) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent<A::Message>>::with_user_event()
        .build()
        .map_err(|e| format!("cannot create the event loop: {e}"))?;
    let event_loop_ready = opts.started.elapsed();
    tracing::debug!(
        ms = event_loop_ready.as_secs_f64() * 1e3,
        "event loop ready"
    );
    let proxy = event_loop.create_proxy();
    let mut ui = Ui::new(opts.theme.clone());
    ui.set_clipboard(Box::new(crate::clipboard::SystemClipboard::new()));
    app.build(&mut ui, Proxy(proxy.clone()));
    let mut opts = opts;
    let bench = opts.bench.take();
    let mut runner = Runner {
        app,
        ui,
        proxy,
        bench,
        opts: Some(opts),
        state: None,
        error: None,
    };
    event_loop
        .run_app(&mut runner)
        .map_err(|e| format!("event loop: {e}"))?;
    match runner.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct WindowState {
    // Field order: gpu (surface) drops before the window.
    gpu: Gpu,
    window: Arc<Window>,
    text: TextSystem,
    a11y: accesskit_winit::Adapter,
    a11y_active: bool,
    title: String,
    modifiers: ModifiersState,
    preedit_active: bool,
    cursor: CursorIcon,
    ime_allowed: bool,
    ime_area: Option<crate::geom::Rect>,
    pointer: Point,
    started: Instant,
    window_created: Duration,
    fonts_ready: Duration,
    exit_after_first_frame: bool,
    on_first_frame: Option<FirstFrameHook>,
    first_frame_done: bool,
}

struct Runner<A: App> {
    app: A,
    ui: Ui,
    bench: Option<Bench>,
    proxy: EventLoopProxy<UserEvent<A::Message>>,
    opts: Option<RunOptions>,
    state: Option<WindowState>,
    error: Option<String>,
}

impl<A: App> Runner<A> {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let opts = self.opts.take().ok_or("window already opened")?;
        let attrs = Window::default_attributes()
            .with_title(opts.title.clone())
            .with_inner_size(LogicalSize::new(opts.size.0, opts.size.1))
            .with_visible(false);
        let attrs = with_app_id(attrs, opts.app_id.as_deref());
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("cannot create a window: {e}"))?,
        );
        // AccessKit's adapter must exist before the window is shown.
        let a11y = accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        );
        window.set_visible(true);
        let window_created = opts.started.elapsed();
        let gpu = Gpu::new(opts.gpu, event_loop, &window, opts.started, opts.vsync)?;
        let text = TextSystem::new(opts.fonts.unwrap_or_else(FontInit::spawn).join());
        let fonts_ready = opts.started.elapsed();
        if let Some(mhz) = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .filter(|&m| m > 0)
        {
            self.ui
                .set_frame_interval(Duration::from_nanos(1_000_000_000_000 / mhz as u64));
        }
        let scale = window.scale_factor();
        let size = window.inner_size();
        self.ui.set_viewport(Size::new(
            (size.width as f64 / scale) as f32,
            (size.height as f64 / scale) as f32,
        ));
        window.request_redraw();
        self.state = Some(WindowState {
            gpu,
            window,
            text,
            a11y,
            a11y_active: false,
            title: opts.title,
            modifiers: ModifiersState::empty(),
            preedit_active: false,
            cursor: CursorIcon::Default,
            ime_allowed: false,
            ime_area: None,
            pointer: Point::ZERO,
            started: opts.started,
            window_created,
            fonts_ready,
            exit_after_first_frame: opts.exit_after_first_frame,
            on_first_frame: opts.on_first_frame,
            first_frame_done: false,
        });
        Ok(())
    }

    /// Routes one input event: keys go to the app's keybindings first.
    fn input(&mut self, ev: Event) {
        let Some(st) = self.state.as_mut() else {
            return;
        };
        route_input(&mut self.app, &mut self.ui, &mut st.text, ev);
    }

    /// After any input: hand actions to the app, sync cursor/IME, and ask
    /// for a frame only if something changed.
    fn after_input(&mut self, event_loop: &ActiveEventLoop) {
        let Some(st) = self.state.as_mut() else {
            return;
        };
        // Actions can trigger more actions (the app may mutate widgets).
        for _ in 0..16 {
            self.ui.flush_posted(&mut st.text);
            let actions = self.ui.take_actions();
            if actions.is_empty() {
                break;
            }
            for a in actions {
                self.app.action(&mut self.ui, a);
            }
        }
        if let Some(t) = self.ui.take_window_title() {
            st.window.set_title(&t);
            st.title = t;
        }
        if self.ui.exit_requested() {
            self.app.exiting(&mut self.ui);
            event_loop.exit();
            return;
        }
        let cursor = self.ui.cursor();
        if cursor != st.cursor {
            st.cursor = cursor;
            st.window.set_cursor(winit_cursor(cursor));
        }
        let allowed = self.ui.ime_allowed();
        if allowed != st.ime_allowed {
            st.ime_allowed = allowed;
            st.window.set_ime_allowed(allowed);
            if !allowed {
                st.preedit_active = false;
            }
        }
        if self.ui.needs_paint() {
            st.window.request_redraw();
        }
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let Some(st) = self.state.as_mut() else {
            return;
        };
        let scale = st.window.scale_factor() as f32;
        let t_frame = Instant::now();
        st.text.begin_frame();
        // Benchmark: inject the next input and time this frame.
        let mut bench_t0 = None;
        if st.first_frame_done
            && let Some(b) = self.bench.as_mut()
            && self.app.ready(&self.ui)
        {
            match (b.step)(&self.ui) {
                Some(ev) => {
                    bench_t0 = Some(Instant::now());
                    route_input(&mut self.app, &mut self.ui, &mut st.text, ev);
                    for a in self.ui.take_actions() {
                        self.app.action(&mut self.ui, a);
                    }
                    self.ui.flush_posted(&mut st.text);
                }
                None => {
                    b.report();
                    event_loop.exit();
                    return;
                }
            }
        }
        let scene = self.ui.paint(&mut st.text);
        let t_paint = t_frame.elapsed();
        let clear = self.ui.theme().colors.window_bg;
        let outcome = st.gpu.frame(&st.window, &scene, &mut st.text, scale, clear);
        tracing::trace!(
            paint_ms = t_paint.as_secs_f64() * 1e3,
            frame_ms = t_frame.elapsed().as_secs_f64() * 1e3,
            shaped = st.text.shaped_this_frame,
            quads = scene.quad_count(),
            texts = scene.text_count(),
            "frame"
        );
        st.text.end_frame();
        match outcome {
            FrameOutcome::Presented => {}
            FrameOutcome::Skipped { retry } => {
                if retry {
                    st.window.request_redraw();
                }
                return;
            }
        }
        if let Some(t0) = bench_t0
            && let Some(b) = self.bench.as_mut()
        {
            let cpu = t0.elapsed();
            st.gpu.wait_idle();
            b.record(
                cpu,
                t0.elapsed(),
                st.text.shaped_this_frame,
                st.text.prefetched_this_frame,
            );
            st.window.request_redraw();
        }
        // IME candidate window follows the caret.
        let area = self.ui.ime_area();
        if area != st.ime_area {
            st.ime_area = area;
            if let Some(r) = area {
                let s = scale as f64;
                st.window.set_ime_cursor_area(
                    PhysicalPosition::new(r.x as f64 * s, r.y as f64 * s),
                    PhysicalSize::new(r.w as f64 * s, r.h as f64 * s),
                );
            }
        }
        if st.a11y_active && self.ui.needs_a11y_update() {
            let ui = &mut self.ui;
            let title = st.title.clone();
            st.a11y
                .update_if_active(|| ui.accessibility(scale as f64, &title));
        }
        if !st.first_frame_done {
            st.first_frame_done = true;
            let t_idle = Instant::now();
            st.gpu.wait_idle();
            tracing::debug!(
                paint_ms = t_paint.as_secs_f64() * 1e3,
                cpu_frame_ms = (t_idle - t_frame).as_secs_f64() * 1e3,
                gpu_wait_ms = t_idle.elapsed().as_secs_f64() * 1e3,
                "first frame breakdown"
            );
            let report = FirstFrameReport {
                window_created: st.window_created,
                gpu_ready: st.gpu.ready_after,
                fonts_ready: st.fonts_ready,
                first_frame: st.started.elapsed(),
                backend: backend_name(st.gpu.backend),
                remember_backend: st.gpu.remember,
                backend_is_default: st.gpu.is_default,
                adapter: st.gpu.adapter_name.clone(),
                present_mode: format!("{:?}", st.gpu.present_mode),
            };
            tracing::info!(
                first_frame_ms = report.first_frame.as_secs_f64() * 1e3,
                backend = report.backend,
                "first frame presented"
            );
            if let Some(f) = st.on_first_frame.take() {
                f(&report);
            }
            if st.exit_after_first_frame {
                event_loop.exit();
            }
            if self.bench.is_some() {
                st.window.request_redraw();
            }
        }
    }
}

impl<A: App> ApplicationHandler<UserEvent<A::Message>> for Runner<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        if let Err(e) = self.open(event_loop) {
            tracing::error!("{e}");
            self.error = Some(e);
            event_loop.exit();
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause
            && let Some(st) = self.state.as_mut()
        {
            self.ui.tick(Instant::now(), &mut st.text);
            self.after_input(event_loop);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(match self.ui.next_wakeup() {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent<A::Message>) {
        match event {
            UserEvent::App(m) => self.app.message(&mut self.ui, m),
            UserEvent::A11y(ev) => {
                let Some(st) = self.state.as_mut() else {
                    return;
                };
                match ev.window_event {
                    accesskit_winit::WindowEvent::InitialTreeRequested => {
                        st.a11y_active = true;
                        let scale = st.window.scale_factor();
                        let ui = &mut self.ui;
                        let title = st.title.clone();
                        // Geometry must be current before the first tree.
                        ui.layout(&mut st.text);
                        st.a11y.update_if_active(|| ui.accessibility(scale, &title));
                    }
                    accesskit_winit::WindowEvent::ActionRequested(req) => {
                        self.ui.a11y_action(&req, &mut st.text);
                    }
                    accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                        st.a11y_active = false;
                    }
                }
            }
        }
        self.after_input(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(st) = self.state.as_mut() else {
            return;
        };
        st.a11y.process_event(&st.window, &event);
        tracing::trace!("window event {}", event_name(&event));
        let scale = st.window.scale_factor();
        let mods = modifiers(st.modifiers);
        let ev = match event {
            WindowEvent::CloseRequested => {
                if self.app.close_requested(&mut self.ui) {
                    self.app.exiting(&mut self.ui);
                    event_loop.exit();
                } else {
                    self.after_input(event_loop);
                }
                return;
            }
            WindowEvent::RedrawRequested => {
                self.redraw(event_loop);
                return;
            }
            WindowEvent::Resized(size) => {
                st.gpu.resize(size.width, size.height);
                self.ui.set_viewport(Size::new(
                    (size.width as f64 / scale) as f32,
                    (size.height as f64 / scale) as f32,
                ));
                None
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.ui.set_viewport(self.ui.viewport());
                None
            }
            WindowEvent::ModifiersChanged(m) => {
                st.modifiers = m.state();
                None
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !st.preedit_active =>
            {
                let key = convert_key(&event.logical_key);
                let text = event
                    .text
                    .as_ref()
                    .map(|t| t.to_string())
                    .filter(|_| !mods.ctrl && !mods.meta);
                Some(Event::Key(KeyEvent {
                    key,
                    text,
                    modifiers: mods,
                    repeat: event.repeat,
                    physical: us_char(event.physical_key),
                }))
            }
            WindowEvent::Ime(ime) => Some(Event::Ime(match ime {
                winit::event::Ime::Enabled => ImeEvent::Enabled,
                winit::event::Ime::Preedit(s, c) => {
                    st.preedit_active = !s.is_empty();
                    ImeEvent::Preedit(s, c)
                }
                winit::event::Ime::Commit(s) => {
                    st.preedit_active = false;
                    ImeEvent::Commit(s)
                }
                winit::event::Ime::Disabled => {
                    st.preedit_active = false;
                    ImeEvent::Disabled
                }
            })),
            WindowEvent::CursorMoved { position, .. } => {
                st.pointer = logical(position, scale);
                Some(Event::PointerMove {
                    pos: st.pointer,
                    modifiers: mods,
                })
            }
            WindowEvent::CursorLeft { .. } => {
                self.ui.pointer_left(&mut st.text);
                None
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pos = st.pointer;
                let button = convert_button(button);
                Some(match state {
                    ElementState::Pressed => Event::PointerDown {
                        pos,
                        button,
                        modifiers: mods,
                        clicks: 1,
                    },
                    ElementState::Released => Event::PointerUp {
                        pos,
                        button,
                        modifiers: mods,
                    },
                })
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let (dx, dy, phase) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        (-x * WHEEL_STEP, -y * WHEEL_STEP, ScrollPhase::Wheel)
                    }
                    MouseScrollDelta::PixelDelta(p) => {
                        let ph = match phase {
                            TouchPhase::Ended | TouchPhase::Cancelled => ScrollPhase::Ended,
                            _ => ScrollPhase::Moved,
                        };
                        ((-p.x / scale) as f32, (-p.y / scale) as f32, ph)
                    }
                };
                Some(Event::Wheel {
                    pos: st.pointer,
                    dx,
                    dy,
                    phase,
                    modifiers: mods,
                })
            }
            _ => None,
        };
        if let Some(ev) = ev {
            self.input(ev);
        }
        self.after_input(event_loop);
    }
}

/// Keys go to the app's keybindings first, then to the focused widget.
fn route_input<A: App>(app: &mut A, ui: &mut Ui, text: &mut TextSystem, ev: Event) {
    if let Event::Key(k) = &ev {
        ui.flush_posted(text);
        if app.key(ui, k) {
            ui.flush_posted(text);
            return;
        }
    }
    ui.dispatch(ev, text);
}

/// The character a physical key has on a US layout (for keybindings).
fn us_char(k: PhysicalKey) -> Option<char> {
    let PhysicalKey::Code(c) = k else {
        return None;
    };
    use KeyCode as K;
    Some(match c {
        K::KeyA => 'a',
        K::KeyB => 'b',
        K::KeyC => 'c',
        K::KeyD => 'd',
        K::KeyE => 'e',
        K::KeyF => 'f',
        K::KeyG => 'g',
        K::KeyH => 'h',
        K::KeyI => 'i',
        K::KeyJ => 'j',
        K::KeyK => 'k',
        K::KeyL => 'l',
        K::KeyM => 'm',
        K::KeyN => 'n',
        K::KeyO => 'o',
        K::KeyP => 'p',
        K::KeyQ => 'q',
        K::KeyR => 'r',
        K::KeyS => 's',
        K::KeyT => 't',
        K::KeyU => 'u',
        K::KeyV => 'v',
        K::KeyW => 'w',
        K::KeyX => 'x',
        K::KeyY => 'y',
        K::KeyZ => 'z',
        K::Digit0 | K::Numpad0 => '0',
        K::Digit1 | K::Numpad1 => '1',
        K::Digit2 | K::Numpad2 => '2',
        K::Digit3 | K::Numpad3 => '3',
        K::Digit4 | K::Numpad4 => '4',
        K::Digit5 | K::Numpad5 => '5',
        K::Digit6 | K::Numpad6 => '6',
        K::Digit7 | K::Numpad7 => '7',
        K::Digit8 | K::Numpad8 => '8',
        K::Digit9 | K::Numpad9 => '9',
        K::Backquote => '`',
        K::Minus | K::NumpadSubtract => '-',
        K::Equal => '=',
        K::BracketLeft => '[',
        K::BracketRight => ']',
        K::Backslash | K::IntlBackslash => '\\',
        K::Semicolon => ';',
        K::Quote => '\'',
        K::Comma | K::NumpadComma => ',',
        K::Period | K::NumpadDecimal => '.',
        K::Slash | K::NumpadDivide => '/',
        K::NumpadAdd => '+',
        K::NumpadMultiply => '*',
        _ => return None,
    })
}

fn logical(p: PhysicalPosition<f64>, scale: f64) -> Point {
    Point::new((p.x / scale) as f32, (p.y / scale) as f32)
}

fn modifiers(m: ModifiersState) -> Modifiers {
    Modifiers {
        shift: m.shift_key(),
        ctrl: m.control_key(),
        alt: m.alt_key(),
        meta: m.super_key(),
    }
}

fn convert_button(b: MouseButton) -> PointerButton {
    match b {
        MouseButton::Left => PointerButton::Primary,
        MouseButton::Right => PointerButton::Secondary,
        MouseButton::Middle => PointerButton::Middle,
        MouseButton::Back => PointerButton::Other(3),
        MouseButton::Forward => PointerButton::Other(4),
        MouseButton::Other(n) => PointerButton::Other(n),
    }
}

fn convert_key(k: &WKey) -> Key {
    let named = |n: NamedKey| Key::Named(n);
    match k {
        WKey::Named(n) => match n {
            WNamed::Enter => named(NamedKey::Enter),
            WNamed::Tab => named(NamedKey::Tab),
            WNamed::Escape => named(NamedKey::Escape),
            WNamed::Backspace => named(NamedKey::Backspace),
            WNamed::Delete => named(NamedKey::Delete),
            WNamed::Space => named(NamedKey::Space),
            WNamed::ArrowLeft => named(NamedKey::ArrowLeft),
            WNamed::ArrowRight => named(NamedKey::ArrowRight),
            WNamed::ArrowUp => named(NamedKey::ArrowUp),
            WNamed::ArrowDown => named(NamedKey::ArrowDown),
            WNamed::Home => named(NamedKey::Home),
            WNamed::End => named(NamedKey::End),
            WNamed::PageUp => named(NamedKey::PageUp),
            WNamed::PageDown => named(NamedKey::PageDown),
            WNamed::Insert => named(NamedKey::Insert),
            WNamed::F1 => named(NamedKey::F(1)),
            WNamed::F2 => named(NamedKey::F(2)),
            WNamed::F3 => named(NamedKey::F(3)),
            WNamed::F4 => named(NamedKey::F(4)),
            WNamed::F5 => named(NamedKey::F(5)),
            WNamed::F6 => named(NamedKey::F(6)),
            WNamed::F7 => named(NamedKey::F(7)),
            WNamed::F8 => named(NamedKey::F(8)),
            WNamed::F9 => named(NamedKey::F(9)),
            WNamed::F10 => named(NamedKey::F(10)),
            WNamed::F11 => named(NamedKey::F(11)),
            WNamed::F12 => named(NamedKey::F(12)),
            _ => Key::Unidentified,
        },
        WKey::Character(c) => Key::Character(c.to_string()),
        _ => Key::Unidentified,
    }
}

fn winit_cursor(c: CursorIcon) -> winit::window::CursorIcon {
    use winit::window::CursorIcon as W;
    match c {
        CursorIcon::Default => W::Default,
        CursorIcon::Pointer => W::Pointer,
        CursorIcon::Text => W::Text,
        CursorIcon::ResizeHorizontal => W::EwResize,
        CursorIcon::ResizeVertical => W::NsResize,
        CursorIcon::NotAllowed => W::NotAllowed,
    }
}

/// Reads a remembered backend preference ("vulkan" / "gl") from `path`.
pub fn read_backend_pref(path: &std::path::Path) -> BackendPref {
    std::fs::read_to_string(path)
        .map(|s| BackendPref::from_name(&s))
        .unwrap_or_default()
}

fn event_name(e: &WindowEvent) -> &'static str {
    match e {
        WindowEvent::RedrawRequested => "redraw",
        WindowEvent::CursorMoved { .. } => "cursor-moved",
        WindowEvent::Resized(_) => "resized",
        WindowEvent::Focused(_) => "focused",
        WindowEvent::Occluded(_) => "occluded",
        WindowEvent::ModifiersChanged(_) => "modifiers",
        WindowEvent::KeyboardInput { .. } => "key",
        WindowEvent::Ime(_) => "ime",
        WindowEvent::CursorEntered { .. } => "cursor-entered",
        WindowEvent::CursorLeft { .. } => "cursor-left",
        WindowEvent::MouseInput { .. } => "mouse",
        WindowEvent::MouseWheel { .. } => "wheel",
        WindowEvent::ScaleFactorChanged { .. } => "scale",
        _ => "other",
    }
}
