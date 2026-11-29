//! Color themes: the built-in Verdigris pair and VS Code themes in
//! `<config>/themes/*.json` (copied there by `Preferences: Import Color
//! Themes from VS Code`, or put there by hand).
//!
//! `workbench.colorTheme` names a theme by its label. Lookup: a built-in
//! name; then `<config>/themes/<file name for the label>.json` (what the
//! import writes); then any theme file with that `name`; else a Verdigris
//! variant chosen by the name ("light" in it → light), so settings
//! imported from VS Code still get a sensible theme.

use patina_ui::theme::{Theme, ThemeKind, vscode};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const BUILTIN: [&str; 2] = ["Verdigris Dark", "Verdigris Light"];

pub fn themes_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("themes")
}

/// The file the import writes for a theme label.
pub fn file_name_for(label: &str) -> String {
    let mut s: String = label
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let s = s.trim_matches('-');
    format!("{}.json", if s.is_empty() { "theme" } else { s })
}

/// A theme the picker shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub label: String,
    /// `None` for the built-in themes.
    pub path: Option<PathBuf>,
}

/// Built-in themes, then theme files sorted by label.
pub fn list(config_dir: Option<&Path>) -> Vec<Listed> {
    let mut out: Vec<Listed> = BUILTIN
        .iter()
        .map(|n| Listed {
            label: (*n).into(),
            path: None,
        })
        .collect();
    let mut files = Vec::new();
    if let Some(dir) = config_dir.map(themes_dir)
        && let Ok(rd) = std::fs::read_dir(&dir)
    {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json")
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                let label = vscode::name_of(&text).unwrap_or_else(|| {
                    p.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
                files.push(Listed {
                    label,
                    path: Some(p),
                });
            }
        }
    }
    files.sort_by_key(|a| a.label.to_lowercase());
    out.extend(files);
    out
}

/// Parses a theme file, resolving `include`s relative to it.
pub fn load_file(
    path: &Path,
    label: Option<&str>,
    kind: Option<ThemeKind>,
) -> Result<vscode::Imported, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut include = includes_next_to(path);
    vscode::parse(&text, label, kind, &mut include)
}

/// Reads an included file relative to the file that names it (nested
/// includes are relative to their own file in VS Code; this resolves them
/// against the outermost directory, which is how theme extensions lay
/// them out in practice).
fn includes_next_to(path: &Path) -> impl FnMut(&str) -> Result<String, String> {
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    move |rel: &str| {
        let p = dir.join(rel);
        std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))
    }
}

/// The fallback for names that are not installed.
pub fn verdigris_for(name: &str) -> Theme {
    if name.to_lowercase().contains("light") {
        Theme::verdigris_light()
    } else {
        Theme::verdigris_dark()
    }
}

/// The theme for a `workbench.colorTheme` value, and a warning when the
/// theme was not found or did not load.
pub fn resolve(name: &str, config_dir: Option<&Path>) -> (Theme, Option<String>) {
    if name.eq_ignore_ascii_case(BUILTIN[0]) {
        return (Theme::verdigris_dark(), None);
    }
    if name.eq_ignore_ascii_case(BUILTIN[1]) {
        return (Theme::verdigris_light(), None);
    }
    let Some(config) = config_dir else {
        return (verdigris_for(name), None);
    };
    let direct = themes_dir(config).join(file_name_for(name));
    let path = if direct.is_file() {
        Some(direct)
    } else {
        list(Some(config))
            .into_iter()
            .find(|l| l.label == name && l.path.is_some())
            .and_then(|l| l.path)
    };
    let Some(path) = path else {
        return (verdigris_for(name), None);
    };
    match load_file(&path, Some(name), None) {
        Ok(imp) => {
            for w in &imp.warnings {
                tracing::warn!(theme = name, "{w}");
            }
            (imp.theme, None)
        }
        Err(e) => (
            verdigris_for(name),
            Some(format!("Theme \"{name}\" did not load: {e}")),
        ),
    }
}

/// VS Code-family extension directories that exist (VSCodium / Code -
/// OSS, then Code).
pub fn vscode_extension_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
        return Vec::new();
    };
    let home = PathBuf::from(home);
    [".vscode-oss/extensions", ".vscode/extensions"]
        .iter()
        .map(|d| home.join(d))
        .filter(|d| d.is_dir())
        .collect()
}

/// A theme an extension contributes (`contributes.themes`).
#[derive(Clone, Debug, PartialEq)]
pub struct Contributed {
    pub label: String,
    pub kind: Option<ThemeKind>,
    pub path: PathBuf,
}

/// `%key%` labels come from `package.nls.json`.
fn localized(label: &str, nls: &Option<Value>) -> String {
    if let Some(key) = label.strip_prefix('%').and_then(|l| l.strip_suffix('%'))
        && let Some(Value::String(s)) = nls.as_ref().and_then(|n| n.get(key))
    {
        return s.clone();
    }
    label.to_owned()
}

/// The color themes contributed by the extensions under `root`.
pub fn contributed_themes(root: &Path) -> Vec<Contributed> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for ext in dirs {
        let Ok(text) = std::fs::read_to_string(ext.join("package.json")) else {
            continue;
        };
        let Ok(pkg) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(themes) = pkg.pointer("/contributes/themes").and_then(Value::as_array) else {
            continue;
        };
        let nls = std::fs::read_to_string(ext.join("package.nls.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        for t in themes {
            let Some(rel) = t.get("path").and_then(Value::as_str) else {
                continue;
            };
            let label = t
                .get("label")
                .or_else(|| t.get("id"))
                .and_then(Value::as_str)
                .map(|l| localized(l, &nls))
                .unwrap_or_else(|| rel.to_owned());
            let kind = t
                .get("uiTheme")
                .and_then(Value::as_str)
                .and_then(vscode::kind_of);
            out.push(Contributed {
                label,
                kind,
                path: ext.join(rel),
            });
        }
    }
    out
}

/// What an import did.
#[derive(Debug, Default)]
pub struct ImportReport {
    pub imported: Vec<String>,
    pub failed: Vec<(String, String)>,
}

impl ImportReport {
    pub fn summary(&self) -> String {
        let mut s = match self.imported.len() {
            0 => "No color themes found to import".to_owned(),
            1 => format!("Imported the color theme \"{}\"", self.imported[0]),
            n => format!("Imported {n} color themes"),
        };
        if !self.failed.is_empty() {
            s.push_str(&format!(
                "; {} failed ({}: {})",
                self.failed.len(),
                self.failed[0].0,
                self.failed[0].1
            ));
        }
        s
    }
}

/// Copies every theme contributed by extensions under `roots` into
/// `dst` (`<config>/themes`) as standalone files (includes merged).
/// Existing copies are replaced.
pub fn import_themes(roots: &[PathBuf], dst: &Path) -> ImportReport {
    let mut r = ImportReport::default();
    for root in roots {
        for c in contributed_themes(root) {
            let result = std::fs::read_to_string(&c.path)
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    let mut inc = includes_next_to(&c.path);
                    vscode::flatten(&text, Some(&c.label), c.kind, &mut inc)
                })
                .and_then(|flat| {
                    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
                    std::fs::write(dst.join(file_name_for(&c.label)), flat)
                        .map_err(|e| e.to_string())
                });
            match result {
                Ok(()) if !r.imported.contains(&c.label) => r.imported.push(c.label),
                Ok(()) => {}
                Err(e) => r.failed.push((c.label, e)),
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("patina-themes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name_for("One Dark Pro"), "one-dark-pro.json");
        assert_eq!(file_name_for("Solarized (light)"), "solarized-light.json");
        assert_eq!(file_name_for("!!!"), "theme.json");
    }

    #[test]
    fn imports_contributed_themes_and_resolves_them() {
        let root = tmp("import");
        let ext = root.join("exts/acme.ocean-1.0.0");
        std::fs::create_dir_all(ext.join("themes")).unwrap();
        std::fs::write(
            ext.join("package.json"),
            r#"{ "name": "ocean", "contributes": { "themes": [
                { "label": "%ocean%", "uiTheme": "vs-dark", "path": "./themes/ocean.json" },
                { "label": "Broken", "uiTheme": "vs", "path": "./themes/missing.json" } ] } }"#,
        )
        .unwrap();
        std::fs::write(ext.join("package.nls.json"), r#"{ "ocean": "Ocean Deep" }"#).unwrap();
        std::fs::write(
            ext.join("themes/base.json"),
            r##"{ "colors": { "editor.background": "#102030" } }"##,
        )
        .unwrap();
        std::fs::write(
            ext.join("themes/ocean.json"),
            r##"{ "include": "./base.json", "tokenColors": [
                { "scope": "keyword", "settings": { "foreground": "#ff0000" } } ] }"##,
        )
        .unwrap();
        let config = root.join("config");
        let report = import_themes(&[root.join("exts")], &themes_dir(&config));
        assert_eq!(report.imported, vec!["Ocean Deep".to_owned()]);
        assert_eq!(report.failed.len(), 1);
        assert!(themes_dir(&config).join("ocean-deep.json").is_file());

        let labels: Vec<String> = list(Some(&config)).into_iter().map(|l| l.label).collect();
        assert_eq!(labels, ["Verdigris Dark", "Verdigris Light", "Ocean Deep"]);
        let (t, warn) = resolve("Ocean Deep", Some(&config));
        assert!(warn.is_none());
        assert_eq!(t.name, "Ocean Deep");
        assert_eq!(t.kind, ThemeKind::Dark);
        assert_eq!(t.colors.editor_bg, patina_ui::theme::Color::hex(0x102030));
        // Unknown names fall back by their name.
        assert_eq!(
            resolve("Default Light Modern", Some(&config)).0.kind,
            ThemeKind::Light
        );
        assert_eq!(resolve("verdigris light", None).0.name, "Verdigris Light");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn broken_files_warn_and_fall_back() {
        let root = tmp("broken");
        std::fs::create_dir_all(themes_dir(&root)).unwrap();
        std::fs::write(themes_dir(&root).join("bad-light.json"), "{ nope").unwrap();
        let (t, warn) = resolve("Bad Light", Some(&root));
        assert_eq!(t.kind, ThemeKind::Light);
        assert!(warn.is_some());
        let _ = std::fs::remove_dir_all(root);
    }
}
