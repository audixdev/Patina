//! Settings: a schema registry for core settings, and the layered values
//! from defaults, the user's `settings.json` and the workspace's
//! `.vscode/settings.json` (JSONC, parsed with `jsonc-parser`, MIT).
//!
//! Keys and semantics follow VS Code, so imported files keep working.
//! Keys Patina does not know are kept (extensions will read them in
//! Phase 2) but have no effect; values of the wrong type are reported
//! and the default is used instead. Language sections (`"[rust]": {…}`)
//! are kept for M7 and otherwise ignored.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Bool,
    /// An integer in `min..=max`.
    Int {
        min: i64,
        max: i64,
    },
    Str,
    Enum(&'static [&'static str]),
    /// An object of glob → bool (`files.exclude`).
    GlobMap,
    /// An object of string → string (`files.associations`).
    StrMap,
    /// Any JSON object.
    Object,
}

#[derive(Clone, Debug)]
pub struct Schema {
    pub key: &'static str,
    pub kind: Kind,
    pub default: Value,
    pub description: &'static str,
}

impl Schema {
    fn valid(&self, v: &Value) -> bool {
        match (&self.kind, v) {
            (Kind::Bool, Value::Bool(_)) => true,
            (Kind::Int { min, max }, Value::Number(n)) => n
                .as_f64()
                .is_some_and(|f| f.fract() == 0.0 && f >= *min as f64 && f <= *max as f64),
            (Kind::Str, Value::String(_)) => true,
            (Kind::GlobMap, Value::Object(m)) => m.values().all(Value::is_boolean),
            (Kind::StrMap, Value::Object(m)) => m.values().all(Value::is_string),
            (Kind::Object, Value::Object(_)) => true,
            // Accept any string for enums whose values VS Code extends
            // (themes): only `workbench.colorTheme` is open-ended.
            (Kind::Enum(vals), Value::String(s)) => {
                vals.contains(&s.as_str()) || self.key == "workbench.colorTheme"
            }
            _ => false,
        }
    }
}

/// The core settings Patina applies.
pub fn core_schema() -> Vec<Schema> {
    use serde_json::json;
    vec![
        Schema {
            key: "workbench.colorTheme",
            kind: Kind::Enum(&["Verdigris Dark", "Verdigris Light"]),
            default: json!("Verdigris Dark"),
            description: "Color theme. Other names (imported from VS Code) pick the dark or light Verdigris variant by their name until theme import (M7).",
        },
        Schema {
            key: "workbench.statusBar.visible",
            kind: Kind::Bool,
            default: json!(true),
            description: "Show the status bar.",
        },
        Schema {
            key: "workbench.activityBar.visible",
            kind: Kind::Bool,
            default: json!(true),
            description: "Show the activity bar.",
        },
        Schema {
            key: "workbench.commandPalette.history",
            kind: Kind::Int { min: 0, max: 50 },
            default: json!(50),
            description: "Number of recently used commands the palette remembers.",
        },
        Schema {
            key: "editor.fontSize",
            kind: Kind::Int { min: 6, max: 100 },
            default: json!(14),
            description: "Editor font size in pixels.",
        },
        Schema {
            key: "editor.lineHeight",
            kind: Kind::Int { min: 0, max: 150 },
            default: json!(0),
            description: "Editor line height in pixels; 0 derives it from the font size.",
        },
        Schema {
            key: "editor.tabSize",
            kind: Kind::Int { min: 1, max: 32 },
            default: json!(4),
            description: "Spaces a tab is wide, and an indent when inserting spaces.",
        },
        Schema {
            key: "editor.insertSpaces",
            kind: Kind::Bool,
            default: json!(true),
            description: "Insert spaces when pressing Tab.",
        },
        Schema {
            key: "editor.wordWrap",
            kind: Kind::Enum(&["off", "on", "wordWrapColumn", "bounded"]),
            default: json!("off"),
            description: "Soft wrap. `wordWrapColumn` and `bounded` wrap at the viewport for now.",
        },
        Schema {
            key: "editor.selectionClipboard",
            kind: Kind::Bool,
            default: json!(true),
            description: "Linux: offer the selection as the primary selection; paste it with a middle click.",
        },
        Schema {
            key: "files.associations",
            kind: Kind::StrMap,
            default: json!({}),
            description: "File patterns (`*.conf`, `**/docs/*.txt`) and the language ID to open them as.",
        },
        Schema {
            key: "files.exclude",
            kind: Kind::GlobMap,
            default: json!({
                "**/.git": true,
                "**/.svn": true,
                "**/.hg": true,
                "**/CVS": true,
                "**/.DS_Store": true,
                "**/Thumbs.db": true
            }),
            description: "Glob patterns of files and folders to hide everywhere (explorer, Quick Open, search).",
        },
        Schema {
            key: "search.exclude",
            kind: Kind::GlobMap,
            default: json!({
                "**/node_modules": true,
                "**/bower_components": true,
                "**/*.code-search": true
            }),
            description: "Glob patterns to leave out of search and Quick Open (on top of `files.exclude`).",
        },
        Schema {
            key: "search.useIgnoreFiles",
            kind: Kind::Bool,
            default: json!(true),
            description: "Honour `.gitignore`, `.ignore` and the global git excludes in search and Quick Open.",
        },
        Schema {
            key: "explorer.excludeGitIgnore",
            kind: Kind::Bool,
            default: json!(false),
            description: "Hide files matched by `.gitignore` in the explorer (otherwise they are shown dimmed).",
        },
        Schema {
            key: "editor.find.seedSearchStringFromSelection",
            kind: Kind::Enum(&["never", "always", "selection"]),
            default: json!("always"),
            description: "Fill the find field from the selection (or the word at the caret with `always`).",
        },
        Schema {
            key: "patina.lsp.enabled",
            kind: Kind::Bool,
            default: json!(true),
            description: "Start language servers for open files (found on PATH or configured in `patina.lsp.servers`; never downloaded).",
        },
        Schema {
            key: "patina.lsp.servers",
            kind: Kind::Object,
            default: json!({}),
            description: "Language servers by name: `command` (list), `languages`, `enabled`, `rootMarkers`, `initializationOptions`, `settings`, `env`. Overrides or adds to the built-in list (rust-analyzer, clangd, gopls, pyright, typescript-language-server, …).",
        },
        Schema {
            key: "editor.hover.enabled",
            kind: Kind::Bool,
            default: json!(true),
            description: "Show hovers (language server information, diagnostics) when the pointer rests over text.",
        },
        Schema {
            key: "editor.hover.delay",
            kind: Kind::Int { min: 0, max: 10000 },
            default: json!(300),
            description: "Milliseconds the pointer rests before a hover shows.",
        },
        Schema {
            key: "editor.suggestOnTriggerCharacters",
            kind: Kind::Bool,
            default: json!(true),
            description: "Ask for completions when typing a trigger character (such as `.`).",
        },
        Schema {
            key: "editor.suggest.insertMode",
            kind: Kind::Enum(&["insert", "replace"]),
            default: json!("insert"),
            description: "Accepting a completion inserts it before the rest of the word (`insert`) or replaces the word (`replace`).",
        },
        Schema {
            key: "editor.acceptSuggestionOnEnter",
            kind: Kind::Enum(&["on", "smart", "off"]),
            default: json!("on"),
            description: "Enter accepts the selected completion (`smart` is treated as `on`).",
        },
        Schema {
            key: "files.eol",
            kind: Kind::Enum(&["\n", "\r\n", "auto"]),
            default: json!("auto"),
            description: "Line ending of new files (`auto`: the platform's).",
        },
        Schema {
            key: "patina.update.checkAutomatically",
            kind: Kind::Bool,
            default: json!(false),
            description: "Ask GitHub once a day whether a newer Patina release exists and show a notice in the status bar. Off by default: without it Patina only checks when you run \"Patina: Check for Updates\". Nothing is downloaded or installed.",
        },
    ]
}

/// Where a value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Default,
    User,
    Workspace,
}

#[derive(Clone, Debug)]
pub struct Settings {
    schema: Vec<Schema>,
    user: Map<String, Value>,
    workspace: Map<String, Value>,
    /// Problems found while loading (shown in the status bar / log).
    pub problems: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self::new()
    }
}

/// Parses JSONC settings text into an object.
pub fn parse_object(text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    let v: Value =
        jsonc_parser::parse_to_serde_value(text, &Default::default()).map_err(|e| e.to_string())?;
    match v {
        Value::Object(m) => Ok(m),
        Value::Null => Ok(Map::new()),
        _ => Err("settings must be a JSON object".into()),
    }
}

/// The user settings file in Patina's config directory.
pub fn user_settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

pub fn user_keybindings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("keybindings.json")
}

/// The workspace settings file (VS Code's location, so repositories that
/// carry `.vscode/settings.json` work unchanged).
pub fn workspace_settings_path(folder: &Path) -> PathBuf {
    folder.join(".vscode").join("settings.json")
}

impl Settings {
    /// The entries of a string → string setting (`files.associations`).
    pub fn str_map(&self, key: &str) -> Vec<(String, String)> {
        match self.get(key) {
            Some(Value::Object(m)) => m
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The enabled globs of a glob → bool setting (`files.exclude`).
    pub fn globs(&self, key: &str) -> Vec<String> {
        match self.get(key) {
            Some(Value::Object(m)) => m
                .iter()
                .filter(|(_, v)| v.as_bool() == Some(true))
                .map(|(k, _)| k.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn new() -> Self {
        Self {
            schema: core_schema(),
            user: Map::new(),
            workspace: Map::new(),
            problems: Vec::new(),
        }
    }

    pub fn schema(&self) -> &[Schema] {
        &self.schema
    }

    fn layer(&mut self, scope: Scope, text: &str, name: &str) {
        let map = match parse_object(text) {
            Ok(m) => m,
            Err(e) => {
                self.problems.push(format!("{name}: {e}"));
                Map::new()
            }
        };
        for (k, v) in &map {
            if let Some(s) = self.schema.iter().find(|s| s.key == k)
                && !s.valid(v)
            {
                self.problems.push(format!(
                    "{name}: invalid value for `{k}`; using the default"
                ));
            }
        }
        match scope {
            Scope::User => self.user = map,
            Scope::Workspace => self.workspace = map,
            Scope::Default => {}
        }
    }

    pub fn set_user_text(&mut self, text: &str) {
        self.layer(Scope::User, text, "settings.json");
    }

    pub fn set_workspace_text(&mut self, text: &str) {
        self.layer(Scope::Workspace, text, ".vscode/settings.json");
    }

    /// Loads both files (missing files are empty).
    pub fn load(config_dir: &Path, folder: Option<&Path>) -> Self {
        let mut s = Settings::new();
        if let Ok(t) = std::fs::read_to_string(user_settings_path(config_dir)) {
            s.set_user_text(&t);
        }
        if let Some(f) = folder
            && let Ok(t) = std::fs::read_to_string(workspace_settings_path(f))
        {
            s.set_workspace_text(&t);
        }
        s
    }

    /// The effective value of `key` and its scope: workspace over user over
    /// default, skipping invalid values of known settings.
    pub fn inspect(&self, key: &str) -> Option<(&Value, Scope)> {
        let schema = self.schema.iter().find(|s| s.key == key);
        let ok = |v: &Value| schema.is_none_or(|s| s.valid(v));
        if let Some(v) = self.workspace.get(key).filter(|v| ok(v)) {
            return Some((v, Scope::Workspace));
        }
        if let Some(v) = self.user.get(key).filter(|v| ok(v)) {
            return Some((v, Scope::User));
        }
        schema.map(|s| (&s.default, Scope::Default))
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.inspect(key).map(|(v, _)| v)
    }

    pub fn bool(&self, key: &str) -> bool {
        self.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn int(&self, key: &str) -> i64 {
        self.get(key).and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn str(&self, key: &str) -> &str {
        self.get(key).and_then(Value::as_str).unwrap_or("")
    }

    /// User settings with workspace settings over them (what language
    /// servers see through `workspace/configuration`).
    pub fn merged(&self) -> Map<String, Value> {
        let mut m = self.user.clone();
        for (k, v) in &self.workspace {
            m.insert(k.clone(), v.clone());
        }
        m
    }

    /// Every key with a value in some scope, for `config.*` context keys.
    pub fn keys(&self) -> Vec<String> {
        let mut k: Vec<String> = self.schema.iter().map(|s| s.key.to_owned()).collect();
        for m in [&self.user, &self.workspace] {
            for key in m.keys() {
                if !key.starts_with('[') && !k.contains(key) {
                    k.push(key.clone());
                }
            }
        }
        k
    }

    /// The defaults as a commented JSON document (for a read-only view).
    pub fn defaults_document(&self) -> String {
        let mut out = String::from("// Patina's core settings and their defaults.\n{\n");
        for (i, s) in self.schema.iter().enumerate() {
            out.push_str(&format!("  // {}\n", s.description));
            let comma = if i + 1 < self.schema.len() { "," } else { "" };
            out.push_str(&format!("  \"{}\": {}{comma}\n", s.key, s.default));
        }
        out.push_str("}\n");
        out
    }
}

/// Sets a string setting in settings text, keeping the rest (comments
/// included): replaces an existing `"key": "…"` or inserts the key after
/// the opening brace.
pub fn set_string_in_text(text: &str, key: &str, value: &str) -> String {
    let esc = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into());
    let pat = format!(r#""{}"\s*:\s*"(?:[^"\\]|\\.)*""#, regex::escape(key));
    if let Ok(re) = regex::Regex::new(&pat)
        && re.is_match(text)
    {
        let line = format!("\"{key}\": {esc}");
        return re.replace(text, regex::NoExpand(&line)).into_owned();
    }
    match text.find('{') {
        Some(i) => {
            let rest = &text[i + 1..];
            let empty = rest.trim_start().starts_with('}');
            let comma = if empty { "" } else { "," };
            format!(
                "{}{{\n    \"{key}\": {esc}{comma}{}",
                &text[..i],
                if empty {
                    format!("\n{}", rest.trim_start())
                } else {
                    rest.to_owned()
                }
            )
        }
        None => format!("{{\n    \"{key}\": {esc}\n}}\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_string_keeps_the_rest() {
        let t = set_string_in_text("", "workbench.colorTheme", "Verdigris Light");
        assert_eq!(
            parse_object(&t).unwrap()["workbench.colorTheme"],
            "Verdigris Light"
        );
        let t = set_string_in_text("{}", "a", "x");
        assert_eq!(parse_object(&t).unwrap()["a"], "x");
        let src = "// mine\n{\n  \"editor.tabSize\": 2,\n  \"workbench.colorTheme\": \"Old \\\"q\\\"\"\n}\n";
        let t = set_string_in_text(src, "workbench.colorTheme", "New");
        assert!(t.starts_with("// mine"));
        let m = parse_object(&t).unwrap();
        assert_eq!(m["workbench.colorTheme"], "New");
        assert_eq!(m["editor.tabSize"], 2);
        let t = set_string_in_text("{ \"b\": 1 }", "a", "x\"y");
        let m = parse_object(&t).unwrap();
        assert_eq!(m["a"], "x\"y");
        assert_eq!(m["b"], 1);
    }

    #[test]
    fn layering_and_validation() {
        let mut s = Settings::new();
        assert_eq!(s.int("editor.tabSize"), 4);
        s.set_user_text(
            r#"{
                // comments and trailing commas are fine
                "editor.tabSize": 2,
                "editor.wordWrap": "on",
                "editor.fontSize": "big",
                "some.extension.setting": [1, 2],
                "[rust]": { "editor.tabSize": 8 },
            }"#,
        );
        assert_eq!(s.int("editor.tabSize"), 2);
        assert_eq!(s.inspect("editor.tabSize").unwrap().1, Scope::User);
        assert_eq!(s.str("editor.wordWrap"), "on");
        // Wrong type: reported, default used.
        assert_eq!(s.int("editor.fontSize"), 14);
        assert_eq!(s.problems.len(), 1, "{:?}", s.problems);
        // Unknown keys are kept.
        assert!(s.get("some.extension.setting").is_some());
        s.set_workspace_text(r#"{ "editor.tabSize": 3 }"#);
        assert_eq!(s.int("editor.tabSize"), 3);
        assert_eq!(s.inspect("editor.tabSize").unwrap().1, Scope::Workspace);
        assert!(s.keys().contains(&"some.extension.setting".to_string()));
        assert!(!s.keys().iter().any(|k| k.starts_with('[')));
    }

    #[test]
    fn bad_files_are_reported() {
        let mut s = Settings::new();
        s.set_user_text("{ \"a\": ");
        assert_eq!(s.problems.len(), 1);
        s.set_user_text("[1]");
        assert_eq!(s.problems.len(), 2);
        assert_eq!(s.int("editor.tabSize"), 4);
        // Any theme name is accepted.
        s.set_user_text(r#"{ "workbench.colorTheme": "Default Light Modern" }"#);
        assert_eq!(s.str("workbench.colorTheme"), "Default Light Modern");
    }

    #[test]
    fn defaults_document_parses() {
        let s = Settings::new();
        let m = parse_object(&s.defaults_document()).unwrap();
        assert_eq!(m.len(), s.schema().len());
    }
}
