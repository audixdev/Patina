//! Update check: asks GitHub's "latest release" API whether a newer
//! Patina exists. Nothing is downloaded or installed; a newer release
//! shows a notice that links to its release page.
//!
//! The network rule (`CLAUDE.md`) allows only opt-in update checks: the
//! automatic daily check runs only with `patina.update.checkAutomatically`
//! on, and "Patina: Check for Updates" asks once when the user runs it.
//! The request goes through the system's `curl` (no HTTP/TLS stack in the
//! binary; ADR 0005) and sends only a generic `User-Agent` with the version.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The running version (the workspace version, same as `patina --version`).
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// `https://github.com/<owner>/<repo>` (the workspace's `repository`).
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The automatic check runs at most this often (per machine: the time of
/// the last attempt is shared through the state directory).
pub const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Network timeout for one check.
const TIMEOUT_SECS: u32 = 20;

/// A published release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// The tag (`0.5.1` or `v0.5.1`).
    pub version: String,
    /// The release page.
    pub url: String,
}

impl Release {
    /// Newer than the running version.
    pub fn is_newer(&self) -> bool {
        is_newer(&self.version, CURRENT)
    }

    /// The version without a leading `v`.
    pub fn display_version(&self) -> &str {
        self.version.strip_prefix('v').unwrap_or(&self.version)
    }
}

/// What the last check found (`<state>/update.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    /// Unix seconds of the last attempt (successful or not).
    pub checked_at: u64,
    /// The latest release the last successful check saw.
    pub latest: Option<Release>,
}

impl UpdateState {
    /// Whether the automatic check is due at `now` (Unix seconds). A clock
    /// that went backwards makes it due rather than waiting for years.
    pub fn due(&self, now: u64) -> bool {
        now < self.checked_at || now - self.checked_at >= INTERVAL.as_secs()
    }

    /// Seconds until the next automatic check is due.
    pub fn wait(&self, now: u64) -> u64 {
        if self.due(now) {
            0
        } else {
            self.checked_at + INTERVAL.as_secs() - now
        }
    }
}

pub fn state_path(state_dir: &Path) -> PathBuf {
    state_dir.join("update.json")
}

pub fn load_state(state_dir: &Path) -> UpdateState {
    crate::state::read_json(&state_path(state_dir)).unwrap_or_default()
}

pub fn save_state(state_dir: &Path, s: &UpdateState) -> std::io::Result<()> {
    crate::state::write_json(&state_path(state_dir), s)
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `https://api.github.com/repos/<owner>/<repo>/releases/latest`.
pub fn api_url() -> String {
    let path = REPOSITORY
        .trim_end_matches('/')
        .trim_start_matches("https://github.com/");
    format!("https://api.github.com/repos/{path}/releases/latest")
}

/// The releases page (when there is no specific release to link to).
pub fn releases_url() -> String {
    format!("{}/releases", REPOSITORY.trim_end_matches('/'))
}

/// A semantic version (`MAJOR.MINOR.PATCH[-PRE][+BUILD]`, optional `v`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    core: [u64; 3],
    pre: Vec<String>,
}

fn parse_version(s: &str) -> Option<Version> {
    let s = s.trim();
    let s = s.strip_prefix('v').unwrap_or(s);
    let s = s.split_once('+').map_or(s, |(v, _)| v);
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, p.split('.').map(str::to_owned).collect()),
        Some(_) => return None,
        None => (s, Vec::new()),
    };
    let mut parts = core.split('.');
    let mut n = [0u64; 3];
    for slot in &mut n {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = p.parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(Version { core: n, pre })
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core.cmp(&other.core).then_with(|| {
            // A pre-release sorts before its release (semver §11).
            match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if o != Ordering::Equal {
                            return o;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Whether `latest` is a newer version than `current`. Tags that are not
/// versions never count as newer.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// Reads the API's answer. The link must point at this repository's
/// releases, so the notice never opens anything else.
pub fn parse_release(json: &str) -> Result<Release, String> {
    #[derive(Deserialize)]
    struct Api {
        tag_name: String,
        html_url: String,
        #[serde(default)]
        draft: bool,
    }
    let a: Api = serde_json::from_str(json).map_err(|e| format!("unexpected answer: {e}"))?;
    if a.draft {
        return Err("the latest release is a draft".into());
    }
    let prefix = format!("{}/releases/", REPOSITORY.trim_end_matches('/'));
    if !a.html_url.starts_with(&prefix) {
        return Err(format!("unexpected release link: {}", a.html_url));
    }
    Ok(Release {
        version: a.tag_name,
        url: a.html_url,
    })
}

/// Asks GitHub for the latest release (blocking; call it off the UI
/// thread).
pub fn fetch() -> Result<Release, String> {
    let out = std::process::Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--max-time",
            &TIMEOUT_SECS.to_string(),
            "--max-filesize",
            "1000000",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "X-GitHub-Api-Version: 2022-11-28",
            "-A",
            &format!("Patina/{CURRENT}"),
            &api_url(),
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "curl is not installed".to_owned(),
            _ => format!("cannot run curl: {e}"),
        })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim().trim_start_matches("curl: ");
        // `releases/latest` is 404 until the first release is published.
        if err.contains("404") {
            return Err("no published release found".into());
        }
        return Err(if err.is_empty() {
            format!("curl failed ({})", out.status)
        } else {
            err.to_owned()
        });
    }
    parse_release(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("0.5.1", "0.5.0"));
        assert!(is_newer("v0.5.1", "0.5.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("0.5.0", "0.5.0"));
        assert!(!is_newer("0.4.9", "0.5.0"));
        // Pre-releases sort before their release.
        assert!(is_newer("0.6.0", "0.6.0-beta.1"));
        assert!(!is_newer("0.6.0-beta.1", "0.6.0"));
        assert!(is_newer("0.6.0-beta.2", "0.6.0-beta.1"));
        assert!(is_newer("0.6.0-beta.10", "0.6.0-beta.9"));
        assert!(is_newer("0.6.0-beta", "0.6.0-alpha"));
        assert!(is_newer("0.6.0-alpha.1", "0.6.0-alpha"));
        // Build metadata is ignored.
        assert!(!is_newer("0.5.0+abc", "0.5.0"));
        // Not versions: never newer.
        for bad in ["nightly", "0.5", "0.5.1.2", "0.5.x", "", "0.5.1-", "v"] {
            assert!(!is_newer(bad, "0.0.1"), "{bad}");
        }
    }

    #[test]
    fn release_answer() {
        let url = format!("{REPOSITORY}/releases/tag/0.5.1");
        let json = format!(r#"{{"tag_name":"0.5.1","html_url":"{url}","draft":false,"x":1}}"#);
        assert_eq!(
            parse_release(&json),
            Ok(Release {
                version: "0.5.1".into(),
                url
            })
        );
        let other = r#"{"tag_name":"9.9.9","html_url":"https://example.com/releases/x"}"#;
        assert!(parse_release(other).is_err());
        assert!(parse_release("{}").is_err());
        assert!(parse_release("not json").is_err());
    }

    #[test]
    fn due_once_a_day() {
        let day = INTERVAL.as_secs();
        let s = UpdateState::default();
        assert!(s.due(10 * day));
        let s = UpdateState {
            checked_at: 10 * day,
            latest: None,
        };
        assert!(!s.due(10 * day + 60));
        assert_eq!(s.wait(10 * day + 60), day - 60);
        assert!(s.due(11 * day));
        // The clock went backwards.
        assert!(s.due(day));
        assert_eq!(s.wait(day), 0);
    }

    #[test]
    fn urls() {
        assert!(api_url().starts_with("https://api.github.com/repos/"));
        assert!(api_url().ends_with("/releases/latest"));
        assert!(!api_url().contains("github.com/repos/https"));
        assert!(releases_url().ends_with("/releases"));
    }

    #[test]
    fn state_round_trip() {
        let dir = std::env::temp_dir().join(format!("patina-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_state(&dir), UpdateState::default());
        let s = UpdateState {
            checked_at: 42,
            latest: Some(Release {
                version: "1.2.3".into(),
                url: "u".into(),
            }),
        };
        save_state(&dir, &s).unwrap();
        assert_eq!(load_state(&dir), s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
