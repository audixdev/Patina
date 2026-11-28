//! Minimal GPUI window for the ADR 0001 comparison (startup time, binary size,
//! build time). Prints the time from process start to first frame request.
use gpui::{
    div, prelude::*, px, rgb, size, App, Application, Bounds, Context, SharedString, Window,
    WindowBounds, WindowOptions,
};
use std::time::Instant;

struct Hello {
    text: SharedString,
}

impl Render for Hello {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .bg(rgb(0x1d1f21))
            .text_color(rgb(0xe0dccc))
            .text_xl()
            .child(self.text.clone())
    }
}

fn main() {
    let t0 = Instant::now();
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(800.), px(600.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Hello { text: "Patina GPUI spike".into() }),
        )
        .unwrap();
        eprintln!("window opened after {:?}", t0.elapsed());
        if std::env::var_os("SPIKE_EXIT").is_some() {
            cx.quit();
        }
    });
}
