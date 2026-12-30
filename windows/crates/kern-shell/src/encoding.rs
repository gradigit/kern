//! File encoding and line-ending fidelity across open and save.
//!
//! The editor buffer is UTF-8 text with LF line breaks; files on disk are not.
//! [`decode`] turns file bytes into that buffer form and records how the file
//! was stored ([`FileMeta`]); [`encode`] turns the buffer back into the file's
//! own form. A user who edits one word of a UTF-16 CRLF file gets UTF-16 CRLF
//! back, not a silent rewrite to UTF-8/LF.
//!
//! # Detection order
//!
//! 1. A byte-order mark decides: UTF-8 (`EF BB BF`), UTF-16 LE (`FF FE`),
//!    UTF-16 BE (`FE FF`).
//! 2. Otherwise strict UTF-8 when the bytes are valid.
//! 3. Otherwise Latin-1 (ISO-8859-1): every byte is a character, so this
//!    fallback never fails.
//!
//! UTF-16 without a BOM is deliberately not guessed: its byte pattern is
//! ambiguous and a wrong guess corrupts the file on save. UTF-32 is not
//! supported; its little-endian BOM starts like UTF-16 LE's. Binary content
//! is not detected either: every byte sequence decodes (as Latin-1 at worst),
//! so a binary file opens as text - a clean save writes it back unchanged,
//! editing it is on the user.
//!
//! # Malformed input
//!
//! Decoding never fails; it repairs, and reports that it did
//! ([`DecodedFile::repaired`]):
//!
//! - UTF-16 with an odd byte length: the trailing half unit is dropped.
//! - UTF-16 with a lone or unpaired surrogate: that unit becomes U+FFFD.
//! - UTF-8 after a UTF-8 BOM that is invalid: the bad sequences become U+FFFD.
//!
//! The recorded encoding is kept, so a save writes well-formed text in the
//! same encoding. The app writes the original bytes back while the document
//! is unedited, and warns once before the first save that would write a
//! repair.
//!
//! # Line endings
//!
//! [`detect_line_ending`] counts `\n`, `\r\n` and `\r` and keeps the dominant
//! style; a tie goes to the tied style that appears first in the text. On save
//! every line break is written in that one style: interior mixed endings are
//! normalized, deliberately (preserving them per line is not worth the
//! complexity); a clean document is saved from its original bytes, so a plain
//! Ctrl+S never normalizes a file the user did not edit.
//!
//! # Ambiguities
//!
//! A BOM is indistinguishable from content that starts with the same bytes:
//! Latin-1 text beginning `FF FE` or `FE FF` is read as UTF-16, and a document
//! whose first character is U+FEFF is written as the UTF-8 BOM (`EF BB BF`),
//! so the next open strips it as one. UTF-32's little-endian BOM
//! (`FF FE 00 00`) reads as UTF-16 LE. These are inherent to BOM sniffing;
//! the planned "Open as encoding..." menu is the escape hatch, and a clean
//! save passes the original bytes through untouched.

use memchr::{memchr, memchr_iter};

#[cfg(any(windows, test))]
pub(crate) mod clipboard;

/// How a file stores its text as bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Encoding {
    /// UTF-8 without a byte-order mark.
    #[default]
    Utf8,
    /// UTF-8 with a byte-order mark (`EF BB BF`).
    Utf8Bom,
    /// UTF-16, little endian, with a byte-order mark (`FF FE`).
    Utf16Le,
    /// UTF-16, big endian, with a byte-order mark (`FE FF`).
    Utf16Be,
    /// One byte per character, `U+0000..=U+00FF` (ISO-8859-1).
    Latin1,
}

impl Encoding {
    /// A short human-readable name.
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 with BOM",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Latin1 => "Latin-1",
        }
    }

    /// Whether every character of `text` survives a save in this encoding.
    ///
    /// UTF-8 and UTF-16 represent every character a Rust `str` can hold;
    /// Latin-1 only `U+0000..=U+00FF`.
    pub fn can_represent(self, text: &str) -> bool {
        match self {
            Encoding::Latin1 => text.chars().all(|ch| u32::from(ch) <= 0xFF),
            _ => true,
        }
    }

    /// The encoding a save actually uses for `text`: Latin-1 upgrades to
    /// UTF-8 when a character does not fit, so a save never loses one.
    pub fn effective_for(self, text: &str) -> Encoding {
        if self == Encoding::Latin1 && !self.can_represent(text) {
            Encoding::Utf8
        } else {
            self
        }
    }
}

/// The byte-order mark of an encoding, empty when it writes none.
const fn bom(encoding: Encoding) -> &'static [u8] {
    match encoding {
        Encoding::Utf8Bom => &[0xEF, 0xBB, 0xBF],
        Encoding::Utf16Le => &[0xFF, 0xFE],
        Encoding::Utf16Be => &[0xFE, 0xFF],
        Encoding::Utf8 | Encoding::Latin1 => &[],
    }
}

/// The line-ending convention of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineEnding {
    /// `\n` (Unix).
    #[default]
    Lf,
    /// `\r\n` (Windows).
    CrLf,
    /// `\r` (classic Mac).
    Cr,
}

impl LineEnding {
    /// The bytes this convention writes for one line break.
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }

    /// A short human-readable name.
    pub fn label(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::CrLf => "CRLF",
            LineEnding::Cr => "CR",
        }
    }
}

/// How an opened file was stored, so a save can write it back the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FileMeta {
    /// The text encoding.
    pub encoding: Encoding,
    /// The dominant line-ending style.
    pub line_ending: LineEnding,
}

/// One decoded file: the buffer text, how to write it back, and whether the
/// bytes needed repair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFile {
    /// The buffer text: UTF-8 with LF line endings.
    pub text: String,
    /// The encoding and line-ending style to write back.
    pub meta: FileMeta,
    /// Whether the bytes were malformed and had to be repaired for display.
    ///
    /// The repair is what a save of edited text would write; the app keeps the
    /// original bytes for an unedited save and warns before the first save
    /// that would replace them.
    pub repaired: bool,
    /// Whether [`encode`] of `text` with `meta` reproduces the original bytes
    /// exactly. When false the app must keep the original bytes for a clean
    /// save (mixed line endings or a repair); when true a clean save could
    /// safely re-encode `text` instead.
    pub round_trips: bool,
}

/// Decode file bytes into buffer text and the metadata a save needs.
///
/// The returned text always uses LF line breaks; `meta.line_ending` is the
/// style the file had, restored by [`encode`]. Never fails: see the module
/// docs for the detection order and the malformed-input policy. Use
/// [`decode_file`] to also learn whether the bytes were repaired.
pub fn decode(bytes: &[u8]) -> (String, FileMeta) {
    let decoded = decode_file(bytes);
    (decoded.text, decoded.meta)
}

/// Decode file bytes into a [`DecodedFile`]: text, metadata, repair and
/// round-trip flags.
///
/// Same policy as [`decode`]; the extra fields say whether the bytes were
/// malformed (odd UTF-16 length, unpaired surrogates, invalid UTF-8 after a
/// UTF-8 BOM) and were repaired for display, and whether re-encoding the
/// text would reproduce `bytes` exactly.
pub fn decode_file(bytes: &[u8]) -> DecodedFile {
    decode_borrowed(bytes)
}

/// Decode owned file bytes, returning the decoded document and the original
/// bytes only when a clean save needs them.
///
/// A valid UTF-8 file with uniform endings, with or without a BOM, can
/// reuse its file allocation. Inspect the endings before mutating anything
/// because a mixed or repaired document needs the exact input bytes.
pub fn decode_file_owned(bytes: Vec<u8>) -> (DecodedFile, Option<Vec<u8>>) {
    let raw = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            let bytes = error.into_bytes();
            let decoded = decode_non_utf8(&bytes);
            let original = (!decoded.round_trips).then_some(bytes);
            return (decoded, original);
        }
    };
    let encoding = if raw.starts_with('\u{feff}') {
        Encoding::Utf8Bom
    } else {
        Encoding::Utf8
    };
    let body = &raw[bom(encoding).len()..];
    let (line_ending, uniform) = line_ending_info(body);
    let (text, original) = if uniform {
        (normalize_owned(raw, bom(encoding).len(), line_ending), None)
    } else {
        (normalize_line_endings(body), Some(raw.into_bytes()))
    };
    let decoded = DecodedFile {
        text,
        meta: FileMeta {
            encoding,
            line_ending,
        },
        repaired: false,
        round_trips: uniform,
    };
    (decoded, original)
}

fn decode_borrowed(bytes: &[u8]) -> DecodedFile {
    match std::str::from_utf8(bytes) {
        Ok(raw) => match raw.strip_prefix('\u{feff}') {
            Some(body) => decode_text(body, Encoding::Utf8Bom),
            None => decode_text(raw, Encoding::Utf8),
        },
        Err(_) => decode_non_utf8(bytes),
    }
}

/// The caller already knows the encoding. A leading U+FEFF here is content.
pub(crate) fn decode_text(raw: &str, encoding: Encoding) -> DecodedFile {
    let (line_ending, uniform) = line_ending_info(raw);
    DecodedFile {
        text: if uniform && line_ending == LineEnding::Lf {
            raw.to_owned()
        } else {
            normalize_line_endings(raw)
        },
        meta: FileMeta {
            encoding,
            line_ending,
        },
        repaired: false,
        round_trips: uniform,
    }
}

/// A UTF-16 BOM cannot start valid UTF-8. Invalid UTF-8 with a UTF-8 BOM
/// must be repaired, while unmarked input follows the Latin-1 fallback.
fn decode_non_utf8(bytes: &[u8]) -> DecodedFile {
    let (encoding, raw, repaired) = if let Some(body) = bytes.strip_prefix(bom(Encoding::Utf8Bom)) {
        (
            Encoding::Utf8Bom,
            String::from_utf8_lossy(body).into_owned(),
            true,
        )
    } else if let Some(body) = bytes.strip_prefix(bom(Encoding::Utf16Le)) {
        let (text, repaired) = decode_utf16(body, true);
        (Encoding::Utf16Le, text, repaired)
    } else if let Some(body) = bytes.strip_prefix(bom(Encoding::Utf16Be)) {
        let (text, repaired) = decode_utf16(body, false);
        (Encoding::Utf16Be, text, repaired)
    } else {
        (
            Encoding::Latin1,
            bytes.iter().copied().map(char::from).collect(),
            false,
        )
    };
    let (line_ending, uniform) = line_ending_info(&raw);
    let text = if uniform {
        normalize_owned(raw, 0, line_ending)
    } else {
        normalize_line_endings(&raw)
    };
    DecodedFile {
        text,
        meta: FileMeta {
            encoding,
            line_ending,
        },
        repaired,
        round_trips: !repaired && uniform,
    }
}

/// Encode buffer text in `meta`'s encoding and line-ending style.
///
/// Line breaks are normalized to LF first (the buffer convention) and then
/// written as `meta.line_ending`. A Latin-1 file whose text no longer fits
/// Latin-1 is written as UTF-8 instead: losing characters to a save is worse
/// than changing the encoding, and the next open detects UTF-8. Use
/// [`encode_with_encoding`] to learn which encoding was written.
pub fn encode(text: &str, meta: &FileMeta) -> Vec<u8> {
    encode_with_encoding(text, meta).0
}

/// [`encode`], also reporting the encoding actually written (Latin-1 may
/// upgrade to UTF-8).
pub fn encode_with_encoding(text: &str, meta: &FileMeta) -> (Vec<u8>, Encoding) {
    let normalized;
    let text = if memchr(b'\r', text.as_bytes()).is_some() {
        normalized = normalize_line_endings(text);
        &normalized
    } else {
        text
    };
    let encoding = meta.encoding.effective_for(text);
    let format = FileMeta { encoding, ..*meta };
    let extra = if meta.line_ending == LineEnding::CrLf {
        memchr_iter(b'\n', text.as_bytes()).count()
    } else {
        0
    };
    let mut bytes = Vec::with_capacity(format.byte_count(text.len(), extra));
    bytes.extend_from_slice(format.prefix());
    format.append(&mut bytes, text);
    (bytes, encoding)
}

impl FileMeta {
    pub(crate) fn prefix(self) -> &'static [u8] {
        bom(self.encoding)
    }

    fn byte_count(self, units: usize, extra: usize) -> usize {
        let width = match self.encoding {
            Encoding::Utf16Le | Encoding::Utf16Be => 2,
            _ => 1,
        };
        self.prefix().len() + width * (units + extra)
    }

    /// The rope tracks all three sizes. The saved snapshot is LF-normalized
    /// and, for Latin-1, has already been checked for representability.
    pub(crate) fn encoded_len(self, buffer: &kern_core::TextBuffer) -> usize {
        let units = match self.encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => buffer.len_bytes(),
            Encoding::Utf16Le | Encoding::Utf16Be => buffer.len_utf16(),
            Encoding::Latin1 => buffer.len_chars(),
        };
        let extra = if self.line_ending == LineEnding::CrLf {
            buffer.len_lines().saturating_sub(1)
        } else {
            0
        };
        self.byte_count(units, extra)
    }

    /// Append a normalized chunk without a BOM. Used both to produce a
    /// save and to verify the previous save point against a file on disk.
    pub(crate) fn append(self, out: &mut Vec<u8>, chunk: &str) {
        if self.line_ending == LineEnding::Lf {
            self.append_text(out, chunk);
            return;
        }
        let mut start = 0;
        for i in memchr_iter(b'\n', chunk.as_bytes()) {
            self.append_text(out, &chunk[start..i]);
            self.append_text(out, self.line_ending.as_str());
            start = i + 1;
        }
        self.append_text(out, &chunk[start..]);
    }

    #[inline]
    fn append_text(self, out: &mut Vec<u8>, text: &str) {
        match self.encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => out.extend_from_slice(text.as_bytes()),
            Encoding::Utf16Le => push_utf16(out, text, true),
            Encoding::Utf16Be => push_utf16(out, text, false),
            Encoding::Latin1 => {
                debug_assert!(self.encoding.can_represent(text));
                out.extend(text.chars().map(|c| c as u8));
            }
        }
    }
}

/// Encode directly from the rope into a single, exactly sized byte array.
/// An embedder can supply non-normalized input. In that case use the full
/// codec to handle CRLF split across two chunks as one line ending.
pub(crate) fn encode_buffer(
    buffer: &kern_core::TextBuffer,
    meta: &FileMeta,
) -> (Vec<u8>, Encoding) {
    let mut format = *meta;
    if format.encoding == Encoding::Latin1
        && !buffer.chunks().all(|s| Encoding::Latin1.can_represent(s))
    {
        format.encoding = Encoding::Utf8;
    }
    let mut out = Vec::with_capacity(format.encoded_len(buffer));
    out.extend_from_slice(format.prefix());
    for chunk in buffer.chunks() {
        if memchr(b'\r', chunk.as_bytes()).is_some() {
            drop(out);
            return encode_with_encoding(&buffer.to_string(), meta);
        }
        format.append(&mut out, chunk);
    }
    debug_assert_eq!(out.len(), format.encoded_len(buffer));
    (out, format.encoding)
}

/// The dominant line-ending style of `text`: the most frequent of LF, CRLF
/// and CR; a tie goes to the tied style that appears first; no line break at
/// all is LF.
pub fn detect_line_ending(text: &str) -> LineEnding {
    line_ending_info(text).0
}

/// Count CRLF and lone CR while scanning the CR positions. Counting all
/// LF bytes separately lets the common CRLF case use a vectorized count.
/// Only mixed inputs can need the position of the first standalone LF.
fn line_ending_info(text: &str) -> (LineEnding, bool) {
    let bytes = text.as_bytes();
    let Some(first) = memchr(b'\r', bytes) else {
        return (LineEnding::Lf, true);
    };
    let mut counts = [0usize; 3];
    let mut first_seen = [usize::MAX; 3];
    for offset in memchr_iter(b'\r', &bytes[first..]) {
        let i = first + offset;
        let slot = if bytes.get(i + 1) == Some(&b'\n') {
            1
        } else {
            2
        };
        counts[slot] += 1;
        first_seen[slot] = first_seen[slot].min(i);
    }
    counts[0] = memchr_iter(b'\n', bytes).count() - counts[1];
    let styles = [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr];
    let uniform = counts.iter().filter(|&&n| n > 0).count() == 1;
    let max = counts[1].max(counts[2]);
    if counts[0] > max {
        return (LineEnding::Lf, false);
    }
    if counts[0] == max {
        first_seen[0] = memchr_iter(b'\n', bytes)
            .find(|&i| i == 0 || bytes[i - 1] != b'\r')
            .expect("at least one standalone LF");
    }
    let slot = (0..3)
        .filter(|&slot| counts[slot] == max)
        .min_by_key(|&slot| first_seen[slot])
        .unwrap();
    (styles[slot], uniform)
}

/// Remove a BOM and normalize uniform endings in place. Each write occurs
/// at or behind the read cursor and removes only ASCII bytes from the body.
fn normalize_owned(mut raw: String, prefix: usize, ending: LineEnding) -> String {
    if ending == LineEnding::Lf {
        if prefix != 0 {
            raw.drain(..prefix);
        }
        return raw;
    }
    normalize_cr(raw, prefix, Some(ending.as_str().len()))
}

/// Input events already own the text. Keep that allocation through
/// ordinary typing and pastes, including a mix of CR, LF and CRLF.
pub(crate) fn normalize_input(raw: String) -> String {
    if memchr(b'\r', raw.as_bytes()).is_none() {
        raw
    } else {
        normalize_cr(raw, 0, None)
    }
}

fn normalize_cr(raw: String, prefix: usize, width: Option<usize>) -> String {
    let mut bytes = raw.into_bytes();
    let mut read = prefix;
    let mut write = 0;
    while let Some(n) = memchr(b'\r', &bytes[read..]) {
        if read != write {
            bytes.copy_within(read..read + n, write);
        }
        bytes[write + n] = b'\n';
        write += n + 1;
        read +=
            n + width.unwrap_or_else(|| 1 + usize::from(bytes.get(read + n + 1) == Some(&b'\n')));
    }
    bytes.copy_within(read.., write);
    bytes.truncate(write + bytes.len() - read);
    String::from_utf8(bytes).expect("normalizing ASCII breaks preserves UTF-8")
}

/// The buffer convention: every CRLF and CR becomes LF.
pub fn normalize_line_endings(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut start = 0;
    for i in memchr_iter(b'\r', bytes) {
        out.push_str(&text[start..i]);
        out.push('\n');
        start = i + 1 + usize::from(bytes.get(i + 1) == Some(&b'\n'));
    }
    out.push_str(&text[start..]);
    out
}

/// Decode UTF-16 payload bytes; the BOM is already stripped.
///
/// An odd trailing byte is dropped and unpaired surrogates become U+FFFD;
/// the flag reports either repair.
fn decode_utf16(body: &[u8], little_endian: bool) -> (String, bool) {
    if little_endian {
        decode_units(body, u16::from_le_bytes)
    } else {
        decode_units(body, u16::from_be_bytes)
    }
}

/// Read directly from the payload without staging a second file-sized
/// array of u16s. Passing the byte order as a function specializes both
/// loops at compile time.
fn decode_units(body: &[u8], read: impl Fn([u8; 2]) -> u16) -> (String, bool) {
    let mut repaired = body.len() % 2 != 0;
    let mut rest = &body[..body.len() / 2 * 2];
    let mut text = String::with_capacity(rest.len() / 2);
    while !rest.is_empty() {
        // A fixed batch lets the compiler combine ASCII checks and narrow
        // the low bytes in parallel. Check every high byte, including BE.
        if let Some(batch) = rest.get(..32) {
            let mut ascii = [0; 16];
            let mut bits = 0;
            for (dst, pair) in ascii.iter_mut().zip(batch.chunks_exact(2)) {
                let unit = read([pair[0], pair[1]]);
                bits |= unit;
                *dst = unit as u8;
            }
            if bits < 0x80 {
                text.push_str(std::str::from_utf8(&ascii).expect("all units were ASCII"));
                rest = &rest[32..];
                continue;
            }
        }

        // Keep the standard decoder running for longer on multilingual
        // text. Never leave a high surrogate at a non-final batch boundary.
        let mut end = rest.len().min(256);
        if end < rest.len() && (0xd800..=0xdbff).contains(&read([rest[end - 2], rest[end - 1]])) {
            end -= 2;
        }
        let units = rest[..end].chunks_exact(2).map(|b| read([b[0], b[1]]));
        for decoded in char::decode_utf16(units) {
            text.push(decoded.unwrap_or_else(|_| {
                repaired = true;
                char::REPLACEMENT_CHARACTER
            }));
        }
        rest = &rest[end..];
    }
    (text, repaired)
}

/// Append text as UTF-16 code units in the requested byte order.
fn push_utf16(bytes: &mut Vec<u8>, text: &str, little_endian: bool) {
    if text.is_ascii() {
        let start = bytes.len();
        bytes.resize(start + 2 * text.len(), 0);
        let low = usize::from(!little_endian);
        for (pair, byte) in bytes[start..].chunks_exact_mut(2).zip(text.bytes()) {
            pair[low] = byte;
        }
        return;
    }
    for unit in text.encode_utf16() {
        let pair = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        bytes.extend_from_slice(&pair);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn normalize_input_reuses_its_storage_for_all_combinations_of_line_breaks() {
        for a in ["", "\n", "\r", "\r\n", "\r\r", "한🙂", "e\u{301}"] {
            for b in ["", "\n", "\r", "\r\n", "\r\r", "한🙂", "e\u{301}"] {
                let raw = format!("한글{a}{b}🙂").repeat(256);
                let expected = normalize_line_endings(&raw);
                let data = raw.as_ptr();
                let normalized = normalize_input(raw);
                assert_eq!(normalized.as_ptr(), data);
                assert_eq!(normalized, expected);
            }
        }
    }

    #[test]
    fn encoding_a_rope_snapshot_matches_the_full_codec_for_every_format() {
        for text in ["", "x\n", "a\rb\r\nc", &"café 🌊\n한글\n".repeat(800)] {
            let buffer = kern_core::TextBuffer::from_text(text);
            for encoding in [
                Encoding::Utf8,
                Encoding::Utf8Bom,
                Encoding::Utf16Le,
                Encoding::Utf16Be,
                Encoding::Latin1,
            ] {
                for line_ending in [LineEnding::Lf, LineEnding::Cr, LineEnding::CrLf] {
                    let meta = FileMeta {
                        encoding,
                        line_ending,
                    };
                    assert_eq!(
                        encode_buffer(&buffer, &meta),
                        encode_with_encoding(text, &meta)
                    );
                }
            }
        }
    }

    use super::*;
}
