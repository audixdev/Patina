//! Workbench state that survives restarts: the layout per workspace
//! (side bar, panel, editor groups and their open files) and global state
//! (recently used commands). Stored as JSON under the state directory:
//! `workbench.json` and `workspaces/<hash>.json` (FNV-1a of the folder
//! path; the path is stored inside and checked on load).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GroupState {
    /// Open files (untitled editors are not restored).
    pub files: Vec<PathBuf>,
    pub active: usize,
    /// Relative width (flex weight).
    pub weight: f32,
}

impl Default for GroupState {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            active: 0,
            weight: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutState {
    pub folder: Option<PathBuf>,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    /// The side bar view (`workbench.view.explorer`, …).
    pub sidebar_view: String,
    pub panel_visible: bool,
    pub panel_height: f32,
    pub panel_view: String,
    pub groups: Vec<GroupState>,
    pub active_group: usize,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            folder: None,
            sidebar_visible: true,
            sidebar_width: 260.0,
            sidebar_view: "workbench.view.explorer".into(),
            panel_visible: false,
            panel_height: 220.0,
            panel_view: "workbench.panel.markers".into(),
            groups: vec![GroupState::default()],
            active_group: 0,
        }
    }
}

impl LayoutState {
    /// Clamps sizes and indices after loading (files may be hand-edited).
    pub fn sanitize(mut self) -> Self {
        self.sidebar_width = finite_or(self.sidebar_width, 260.0).clamp(120.0, 1200.0);
        self.panel_height = finite_or(self.panel_height, 220.0).clamp(80.0, 1200.0);
        if self.groups.is_empty() {
            self.groups.push(GroupState::default());
        }
        self.groups.truncate(8);
        for g in &mut self.groups {
            g.weight = finite_or(g.weight, 1.0).clamp(0.05, 20.0);
            g.active = g.active.min(g.files.len().saturating_sub(1));
        }
        self.active_group = self.active_group.min(self.groups.len() - 1);
        self
    }
}

fn finite_or(v: f32, d: f32) -> f32 {
    if v.is_finite() { v } else { d }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalState {
    pub recent_commands: Vec<String>,
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The layout file for `folder` (or for windows without a folder).
pub fn layout_path(state_dir: &Path, folder: Option<&Path>) -> PathBuf {
    let name = match folder {
        Some(f) => format!("{:016x}.json", fnv1a(f.as_os_str().as_encoded_bytes())),
        None => "empty.json".into(),
    };
    state_dir.join("workspaces").join(name)
}

pub fn global_path(state_dir: &Path) -> PathBuf {
    state_dir.join("workbench.json")
}

pub(crate) fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!(path = %path.display(), "ignoring unreadable state: {e}");
            None
        }
    }
}

/// Writes atomically (temp file + rename) so a crash never leaves half a
/// file.
pub(crate) fn write_json<T: Serialize>(path: &Path, v: &T) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let text = serde_json::to_string_pretty(v).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

pub fn load_layout(state_dir: &Path, folder: Option<&Path>) -> LayoutState {
    let path = layout_path(state_dir, folder);
    read_json::<LayoutState>(&path)
        .filter(|l| l.folder.as_deref() == folder)
        .unwrap_or_else(|| LayoutState {
            folder: folder.map(Path::to_path_buf),
            ..LayoutState::default()
        })
        .sanitize()
}

pub fn save_layout(state_dir: &Path, layout: &LayoutState) -> std::io::Result<()> {
    // Sanitise first: serde_json writes NaN as null, which would not load.
    let l = layout.clone().sanitize();
    write_json(&layout_path(state_dir, l.folder.as_deref()), &l)
}

pub fn load_global(state_dir: &Path) -> GlobalState {
    read_json(&global_path(state_dir)).unwrap_or_default()
}

pub fn save_global(state_dir: &Path, g: &GlobalState) -> std::io::Result<()> {
    write_json(&global_path(state_dir), g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_sanitize() {
        let dir = std::env::temp_dir().join(format!("patina-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = Path::new("/some/project");
        let mut l = load_layout(&dir, Some(folder));
        assert_eq!(
            l,
            LayoutState {
                folder: Some(folder.into()),
                ..Default::default()
            }
        );
        l.sidebar_width = 333.0;
        l.groups.push(GroupState {
            files: vec!["/some/project/a.rs".into()],
            active: 5,
            weight: f32::NAN,
        });
        save_layout(&dir, &l).unwrap();
        let back = load_layout(&dir, Some(folder));
        assert_eq!(back.sidebar_width, 333.0);
        assert_eq!(back.groups[1].active, 0);
        assert_eq!(back.groups[1].weight, 1.0);
        // Another folder gets its own (default) layout.
        assert_eq!(
            load_layout(&dir, Some(Path::new("/other"))).sidebar_width,
            260.0
        );
        let g = GlobalState {
            recent_commands: vec!["a".into()],
        };
        save_global(&dir, &g).unwrap();
        assert_eq!(load_global(&dir), g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hash_is_stable() {
        // FNV-1a test vector.
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
