//! In-buffer find: all matches and the next match, in a 10k-line file and
//! a 100 MB file (generated Rust-like lines of ~50 bytes, as in
//! `docs/perf.md`).
//!
//! `cargo bench -p patina-text --bench find`

use criterion::{Criterion, criterion_group, criterion_main};
use patina_text::Buffer;
use patina_text::find::{FindQuery, MATCH_LIMIT, find_all, find_next};
use std::hint::black_box;

fn text(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 52);
    for i in 0..lines {
        s.push_str(&format!(
            "    let value_{i} = compute(input[{}], {});\n",
            i % 97,
            i % 13
        ));
    }
    s
}

fn bench(c: &mut Criterion) {
    for (name, lines) in [("10k", 10_000usize), ("100MB", 2_000_000)] {
        let buf = Buffer::from_str(&text(lines));
        let mut g = c.benchmark_group(format!("find_{name}"));
        if lines > 100_000 {
            g.sample_size(10);
        }
        let cases = [
            ("absent", FindQuery::literal("needle"), true),
            ("common_capped", FindQuery::literal("compute"), true),
            (
                "regex",
                FindQuery {
                    pattern: r"input\[9\d\]".into(),
                    regex: true,
                    ..Default::default()
                },
                true,
            ),
        ];
        for (case, q, _) in cases {
            let re = q.build().unwrap();
            g.bench_function(format!("find_all/{case}"), |b| {
                b.iter(|| black_box(find_all(&buf, &q, &re, MATCH_LIMIT)))
            });
        }
        let q = FindQuery::literal("value_1999");
        let re = q.build().unwrap();
        g.bench_function("find_next/near", |b| {
            b.iter(|| black_box(find_next(&buf, &q, &re, 0, true)))
        });
        g.finish();
    }
}

criterion_group!(benches, bench);
criterion_main!(benches);
