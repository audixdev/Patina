//! Phase 0 extension host spike (ADR 0002):
//! 1. pack a fixture extension into a real `.vsix` and install it,
//! 2. show that no host process runs until a command needs the extension,
//! 3. run the command: host starts, extension activates, registers commands,
//!    and calls back into the Rust core (a core command + a UI request),
//! 4. measure startup, activation and command round-trip latency.

use patina_exthost::rpc::RpcError;
use patina_exthost::{ExtensionManager, HostConfig, vsix};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

fn pack_vsix(src: &Path, out: &Path) -> std::io::Result<()> {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(out)?);
    let opts = zip::write::SimpleFileOptions::default();
    // Minimal OPC parts so the archive looks like what `vsce package` emits.
    zip.start_file("[Content_Types].xml", opts)?;
    zip.write_all(br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension=".json" ContentType="application/json"/><Default Extension=".js" ContentType="application/javascript"/><Default Extension=".vsixmanifest" ContentType="text/xml"/></Types>"#)?;
    zip.start_file("extension.vsixmanifest", opts)?;
    zip.write_all(
        b"<?xml version=\"1.0\" encoding=\"utf-8\"?><PackageManifest Version=\"2.0.0\"/>",
    )?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = format!("extension/{}", entry.file_name().to_string_lossy());
        zip.start_file(name, opts)?;
        zip.write_all(&std::fs::read(entry.path())?)?;
    }
    zip.finish().map_err(std::io::Error::other)?;
    Ok(())
}

fn rss_kib(pid: u32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    s.lines()
        .find(|l| l.starts_with("VmRSS:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() as f64 - 1.0) * p).round() as usize]
}

/// The core side of the protocol: what the host may ask the editor.
fn core_handler(method: &str, params: Value) -> Result<Value, RpcError> {
    match method {
        "log" => {
            eprintln!(
                "[host {}] {}",
                params["level"].as_str().unwrap_or("log"),
                params["message"].as_str().unwrap_or("")
            );
            Ok(Value::Null)
        }
        "command/registered" => {
            println!("core: extension registered command {}", params["command"]);
            Ok(Value::Null)
        }
        "command/unregistered" => Ok(Value::Null),
        "command/list" => Ok(json!(["patina.core.version"])),
        "command/execute" => match params["command"].as_str() {
            Some("patina.core.version") => Ok(json!(env!("CARGO_PKG_VERSION"))),
            other => Err(RpcError::new(
                RpcError::METHOD_NOT_FOUND,
                format!("core has no command {other:?}"),
            )),
        },
        "window/showMessage" => {
            println!(
                "core: [{}] {} {:?}",
                params["severity"].as_str().unwrap_or("info"),
                params["message"].as_str().unwrap_or(""),
                params["items"]
            );
            // A real UI would wait for the user; pick the first item.
            Ok(params["items"].get(0).cloned().unwrap_or(Value::Null))
        }
        _ => Err(RpcError::new(RpcError::METHOD_NOT_FOUND, method)),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir
        .join("../../exthost/src/main.js")
        .canonicalize()?;
    let work = std::env::temp_dir().join(format!("patina-exthost-spike-{}", std::process::id()));
    std::fs::create_dir_all(&work)?;

    let t = Instant::now();
    let vsix_path = work.join("hello-patina-0.1.0.vsix");
    pack_vsix(&manifest_dir.join("fixtures/hello-ext"), &vsix_path)?;
    let ext = vsix::install(&vsix_path, &work.join("extensions"))?;
    println!(
        "installed {} {} in {:.1} ms -> {}",
        ext.manifest.id(),
        ext.manifest.version,
        t.elapsed().as_secs_f64() * 1e3,
        ext.root.display()
    );

    let mut mgr = ExtensionManager::new(HostConfig::new(entry), Arc::new(core_handler));
    mgr.add(ext);
    println!(
        "host running before first command: {}",
        mgr.host().is_some()
    );

    let t = Instant::now();
    let result = mgr.execute_command("helloPatina.sayHello", json!(["Patina"]))?;
    let first = t.elapsed();
    let host = mgr.host().expect("host started");
    println!("result: {result}");
    println!(
        "host_startup_ms={:.1} first_command_total_ms={:.1} host_pid={}",
        host.startup.as_secs_f64() * 1e3,
        first.as_secs_f64() * 1e3,
        host.pid()
    );
    let pid = host.pid();

    // Unknown commands surface as errors, not hangs.
    match mgr.execute_command("does.not.exist", json!([])) {
        Err(e) => println!("unknown command -> {e}"),
        Ok(v) => println!("unknown command unexpectedly returned {v}"),
    }

    // Round-trip latency: core -> host -> extension -> host -> core.
    let n = 5_000;
    let payload = json!({"text": "x".repeat(64), "n": 1});
    let mut lat = Vec::with_capacity(n);
    for _ in 0..n {
        let t = Instant::now();
        let r = mgr.execute_command("helloPatina.echo", json!([payload]))?;
        lat.push(t.elapsed().as_secs_f64() * 1e6);
        debug_assert_eq!(r, payload);
    }
    println!(
        "echo_roundtrip: n={n} p50={:.0}us p99={:.0}us max={:.0}us",
        pct(&mut lat, 0.5),
        pct(&mut lat, 0.99),
        lat.last().copied().unwrap_or(0.0)
    );
    if let Some(r) = rss_kib(pid) {
        println!("host_rss_kib={r}");
    }

    let t = Instant::now();
    mgr.shutdown();
    println!("shutdown_ms={:.1}", t.elapsed().as_secs_f64() * 1e3);
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}
