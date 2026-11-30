//! `patina` entry point.

use patina_app::cli::{self, Parsed};
use patina_app::{Target, logging, paths::Paths, resolve_target};
use patina_workbench::ui::{self, FontInit, GpuInit, RunOptions};
use patina_workbench::{EditorBench, Shell, ShellConfig};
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
    let paths = match Paths::resolve() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("patina: cannot determine config directories: {e}");
            return ExitCode::FAILURE;
        }
    };

    // GPU bring-up and font discovery dominate startup (docs/perf.md), so
    // they start on their own threads before anything else.
    // Only written when the default backend failed (see patina_ui::gpu).
    let backend_file = paths.state.join("gpu-fallback");
    let gpu = GpuInit::spawn(ui::read_backend_pref(&backend_file));
    let fonts = FontInit::spawn();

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
    tracing::info!(?target, init_ms = init.as_secs_f64() * 1e3, "initialised");

    let file = match &target {
        Target::File(p) => Some(p.clone()),
        _ => None,
    };
    let folder = match &target {
        Target::Empty => None,
        Target::Folder(p) => Some(p.clone()),
        Target::File(p) | Target::NewFile(p) => p.parent().map(|d| d.to_path_buf()),
    };
    let title = match &target {
        Target::Empty => "Patina".to_owned(),
        Target::Folder(p) | Target::File(p) | Target::NewFile(p) => format!(
            "{} — Patina",
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        ),
    };

    let report = args.startup_report;
    // Settings, keybindings and the saved layout (small files, read before
    // the window opens so the first frame has the right theme).
    let mut commands = args.commands.clone();
    if matches!(args.bench, Some((cli::Bench::TerminalScroll, _))) {
        commands.push("workbench.action.terminal.focus".into());
    }
    let shell = Shell::new(ShellConfig {
        folder,
        file,
        wrap: args.wrap,
        no_lsp: args.no_lsp,
        config_dir: Some(paths.config.clone()),
        state_dir: Some(paths.state.clone()),
        // Benchmarks start from the default layout, not the saved one.
        fresh_layout: args.bench.is_some(),
        commands,
    });
    let mut opts = RunOptions::new(title);
    // Matches `assets/linux/patina.desktop` (`StartupWMClass=patina`).
    opts.app_id = Some("patina".into());
    opts.gpu = gpu;
    opts.fonts = Some(fonts);
    opts.started = t0;
    opts.theme = shell.theme();
    opts.exit_after_first_frame = report;
    opts.on_first_frame = Some(Box::new(move |r| {
        // Remember a backend only when the default failed, so the failed
        // attempt is not repeated on every start; otherwise forget it.
        if r.remember_backend {
            if r.backend_is_default {
                let _ = std::fs::remove_file(&backend_file);
            } else if let Some(dir) = backend_file.parent()
                && std::fs::create_dir_all(dir).is_ok()
            {
                let _ = std::fs::write(&backend_file, r.backend);
            }
        }
        if report {
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
            // "Ready" means the first frame was presented and the GPU
            // finished it.
            println!("startup_init_ms={:.3}", ms(init));
            println!("startup_window_ms={:.2}", ms(r.window_created));
            println!("startup_gpu_ms={:.2}", ms(r.gpu_ready));
            println!("startup_fonts_joined_ms={:.2}", ms(r.fonts_ready));
            println!("startup_first_frame_ms={:.2}", ms(r.first_frame));
            println!("startup_backend={}", r.backend);
            println!("startup_present_mode={}", r.present_mode);
            println!("startup_ready_epoch_ns={}", epoch_ns());
        }
    }));
    if let Some((kind, n)) = args.bench {
        let kind = match kind {
            cli::Bench::Type => EditorBench::Type,
            cli::Bench::Scroll => EditorBench::Scroll,
            cli::Bench::TerminalScroll => EditorBench::TerminalScroll,
        };
        opts.bench = Some(shell.bench(kind, n));
        opts.vsync = false;
    }
    match ui::run(shell, opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            eprintln!("patina: {e}");
            ExitCode::FAILURE
        }
    }
}
