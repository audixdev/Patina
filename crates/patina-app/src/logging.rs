//! Logging: `tracing` to stderr and to a local log file. Nothing leaves the
//! machine.
//!
//! The file is `<state>/logs/patina.log`. At startup the previous logs shift
//! to `patina.1.log` … `patina.{KEEP}.log`, and the oldest is dropped.

use std::fs::{self, File};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;
use tracing_subscriber::Layer as _;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Rotated log files kept besides the current one.
pub const KEEP: usize = 4;

/// Parses a filter like `info` or `warn,patina_ui=debug`.
pub fn parse_filter(s: &str) -> Result<Targets, String> {
    Targets::from_str(s).map_err(|e| format!("invalid log filter `{s}`: {e}"))
}

/// Shifts `patina.log` → `patina.1.log` → … and returns the new log path.
pub fn rotate(dir: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let name = |i: usize| {
        if i == 0 {
            dir.join("patina.log")
        } else {
            dir.join(format!("patina.{i}.log"))
        }
    };
    let _ = fs::remove_file(name(KEEP));
    for i in (0..KEEP).rev() {
        if name(i).exists() {
            fs::rename(name(i), name(i + 1))?;
        }
    }
    Ok(name(0))
}

/// Installs the global subscriber. If the log file cannot be created,
/// logging continues on stderr only and the returned path is `None`.
pub fn init(filter: Targets, log_dir: &Path) -> Option<PathBuf> {
    let file = rotate(log_dir)
        .and_then(|p| File::create(&p).map(|f| (p, f)))
        .map_err(|e| eprintln!("patina: cannot open log file in {}: {e}", log_dir.display()))
        .ok();
    let stderr = tracing_subscriber::fmt::layer()
        .with_writer(io::stderr)
        .with_ansi(io::stderr().is_terminal())
        .with_target(true)
        .compact();
    let (path, file_layer) = match file {
        Some((p, f)) => (
            Some(p),
            Some(
                tracing_subscriber::fmt::layer()
                    .with_writer(Mutex::new(f))
                    .with_ansi(false),
            ),
        ),
        None => (None, None),
    };
    tracing_subscriber::registry()
        .with(stderr.with_filter(filter.clone()))
        .with(file_layer.map(|l| l.with_filter(filter)))
        .init();
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_parsing() {
        assert!(parse_filter("info").is_ok());
        assert!(parse_filter("warn,patina_ui=debug").is_ok());
        assert!(parse_filter("patina_ui=loud").is_err());
    }

    #[test]
    fn rotation_keeps_bounded_history() {
        let dir = std::env::temp_dir().join(format!("patina-logrot-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for run in 0..(KEEP + 3) {
            let p = rotate(&dir).unwrap();
            fs::write(&p, format!("run {run}")).unwrap();
        }
        let mut files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        assert_eq!(files.len(), KEEP + 1, "{files:?}");
        let last = KEEP + 2;
        assert_eq!(
            fs::read_to_string(dir.join("patina.log")).unwrap(),
            format!("run {last}")
        );
        assert_eq!(
            fs::read_to_string(dir.join("patina.1.log")).unwrap(),
            format!("run {}", last - 1)
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
