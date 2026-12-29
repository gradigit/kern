//! Stream a range into its final COM allocation. A full Value or GetText
//! request should not require a flat UTF-8 copy and an extra UTF-16 vector.
use super::{AccessibleText, Error, Result, TextSpan, BSTR, E_OUTOFMEMORY};
use std::{mem::MaybeUninit, ops::Range};
use windows_sys::Win32::Foundation::SysAllocStringLen;

impl AccessibleText {
    pub(super) fn value(&self) -> Result<BSTR> {
        self.encode(0..self.buffer.len_chars(), self.buffer.len_utf16())
    }

    pub(super) fn range_value(&self, span: TextSpan, max: i32) -> Result<BSTR> {
        let chars = self.chars(span, max);
        let len = self.buffer.char_to_utf16(chars.end) - self.buffer.char_to_utf16(chars.start);
        self.encode(chars, len)
    }

    fn encode(&self, chars: Range<usize>, len: usize) -> Result<BSTR> {
        if len == 0 {
            return Ok(BSTR::new());
        }
        // Both the BSTR byte count and a Rust slice length must fit.
        if len > (u32::MAX as usize).min(isize::MAX as usize) / 2 {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        // SAFETY: null input requests space for len UTF-16 units plus the
        // trailing null. SysAllocStringLen owns the prefix and terminator.
        let ptr = unsafe { SysAllocStringLen(std::ptr::null(), len as u32) };
        if ptr.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        // SAFETY: take sole ownership of this COM allocation. Its contents
        // remain unobserved until every requested unit has been written.
        let value = unsafe { BSTR::from_raw(ptr) };
        // SAFETY: exclusively borrowed payload, the checked region excludes
        // both the length field and terminator. Units start uninitialized.
        let mut out = unsafe {
            std::slice::from_raw_parts_mut(ptr.cast_mut().cast::<MaybeUninit<u16>>(), len)
        };
        let rope = self.buffer.snapshot();
        for chunk in rope.slice(chars).chunks() {
            if chunk.is_ascii() {
                // Widen ASCII in a contiguous loop the compiler can vectorize.
                let (head, tail) = out
                    .split_at_mut_checked(chunk.len())
                    .ok_or_else(|| Error::from_hresult(E_OUTOFMEMORY))?;
                for (dst, src) in head.iter_mut().zip(chunk.bytes()) {
                    dst.write(u16::from(src));
                }
                out = tail;
            } else {
                for code in chunk.encode_utf16() {
                    let (head, tail) = out
                        .split_first_mut()
                        .ok_or_else(|| Error::from_hresult(E_OUTOFMEMORY))?;
                    head.write(code);
                    out = tail;
                }
            }
        }
        if !out.is_empty() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_core::TextBuffer;

    #[test]
    fn com_text_matches_partial_pairs_embedded_nulls_and_multi_leaf_ranges() {
        for raw in [
            "".to_owned(),
            "한\0🙂abc👨‍👧e\u{301}\n".to_owned(),
            format!("{}{}끝", "a".repeat(1500), "✍🏾a🙂\r\n".repeat(500)),
        ] {
            let text = AccessibleText::new(&TextBuffer::from_text(&raw));
            let end = text.document().end;
            assert_eq!(text.value().unwrap().to_string(), raw);
            for start in [0, 1, 3, 999, 1499, end.saturating_sub(3), end + 10] {
                for stop in [0, 3, 5, 1602, end, end + 2] {
                    for max in [-1, 0, 1, 4, 999, i32::MAX] {
                        let span = TextSpan::new(start, stop);
                        let result = text.range_value(span, max).unwrap();
                        assert_eq!(
                            result.to_string(),
                            span.text(&raw, max),
                            "{span:?} max {max}"
                        );
                    }
                }
            }
        }
    }
}
