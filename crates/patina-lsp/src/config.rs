//! Which language servers exist and how to start them.
//!
//! Patina never downloads servers (decision D4): a server runs when its
//! command is found on `PATH` (or is an absolute path) and is enabled.
//! The defaults below are the usual open-source servers; settings
//! (`patina.lsp.servers`) override or add to them:
//!
//! ```jsonc
//! "patina.lsp.servers": {
//!   "rust-analyzer": { "command": ["/opt/ra/rust-analyzer"] },
//!   "pyright": { "enabled": false },
//!   "my-server": { "command": ["my-ls", "--stdio"], "languages": ["foo"] }
//! }
//! ```

use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct ServerConfig {
    /// Settings key and display name (`rust-analyzer`).
    pub name: String,
    /// Program and arguments.
    pub command: Vec<String>,
    /// VS Code language IDs this server handles.
    pub languages: Vec<String>,
    pub enabled: bool,
    pub initialization_options: Option<Value>,
    /// Answers `workspace/configuration` for these sections, merged over
    /// the user's settings with the same prefix.
    pub settings: Option<Value>,
    pub env: Vec<(String, String)>,
    /// Files that mark a project root (nearest ancestor wins when no
    /// folder is open).
    pub root_markers: Vec<String>,
}

/// (name, command, languages, root markers)
type BuiltIn = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);

const DEFAULTS: &[BuiltIn] = &[
    (
        "rust-analyzer",
        &["rust-analyzer"],
        &["rust"],
        &["Cargo.toml", "rust-project.json"],
    ),
    (
        "clangd",
        &["clangd"],
        &["c", "cpp"],
        &["compile_commands.json", "compile_flags.txt", ".clangd"],
    ),
    ("gopls", &["gopls"], &["go"], &["go.work", "go.mod"]),
    (
        "pyright",
        &["pyright-langserver", "--stdio"],
        &["python"],
        &[
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "pyrightconfig.json",
        ],
    ),
    (
        "typescript-language-server",
        &["typescript-language-server", "--stdio"],
        &[
            "typescript",
            "typescriptreact",
            "javascript",
            "javascriptreact",
        ],
        &["tsconfig.json", "jsconfig.json", "package.json"],
    ),
    (
        "bash-language-server",
        &["bash-language-server", "start"],
        &["shellscript"],
        &[],
    ),
    ("taplo", &["taplo", "lsp", "stdio"], &["toml"], &[]),
    (
        "vscode-json-language-server",
        &["vscode-json-language-server", "--stdio"],
        &["json", "jsonc"],
        &[],
    ),
    (
        "yaml-language-server",
        &["yaml-language-server", "--stdio"],
        &["yaml"],
        &[],
    ),
    (
        "marksman",
        &["marksman", "server"],
        &["markdown"],
        &[".marksman.toml"],
    ),
];

fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| {
        a.iter()
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect()
    })
}

/// The built-in servers with `overrides` (the `patina.lsp.servers`
/// setting) applied. Returns problems for the status bar.
pub fn servers(overrides: Option<&Value>) -> (Vec<ServerConfig>, Vec<String>) {
    let mut out: Vec<ServerConfig> = DEFAULTS
        .iter()
        .map(|(name, cmd, langs, markers)| ServerConfig {
            name: (*name).into(),
            command: cmd.iter().map(|s| (*s).into()).collect(),
            languages: langs.iter().map(|s| (*s).into()).collect(),
            enabled: true,
            initialization_options: None,
            settings: None,
            env: Vec::new(),
            root_markers: markers.iter().map(|s| (*s).into()).collect(),
        })
        .collect();
    let mut problems = Vec::new();
    let Some(map) = overrides.and_then(Value::as_object) else {
        if overrides.is_some_and(|v| !v.is_null()) {
            problems.push("patina.lsp.servers must be an object".into());
        }
        return (out, problems);
    };
    for (name, o) in map {
        let Some(o) = o.as_object() else {
            problems.push(format!("patina.lsp.servers.{name} must be an object"));
            continue;
        };
        let i = match out.iter().position(|s| &s.name == name) {
            Some(i) => i,
            None => {
                out.push(ServerConfig {
                    name: name.clone(),
                    command: Vec::new(),
                    languages: Vec::new(),
                    enabled: true,
                    initialization_options: None,
                    settings: None,
                    env: Vec::new(),
                    root_markers: Vec::new(),
                });
                out.len() - 1
            }
        };
        let s = &mut out[i];
        match o.get("command") {
            Some(Value::String(c)) => s.command = vec![c.clone()],
            Some(v) => match strings(v) {
                Some(c) if !c.is_empty() => s.command = c,
                _ => problems.push(format!(
                    "patina.lsp.servers.{name}.command: expected a string or a list of strings"
                )),
            },
            None => {}
        }
        if let Some(a) = o.get("args").and_then(strings) {
            s.command.truncate(1);
            s.command.extend(a);
        }
        if let Some(l) = o.get("languages").and_then(strings) {
            s.languages = l;
        }
        if let Some(m) = o.get("rootMarkers").and_then(strings) {
            s.root_markers = m;
        }
        if let Some(b) = o.get("enabled").and_then(Value::as_bool) {
            s.enabled = b;
        }
        if let Some(v) = o.get("initializationOptions") {
            s.initialization_options = Some(v.clone());
        }
        if let Some(v) = o.get("settings") {
            s.settings = Some(v.clone());
        }
        if let Some(env) = o.get("env").and_then(Value::as_object) {
            s.env = env
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                .collect();
        }
        if s.command.is_empty() {
            problems.push(format!("patina.lsp.servers.{name}: no command"));
            s.enabled = false;
        }
    }
    (out, problems)
}

/// Finds a program: an absolute or relative path with a separator as is,
/// otherwise the first executable on `PATH`.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let p = Path::new(program);
    if p.components().count() > 1 {
        return is_executable(p).then(|| p.to_path_buf());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(program))
        .find(|c| is_executable(c))
}

fn is_executable(p: &Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        m.is_file()
    }
}

/// The project root for a file: the open folder when the file is inside
/// it, else the nearest ancestor with one of `markers`, else the file's
/// directory.
pub fn root_for(file: &Path, folder: Option<&Path>, markers: &[String]) -> PathBuf {
    if let Some(f) = folder
        && file.starts_with(f)
    {
        return f.to_path_buf();
    }
    let dir = file.parent().unwrap_or(file);
    dir.ancestors()
        .find(|d| markers.iter().any(|m| d.join(m).exists()))
        .unwrap_or(dir)
        .to_path_buf()
}

/// `workspace/configuration` for `section`: the server's `settings`
/// value at that path over the user's flat settings (`"a.b.c": v` keys)
/// under the same prefix, as a nested object.
pub fn configuration(section: Option<&str>, server: Option<&Value>, user: &Value) -> Value {
    let mut nested = Value::Object(Default::default());
    if let Some(user) = user.as_object() {
        for (k, v) in user {
            match section {
                Some(sec) if k == sec => merge(&mut nested, v),
                Some(sec) => {
                    if let Some(rest) = k.strip_prefix(sec).and_then(|r| r.strip_prefix('.')) {
                        insert_path(&mut nested, rest, v.clone());
                    }
                }
                None => insert_path(&mut nested, k, v.clone()),
            }
        }
    }
    if let Some(s) = server {
        let mut v = s;
        let mut found = true;
        for part in section.into_iter().flat_map(|s| s.split('.')) {
            match v.get(part) {
                Some(x) => v = x,
                None => {
                    found = false;
                    break;
                }
            }
        }
        if found {
            merge(&mut nested, v);
        }
    }
    match &nested {
        Value::Object(m) if m.is_empty() => Value::Null,
        _ => nested,
    }
}

fn insert_path(root: &mut Value, path: &str, v: Value) {
    let mut cur = root;
    let mut parts = path.split('.').peekable();
    while let Some(p) = parts.next() {
        if !cur.is_object() {
            *cur = Value::Object(Default::default());
        }
        let m = cur.as_object_mut().expect("object");
        if parts.peek().is_none() {
            m.insert(p.to_owned(), v);
            return;
        }
        cur = m
            .entry(p.to_owned())
            .or_insert_with(|| Value::Object(Default::default()));
    }
}

fn merge(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(d), Value::Object(s)) => {
            for (k, v) in s {
                merge(d.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (d, s) => *d = s.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn overrides_merge_with_defaults() {
        let (s, p) = servers(Some(&json!({
            "rust-analyzer": { "command": "/opt/ra", "settings": {"x": 1} },
            "pyright": { "enabled": false },
            "mine": { "command": ["my-ls", "--stdio"], "languages": ["foo"] },
            "broken": { "languages": ["bar"] },
        })));
        let ra = s.iter().find(|s| s.name == "rust-analyzer").unwrap();
        assert_eq!(ra.command, vec!["/opt/ra"]);
        assert_eq!(ra.languages, vec!["rust"]);
        assert!(!s.iter().find(|s| s.name == "pyright").unwrap().enabled);
        let mine = s.iter().find(|s| s.name == "mine").unwrap();
        assert_eq!(mine.command, vec!["my-ls", "--stdio"]);
        assert!(!s.iter().find(|s| s.name == "broken").unwrap().enabled);
        assert_eq!(p.len(), 1, "{p:?}");
    }

    #[test]
    fn configuration_nests_flat_user_settings() {
        let user = json!({
            "rust-analyzer.cargo.features": ["a"],
            "rust-analyzer.check.command": "clippy",
            "editor.tabSize": 4,
        });
        let server = json!({"rust-analyzer": {"check": {"extraArgs": ["-q"]}}});
        let v = configuration(Some("rust-analyzer"), Some(&server), &user);
        assert_eq!(
            v,
            json!({"cargo": {"features": ["a"]}, "check": {"command": "clippy", "extraArgs": ["-q"]}})
        );
        assert_eq!(configuration(Some("nothing"), None, &user), Value::Null);
        let v = configuration(Some("editor"), None, &user);
        assert_eq!(v, json!({"tabSize": 4}));
    }

    #[test]
    fn roots() {
        let d = std::env::temp_dir().join(format!("patina-lsp-root-{}", std::process::id()));
        std::fs::create_dir_all(d.join("crate/src")).unwrap();
        std::fs::write(d.join("crate/Cargo.toml"), "").unwrap();
        let f = d.join("crate/src/main.rs");
        let m = vec!["Cargo.toml".to_string()];
        assert_eq!(root_for(&f, None, &m), d.join("crate"));
        assert_eq!(root_for(&f, Some(&d), &m), d);
        assert_eq!(root_for(&f, None, &[]), d.join("crate/src"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn finds_programs_on_path() {
        assert!(find_program("sh").is_some());
        assert!(find_program("surely-not-a-program-patina").is_none());
    }
}
