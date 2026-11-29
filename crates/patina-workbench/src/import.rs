//! Import of a VS Code (or VSCodium / Code - OSS) user `settings.json`
//! and `keybindings.json` into Patina's config directory.
//!
//! - If Patina's file is missing or empty, the file is copied verbatim
//!   (comments kept).
//! - Otherwise the files are merged: Patina's own values win, keys and
//!   rules only VS Code has are added. The old file is kept as
//!   `<name>.bak` and the merged file is written as plain JSON (comments
//!   in Patina's file are lost; the backup has them).
//! - `telemetry.*` settings are skipped (Patina has no telemetry).

use crate::settings::parse_object;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    NotFound,
    Copied,
    Merged {
        added: usize,
        backup: PathBuf,
    },
    /// Everything was already there.
    UpToDate,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub source: PathBuf,
    pub settings: Outcome,
    pub keybindings: Outcome,
}

impl Report {
    pub fn summary(&self) -> String {
        let f = |o: &Outcome| match o {
            Outcome::NotFound => "not found".to_owned(),
            Outcome::Copied => "copied".to_owned(),
            Outcome::Merged { added, .. } => format!("{added} added"),
            Outcome::UpToDate => "already up to date".to_owned(),
            Outcome::Failed(e) => format!("failed: {e}"),
        };
        format!(
            "Imported from {}: settings {}, keybindings {}",
            self.source.display(),
            f(&self.settings),
            f(&self.keybindings)
        )
    }
}

/// VS Code-family user directories that exist, most open first
/// (VSCodium, Code - OSS, then Code).
pub fn find_vscode_user_dirs() -> Vec<PathBuf> {
    let mut bases = Vec::new();
    if cfg!(target_os = "macos") {
        if let Some(h) = std::env::var_os("HOME") {
            bases.push(PathBuf::from(h).join("Library/Application Support"));
        }
    } else if cfg!(windows) {
        if let Some(a) = std::env::var_os("APPDATA") {
            bases.push(PathBuf::from(a));
        }
    } else {
        match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            Some(x) => bases.push(PathBuf::from(x)),
            None => {
                if let Some(h) = std::env::var_os("HOME") {
                    bases.push(PathBuf::from(h).join(".config"));
                }
            }
        }
    }
    let mut out = Vec::new();
    for b in bases {
        for app in ["VSCodium", "Code - OSS", "Code"] {
            let d = b.join(app).join("User");
            if d.join("settings.json").is_file() || d.join("keybindings.json").is_file() {
                out.push(d);
            }
        }
    }
    out
}

/// Imports from `src` (a VS Code `User` directory) into `dst` (Patina's
/// config directory).
pub fn import(src: &Path, dst: &Path) -> Report {
    Report {
        source: src.to_path_buf(),
        settings: import_settings(&src.join("settings.json"), &dst.join("settings.json")),
        keybindings: import_keybindings(
            &src.join("keybindings.json"),
            &dst.join("keybindings.json"),
        ),
    }
}

fn read_existing(dst: &Path) -> Option<String> {
    std::fs::read_to_string(dst)
        .ok()
        .filter(|t| !t.trim().is_empty() && t.trim() != "{}" && t.trim() != "[]")
}

fn write_merged(dst: &Path, old: &str, merged: &Value, added: usize) -> Outcome {
    let backup = dst.with_extension("json.bak");
    let text = match serde_json::to_string_pretty(merged) {
        Ok(t) => t + "\n",
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    if let Err(e) = std::fs::write(&backup, old) {
        return Outcome::Failed(format!("cannot write {}: {e}", backup.display()));
    }
    match std::fs::write(dst, text) {
        Ok(()) => Outcome::Merged { added, backup },
        Err(e) => Outcome::Failed(format!("cannot write {}: {e}", dst.display())),
    }
}

fn copy_verbatim(src_text: &str, dst: &Path) -> Outcome {
    if let Some(d) = dst.parent()
        && let Err(e) = std::fs::create_dir_all(d)
    {
        return Outcome::Failed(e.to_string());
    }
    match std::fs::write(dst, src_text) {
        Ok(()) => Outcome::Copied,
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

fn import_settings(src: &Path, dst: &Path) -> Outcome {
    let Ok(src_text) = std::fs::read_to_string(src) else {
        return Outcome::NotFound;
    };
    let theirs = match parse_object(&src_text) {
        Ok(m) => m,
        Err(e) => return Outcome::Failed(format!("{}: {e}", src.display())),
    };
    let has_telemetry = theirs.keys().any(|k| k.starts_with("telemetry."));
    let Some(old) = read_existing(dst) else {
        if !has_telemetry {
            return copy_verbatim(&src_text, dst);
        }
        let mut m = theirs;
        m.retain(|k, _| !k.starts_with("telemetry."));
        return match serde_json::to_string_pretty(&Value::Object(m)) {
            Ok(t) => copy_verbatim(&(t + "\n"), dst),
            Err(e) => Outcome::Failed(e.to_string()),
        };
    };
    let mut ours = match parse_object(&old) {
        Ok(m) => m,
        Err(e) => return Outcome::Failed(format!("{}: {e}", dst.display())),
    };
    let mut added = 0;
    for (k, v) in theirs {
        if k.starts_with("telemetry.") || ours.contains_key(&k) {
            continue;
        }
        ours.insert(k, v);
        added += 1;
    }
    if added == 0 {
        return Outcome::UpToDate;
    }
    write_merged(dst, &old, &Value::Object(ours), added)
}

fn parse_array(text: &str) -> Result<Vec<Value>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let v: Value =
        jsonc_parser::parse_to_serde_value(text, &Default::default()).map_err(|e| e.to_string())?;
    match v {
        Value::Array(a) => Ok(a),
        Value::Null => Ok(Vec::new()),
        _ => Err("keybindings must be a JSON array".into()),
    }
}

fn import_keybindings(src: &Path, dst: &Path) -> Outcome {
    let Ok(src_text) = std::fs::read_to_string(src) else {
        return Outcome::NotFound;
    };
    let theirs = match parse_array(&src_text) {
        Ok(a) => a,
        Err(e) => return Outcome::Failed(format!("{}: {e}", src.display())),
    };
    let Some(old) = read_existing(dst) else {
        return copy_verbatim(&src_text, dst);
    };
    let mut ours = match parse_array(&old) {
        Ok(a) => a,
        Err(e) => return Outcome::Failed(format!("{}: {e}", dst.display())),
    };
    let mut added = 0;
    for r in theirs {
        if !ours.contains(&r) {
            ours.push(r);
            added += 1;
        }
    }
    if added == 0 {
        return Outcome::UpToDate;
    }
    write_merged(dst, &old, &Value::Array(ours), added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "patina-import-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn copies_when_missing_and_merges_otherwise() {
        let src = tmp("src");
        let dst = tmp("dst");
        std::fs::write(
            src.join("settings.json"),
            "// mine\n{ \"editor.tabSize\": 2, \"editor.wordWrap\": \"on\" }",
        )
        .unwrap();
        std::fs::write(
            src.join("keybindings.json"),
            r#"[{ "key": "ctrl+e", "command": "x" }]"#,
        )
        .unwrap();
        let r = import(&src, &dst);
        assert_eq!(r.settings, Outcome::Copied);
        assert_eq!(r.keybindings, Outcome::Copied);
        // Verbatim: the comment survives.
        assert!(
            std::fs::read_to_string(dst.join("settings.json"))
                .unwrap()
                .contains("// mine")
        );
        // Second import: nothing new.
        let r = import(&src, &dst);
        assert_eq!(r.settings, Outcome::UpToDate);
        assert_eq!(r.keybindings, Outcome::UpToDate);
        // Patina's values win in a merge; new keys are added.
        std::fs::write(dst.join("settings.json"), "{ \"editor.tabSize\": 8 }").unwrap();
        let r = import(&src, &dst);
        assert!(
            matches!(r.settings, Outcome::Merged { added: 1, .. }),
            "{r:?}"
        );
        let m = parse_object(&std::fs::read_to_string(dst.join("settings.json")).unwrap()).unwrap();
        assert_eq!(m["editor.tabSize"], 8);
        assert_eq!(m["editor.wordWrap"], "on");
        assert!(dst.join("settings.json.bak").is_file());
        assert!(r.summary().contains("1 added"));
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
    }

    #[test]
    fn skips_telemetry_and_reports_missing() {
        let src = tmp("tsrc");
        let dst = tmp("tdst");
        std::fs::write(
            src.join("settings.json"),
            r#"{ "telemetry.telemetryLevel": "all", "editor.tabSize": 2 }"#,
        )
        .unwrap();
        let r = import(&src, &dst);
        assert_eq!(r.settings, Outcome::Copied);
        assert_eq!(r.keybindings, Outcome::NotFound);
        let m = parse_object(&std::fs::read_to_string(dst.join("settings.json")).unwrap()).unwrap();
        assert!(!m.contains_key("telemetry.telemetryLevel"));
        assert_eq!(m["editor.tabSize"], 2);
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
    }
}
