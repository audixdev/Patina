//! Syntax costs on a ~10k-line Rust file (Patina's own sources, repeated):
//!
//! - `keystroke_ui`: what the UI thread pays per keystroke: apply the edit
//!   to the trees, then query highlights for one screen (60 lines) around
//!   the caret.
//! - `screen_query`: highlights for 60 lines with an unchanged tree (a
//!   scroll to a new page).
//! - `reparse`: the worker's incremental reparse after one keystroke,
//!   edit to adopted trees (off the UI thread).
//! - `full_parse`: parsing the whole file from scratch (opening it).

use criterion::{Criterion, criterion_group, criterion_main};
use patina_syntax::{Notify, Syntax, languages};
use patina_text::Buffer;
use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

fn source() -> String {
    let parts = [
        include_str!("../../patina-workbench/src/shell.rs"),
        include_str!("../../patina-editor/src/view.rs"),
        include_str!("../../patina-ui/src/ui.rs"),
    ];
    let mut s = String::new();
    while s.lines().count() < 10_000 {
        for p in parts {
            s.push_str(p);
        }
    }
    s
}

fn noop() -> Notify {
    Arc::new(|| {})
}

fn bench(c: &mut Criterion) {
    let text = source();
    let lang = languages::detect(Some(Path::new("big.rs")), "", &[]);
    let wait = Duration::from_secs(30);
    let mut b = Buffer::from_str(&text);
    let mut s = Syntax::new(lang, b.rope(), noop()).unwrap();
    assert!(s.wait(wait));
    eprintln!(
        "{} lines, {} layers, first parse {:?}",
        b.len_lines(),
        s.layer_count(),
        s.last_parse()
    );
    let mid = b.len_lines() / 2;
    let caret = b.line_to_char(mid) + 8;

    c.bench_function("keystroke_ui", |bn| {
        let mut flip = false;
        bn.iter(|| {
            if flip {
                b.remove(caret..caret + 1);
            } else {
                b.insert(caret, "x");
            }
            flip = !flip;
            s.edit(b.take_text_edits(), b.rope());
            black_box(s.highlight_lines(b.rope(), mid - 30..mid + 30));
        });
    });
    assert!(s.wait(wait));

    c.bench_function("screen_query", |bn| {
        bn.iter(|| black_box(s.highlight_lines(b.rope(), mid - 30..mid + 30)));
    });

    c.bench_function("reparse", |bn| {
        let mut flip = false;
        bn.iter(|| {
            if flip {
                b.remove(caret..caret + 1);
            } else {
                b.insert(caret, "x");
            }
            flip = !flip;
            s.edit(b.take_text_edits(), b.rope());
            assert!(s.wait(wait));
        });
    });

    let mut g = c.benchmark_group("full_parse");
    g.sample_size(10);
    g.bench_function("10k_lines", |bn| {
        bn.iter(|| {
            let mut f = Syntax::new(lang, b.rope(), noop()).unwrap();
            assert!(f.wait(wait));
            black_box(f.layer_count())
        });
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
