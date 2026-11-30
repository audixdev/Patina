//! Command-line arguments. Hand-rolled: the surface is small, and a parser
//! crate would cost startup and compile time for no gain yet.

use std::ffi::OsString;
use std::path::PathBuf;

pub const USAGE: &str = "\
Usage: patina [OPTIONS] [PATH]

Open PATH (a file or a folder) in Patina.

Options:
      --log-level <FILTER>  Log filter, e.g. `info` or `warn,patina_ui=debug`
                            (default: $PATINA_LOG, else `info`)
  -v, --verbose             Same as --log-level debug
  -h, --help                Print this help and exit
  -V, --version             Print the version and exit

Development:
      --startup-report      Print startup timings as key=value lines and exit
                            after the first presented frame (used by
                            scripts/bench-startup.sh)
      --bench-type <N>      Type and delete N characters in the opened file,
                            print keystroke-to-GPU timings and exit
      --bench-scroll <N>    Jump 1.37 pages per frame N times, print frame
                            timings and exit
      --bench-terminal-scroll <N>
                            Open a terminal, fill 10,000 colored lines and
                            page through them N times, print frame timings
      --wrap                Turn on soft wrap (overrides editor.wordWrap)
      --no-lsp              Start no language servers (overrides patina.lsp.enabled)
      --command <CMD>       Run a command after startup (repeatable), e.g.
                            `actions.find` or, with JSON arguments,
                            'workbench.action.findInFiles {\"query\":\"fn\"}'

Environment:
  PATINA_HOME   Keep config, data, cache and logs under this one directory
  PATINA_LOG    Default log filter
  WGPU_BACKEND  Force a GPU backend (`vulkan` or `gl`)

Settings: <config>/settings.json and keybindings.json (VS Code format);
the theme is `workbench.colorTheme` (\"Verdigris Dark\" or \"Verdigris Light\").
";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    pub path: Option<PathBuf>,
    pub log_filter: Option<String>,
    pub startup_report: bool,
    pub bench: Option<(Bench, usize)>,
    pub wrap: bool,
    pub no_lsp: bool,
    /// `--command`: command IDs with optional JSON arguments.
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bench {
    Type,
    Scroll,
    TerminalScroll,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Run(Args),
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CliError(pub String);

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}\n\nRun `patina --help` for usage.", self.0)
    }
}

/// Parses arguments (without the program name).
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Parsed, CliError> {
    let mut out = Args::default();
    let mut it = args.into_iter();
    let mut only_paths = false;
    while let Some(arg) = it.next() {
        let Some(s) = arg.to_str().filter(|_| !only_paths) else {
            // Non-UTF-8 or after `--`: always a path.
            set_path(&mut out, arg)?;
            continue;
        };
        match s {
            "-h" | "--help" => return Ok(Parsed::Help),
            "-V" | "--version" => return Ok(Parsed::Version),
            "-v" | "--verbose" => out.log_filter = Some("debug".into()),
            "--log-level" => {
                let v = it
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .ok_or_else(|| CliError("--log-level needs a value".into()))?;
                out.log_filter = Some(v);
            }
            "--startup-report" => out.startup_report = true,
            "--wrap" => out.wrap = true,
            "--no-lsp" => out.no_lsp = true,
            "--command" => {
                let v = it
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .filter(|v| !v.trim().is_empty())
                    .ok_or_else(|| CliError("--command needs a command ID".into()))?;
                out.commands.push(v);
            }
            "--bench-type" | "--bench-scroll" | "--bench-terminal-scroll" => {
                let n = it
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .and_then(|v| v.parse::<usize>().ok())
                    .filter(|&n| n > 0)
                    .ok_or_else(|| CliError(format!("{s} needs a positive count")))?;
                let kind = match s {
                    "--bench-type" => Bench::Type,
                    "--bench-scroll" => Bench::Scroll,
                    _ => Bench::TerminalScroll,
                };
                out.bench = Some((kind, n));
            }
            "--" => only_paths = true,
            _ if s.starts_with("--log-level=") => {
                out.log_filter = Some(s["--log-level=".len()..].to_owned());
            }
            _ if s.starts_with('-') && s.len() > 1 => {
                return Err(CliError(format!("unknown option `{s}`")));
            }
            _ => set_path(&mut out, arg)?,
        }
    }
    Ok(Parsed::Run(out))
}

fn set_path(out: &mut Args, arg: OsString) -> Result<(), CliError> {
    if out.path.is_some() {
        return Err(CliError(
            "only one PATH is supported for now (open a folder to work on several files)".into(),
        ));
    }
    out.path = Some(PathBuf::from(arg));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Parsed, CliError> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn empty_runs_with_defaults() {
        assert_eq!(p(&[]), Ok(Parsed::Run(Args::default())));
    }

    #[test]
    fn path_and_log_level_forms() {
        let want = Parsed::Run(Args {
            path: Some("src".into()),
            log_filter: Some("warn".into()),
            ..Args::default()
        });
        assert_eq!(p(&["--log-level", "warn", "src"]), Ok(want));
        let Ok(Parsed::Run(a)) = p(&["src", "--log-level=trace"]) else {
            panic!()
        };
        assert_eq!(a.log_filter.as_deref(), Some("trace"));
        let Ok(Parsed::Run(a)) = p(&["-v"]) else {
            panic!()
        };
        assert_eq!(a.log_filter.as_deref(), Some("debug"));
    }

    #[test]
    fn bench_options() {
        let Ok(Parsed::Run(a)) = p(&["--bench-type", "50", "f.rs", "--wrap"]) else {
            panic!()
        };
        assert_eq!(a.bench, Some((Bench::Type, 50)));
        assert!(a.wrap);
        assert!(p(&["--bench-scroll", "0"]).is_err());
        let Ok(Parsed::Run(a)) = p(&["--bench-terminal-scroll", "9"]) else {
            panic!()
        };
        assert_eq!(a.bench, Some((Bench::TerminalScroll, 9)));
        assert!(p(&["--bench-scroll"]).is_err());
    }

    #[test]
    fn help_and_version_win() {
        assert_eq!(p(&["src", "--help"]), Ok(Parsed::Help));
        assert_eq!(p(&["-V"]), Ok(Parsed::Version));
    }

    #[test]
    fn errors() {
        assert!(p(&["--nope"]).is_err());
        assert!(p(&["--log-level"]).is_err());
        assert!(p(&["--command"]).is_err());
        let Ok(Parsed::Run(a)) = p(&["--command", "actions.find", "--command", "x {}"]) else {
            panic!()
        };
        assert_eq!(a.commands, ["actions.find", "x {}"]);
        assert!(p(&["a", "b"]).is_err());
    }

    #[test]
    fn double_dash_allows_dash_paths() {
        let Ok(Parsed::Run(a)) = p(&["--", "-weird"]) else {
            panic!()
        };
        assert_eq!(a.path, Some(PathBuf::from("-weird")));
        // A lone "-" is a path too (stdin support may come later).
        assert!(matches!(p(&["-"]), Ok(Parsed::Run(_))));
    }
}
