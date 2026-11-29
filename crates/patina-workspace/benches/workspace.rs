//! Quick Open matching over 100k synthetic paths, and (if
//! `PATINA_BENCH_TREE` names a folder) walking and searching a real tree.
//!
//! `cargo bench -p patina-workspace`

use criterion::{Criterion, criterion_group, criterion_main};
use patina_workspace::files::{WalkOptions, list_files};
use patina_workspace::quick_open::{PathIndex, PathSearch};
use std::hint::black_box;
use std::sync::atomic::AtomicBool;

/// 100k paths shaped like a large repository: 3–6 folders deep, mixed
/// names and extensions (deterministic).
fn synthetic(n: usize) -> Vec<String> {
    let words = [
        "src",
        "lib",
        "components",
        "utils",
        "core",
        "editor",
        "widgets",
        "test",
        "fixtures",
        "render",
        "text",
        "layout",
        "theme",
        "workspace",
        "search",
        "server",
        "client",
        "api",
        "model",
        "view",
        "controller",
        "parser",
        "lexer",
        "index",
        "config",
        "docs",
    ];
    let exts = [
        "rs", "ts", "js", "json", "md", "toml", "css", "html", "py", "go",
    ];
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    (0..n)
        .map(|i| {
            let depth = 3 + (next() % 4) as usize;
            let mut p: Vec<String> = (0..depth)
                .map(|_| words[(next() % words.len() as u64) as usize].to_owned())
                .collect();
            let stem = words[(next() % words.len() as u64) as usize];
            let ext = exts[(next() % exts.len() as u64) as usize];
            p.push(format!("{stem}_{i}.{ext}"));
            p.join("/")
        })
        .collect()
}

fn quick_open(c: &mut Criterion) {
    let index = PathIndex::new(synthetic(100_000));
    let mut g = c.benchmark_group("quick_open_100k");
    for q in ["e", "edr", "editor", "srcwidgetsview", "zzzq"] {
        g.bench_function(format!("fresh/{q}"), |b| {
            b.iter(|| {
                let mut s = PathSearch::default();
                black_box(s.search(&index, black_box(q), 200))
            })
        });
    }
    // Typing "editorview" one char at a time (narrowing): the whole
    // sequence per iteration.
    g.bench_function("typing/editorview", |b| {
        b.iter(|| {
            let mut s = PathSearch::default();
            let q = "editorview";
            for n in 1..=q.len() {
                black_box(s.search(&index, &q[..n], 200));
            }
        })
    });
    g.finish();
}

fn real_tree(c: &mut Criterion) {
    let Some(root) = std::env::var_os("PATINA_BENCH_TREE") else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    let cancel = AtomicBool::new(false);
    let mut g = c.benchmark_group("tree");
    g.sample_size(10);
    g.bench_function("list_files", |b| {
        b.iter(|| black_box(list_files(&root, &WalkOptions::default(), &cancel)))
    });
    let q = patina_workspace::search::SearchQuery {
        find: patina_text::find::FindQuery::literal("fn main"),
        ..Default::default()
    };
    g.bench_function("search/fn main", |b| {
        b.iter(|| {
            patina_workspace::search::search(&root, &q, &cancel, &|f| {
                black_box(f);
            })
        })
    });
    g.finish();
}

criterion_group!(benches, quick_open, real_tree);
criterion_main!(benches);
