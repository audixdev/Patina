//! Patina's UI toolkit: GPU bring-up, renderer, widget tree, layout, input
//! routing, focus and accessibility (ADR 0001). Knows nothing about editing.
//! Milestone M3 in `docs/roadmap.md`; the architecture is in ADR 0003.
//!
//! - [`Ui`]: the retained widget tree (layout with taffy, events, focus,
//!   invalidation, painting into a [`Scene`]). GPU-free and unit-tested.
//! - [`run`]: opens a window and drives a [`Ui`] with winit + wgpu.
//! - [`widgets`]: label, button, text input, scroll view, virtualised list.

mod a11y;
pub mod bench;
pub mod clipboard;
pub mod event;
pub mod geom;
mod gpu;
pub mod icons;
mod render;
mod run;
pub mod scene;
mod scroll;
pub mod text;
mod ui;
mod widget;
pub mod widgets;

pub use a11y::virtual_item as a11y_virtual_item;
pub use accesskit;
pub use bench::{Bench, BenchStep};
pub use clipboard::{Clipboard, ClipboardKind, MemoryClipboard, SystemClipboard};
pub use gpu::{BackendPref, GpuInit};
pub use icons::Icon;
pub use patina_theme as theme;
pub use render::{QuadInstance, build_instances};
pub use run::{App, FirstFrameReport, Proxy, RunOptions, read_backend_pref, run};
pub use scene::Scene;
pub use scroll::Scroller;
pub use taffy;
pub use text::{FontInit, MonoMeasure, TextMeasure, TextSpan, TextStyle};
pub use ui::Ui;
pub use widget::{
    A11yCx, Action, ActionKind, CursorIcon, EventCx, LayoutInfo, MeasureCx, PaintCx, Widget,
    WidgetId, WidgetState,
};
