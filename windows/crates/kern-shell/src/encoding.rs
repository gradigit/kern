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
/// For the common case (valid BOM-less UTF-8 with LF line endings) this reuses
/// the caller's allocation instead of copying the whole document, and skips
/// the re-encode comparison because the bytes are known to round-trip.
pub fn decode_file_owned(bytes: Vec<u8>) -> (DecodedFile, Option<Vec<u8>>) {
    let has_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF])
        || bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(&[0xFE, 0xFF]);
    if !has_bom && !bytes.as_slice().contains(&b'\r') {
        match String::from_utf8(bytes) {
            Ok(text) => {
                return (
                    DecodedFile {
                        text,
                        meta: FileMeta {
                            encoding: Encoding::Utf8,
                            line_ending: LineEnding::Lf,
                        },
                        repaired: false,
                        round_trips: true,
                    },
                    None,
                );
            }
            Err(err) => {
                let bytes = err.into_bytes();
                let decoded = decode_borrowed(&bytes);
                let original = if decoded.round_trips {
                    None
                } else {
                    Some(bytes)
                };
                return (decoded, original);
            }
        }
    }
    let decoded = decode_borrowed(&bytes);
    let original = if decoded.round_trips {
        None
    } else {
        Some(bytes)
    };
    (decoded, original)
}

/// Borrowed-input decoder shared by [`decode_file`] and the owned fallback.
fn decode_borrowed(bytes: &[u8]) -> DecodedFile {
    if let Some(body) = bytes.strip_prefix(bom(Encoding::Utf8Bom)) {
        let (raw, repaired) = match std::str::from_utf8(body) {
            Ok(text) => (text.to_owned(), false),
            Err(_) => (String::from_utf8_lossy(body).into_owned(), true),
        };
        return finish_decoded(Encoding::Utf8Bom, raw, repaired);
    }
    if let Some(body) = bytes.strip_prefix(bom(Encoding::Utf16Le)) {
        let (raw, repaired) = decode_utf16(body, true);
        return finish_decoded(Encoding::Utf16Le, raw, repaired);
    }
    if let Some(body) = bytes.strip_prefix(bom(Encoding::Utf16Be)) {
        let (raw, repaired) = decode_utf16(body, false);
        return finish_decoded(Encoding::Utf16Be, raw, repaired);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return finish_decoded(Encoding::Utf8, text.to_owned(), false);
    }
    let raw: String = bytes.iter().map(|&byte| char::from(byte)).collect();
    finish_decoded(Encoding::Latin1, raw, false)
}

/// Normalize decoded text to LF and compute its line-ending metadata and
/// whether the original line breaks were uniform (needed for `round_trips`).
fn finish_decoded(encoding: Encoding, raw: String, repaired: bool) -> DecodedFile {
    let (text, line_ending, uniform) = if raw.as_bytes().contains(&b'\r') {
        normalize_and_detect(&raw)
    } else {
        // No CR: every line break is LF (or there are none), so the dominant
        // style is LF and the text is already normalized in place.
        (raw, LineEnding::Lf, true)
    };
    let round_trips = !repaired && uniform && encoding.effective_for(&text) == encoding;
    DecodedFile {
        text,
        meta: FileMeta {
            encoding,
            line_ending,
        },
        repaired,
        round_trips,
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
    let normalized_owned = if text.as_bytes().contains(&b'\r') {
        Some(normalize_line_endings(text))
    } else {
        None
    };
    let normalized = normalized_owned.as_deref().unwrap_or(text);
    let expanded_owned = match meta.line_ending {
        LineEnding::Lf => None,
        separator => Some(normalized.replace('\n', separator.as_str())),
    };
    let expanded = expanded_owned.as_deref().unwrap_or(normalized);
    let encoding = meta.encoding.effective_for(expanded);
    let mut bytes = Vec::with_capacity(expanded.len() + bom(encoding).len());
    bytes.extend_from_slice(bom(encoding));
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => bytes.extend_from_slice(expanded.as_bytes()),
        Encoding::Utf16Le => push_utf16(&mut bytes, expanded, true),
        Encoding::Utf16Be => push_utf16(&mut bytes, expanded, false),
        Encoding::Latin1 => {
            let latin1 = latin1_bytes(expanded)
                .expect("effective_for only keeps Latin-1 when every character fits");
            bytes.extend_from_slice(&latin1);
        }
    }
    (bytes, encoding)
}

/// Encode a persistent document snapshot. UTF-8 and UTF-8 with a BOM
/// write directly from rope chunks to the final byte array. An embedder
/// can still supply non-normalized input, which needs the full codec.
pub(crate) fn encode_buffer(
    buffer: &kern_core::TextBuffer,
    meta: &FileMeta,
) -> (Vec<u8>, Encoding) {
    let encoding = meta.encoding;
    if !matches!(encoding, Encoding::Utf8 | Encoding::Utf8Bom) {
        return encode_with_encoding(&buffer.to_string(), meta);
    }
    let prefix = bom(encoding);
    let extra = if meta.line_ending == LineEnding::CrLf {
        buffer.len_lines().saturating_sub(1)
    } else {
        0
    };
    let mut out = Vec::with_capacity(prefix.len() + buffer.len_bytes() + extra);
    out.extend_from_slice(prefix);
    for chunk in buffer.chunks() {
        if chunk.as_bytes().contains(&b'\r') {
            return encode_with_encoding(&buffer.to_string(), meta);
        }
        if meta.line_ending == LineEnding::Lf {
            out.extend_from_slice(chunk.as_bytes());
        } else {
            let mut rest = chunk;
            while let Some((line, next)) = rest.split_once('\n') {
                out.extend_from_slice(line.as_bytes());
                out.extend_from_slice(meta.line_ending.as_str().as_bytes());
                rest = next;
            }
            out.extend_from_slice(rest.as_bytes());
        }
    }
    (out, encoding)
}

/// The dominant line-ending style of `text`: the most frequent of LF, CRLF
/// and CR; a tie goes to the tied style that appears first; no line break at
/// all is LF.
pub fn detect_line_ending(text: &str) -> LineEnding {
    let mut counts = [0usize; 3];
    let mut first_seen = [usize::MAX; 3];
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let (slot, width) = match bytes[index] {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => (1, 2),
            b'\r' => (2, 1),
            b'\n' => (0, 1),
            _ => {
                index += 1;
                continue;
            }
        };
        counts[slot] += 1;
        if first_seen[slot] == usize::MAX {
            first_seen[slot] = index;
        }
        index += width;
    }
    dominant_line_ending(counts, first_seen)
}

/// The earliest of the styles tied at the maximum count, LF when none occur.
fn dominant_line_ending(counts: [usize; 3], first_seen: [usize; 3]) -> LineEnding {
    let max = counts.iter().copied().max().unwrap_or(0);
    if max == 0 {
        return LineEnding::Lf;
    }
    let slot = (0..3)
        .filter(|&slot| counts[slot] == max)
        .min_by_key(|&slot| first_seen[slot])
        .unwrap_or(0);
    [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr][slot]
}

/// One pass over `text` (which must contain at least one CR): normalize every
/// CRLF and CR to LF while counting line-ending styles and whether they are
/// uniform.
fn normalize_and_detect(text: &str) -> (String, LineEnding, bool) {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut counts = [0usize; 3];
    let mut first_seen = [usize::MAX; 3];
    let mut chunk_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                out.push_str(&text[chunk_start..index]);
                out.push('\n');
                if bytes.get(index + 1) == Some(&b'\n') {
                    counts[1] += 1;
                    if first_seen[1] == usize::MAX {
                        first_seen[1] = index;
                    }
                    index += 2;
                } else {
                    counts[2] += 1;
                    if first_seen[2] == usize::MAX {
                        first_seen[2] = index;
                    }
                    index += 1;
                }
                chunk_start = index;
            }
            b'\n' => {
                counts[0] += 1;
                if first_seen[0] == usize::MAX {
                    first_seen[0] = index;
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    out.push_str(&text[chunk_start..]);
    let style = dominant_line_ending(counts, first_seen);
    let uniform = counts.iter().filter(|&&count| count > 0).count() <= 1;
    (out, style, uniform)
}

/// The buffer convention: every CRLF and CR becomes LF.
pub fn normalize_line_endings(text: &str) -> String {
    if !text.as_bytes().contains(&b'\r') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut chunk_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\r' {
            out.push_str(&text[chunk_start..index]);
            out.push('\n');
            index += if bytes.get(index + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            chunk_start = index;
        } else {
            index += 1;
        }
    }
    out.push_str(&text[chunk_start..]);
    out
}

/// Decode UTF-16 payload bytes; the BOM is already stripped.
///
/// An odd trailing byte is dropped and unpaired surrogates become U+FFFD;
/// the flag reports either repair.
fn decode_utf16(body: &[u8], little_endian: bool) -> (String, bool) {
    let mut units = Vec::with_capacity(body.len() / 2);
    for pair in body.chunks_exact(2) {
        units.push(if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        });
    }
    let odd = body.len() % 2 != 0;
    match String::from_utf16(&units) {
        Ok(text) => (text, odd),
        Err(_) => (String::from_utf16_lossy(&units), true),
    }
}

/// Append `text` as UTF-16 code units in the requested byte order.
fn push_utf16(bytes: &mut Vec<u8>, text: &str, little_endian: bool) {
    for unit in text.encode_utf16() {
        let pair = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        bytes.extend_from_slice(&pair);
    }
}

/// Latin-1 bytes of `text`, `None` when a character does not fit.
fn latin1_bytes(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|ch| u8::try_from(u32::from(ch)).ok())
        .collect()
}

#[cfg(test)]
mod tests {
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
