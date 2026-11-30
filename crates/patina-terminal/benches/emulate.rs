//! The terminal's per-frame and per-byte costs, without a GPU or a shell:
//! parsing colored output (the I/O thread) and turning a full screen into
//! text runs (the UI thread, before shaping). `docs/perf.md` "M9".

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use patina_terminal::alacritty_terminal::event::VoidListener;
use patina_terminal::alacritty_terminal::term::{Config, Term};
use patina_terminal::alacritty_terminal::vte::ansi::Processor;
use patina_terminal::{GridSize, bench_build_rows};
use patina_theme::Theme;
use std::hint::black_box;

fn colored(lines: usize) -> Vec<u8> {
    let mut s = String::new();
    for i in 0..lines {
        let c = 31 + i % 7;
        s.push_str(&format!(
            "\x1b[1;{c}m{i:>6}\x1b[0m  \x1b[34msrc/module_{}/file_{i}.rs\x1b[0m:{}:{}  \x1b[2mwarning: unused variable `value_{i}`\x1b[0m \x1b[48;5;{}m  \x1b[0m done\r\n",
            i % 13,
            i % 997 + 1,
            i % 80 + 1,
            16 + i % 216
        ));
    }
    s.into_bytes()
}

fn term(cols: u16, rows: u16) -> Term<VoidListener> {
    let size = GridSize {
        cols,
        rows,
        cell_w: 8,
        cell_h: 18,
    };
    Term::new(Config::default(), &size, VoidListener)
}

fn bench(c: &mut Criterion) {
    let data = colored(10_000);
    let mut g = c.benchmark_group("terminal");
    g.throughput(Throughput::Bytes(data.len() as u64));
    g.bench_function("parse_10k_colored_lines", |b| {
        b.iter(|| {
            let mut t = term(200, 50);
            let mut p: Processor = Processor::new();
            p.advance(&mut t, black_box(&data));
            t
        })
    });
    g.finish();

    let palette = Theme::verdigris_dark().terminal;
    let mut t = term(200, 50);
    let mut p: Processor = Processor::new();
    p.advance(&mut t, &data);
    c.bench_function("terminal/build_rows_200x50", |b| {
        b.iter(|| bench_build_rows(black_box(&t), &palette))
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
