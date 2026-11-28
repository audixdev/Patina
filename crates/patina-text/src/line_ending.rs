//! Line endings.

use crate::Buffer;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
    /// Classic Mac OS; rare, but preserved.
    Cr,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }

    /// The platform default for new files.
    pub fn native() -> Self {
        if cfg!(windows) {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        }
    }

    /// Majority line ending among the first `max_lines` lines; `None` if
    /// there are no line breaks.
    pub fn detect(buf: &Buffer, max_lines: usize) -> Option<Self> {
        let mut counts = LineEndingCounts::default();
        for line in buf.rope().lines().take(max_lines) {
            let n = line.len_chars();
            if n == 0 {
                continue;
            }
            match (line.char(n - 1), n >= 2 && line.char(n - 2) == '\r') {
                ('\n', true) => counts.crlf += 1,
                ('\n', false) => counts.lf += 1,
                ('\r', _) => counts.cr += 1,
                _ => {}
            }
        }
        counts.majority()
    }
}

/// Line-ending tallies, e.g. gathered while loading a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineEndingCounts {
    pub lf: usize,
    pub crlf: usize,
    pub cr: usize,
}

impl LineEndingCounts {
    pub fn majority(&self) -> Option<LineEnding> {
        let max = self.lf.max(self.crlf).max(self.cr);
        if max == 0 {
            None
        } else if self.lf == max {
            Some(LineEnding::Lf)
        } else if self.crlf == max {
            Some(LineEnding::CrLf)
        } else {
            Some(LineEnding::Cr)
        }
    }

    /// More than one kind present.
    pub fn is_mixed(&self) -> bool {
        [self.lf, self.crlf, self.cr]
            .iter()
            .filter(|&&n| n > 0)
            .count()
            > 1
    }
}
