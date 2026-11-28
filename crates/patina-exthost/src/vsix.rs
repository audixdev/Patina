//! Installing `.vsix` packages: a `.vsix` is a ZIP (OPC) archive whose
//! payload lives under `extension/`, with `extension/package.json` as the
//! manifest.

use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// The subset of `package.json` Patina reads today.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub name: String,
    pub publisher: String,
    pub version: String,
    #[serde(default)]
    pub main: Option<String>,
    #[serde(default)]
    pub activation_events: Vec<String>,
    #[serde(default)]
    pub contributes: Value,
    #[serde(default)]
    pub engines: Value,
}

impl Manifest {
    /// `publisher.name`, VS Code's extension identifier.
    pub fn id(&self) -> String {
        format!("{}.{}", self.publisher, self.name)
    }

    /// Commands listed under `contributes.commands`.
    pub fn contributed_commands(&self) -> Vec<String> {
        self.contributes
            .get("commands")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.get("command")?.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether running `command` must activate this extension. Since VS Code
    /// 1.74, contributed commands imply `onCommand:` activation.
    pub fn activates_on_command(&self, command: &str) -> bool {
        self.activation_events
            .iter()
            .any(|e| e == "*" || e.strip_prefix("onCommand:") == Some(command))
            || self.contributed_commands().iter().any(|c| c == command)
    }
}

#[derive(Debug, Clone)]
pub struct InstalledExtension {
    pub manifest: Manifest,
    /// Directory containing `package.json`.
    pub root: PathBuf,
}

/// Extracts `vsix` into `<extensions_dir>/<publisher.name-version>/` and
/// returns the parsed manifest. Rejects entries that escape the target.
pub fn install(vsix: &Path, extensions_dir: &Path) -> io::Result<InstalledExtension> {
    let file = fs::File::open(vsix)?;
    let mut zip = zip::ZipArchive::new(file).map_err(io::Error::other)?;

    // Read the manifest first to name the target directory.
    let manifest: Manifest = {
        let mut f = zip
            .by_name("extension/package.json")
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "no extension/package.json"))?;
        serde_json::from_reader(&mut f)?
    };
    let root = extensions_dir.join(format!("{}-{}", manifest.id(), manifest.version));
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    fs::create_dir_all(&root)?;
    if let Err(e) = extract(&mut zip, &root) {
        let _ = fs::remove_dir_all(&root); // never leave a half-installed extension
        return Err(e);
    }
    Ok(InstalledExtension { manifest, root })
}

fn extract(zip: &mut zip::ZipArchive<fs::File>, root: &Path) -> io::Result<()> {
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(io::Error::other)?;
        let name = entry.name().map_err(io::Error::other)?.into_owned();
        // Symlink entries are refused outright: extensions never need them
        // and they are the classic way out of the destination directory.
        if entry.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("symlink in vsix: {name}"),
            ));
        }
        let Some(rel) = Path::new(&name).strip_prefix("extension").ok() else {
            continue; // [Content_Types].xml, extension.vsixmanifest, …
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsafe path in vsix: {name}"),
            ));
        }
        let out = root.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
        } else {
            if let Some(p) = out.parent() {
                fs::create_dir_all(p)?;
            }
            io::copy(&mut entry, &mut fs::File::create(&out)?)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_vsix(dir: &Path, entries: &[(&str, &str)]) -> PathBuf {
        let p = dir.join("t.vsix");
        let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
        for (name, body) in entries {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        p
    }

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("patina-vsix-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    const PKG: &str = r#"{"name":"x","publisher":"p","version":"1.0.0","main":"./a.js",
        "contributes":{"commands":[{"command":"x.run","title":"Run"}]}}"#;

    #[test]
    fn installs_and_reads_manifest() {
        let d = tmp("ok");
        let v = make_vsix(
            &d,
            &[
                ("extension/package.json", PKG),
                ("extension/a.js", "1"),
                ("extension.vsixmanifest", ""),
            ],
        );
        let ext = install(&v, &d.join("exts")).unwrap();
        assert_eq!(ext.manifest.id(), "p.x");
        assert!(ext.root.join("a.js").exists());
        assert!(ext.manifest.activates_on_command("x.run"));
        assert!(!ext.manifest.activates_on_command("y.run"));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn rejects_path_traversal() {
        let d = tmp("slip");
        let v = make_vsix(
            &d,
            &[
                ("extension/package.json", PKG),
                ("extension/../../evil.js", "x"),
            ],
        );
        let err = install(&v, &d.join("exts")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(!d.join("evil.js").exists());
        assert!(
            !d.join("exts/p.x-1.0.0").exists(),
            "partial install left behind"
        );
        fs::remove_dir_all(d).unwrap();
    }
}
