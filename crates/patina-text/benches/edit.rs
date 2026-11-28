//! Buffer-side cost of a keystroke on a 10k-line file, and loading large files.
//! The end-to-end keystroke-to-present number comes from the UI spike's
//! `--bench-type` mode; see docs/perf.md.

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use patina_text::{Buffer, Editor, Motion};
use std::hint::black_box;

fn sample_text(lines: usize) -> String {
    (0..lines)
        .map(|i| {
            format!(
                "    let value_{i} = compute(value_{}, \"str {i}\"); // comment\n",
                i / 2
            )
        })
        .collect()
}

fn bench_keystroke(c: &mut Criterion) {
    let text = sample_text(10_000);
    let fresh = || {
        let mut e = Editor::new(Buffer::from_str(&text));
        let mid = e.buffer.line_to_char(5_000) + 10;
        e.set_caret(mid);
        e
    };

    c.bench_function("insert_then_backspace_10k_lines", |b| {
        // Type and delete alternately so the line does not grow unboundedly.
        let mut ed = fresh();
        b.iter(|| {
            ed.insert(black_box("x"));
            ed.backspace();
        })
    });
    c.bench_function("backspace_10k_lines", |b| {
        b.iter_batched(
            fresh,
            |mut e| {
                e.backspace();
                e // returned so the drop is not timed
            },
            BatchSize::LargeInput,
        )
    });
    let mut ed = fresh();
    let mid = ed.selection.head;
    c.bench_function("caret_down_10k_lines", |b| {
        b.iter(|| {
            ed.move_caret(Motion::Down, false);
            if ed.caret_line_col().0 > 9_000 {
                ed.set_caret(mid);
            }
        })
    });
    c.bench_function("visible_lines_60_10k_lines", |b| {
        b.iter(|| {
            for l in 5_000..5_060 {
                black_box(ed.buffer.line_text(l));
            }
        })
    });
}

fn bench_load(c: &mut Criterion) {
    let text = sample_text(150_000); // ~10 MB
    let mut g = c.benchmark_group("load");
    g.sample_size(10);
    g.bench_function("from_reader_10mb", |b| {
        b.iter(|| Buffer::from_reader(black_box(text.as_bytes())).unwrap())
    });
    g.finish();
}

criterion_group!(benches, bench_keystroke, bench_load);
criterion_main!(benches);
