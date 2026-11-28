//! Loading and saving text files.
//!
//! * Encoding: BOM (UTF-8, UTF-16LE/BE) first; else valid UTF-8; else a
//!   guess by `chardetng` over the first 64 KiB. Files with NUL bytes in
//!   that window are treated as binary.
//! * Decoding streams into the rope in 1 MiB chunks, so a 100 MB file never
//!   exists as one big `String`.
//! * Undecodable bytes become U+FFFD and mark the file `lossy` (and
//!   read-only): saving it would silently corrupt data.
//! * Line endings are counted while decoding and preserved: the buffer
//!   keeps them as they were.
//! * Saving refuses characters the file's encoding cannot represent, writes
//!   to a temporary file next to the target and renames it into place
//!   (atomic on POSIX). Symlinks are followed; hard-linked files are
//!   rewritten in place so the link survives.

use crate::line_ending::LineEndingCounts;
use crate::{Buffer, LineEnding};
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{CoderResult, EncoderResult, Encoding, UTF_8, UTF_16BE, UTF_16LE};
use ropey::RopeBuilder;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

/// Bytes inspected for BOM, binary content and encoding detection.
pub const SNIFF_LEN: usize = 64 * 1024;
const CHUNK: usize = 1 << 20;

/// An encoding plus whether the file starts with a byte order mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextEncoding {
    pub encoding: &'static Encoding,
    pub bom: bool,
}

impl TextEncoding {
    pub const UTF8: Self = Self {
        encoding: UTF_8,
        bom: false,
    };

    /// WHATWG name, e.g. `UTF-8`, `windows-1252`, `Shift_JIS`.
    pub fn name(&self) -> &'static str {
        self.encoding.name()
    }
}

impl Default for TextEncoding {
    fn default() -> Self {
        Self::UTF8
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LoadOptions {
    /// Files at least this big are flagged `large` (the UI may disable
    /// expensive features such as highlighting).
    pub large_file_threshold: u64,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            large_file_threshold: 64 * 1024 * 1024,
        }
    }
}

/// Result of decoding bytes into a buffer.
#[derive(Debug)]
pub struct Decoded {
    pub buffer: Buffer,
    pub encoding: TextEncoding,
    pub line_endings: LineEndingCounts,
    /// Some bytes could not be decoded and were replaced by U+FFFD.
    pub lossy: bool,
}

impl Decoded {
    /// The dominant line ending, if the text has any line breaks.
    pub fn line_ending(&self) -> Option<LineEnding> {
        self.line_endings.majority()
    }
}

#[derive(Debug)]
pub struct LoadedFile {
    pub path: PathBuf,
    pub decoded: Decoded,
    pub len_bytes: u64,
    /// No write permission, or `lossy`.
    pub read_only: bool,
    pub large: bool,
}

#[derive(Debug)]
pub enum LoadError {
    Io(io::Error),
    /// NUL bytes in the first 64 KiB and no UTF-16 BOM.
    Binary,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Io(e) => e.fmt(f),
            LoadError::Binary => f.write_str("the file appears to be binary"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<io::Error> for LoadError {
    fn from(e: io::Error) -> Self {
        LoadError::Io(e)
    }
}

#[derive(Debug)]
pub enum SaveError {
    Io(io::Error),
    /// `ch` (at char index `char_idx`) has no representation in `encoding`.
    Unencodable {
        encoding: &'static str,
        ch: char,
        char_idx: usize,
    },
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Io(e) => e.fmt(f),
            SaveError::Unencodable {
                encoding,
                ch,
                char_idx,
            } => write!(
                f,
                "{ch:?} (U+{:04X}, at character {char_idx}) cannot be saved as {encoding}",
                *ch as u32
            ),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        SaveError::Io(e)
    }
}

pub fn load(path: &Path, opts: &LoadOptions) -> Result<LoadedFile, LoadError> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    let decoded = decode(&mut file)?;
    let len = meta.len();
    Ok(LoadedFile {
        path: path.to_path_buf(),
        read_only: meta.permissions().readonly() || decoded.lossy,
        large: len >= opts.large_file_threshold,
        len_bytes: len,
        decoded,
    })
}

fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Picks the encoding from the first bytes: `(encoding, bom length)`.
fn sniff(head: &[u8], complete: bool) -> Result<(&'static Encoding, usize), LoadError> {
    if let Some(found) = Encoding::for_bom(head) {
        return Ok(found);
    }
    if head.contains(&0) {
        return Err(LoadError::Binary);
    }
    let utf8 = match std::str::from_utf8(head) {
        Ok(_) => true,
        // A sequence cut off by the sniff window is fine.
        Err(e) => e.error_len().is_none() && !complete,
    };
    if utf8 {
        return Ok((UTF_8, 0));
    }
    let mut det = EncodingDetector::new(Iso2022JpDetection::Deny);
    det.feed(head, complete);
    Ok((det.guess(None, Utf8Detection::Allow), 0))
}

/// Decodes everything `reader` yields.
pub fn decode(reader: &mut impl Read) -> Result<Decoded, LoadError> {
    let mut head = vec![0; SNIFF_LEN];
    let n = read_full(reader, &mut head)?;
    head.truncate(n);
    let complete = n < SNIFF_LEN;
    let (encoding, bom_len) = sniff(&head, complete)?;

    let mut sink = Sink {
        decoder: encoding.new_decoder_without_bom_handling(),
        builder: RopeBuilder::new(),
        out: String::new(),
        eol: EolCounter::default(),
        lossy: false,
    };
    sink.feed(&head[bom_len..], complete);
    if !complete {
        let mut buf = vec![0; CHUNK];
        loop {
            let n = read_full(reader, &mut buf)?;
            sink.feed(&buf[..n], n == 0);
            if n == 0 {
                break;
            }
        }
    }
    sink.eol.finish();
    Ok(Decoded {
        buffer: Buffer::from_builder(sink.builder),
        encoding: TextEncoding {
            encoding,
            bom: bom_len > 0,
        },
        line_endings: sink.eol.counts,
        lossy: sink.lossy,
    })
}

struct Sink {
    decoder: encoding_rs::Decoder,
    builder: RopeBuilder,
    out: String,
    eol: EolCounter,
    lossy: bool,
}

impl Sink {
    fn feed(&mut self, src: &[u8], last: bool) {
        self.out.clear();
        let need = self
            .decoder
            .max_utf8_buffer_length(src.len())
            .unwrap_or(src.len() * 3 + 16);
        self.out.reserve(need);
        let (res, read, had_errors) = self.decoder.decode_to_string(src, &mut self.out, last);
        debug_assert!(res == CoderResult::InputEmpty && read == src.len());
        self.lossy |= had_errors;
        self.eol.feed(&self.out);
        self.builder.append(&self.out);
    }
}

/// Counts LF / CRLF / CR across chunk boundaries.
#[derive(Default)]
struct EolCounter {
    counts: LineEndingCounts,
    pending_cr: bool,
}

impl EolCounter {
    fn feed(&mut self, s: &str) {
        let b = s.as_bytes();
        if b.is_empty() {
            return;
        }
        let mut lf_taken = 0;
        if self.pending_cr {
            self.pending_cr = false;
            if b[0] == b'\n' {
                self.counts.crlf += 1;
                lf_taken = 1;
            } else {
                self.counts.cr += 1;
            }
        }
        let lf_total = b.iter().filter(|&&c| c == b'\n').count();
        let mut crlf = 0;
        for (i, _) in s.match_indices('\r') {
            match b.get(i + 1) {
                Some(b'\n') => crlf += 1,
                Some(_) => self.counts.cr += 1,
                None => self.pending_cr = true,
            }
        }
        self.counts.crlf += crlf;
        self.counts.lf += lf_total - crlf - lf_taken;
    }

    fn finish(&mut self) {
        if self.pending_cr {
            self.counts.cr += 1;
            self.pending_cr = false;
        }
    }
}

/// Writes `buffer` in `enc` (with its BOM, if any).
pub fn encode(buffer: &Buffer, enc: TextEncoding, w: &mut impl Write) -> Result<(), SaveError> {
    let e = enc.encoding;
    if enc.bom {
        let bom: &[u8] = if e == UTF_8 {
            &[0xEF, 0xBB, 0xBF]
        } else if e == UTF_16LE {
            &[0xFF, 0xFE]
        } else if e == UTF_16BE {
            &[0xFE, 0xFF]
        } else {
            &[]
        };
        w.write_all(bom)?;
    }
    if e == UTF_8 {
        for chunk in buffer.rope().chunks() {
            w.write_all(chunk.as_bytes())?;
        }
        return Ok(());
    }
    if e == UTF_16LE || e == UTF_16BE {
        // encoding_rs only decodes UTF-16 (WHATWG); encode it ourselves.
        let mut v = Vec::new();
        for chunk in buffer.rope().chunks() {
            v.clear();
            for u in chunk.encode_utf16() {
                v.extend_from_slice(&if e == UTF_16LE {
                    u.to_le_bytes()
                } else {
                    u.to_be_bytes()
                });
            }
            w.write_all(&v)?;
        }
        return Ok(());
    }
    let mut encoder = e.new_encoder();
    let mut out = vec![0u8; 64 * 1024];
    let mut consumed_chars = 0;
    let chunks = buffer
        .rope()
        .chunks()
        .map(|c| (c, false))
        .chain([("", true)]);
    for (chunk, last) in chunks {
        let mut src = chunk;
        loop {
            let (res, read, written) =
                encoder.encode_from_utf8_without_replacement(src, &mut out, last);
            w.write_all(&out[..written])?;
            consumed_chars += src[..read].chars().count();
            src = &src[read..];
            match res {
                EncoderResult::InputEmpty => break,
                EncoderResult::OutputFull => {}
                EncoderResult::Unmappable(ch) => {
                    return Err(SaveError::Unencodable {
                        encoding: e.name(),
                        ch,
                        char_idx: consumed_chars - 1,
                    });
                }
            }
        }
    }
    Ok(())
}

/// Saves `buffer` to `path` in `enc`. See the module docs for how.
pub fn save(path: &Path, buffer: &Buffer, enc: TextEncoding) -> Result<(), SaveError> {
    let target = match fs::canonicalize(path) {
        Ok(p) => p,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(e) => return Err(e.into()),
    };
    let existing = fs::metadata(&target).ok();

    #[cfg(unix)]
    let hard_linked = {
        use std::os::unix::fs::MetadataExt;
        existing.as_ref().is_some_and(|m| m.nlink() > 1)
    };
    #[cfg(not(unix))]
    let hard_linked = false;

    if hard_linked {
        // Renaming would detach this path from the other links. Encode in
        // memory first so an encoding error cannot truncate the file.
        let mut bytes = Vec::with_capacity(buffer.len_bytes());
        encode(buffer, enc, &mut bytes)?;
        let mut f = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&target)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        return Ok(());
    }

    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let tmp = dir.join(format!(
        ".{}.patina-save-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let _ = fs::remove_file(&tmp);
    let write = || -> Result<(), SaveError> {
        let f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        let mut w = BufWriter::with_capacity(CHUNK, f);
        encode(buffer, enc, &mut w)?;
        let f = w.into_inner().map_err(|e| e.into_error())?;
        if let Some(m) = &existing {
            f.set_permissions(m.permissions())?;
        }
        f.sync_all()?;
        fs::rename(&tmp, &target)?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all(); // make the rename durable
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{SHIFT_JIS, WINDOWS_1252};

    fn dec(bytes: &[u8]) -> Decoded {
        decode(&mut &bytes[..]).unwrap()
    }

    fn enc_bytes(d: &Decoded) -> Vec<u8> {
        let mut v = Vec::new();
        encode(&d.buffer, d.encoding, &mut v).unwrap();
        v
    }

    #[test]
    fn utf8_and_boms_roundtrip() {
        let cases: Vec<Vec<u8>> = vec![
            "plain ascii\n".into(),
            "héllo wörld 🦀\r\n".into(),
            [&[0xEF, 0xBB, 0xBF][..], "bom ✓".as_bytes()].concat(),
            [0xFF, 0xFE, b'h', 0, b'i', 0, 0x3D, 0xD8, 0x80, 0xDE].to_vec(), // UTF-16LE "hi😀"
            [0xFE, 0xFF, 0, b'h', 0, b'i'].to_vec(),
        ];
        for bytes in cases {
            let d = dec(&bytes);
            assert!(!d.lossy, "{bytes:?}");
            assert_eq!(enc_bytes(&d), bytes);
        }
        assert_eq!(dec(&[0xFF, 0xFE, b'h', 0]).buffer.to_string(), "h");
        assert_eq!(dec(&[0xFF, 0xFE, b'h', 0]).encoding.encoding, UTF_16LE);
    }

    #[test]
    fn legacy_encodings_are_detected_and_preserved() {
        let src = "Café crème brûlée, déjà vu — naïve façade. ".repeat(20);
        let (bytes, _, _) = WINDOWS_1252.encode(&src);
        let d = dec(&bytes);
        assert_eq!(d.encoding.encoding, WINDOWS_1252);
        assert!(d.buffer.to_string().starts_with("Café"));
        assert_eq!(enc_bytes(&d), bytes.as_ref());

        let src = "日本語のテキストです。これは文字コードの判定テストです。".repeat(10);
        let (bytes, _, _) = SHIFT_JIS.encode(&src);
        let d = dec(&bytes);
        assert_eq!(d.encoding.encoding, SHIFT_JIS);
        assert_eq!(enc_bytes(&d), bytes.as_ref());
    }

    #[test]
    fn binary_and_lossy() {
        assert!(matches!(
            decode(&mut &b"ab\0cd"[..]),
            Err(LoadError::Binary)
        ));
        // Valid UTF-8 head, invalid byte after the sniff window.
        let mut bytes = vec![b'a'; SNIFF_LEN + 10];
        bytes.push(0xFF);
        let d = dec(&bytes);
        assert!(d.lossy);
        assert_eq!(d.encoding.encoding, UTF_8);
    }

    #[test]
    fn line_endings_across_chunks() {
        // Put a CRLF exactly on the sniff/chunk boundary.
        let mut s = "x".repeat(SNIFF_LEN - 1);
        s.push_str("\r\nA\nB\rC\r\n");
        let d = dec(s.as_bytes());
        assert_eq!(
            d.line_endings,
            LineEndingCounts {
                lf: 1,
                crlf: 2,
                cr: 1
            }
        );
        assert_eq!(d.line_ending(), Some(LineEnding::CrLf));
        assert!(d.line_endings.is_mixed());
        assert_eq!(dec(b"no breaks").line_ending(), None);
        assert_eq!(dec(b"trailing\r").line_endings.cr, 1);
    }

    #[test]
    fn unencodable_char_is_refused() {
        let d = Decoded {
            buffer: Buffer::from_str("abc🦀"),
            encoding: TextEncoding {
                encoding: WINDOWS_1252,
                bom: false,
            },
            line_endings: LineEndingCounts::default(),
            lossy: false,
        };
        let mut v = Vec::new();
        match encode(&d.buffer, d.encoding, &mut v) {
            Err(SaveError::Unencodable { ch, char_idx, .. }) => {
                assert_eq!((ch, char_idx), ('🦀', 3))
            }
            other => panic!("{other:?}"),
        }
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("patina-io-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn atomic_save_keeps_permissions_and_follows_symlinks() {
        let d = tmpdir("save");
        let f = d.join("a.txt");
        fs::write(&f, "old").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&f, fs::Permissions::from_mode(0o640)).unwrap();
            std::os::unix::fs::symlink(&f, d.join("link.txt")).unwrap();
            save(
                &d.join("link.txt"),
                &Buffer::from_str("new"),
                TextEncoding::UTF8,
            )
            .unwrap();
            assert!(
                fs::symlink_metadata(d.join("link.txt"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(
                fs::metadata(&f).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
        #[cfg(not(unix))]
        save(&f, &Buffer::from_str("new"), TextEncoding::UTF8).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
        // No temporary files left behind.
        let names: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(
            names
                .iter()
                .all(|n| !n.to_string_lossy().contains("patina-save")),
            "{names:?}"
        );
        fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_survive_save() {
        let d = tmpdir("hardlink");
        let a = d.join("a.txt");
        fs::write(&a, "old").unwrap();
        fs::hard_link(&a, d.join("b.txt")).unwrap();
        save(&a, &Buffer::from_str("new"), TextEncoding::UTF8).unwrap();
        assert_eq!(fs::read_to_string(d.join("b.txt")).unwrap(), "new");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn failed_encoding_leaves_file_untouched() {
        let d = tmpdir("fail");
        let f = d.join("a.txt");
        fs::write(&f, "keep me").unwrap();
        let enc = TextEncoding {
            encoding: WINDOWS_1252,
            bom: false,
        };
        assert!(save(&f, &Buffer::from_str("🦀"), enc).is_err());
        assert_eq!(fs::read_to_string(&f).unwrap(), "keep me");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn load_flags() {
        let d = tmpdir("load");
        let f = d.join("big.txt");
        fs::write(&f, "x".repeat(2000)).unwrap();
        let l = load(
            &f,
            &LoadOptions {
                large_file_threshold: 1000,
            },
        )
        .unwrap();
        assert!(l.large && !l.read_only);
        assert_eq!(l.len_bytes, 2000);
        fs::remove_dir_all(d).unwrap();
    }
}
