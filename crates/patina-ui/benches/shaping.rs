//! Shaping one editor line with the system monospace font: plain, and
//! with syntax colors (12 spans, two of them italic). Each iteration
//! shapes fresh text (a counter makes every line new), as when a line is
//! edited or scrolled into view. Needs system fonts, not a GPU.

use criterion::{Criterion, criterion_main};
use patina_ui::TextSpan;
use patina_ui::TextStyle;
use patina_ui::text::TextSystem;
use patina_ui::theme::{Color, FontRole};
use std::hint::black_box;

fn bench() {
    let mut c = Criterion::default().configure_from_args();
    let mut ts = TextSystem::new(glyphon::FontSystem::new());
    let style = TextStyle::new(FontRole::Mono, 14.0, 20.0);
    let base = "    let value = self.items.iter().map(|x| x * 2).sum::<u32>(); // n=";
    let spans: Vec<TextSpan> = [
        (4, 7),
        (8, 13),
        (16, 20),
        (21, 26),
        (27, 31),
        (34, 37),
        (38, 39),
        (40, 41),
        (43, 44),
        (47, 50),
        (53, 56),
        (63, 69),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(s, e))| TextSpan {
        start: s,
        end: e,
        color: Color::hex(0x6FCDB2 + i as u32 * 0x10),
        bold: false,
        italic: i == 11 || i == 3,
    })
    .collect();
    // Warm the font faces like the font thread does.
    ts.ensure_rich("warm up 0123", &style, &[]);
    let mut n = 0u64;
    c.bench_function("shape_plain", |b| {
        b.iter(|| {
            n += 1;
            let text = format!("{base}{n}");
            ts.ensure_rich(black_box(&text), &style, &[]);
            if n.is_multiple_of(256) {
                ts.begin_frame();
                ts.begin_frame();
                ts.end_frame();
            }
        })
    });
    c.bench_function("shape_colored", |b| {
        b.iter(|| {
            n += 1;
            let text = format!("{base}{n}");
            ts.ensure_rich(black_box(&text), &style, &spans);
            if n.is_multiple_of(256) {
                ts.begin_frame();
                ts.begin_frame();
                ts.end_frame();
            }
        })
    });
    c.final_summary();
}

criterion_main!(bench);
