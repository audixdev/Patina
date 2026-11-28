//! Benchmark mode for the event loop: synthetic input, one step per frame,
//! each timed from dispatch until the GPU has finished the frame. Used by
//! `patina --bench-type` / `--bench-scroll` (docs/perf.md).

use crate::event::Event;
use crate::ui::Ui;
use std::time::Duration;

/// Returns the next input event, or `None` when the benchmark is done.
pub type BenchStep = Box<dyn FnMut(&Ui) -> Option<Event>>;

pub struct Bench {
    /// Prefix of the printed result lines.
    pub name: String,
    pub step: BenchStep,
    pub(crate) cpu: Vec<f64>,
    pub(crate) gpu: Vec<f64>,
    pub(crate) max_shaped: usize,
    pub(crate) prefetched: usize,
}

impl Bench {
    pub fn new(name: impl Into<String>, step: BenchStep) -> Self {
        Self {
            name: name.into(),
            step,
            cpu: Vec::new(),
            gpu: Vec::new(),
            max_shaped: 0,
            prefetched: 0,
        }
    }

    pub(crate) fn record(
        &mut self,
        cpu: Duration,
        gpu: Duration,
        shaped: usize,
        prefetched: usize,
    ) {
        self.cpu.push(cpu.as_secs_f64() * 1e6);
        self.gpu.push(gpu.as_secs_f64() * 1e6);
        self.max_shaped = self.max_shaped.max(shaped);
        self.prefetched += prefetched;
    }

    /// `p50`, `p99` and max of microsecond samples.
    pub fn stats(v: &[f64]) -> Option<(f64, f64, f64)> {
        if v.is_empty() {
            return None;
        }
        let mut s = v.to_vec();
        s.sort_by(|a, b| a.total_cmp(b));
        let pct = |p: f64| s[((s.len() as f64 - 1.0) * p).round() as usize];
        Some((pct(0.5), pct(0.99), s[s.len() - 1]))
    }

    /// Prints `key=value`-style result lines to stdout.
    pub(crate) fn report(&self) {
        for (what, v) in [("cpu_to_present", &self.cpu), ("to_gpu_done", &self.gpu)] {
            if let Some((p50, p99, max)) = Self::stats(v) {
                println!(
                    "{}_{what}: n={} p50={p50:.0}us p99={p99:.0}us max={max:.0}us",
                    self.name,
                    v.len()
                );
            }
        }
        println!("max_lines_shaped_in_one_frame={}", self.max_shaped);
        println!("lines_shaped_ahead={}", self.prefetched);
        if let Some(kib) = rss_kib() {
            println!("rss_end_kib={kib}");
        }
    }
}

fn rss_kib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(Bench::stats(&v), Some((51.0, 99.0, 100.0)));
        assert_eq!(Bench::stats(&[]), None);
    }
}
