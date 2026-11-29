//! `file://` URIs for paths (RFC 8089, percent-encoded as VS Code does).

use lsp_types::Uri;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Bytes left as they are in a path; everything else is `%XX`.
fn keep(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/')
}

/// The URI string for an absolute path.
pub fn path_to_uri_string(path: &Path) -> String {
    let s = path.to_string_lossy();
    #[cfg(windows)]
    let s = s.replace('\\', "/");
    let mut out = String::with_capacity(s.len() + 8);
    out.push_str("file://");
    if !s.starts_with('/') {
        out.push('/'); // Windows drive letters: file:///C:/…
    }
    for (i, b) in s.bytes().enumerate() {
        if keep(b) || (b == b':' && i == 1 && cfg!(windows)) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn path_to_uri(path: &Path) -> Uri {
    Uri::from_str(&path_to_uri_string(path)).expect("percent-encoded file URI is valid")
}

/// The path of a `file:` URI; `None` for other schemes.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // Skip an authority ("localhost" or empty).
    let rest = match rest.find('/') {
        Some(i) => &rest[i..],
        None => return None,
    };
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(v) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let s = String::from_utf8_lossy(&out).into_owned();
    #[cfg(windows)]
    let s = s.trim_start_matches('/').replace('/', "\\");
    Some(PathBuf::from(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for p in ["/home/a b/c#d.rs", "/tmp/ü/x%y.rs", "/plain/path_1-2.~"] {
            let u = path_to_uri_string(Path::new(p));
            assert!(u.starts_with("file:///"), "{u}");
            assert!(!u.contains(' ') && !u.contains('#'), "{u}");
            assert_eq!(uri_to_path(&u).unwrap(), PathBuf::from(p));
            // lsp-types accepts it.
            path_to_uri(Path::new(p));
        }
        assert_eq!(
            uri_to_path("file://localhost/etc/hosts").unwrap(),
            PathBuf::from("/etc/hosts")
        );
        assert_eq!(uri_to_path("untitled:Untitled-1"), None);
    }
}
