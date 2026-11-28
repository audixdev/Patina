//! `patina` entry point.

use patina_app::cli::{self, Parsed};
use patina_app::{logging, paths::Paths, resolve_target};
use std::process::ExitCode;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn epoch_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn main() -> ExitCode {
    let t0 = Instant::now();
    let args = match cli::parse(std::env::args_os().skip(1)) {
        Ok(Parsed::Run(a)) => a,
        Ok(Parsed::Help) => {
            print!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Version) => {
            println!("patina {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("patina: {e}");
            return ExitCode::from(2);
        }
    };

    let filter_src = args
        .log_filter
        .clone()
        .or_else(|| std::env::var("PATINA_LOG").ok())
        .unwrap_or_else(|| "info".into());
    let filter = match logging::parse_filter(&filter_src) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("patina: {e}");
            return ExitCode::from(2);
        }
    };
    let paths = match Paths::resolve() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("patina: cannot determine config directories: {e}");
            return ExitCode::FAILURE;
        }
    };
    let log_file = logging::init(filter, &paths.logs());
    tracing::info!(version = env!("CARGO_PKG_VERSION"), ?log_file, "starting");
    tracing::debug!(?paths, "directories");

    let target = match resolve_target(args.path.as_deref()) {
        Ok(t) => t,
        Err(e) => {
            tracing::error!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let init = t0.elapsed();
    tracing::info!(?target, init_ms = init.as_secs_f64() * 1e3, "ready");

    if args.startup_report {
        // M1: "ready" means initialised; from M3 on, the first presented frame.
        println!("startup_init_ms={:.3}", init.as_secs_f64() * 1e3);
        println!("startup_ready_epoch_ns={}", epoch_ns());
        return ExitCode::SUCCESS;
    }

    // The window arrives with the UI toolkit (milestone M3).
    tracing::warn!("no UI yet: Patina is in Phase 1, milestone M1; see docs/roadmap.md");
    ExitCode::SUCCESS
}
