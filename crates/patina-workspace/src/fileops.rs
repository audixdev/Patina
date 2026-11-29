//! File operations for the explorer: new file / folder, rename, move to
//! the trash, delete permanently.
//!
//! The trash follows the freedesktop.org Trash specification (home trash,
//! `$XDG_DATA_HOME/Trash`) on Linux and the BSDs. Files on another file
//! system than the home trash are not moved (that needs the per-volume
//! `$topdir/.Trash-$uid`, not implemented yet): [`trash`] returns
//! [`TrashError::Unsupported`] and the caller offers to delete permanently.
//! On macOS and Windows the trash is not implemented yet either.

use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum TrashError {
    /// No trash for this file here; delete permanently instead?
    Unsupported(String),
    Io(io::Error),
}

impl std::fmt::Display for TrashError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TrashError::Unsupported(s) => write!(f, "{s}"),
            TrashError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// Checks a new file or folder name typed by the user.
pub fn validate_name(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("A file or folder name must be provided.".into());
    }
    if n == "." || n == ".." {
        return Err(format!(
            "The name {n} is not valid as a file or folder name."
        ));
    }
    if n.contains('\0') {
        return Err("Names cannot contain NUL characters.".into());
    }
    if n.starts_with('/') {
        return Err("A file or folder name cannot start with a slash.".into());
    }
    Ok(())
}

/// Creates an empty file at `dir/name` (`name` may contain `/` to create
/// folders on the way, as in VS Code). Fails if it exists.
pub fn create_file(dir: &Path, name: &str) -> io::Result<PathBuf> {
    validate_name(name).map_err(io::Error::other)?;
    let p = dir.join(name.trim());
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&p)?;
    Ok(p)
}

/// Creates the folder `dir/name` (and its parents). Fails if it exists.
pub fn create_dir(dir: &Path, name: &str) -> io::Result<PathBuf> {
    validate_name(name).map_err(io::Error::other)?;
    let p = dir.join(name.trim());
    if p.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("A file or folder {} already exists", p.display()),
        ));
    }
    std::fs::create_dir_all(&p)?;
    Ok(p)
}

/// Renames `from` to `new_name` in the same folder. Fails if the target
/// exists (unless only the case changes).
pub fn rename(from: &Path, new_name: &str) -> io::Result<PathBuf> {
    validate_name(new_name).map_err(io::Error::other)?;
    let parent = from.parent().unwrap_or(Path::new("/"));
    let to = parent.join(new_name.trim());
    let case_only = from
        .file_name()
        .is_some_and(|n| n.to_string_lossy().to_lowercase() == new_name.trim().to_lowercase());
    if to.exists() && !case_only {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("A file or folder {} already exists", to.display()),
        ));
    }
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::rename(from, &to)?;
    Ok(to)
}

/// Deletes a file or a folder with its contents. Not undoable.
pub fn delete_permanently(path: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// The home trash directory (`$XDG_DATA_HOME/Trash`).
#[cfg(all(unix, not(target_os = "macos")))]
fn home_trash() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(data.join("Trash"))
}

/// Moves `path` to the trash.
pub fn trash(path: &Path) -> Result<(), TrashError> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let trash =
            home_trash().ok_or_else(|| TrashError::Unsupported("No home directory".into()))?;
        trash_into(&trash, path, &deletion_date())
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = path;
        Err(TrashError::Unsupported(
            "Moving to the trash is not supported on this platform yet".into(),
        ))
    }
}

/// Moves `path` into the trash at `trash` with a `.trashinfo` record.
pub fn trash_into(trash: &Path, path: &Path, date: &str) -> Result<(), TrashError> {
    let abs = std::path::absolute(path).map_err(TrashError::Io)?;
    let files = trash.join("files");
    let info = trash.join("info");
    std::fs::create_dir_all(&files).map_err(TrashError::Io)?;
    std::fs::create_dir_all(&info).map_err(TrashError::Io)?;
    let base = abs
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    // Reserve a unique name by creating the info file first (spec).
    let mut k = 1;
    let (name, info_path) = loop {
        let name = if k == 1 {
            base.clone()
        } else {
            format!("{base}.{k}")
        };
        let ip = info.join(format!("{name}.trashinfo"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&ip)
        {
            Ok(mut f) => {
                use std::io::Write;
                let body = format!(
                    "[Trash Info]\nPath={}\nDeletionDate={date}\n",
                    percent_encode(&abs.to_string_lossy())
                );
                f.write_all(body.as_bytes()).map_err(TrashError::Io)?;
                break (name, ip);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => k += 1,
            Err(e) => return Err(TrashError::Io(e)),
        }
        if k > 10_000 {
            return Err(TrashError::Io(io::Error::other(
                "trash is full of this name",
            )));
        }
    };
    if let Err(e) = std::fs::rename(&abs, files.join(&name)) {
        let _ = std::fs::remove_file(&info_path);
        // EXDEV: another file system.
        return Err(if e.raw_os_error() == Some(18) {
            TrashError::Unsupported(format!(
                "{} is on another file system than the trash",
                abs.display()
            ))
        } else {
            TrashError::Io(e)
        });
    }
    Ok(())
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `YYYY-MM-DDThh:mm:ss`. The spec asks for local time; this is UTC
/// (no time zone database without a new dependency). File managers only
/// show it.
fn deletion_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc(secs)
}

/// Civil date from Unix seconds (Howard Hinnant's algorithm).
pub fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ignores::tests::scratch;

    #[test]
    fn create_rename_delete() {
        let d = scratch("fileops");
        let f = create_file(&d, "a/b/new.txt").unwrap();
        assert!(f.is_file());
        assert!(create_file(&d, "a/b/new.txt").is_err());
        assert!(create_file(&d, "  ").is_err());
        let dir = create_dir(&d, "folder").unwrap();
        assert!(dir.is_dir());
        assert!(create_dir(&d, "folder").is_err());
        let r = rename(&f, "renamed.txt").unwrap();
        assert_eq!(r, d.join("a/b/renamed.txt"));
        assert!(!f.exists());
        std::fs::write(d.join("a/b/other.txt"), "").unwrap();
        assert!(rename(&r, "other.txt").is_err());
        assert!(rename(&r, "RENAMED.txt").is_ok(), "case-only rename");
        delete_permanently(&d.join("a")).unwrap();
        assert!(!d.join("a").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn trash_with_info_and_unique_names() {
        let d = scratch("trash");
        let t = d.join("Trash");
        for _ in 0..2 {
            std::fs::write(d.join("x y.txt"), "data").unwrap();
            trash_into(&t, &d.join("x y.txt"), "2026-11-29T10:00:00").unwrap();
        }
        assert!(t.join("files/x y.txt").is_file());
        assert!(t.join("files/x y.txt.2").is_file());
        let info = std::fs::read_to_string(t.join("info/x y.txt.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/"));
        assert!(info.contains("x%20y.txt\nDeletionDate=2026-11-29T10:00:00\n"));
        assert!(!d.join("x y.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn utc_dates() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00");
        assert_eq!(format_utc(1_795_000_000), "2026-11-18T11:06:40");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00");
    }
}
