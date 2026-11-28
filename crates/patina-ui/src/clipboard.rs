//! Clipboard access for widgets: the regular clipboard and, on Linux, the
//! primary selection (select to copy, middle-click to paste).
//!
//! Widgets reach it through [`crate::EventCx::clipboard`]. The [`Ui`]
//! starts with a [`MemoryClipboard`] (tests, headless use); [`crate::run`]
//! installs a [`SystemClipboard`], which opens the platform clipboard on
//! first use so it stays off the startup path.
//!
//! [`Ui`]: crate::Ui

/// Which clipboard to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClipboardKind {
    /// Explicit cut, copy and paste.
    Clipboard,
    /// The primary selection (X11 and Wayland). Where a platform has none,
    /// it is kept in memory, so middle-click paste still works within
    /// Patina.
    Primary,
}

pub trait Clipboard {
    /// The clipboard's text, if it holds any.
    fn get(&mut self, kind: ClipboardKind) -> Option<String>;
    fn set(&mut self, kind: ClipboardKind, text: String);
}

/// An in-process clipboard.
#[derive(Clone, Debug, Default)]
pub struct MemoryClipboard {
    pub clipboard: Option<String>,
    pub primary: Option<String>,
}

impl MemoryClipboard {
    fn slot(&mut self, kind: ClipboardKind) -> &mut Option<String> {
        match kind {
            ClipboardKind::Clipboard => &mut self.clipboard,
            ClipboardKind::Primary => &mut self.primary,
        }
    }
}

impl Clipboard for MemoryClipboard {
    fn get(&mut self, kind: ClipboardKind) -> Option<String> {
        self.slot(kind).clone()
    }

    fn set(&mut self, kind: ClipboardKind, text: String) {
        *self.slot(kind) = Some(text);
    }
}

/// The platform clipboard via `arboard` (Wayland data-control, X11,
/// macOS, Windows). Opened lazily; if it cannot be opened, falls back to
/// an in-memory clipboard and logs a warning once.
#[derive(Default)]
pub struct SystemClipboard {
    inner: Option<arboard::Clipboard>,
    failed: bool,
    fallback: MemoryClipboard,
}

impl SystemClipboard {
    pub fn new() -> Self {
        Self::default()
    }

    fn open(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.inner.is_none() && !self.failed {
            let t = std::time::Instant::now();
            match arboard::Clipboard::new() {
                Ok(c) => {
                    tracing::debug!(ms = t.elapsed().as_secs_f64() * 1e3, "clipboard opened");
                    self.inner = Some(c);
                }
                Err(e) => {
                    tracing::warn!("clipboard unavailable, using an in-memory one: {e}");
                    self.failed = true;
                }
            }
        }
        self.inner.as_mut()
    }
}

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "android", target_os = "emscripten"))
))]
fn linux_kind(kind: ClipboardKind) -> arboard::LinuxClipboardKind {
    match kind {
        ClipboardKind::Clipboard => arboard::LinuxClipboardKind::Clipboard,
        ClipboardKind::Primary => arboard::LinuxClipboardKind::Primary,
    }
}

impl Clipboard for SystemClipboard {
    fn get(&mut self, kind: ClipboardKind) -> Option<String> {
        let Some(c) = self.open() else {
            return self.fallback.get(kind);
        };
        #[cfg(all(
            unix,
            not(any(target_os = "macos", target_os = "android", target_os = "emscripten"))
        ))]
        let r = {
            use arboard::GetExtLinux;
            c.get().clipboard(linux_kind(kind)).text()
        };
        #[cfg(not(all(
            unix,
            not(any(target_os = "macos", target_os = "android", target_os = "emscripten"))
        )))]
        let r = match kind {
            ClipboardKind::Clipboard => c.get_text(),
            ClipboardKind::Primary => return self.fallback.get(kind),
        };
        match r {
            Ok(t) => Some(t),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(e) => {
                tracing::debug!(?kind, "clipboard read failed: {e}");
                // Primary may be unsupported (old compositors): use ours.
                self.fallback.get(kind)
            }
        }
    }

    fn set(&mut self, kind: ClipboardKind, text: String) {
        self.fallback.set(kind, text.clone());
        let Some(c) = self.open() else { return };
        #[cfg(all(
            unix,
            not(any(target_os = "macos", target_os = "android", target_os = "emscripten"))
        ))]
        let r = {
            use arboard::SetExtLinux;
            c.set().clipboard(linux_kind(kind)).text(text)
        };
        #[cfg(not(all(
            unix,
            not(any(target_os = "macos", target_os = "android", target_os = "emscripten"))
        )))]
        let r = match kind {
            ClipboardKind::Clipboard => c.set_text(text),
            ClipboardKind::Primary => Ok(()),
        };
        if let Err(e) = r {
            tracing::debug!(?kind, "clipboard write failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_clipboard_keeps_kinds_apart() {
        let mut c = MemoryClipboard::default();
        assert_eq!(c.get(ClipboardKind::Clipboard), None);
        c.set(ClipboardKind::Clipboard, "a".into());
        c.set(ClipboardKind::Primary, "b".into());
        assert_eq!(c.get(ClipboardKind::Clipboard).as_deref(), Some("a"));
        assert_eq!(c.get(ClipboardKind::Primary).as_deref(), Some("b"));
    }
}
