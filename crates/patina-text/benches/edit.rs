//! Text-model costs behind the keystroke budget: single and multicursor
//! edits, undo, motions, and loading files. The end-to-end keystroke number
//! comes from the UI (see docs/perf.md).

use criterion::{BatchSize, BenchmarkId, Criterion, criterion_group, criterion_main};
use patina_text::{Buffer, Editor, Motion, Selection, Selections, io};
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

/// An editor over `lines` lines with `carets` carets spread evenly, at
/// column 10 of their lines.
fn editor(text: &str, carets: usize) -> Editor {
    let mut e = Editor::new(Buffer::from_str(text));
    let lines = e.buffer().len_lines() - 1;
    let step = (lines / carets).max(1);
    let sels: Vec<Selection> = (0..carets)
        .map(|i| Selection::caret(e.buffer().line_col_to_char(i * step, 10)))
        .collect();
    e.set_selections(Selections::new(sels, 0));
    e
}

fn bench_keystroke(c: &mut Criterion) {
    let text = sample_text(10_000);
    let fresh = || {
        let mut e = Editor::new(Buffer::from_str(&text));
        let mid = e.buffer().line_to_char(5_000) + 10;
        e.set_caret(mid);
        e
    };

    c.bench_function("insert_then_backspace_10k_lines", |b| {
        // Type and delete alternately so the line does not grow unboundedly.
        // Each pair is one typing group in the undo tree.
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
    let mid = ed.primary().head;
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
                black_box(ed.buffer().line_text(l));
            }
        })
    });
}

fn bench_multicursor(c: &mut Criterion) {
    let text = sample_text(20_000);
    let mut g = c.benchmark_group("multicursor_insert_20k_lines");
    for carets in [1usize, 100, 10_000] {
        g.bench_with_input(BenchmarkId::from_parameter(carets), &carets, |b, &n| {
            b.iter_batched(
                || editor(&text, n),
                |mut e| {
                    e.insert("x");
                    e
                },
                BatchSize::LargeInput,
            )
        });
    }
    g.finish();

    let mut g = c.benchmark_group("multicursor_undo_20k_lines");
    for carets in [1usize, 100, 10_000] {
        g.bench_with_input(BenchmarkId::from_parameter(carets), &carets, |b, &n| {
            b.iter_batched(
                || {
                    let mut e = editor(&text, n);
                    e.insert("x");
                    e
                },
                |mut e| {
                    e.undo();
                    e
                },
                BatchSize::LargeInput,
            )
        });
    }
    g.finish();

    let mut g = c.benchmark_group("multicursor_move_word_20k_lines");
    for carets in [100usize, 10_000] {
        g.bench_with_input(BenchmarkId::from_parameter(carets), &carets, |b, &n| {
            b.iter_batched(
                || editor(&text, n),
                |mut e| {
                    e.move_caret(Motion::WordRight, false);
                    e
                },
                BatchSize::LargeInput,
            )
        });
    }
    g.finish();
}

fn bench_load(c: &mut Criterion) {
    let text = sample_text(150_000); // ~10 MB
    let mut g = c.benchmark_group("load");
    g.sample_size(10);
    g.bench_function("from_reader_10mb", |b| {
        b.iter(|| Buffer::from_reader(black_box(text.as_bytes())).unwrap())
    });
    // Full path used for opening files: sniffing, decoding, line endings.
    g.bench_function("io_decode_utf8_10mb", |b| {
        b.iter(|| {
            let mut r = black_box(text.as_bytes());
            io::decode(&mut r).unwrap()
        })
    });
    let accented = text.replace("str", "stré");
    let (latin1, _, _) = encoding_rs::WINDOWS_1252.encode(&accented);
    g.bench_function("io_decode_windows1252_10mb", |b| {
        b.iter(|| {
            let mut r = black_box(&latin1[..]);
            io::decode(&mut r).unwrap()
        })
    });
    g.finish();
}

criterion_group!(benches, bench_keystroke, bench_multicursor, bench_load);
criterion_main!(benches);
