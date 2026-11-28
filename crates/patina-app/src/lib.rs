//! The `patina` application: argument parsing, paths, logging and startup
//! orchestration. The binary (`main.rs`) stays a thin wrapper around this.

pub mod cli;
pub mod logging;
pub mod paths;

use std::io;
use std::path::{Path, PathBuf};

/// What the user asked to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// No path: an empty window.
    Empty,
    Folder(PathBuf),
    File(PathBuf),
    /// A path that does not exist yet: opened as a new, unsaved file.
    NewFile(PathBuf),
}

/// Classifies `path`, making it absolute. A missing file is allowed (it is
/// created on save) as long as its parent directory exists.
pub fn resolve_target(path: Option<&Path>) -> io::Result<Target> {
    let Some(path) = path else {
        return Ok(Target::Empty);
    };
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => Ok(Target::Folder(path.canonicalize()?)),
        Ok(_) => Ok(Target::File(path.canonicalize()?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let abs = std::path::absolute(path)?;
            match abs.parent() {
                Some(p) if p.is_dir() => Ok(Target::NewFile(abs)),
                _ => Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{}: no such file or directory", path.display()),
                )),
            }
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_paths() {
        let dir = std::env::temp_dir().join(format!("patina-target-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(resolve_target(None).unwrap(), Target::Empty);
        assert!(matches!(
            resolve_target(Some(&dir)).unwrap(),
            Target::Folder(_)
        ));
        assert!(matches!(
            resolve_target(Some(&file)).unwrap(),
            Target::File(_)
        ));
        assert!(matches!(
            resolve_target(Some(&dir.join("new.rs"))).unwrap(),
            Target::NewFile(_)
        ));
        assert!(resolve_target(Some(&dir.join("missing/dir/x.rs"))).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
