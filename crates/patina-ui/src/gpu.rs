//! GPU bring-up (see `docs/perf.md`, "Startup", and decision D5 in
//! `docs/roadmap.md`).
//!
//! - Never let wgpu initialise all backends (~720 ms on the reference
//!   machine): exactly one backend at a time, the other only as a fallback.
//! - **Linux default: GL first** (81 ms to first frame on machine A versus
//!   198 ms for Vulkan, whose loader alone takes ~130 ms). GL needs the
//!   display handle, so it is created right after the window. Vulkan is the
//!   fallback.
//! - Elsewhere (and when asked for), Vulkan is created on a thread started
//!   from `main()`, overlapping event-loop and window creation.
//! - If the default backend fails, the one that worked is remembered by the
//!   app ([`BackendPref`]), so the failed attempt is not repeated on every
//!   start.

use crate::render::Renderer;
use crate::scene::Scene;
use crate::text::TextSystem;
use patina_theme::Color;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

/// Which backend to try first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackendPref {
    /// The platform default (GL on Linux, Vulkan elsewhere).
    #[default]
    Auto,
    Gl,
    Vulkan,
}

impl BackendPref {
    /// Parses a remembered backend name ("vulkan", "gl").
    pub fn from_name(s: &str) -> Self {
        match s.trim() {
            "gl" => BackendPref::Gl,
            "vulkan" => BackendPref::Vulkan,
            _ => BackendPref::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Gl,
    Vulkan,
}

/// The backend tried first when nothing is remembered or forced.
fn platform_default() -> Kind {
    if cfg!(target_os = "linux") {
        Kind::Gl
    } else {
        Kind::Vulkan
    }
}

/// Name of a backend as stored by the app (`"vulkan"`, `"gl"`, …).
pub fn backend_name(b: wgpu::Backend) -> &'static str {
    match b {
        wgpu::Backend::Vulkan => "vulkan",
        wgpu::Backend::Gl => "gl",
        wgpu::Backend::Metal => "metal",
        wgpu::Backend::Dx12 => "dx12",
        _ => "other",
    }
}

struct EarlyGpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// GPU initialisation started early; finished once the window exists.
pub struct GpuInit {
    first: Kind,
    early: Option<JoinHandle<Option<EarlyGpu>>>,
    /// `WGPU_BACKEND` chose the backend: do not remember the result.
    forced: bool,
}

fn env_backends() -> Option<wgpu::Backends> {
    std::env::var("WGPU_BACKEND")
        .ok()
        .map(|_| wgpu::InstanceDescriptor::new_without_display_handle_from_env().backends)
}

impl GpuInit {
    /// Picks the first backend and, if it is Vulkan, starts it on a thread.
    /// Call this first thing in `main()`.
    pub fn spawn(pref: BackendPref) -> Self {
        let forced = env_backends();
        let first = match (forced, pref) {
            (Some(b), _)
                if b.contains(wgpu::Backends::GL) && !b.contains(wgpu::Backends::VULKAN) =>
            {
                Kind::Gl
            }
            (Some(b), _)
                if b.contains(wgpu::Backends::VULKAN) && !b.contains(wgpu::Backends::GL) =>
            {
                Kind::Vulkan
            }
            (_, BackendPref::Gl) => Kind::Gl,
            (_, BackendPref::Vulkan) => Kind::Vulkan,
            (_, BackendPref::Auto) => platform_default(),
        };
        let early = (first == Kind::Vulkan)
            .then(|| {
                std::thread::Builder::new()
                    .name("patina-gpu-init".into())
                    .spawn(init_vulkan)
                    .ok()
            })
            .flatten();
        Self {
            first,
            early,
            forced: forced.is_some(),
        }
    }

    /// The platform default, without an early thread.
    pub fn deferred() -> Self {
        Self {
            first: platform_default(),
            early: None,
            forced: false,
        }
    }
}

fn init_vulkan() -> Option<EarlyGpu> {
    let t = Instant::now();
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(desc);
    let t_instance = t.elapsed();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    let t_adapter = t.elapsed();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    tracing::debug!(
        instance_ms = t_instance.as_secs_f64() * 1e3,
        adapter_ms = t_adapter.as_secs_f64() * 1e3,
        device_ms = t.elapsed().as_secs_f64() * 1e3,
        "vulkan initialised"
    );
    Some(EarlyGpu {
        instance,
        adapter,
        device,
        queue,
    })
}

/// Finishes Vulkan bring-up for `window` (from the early thread or now).
fn vulkan_parts(early: Option<EarlyGpu>, window: &Arc<Window>) -> Result<Parts, String> {
    let g = early.ok_or("no Vulkan device")?;
    let surface = g
        .instance
        .create_surface(window.clone())
        .map_err(|e| format!("create Vulkan surface: {e}"))?;
    if !g.adapter.is_surface_supported(&surface) {
        return Err("Vulkan adapter cannot present to this window".into());
    }
    Ok((g.instance, surface, g.adapter, g.device, g.queue))
}

type Parts = (
    wgpu::Instance,
    wgpu::Surface<'static>,
    wgpu::Adapter,
    wgpu::Device,
    wgpu::Queue,
);

fn init_gl(event_loop: &ActiveEventLoop, window: &Arc<Window>) -> Result<Parts, String> {
    let mut desc = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
        event_loop.owned_display_handle(),
    ));
    desc.backends = wgpu::Backends::GL;
    let instance = wgpu::Instance::new(desc);
    let surface = instance
        .create_surface(window.clone())
        .map_err(|e| format!("create GL surface: {e}"))?;
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(&surface),
        ..Default::default()
    }))
    .map_err(|e| format!("no GL adapter: {e}"))?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(|e| format!("GL device: {e}"))?;
    Ok((instance, surface, adapter, device, queue))
}

/// A configured surface plus the renderer.
pub(crate) struct Gpu {
    // Field order: the surface must drop before the window it refers to.
    surface: wgpu::Surface<'static>,
    _instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    pub backend: wgpu::Backend,
    pub adapter_name: String,
    pub present_mode: wgpu::PresentMode,
    pub ready_after: Duration,
    /// False when the backend was forced by the environment.
    pub remember: bool,
    /// The backend in use is the platform default (nothing to remember).
    pub is_default: bool,
}

pub(crate) enum FrameOutcome {
    Presented,
    /// Surface lost/outdated/occluded: try again on the next redraw.
    Skipped {
        retry: bool,
    },
}

impl Gpu {
    pub fn new(
        init: GpuInit,
        event_loop: &ActiveEventLoop,
        window: &Arc<Window>,
        started: Instant,
        vsync: bool,
    ) -> Result<Self, String> {
        let remember = !init.forced;
        let parts = match init.first {
            Kind::Vulkan => {
                let early = init.early.and_then(|h| h.join().ok()).flatten();
                vulkan_parts(early, window).or_else(|e| {
                    tracing::info!("{e}; falling back to GL");
                    init_gl(event_loop, window)
                })
            }
            Kind::Gl => init_gl(event_loop, window).or_else(|e| {
                tracing::info!("{e}; falling back to Vulkan");
                vulkan_parts(init_vulkan(), window)
            }),
        }?;
        let (instance, surface, adapter, device, queue) = parts;
        let info = adapter.get_info();
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or("surface reports no formats")?;
        // Frames are only drawn on demand, so Mailbox gives the lowest
        // latency without tearing; animations are paced by timers.
        // Benchmarks turn vsync off to measure our own work.
        let wanted: &[wgpu::PresentMode] = if vsync {
            &[wgpu::PresentMode::Mailbox, wgpu::PresentMode::Fifo]
        } else {
            &[
                wgpu::PresentMode::Immediate,
                wgpu::PresentMode::Mailbox,
                wgpu::PresentMode::Fifo,
            ]
        };
        let present_mode = wanted
            .iter()
            .copied()
            .find(|m| caps.present_modes.contains(m))
            .unwrap_or(wgpu::PresentMode::Fifo);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            alpha_mode: caps
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);
        let renderer = Renderer::new(&device, &queue, format);
        tracing::info!(
            backend = backend_name(info.backend),
            adapter = %info.name,
            driver = %info.driver_info,
            ?format,
            ?present_mode,
            "GPU ready"
        );
        Ok(Self {
            surface,
            _instance: instance,
            device,
            queue,
            config,
            renderer,
            backend: info.backend,
            adapter_name: info.name,
            present_mode,
            ready_after: started.elapsed(),
            remember,
            is_default: match platform_default() {
                Kind::Gl => info.backend == wgpu::Backend::Gl,
                Kind::Vulkan => info.backend == wgpu::Backend::Vulkan,
            },
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let (w, h) = (width.max(1), height.max(1));
        if (w, h) != self.size() {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub fn frame(
        &mut self,
        window: &Window,
        scene: &Scene,
        text: &mut TextSystem,
        scale: f32,
        clear: Color,
    ) -> FrameOutcome {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                self.surface.configure(&self.device, &self.config);
                f
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return FrameOutcome::Skipped { retry: true };
            }
            other => {
                tracing::debug!("no surface texture this frame: {other:?}");
                return FrameOutcome::Skipped { retry: false };
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        self.renderer.render(
            &self.device,
            &self.queue,
            &mut enc,
            &view,
            self.size(),
            scale,
            scene,
            text,
            clear,
        );
        self.queue.submit(Some(enc.finish()));
        window.pre_present_notify();
        self.queue.present(frame);
        self.renderer.trim();
        FrameOutcome::Presented
    }

    /// Blocks until the GPU has finished all submitted work.
    pub fn wait_idle(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }
}
