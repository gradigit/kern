//! The Windows CF_UNICODETEXT block, independent of clipboard ownership.
//! The document uses LF, while the clipboard needs CRLF and a final NUL.
use memchr::{memchr, memchr_iter};

pub(crate) fn size(text: &str) -> Option<usize> {
    // A successful Cut must never be truncated by an embedded terminator.
    if memchr(0, text.as_bytes()).is_some() {
        return None;
    }
    str_indices::utf16::count(text)
        .checked_add(memchr_iter(b'\n', text.as_bytes()).count())?
        .checked_add(1)
}

/// Fill exactly one block sized by `size`. Widen complete ASCII runs
/// together, including those in otherwise multilingual documents.
pub(crate) fn write(text: &str, mut out: &mut [u16]) {
    for line in text.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        if content.is_ascii() {
            for (unit, byte) in out[..content.len()].iter_mut().zip(content.bytes()) {
                *unit = u16::from(byte);
            }
            out = &mut out[content.len()..];
        } else {
            for u in content.encode_utf16() {
                out[0] = u;
                out = &mut out[1..];
            }
        }
        if content.len() != line.len() {
            out[..2].copy_from_slice(&[13, 10]);
            out = &mut out[2..];
        }
    }
    debug_assert_eq!(out.len(), 1);
    out[0] = 0;
}

/// Decode only the units in the caller's locked allocation. A missing
/// terminator uses the whole block. Repair malformed UTF-16 just as
/// String::from_utf16_lossy would, even across a batch boundary.
pub(crate) fn read(units: &[u16]) -> String {
    const BATCH: usize = 32;
    let len = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    let mut rest = &units[..len];
    let mut text = String::with_capacity(len);
    while !rest.is_empty() {
        if let Some(chunk) = rest.get(..BATCH) {
            let mut ascii = [0; BATCH];
            let mut bits = 0;
            for (byte, &code) in ascii.iter_mut().zip(chunk) {
                bits |= code;
                *byte = code as u8;
            }
            if bits < 128 {
                text.push_str(std::str::from_utf8(&ascii).expect("ASCII"));
                rest = &rest[BATCH..];
                continue;
            }
        }
        let mut end = rest.len().min(BATCH);
        if end < rest.len() && (0xd800..=0xdbff).contains(&rest[end - 1]) {
            end -= 1;
        }
        for ch in char::decode_utf16(rest[..end].iter().copied()) {
            text.push(ch.unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        rest = &rest[end..];
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_length_includes_the_crs_surrogate_pairs_and_one_terminator() {
        assert!(size("one\0two").is_none());
        for n in 0..70 {
            for tail in ["", "\n", "\n\n", "한\nα\ne\u{301}", "🙂🚀", "\n雪\n\n🙂\n"] {
                let text = "a".repeat(n) + tail;
                let crlf = text.replace('\n', "\r\n");
                let expected: Vec<_> = crlf.encode_utf16().chain([0]).collect();
                let mut out = vec![0xffff; size(&text).unwrap()];
                write(&text, &mut out);
                assert_eq!(out, expected);
                out.extend([0x1234, 0xdfff]);
                assert_eq!(read(&out), crlf);
            }
        }
    }

    #[test]
    fn decoding_matches_lossy_utf16_for_split_or_unpaired_surrogates() {
        for n in 0..70 {
            for middle in [
                [0xdbff, 0xdc00],
                [0xd800, 41],
                [0xd800, 0xdbff],
                [0xdc00, 0xdfff],
                [0xd800, 0],
            ] {
                let mut units = vec![0x41; n];
                units.extend(middle);
                for trailing in [false, true] {
                    if trailing {
                        units.extend([0xdfff, 0x20, 0x20]);
                    }
                    let before = units.split(|u| *u == 0).next().unwrap();
                    assert_eq!(read(&units), String::from_utf16_lossy(before));
                }
            }
        }
    }
}
