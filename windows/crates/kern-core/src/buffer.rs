//! Rope-backed text buffer for the editor core.
//!
//! `TextBuffer` wraps a [`ropey::Rope`]. Line queries use the rope's built-in
//! line tree (O(log n), maintained incrementally by the rope), so edits never
//! trigger a full-document reindex.
//!
//! Line semantics are unified on `\n`: a line ends at a `\n` (or at the end of
//! the document) and `line()` / `line_range()` exclude the line break. For
//! CRLF documents the `\r` before the `\n` is also excluded, so `"a\r\nb"`
//! yields `"a"` and `"b"`, never `"a\r"`. A lone `\r` not followed by `\n` is
//! ordinary line content.

use std::fmt;
use std::ops::Range;

use ropey::Rope;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};

/// User-visible characters for wrapping and shortening a visible text run.
pub fn graphemes(text: &str) -> impl Iterator<Item = &str> {
    text.graphemes(true)
}

/// Boundaries of extended grapheme clusters within a visible text run.
/// Shapers can report smaller clusters for a font fallback sequence.
pub fn grapheme_starts(text: &str) -> impl DoubleEndedIterator<Item = usize> + '_ {
    text.grapheme_indices(true).map(|(start, _)| start)
}

/// A growable text buffer addressed by character offsets.
///
/// All positions are *char* offsets (Unicode scalar values). Out-of-range
/// positions are clamped, so callers can pass a stale caret position after an
/// external edit without panicking. UTF-16 conversions are provided for the
/// Windows text APIs.
///
/// The buffer is `Send + Sync`: it holds only the rope and can be shared
/// across threads (parser workers consume [`TextBuffer::snapshot`]s).
#[derive(Clone, PartialEq)]
pub struct TextBuffer {
    rope: Rope,
}

// A line normally fits in the leaf containing its preceding newline.
// Keep a borrowed prefix so string-only readers need no scalar-count pass.
struct LineHead<'a> {
    base: usize,
    prefix: &'a str,
    text: &'a str,
    next_byte: Option<usize>,
}

/// A grapheme cursor over the original rope. Keep its current chunk and
/// Unicode context across a word walk, including backward walks.
struct GraphemeWalk<'a> {
    rope: &'a Rope,
    text: &'a str,
    base: usize,
    cursor: GraphemeCursor,
}

impl<'a> GraphemeWalk<'a> {
    fn new(rope: &'a Rope, at: usize) -> Self {
        let mut pos = at.min(rope.len_bytes());
        let (text, base, _, _) = rope.chunk_at_byte(pos);
        while !text.is_char_boundary(pos - base) {
            pos -= 1;
        }
        Self {
            rope,
            text,
            base,
            cursor: GraphemeCursor::new(pos, rope.len_bytes(), true),
        }
    }

    fn step(&mut self, forward: bool, mut check: bool) -> Option<usize> {
        loop {
            let step = if check {
                match self.cursor.is_boundary(self.text, self.base) {
                    Ok(true) => return Some(self.cursor.cur_cursor()),
                    Ok(false) => {
                        check = false;
                        continue;
                    }
                    Err(need) => Err(need),
                }
            } else if forward {
                self.cursor.next_boundary(self.text, self.base)
            } else {
                self.cursor.prev_boundary(self.text, self.base)
            };
            let next_chunk = match step {
                Ok(boundary) => return boundary,
                Err(GraphemeIncomplete::NextChunk) => self.base + self.text.len(),
                Err(GraphemeIncomplete::PrevChunk) => self.base - 1,
                Err(GraphemeIncomplete::PreContext(end)) => {
                    let (previous, start, _, _) = self.rope.chunk_at_byte(end - 1);
                    self.cursor.provide_context(&previous[..end - start], start);
                    continue;
                }
                Err(GraphemeIncomplete::InvalidOffset) => {
                    unreachable!("cursor stays in the active rope chunk")
                }
            };
            (self.text, self.base, _, _) = self.rope.chunk_at_byte(next_chunk);
        }
    }

    fn next_head(&mut self, forward: bool) -> Option<(usize, char)> {
        let at = self.cursor.cur_cursor();
        // Two adjacent ASCII bytes always have a boundary except CRLF.
        // This covers long identifiers without a Unicode lookup per byte.
        let local = at - self.base;
        let pair = if forward {
            Some(local)
        } else {
            local.checked_sub(2)
        };
        if let Some([a, b]) = pair.and_then(|i| self.text.as_bytes().get(i..i + 2)) {
            if a.is_ascii() && b.is_ascii() && (*a, *b) != (b'\r', b'\n') {
                let (next, ch) = if forward { (at + 1, *a) } else { (at - 1, *b) };
                self.cursor.set_cursor(next);
                return Some((next, char::from(ch)));
            }
        }
        let next = self.step(forward, false)?;
        let start = at.min(next);
        let (text, base) = if (self.base..self.base + self.text.len()).contains(&start) {
            (self.text, self.base)
        } else {
            let (text, base, _, _) = self.rope.chunk_at_byte(start);
            (text, base)
        };
        Some((next, text[start - base..].chars().next()?))
    }
}

impl TextBuffer {
    /// Create an empty buffer.
    pub fn new() -> Self {
        Self { rope: Rope::new() }
    }

    /// Create a buffer from `text`.
    pub fn from_text(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
        }
    }

    /// Nearest extended grapheme boundary in the selected direction.
    /// Offsets are bytes. With `inclusive` a legal boundary is kept.
    /// Read only the chunks a cluster straddles, including required
    /// look-behind for regional indicators and combining sequences.
    pub fn grapheme_boundary(&self, at: usize, forward: bool, inclusive: bool) -> usize {
        let n = self.len_bytes();
        let at = at.min(n);
        if at == 0 && (!forward || inclusive) || at == n && (forward || inclusive) {
            return at;
        }
        let mut walk = GraphemeWalk::new(&self.rope, at);
        let check = inclusive && (walk.cursor.cur_cursor() == at || !forward);
        walk.step(forward, check)
            .unwrap_or(if forward { n } else { 0 })
    }

    /// Visit whole visible characters starting at a grapheme boundary.
    /// Each item gives the next byte boundary in the direction of travel
    /// and the first scalar of the character just crossed.
    pub fn grapheme_heads_from_byte(
        &self,
        at: usize,
        forward: bool,
    ) -> impl Iterator<Item = (usize, char)> + '_ {
        let mut walk = GraphemeWalk::new(&self.rope, at);
        std::iter::from_fn(move || walk.next_head(forward))
    }

    /// O(1) immutable snapshot of the current contents.
    ///
    /// `ropey` clones share chunks copy-on-write, so handing snapshots to
    /// parser workers is cheap; the first write after a clone copies only the
    /// touched chunks.
    pub fn snapshot(&self) -> Rope {
        self.rope.clone()
    }

    /// Borrow the UTF-8 text of the byte range, or `None` when the range is
    /// out of bounds or either end is not a char boundary.
    ///
    /// This is the byte-addressed counterpart of [`slice`](Self::slice) for
    /// callers (such as find/replace) whose offsets come from byte-based
    /// scanners. A whole-document range still allocates; stream with
    /// [`chunks`](Self::chunks) when the reader can consume chunks.
    pub fn slice_bytes(&self, range: Range<usize>) -> Option<String> {
        let (start, end) = self.byte_char_range(&range)?;
        Some(self.rope.slice(start..end).to_string())
    }

    /// A copy of this buffer with the byte range replaced by `text`, or
    /// `None` when the range is out of bounds or not on char boundaries.
    ///
    /// The copy shares every untouched rope chunk with `self` (copy-on-write
    /// snapshots), so replacing a range is O(log n) in the document size
    /// rather than O(document): find/replace can compute post-replacement
    /// matches without flattening or cloning the whole text.
    pub fn replace_byte_range_copy(&self, range: Range<usize>, text: &str) -> Option<Self> {
        let (start, end) = self.byte_char_range(&range)?;
        let mut rope = self.snapshot();
        if start < end {
            rope.remove(start..end);
        }
        if !text.is_empty() {
            rope.insert(start, text);
        }
        Some(Self { rope })
    }

    /// Convert a valid UTF-8 byte range to a char range.
    fn byte_char_range(&self, range: &Range<usize>) -> Option<(usize, usize)> {
        if range.start > range.end || range.end > self.len_bytes() {
            return None;
        }
        let start = self.rope.try_byte_to_char(range.start).ok()?;
        let end = self.rope.try_byte_to_char(range.end).ok()?;
        if start > end
            || self.rope.char_to_byte(start) != range.start
            || self.rope.char_to_byte(end) != range.end
        {
            return None;
        }
        Some((start, end))
    }

    /// The buffer's text as consecutive UTF-8 chunks, in document order.
    ///
    /// The chunks are borrowed slices of the rope and concatenate to
    /// [`len_bytes`](Self::len_bytes) bytes; a reader can stream the text
    /// without flattening it into a new `String`.
    pub fn chunks(&self) -> impl Iterator<Item = &str> + '_ {
        self.rope.chunks()
    }

    /// Borrow the chunks in a byte range. Return `None` for out-of-bounds,
    /// reversed or partial-scalar ranges, just like [Self::slice_bytes].
    pub fn chunks_in(&self, range: Range<usize>) -> Option<impl Iterator<Item = &str> + '_> {
        Some(self.rope.get_byte_slice(range)?.chunks())
    }

    /// Byte just after the first LF at or beyond `byte`. The byte can be
    /// inside a scalar. Use the line tree to skip long lines in one seek.
    pub fn next_line_byte(&self, byte: usize) -> Option<usize> {
        let next = self.rope.try_byte_to_line(byte).ok()? + 1;
        (next < self.len_lines()).then(|| self.rope.line_to_byte(next))
    }

    /// Number of characters (Unicode scalar values) in the buffer.
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Number of UTF-8 bytes in the buffer.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Number of UTF-16 code units in the buffer.
    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    /// Number of lines (`\n`s + 1), as maintained by the rope's line tree.
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Whether the buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }

    /// Insert `text` before char offset `char_idx` (clamped to the end).
    pub fn insert(&mut self, char_idx: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        let char_idx = char_idx.min(self.rope.len_chars());
        self.rope.insert(char_idx, text);
    }

    /// Remove the char range and return the removed text.
    ///
    /// The range is clamped to the buffer; an empty or inverted range removes
    /// nothing and returns an empty string.
    pub fn remove(&mut self, range: Range<usize>) -> String {
        let len = self.rope.len_chars();
        let start = range.start.min(len);
        let end = range.end.min(len).max(start);
        if start == end {
            return String::new();
        }
        let removed = self.slice(start..end);
        self.discard(start..end);
        removed
    }

    /// Delete an already bounded range when the caller has captured the
    /// original bytes for history. No second allocation on replacement.
    pub(crate) fn discard(&mut self, chars: Range<usize>) {
        if !chars.is_empty() {
            self.rope.remove(chars);
        }
    }

    /// Get the char at `char_idx`, if it exists.
    pub fn char_at(&self, char_idx: usize) -> Option<char> {
        if char_idx < self.rope.len_chars() {
            Some(self.rope.char(char_idx))
        } else {
            None
        }
    }

    /// Iterate over every char in the buffer.
    pub fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.rope.chars()
    }

    /// Walk from a byte boundary with one rope seek. Forward begins at
    /// the character at the boundary, backward at the preceding character.
    pub fn chars_from_byte(&self, offset: usize, forward: bool) -> impl Iterator<Item = char> + '_ {
        let chars = self
            .rope
            .chars_at(self.byte_to_char(offset.min(self.len_bytes())));
        if forward {
            chars
        } else {
            chars.reversed()
        }
    }

    /// Whether the buffer's text is exactly `other`.
    ///
    /// Exact and allocation-free: the rope's chunks are compared against
    /// `other`'s bytes, so it stops at the first difference. Unlike
    /// `to_string() == other` it never materializes the document - the
    /// shell's dirty check calls it after every same-length edit.
    pub fn eq_str(&self, other: &str) -> bool {
        if self.len_bytes() != other.len() {
            return false;
        }
        let other = other.as_bytes();
        let mut offset = 0;
        for chunk in self.rope.chunks() {
            let end = offset + chunk.len();
            if other[offset..end] != *chunk.as_bytes() {
                return false;
            }
            offset = end;
        }
        true
    }

    /// Whether the buffer's text is exactly the text of `other`.
    ///
    /// Like [`eq_str`](Self::eq_str), exact and allocation-free, but when the
    /// two buffers are related by a snapshot (the shell's save point) their
    /// untouched rope chunks share the same allocation. A shared chunk is
    /// proven equal by its address, so an edit that cancels out - type a
    /// character then backspace it, undo back to the save point - compares
    /// only the changed chunk instead of scanning the whole document.
    pub fn eq_buffer(&self, other: &TextBuffer) -> bool {
        if self.len_bytes() != other.len_bytes() {
            return false;
        }
        self.rope.is_instance(&other.rope) || Self::equal_chunks(self.chunks(), other.chunks())
    }

    /// Compare the bytes in a known common interval, skipping shared leaves.
    /// An invalid or non-scalar boundary cannot establish equality.
    pub fn eq_span(&self, other: &Self, span: Range<usize>) -> bool {
        match (self.chunks_in(span.clone()), other.chunks_in(span)) {
            (Some(left), Some(right)) => Self::equal_chunks(left, right),
            _ => false,
        }
    }

    // Callers have established equal lengths.
    fn equal_chunks<'a, 'b>(
        mut left: impl Iterator<Item = &'a str>,
        mut right: impl Iterator<Item = &'b str>,
    ) -> bool {
        let mut a = left.next().unwrap_or("").as_bytes();
        let mut b = right.next().unwrap_or("").as_bytes();
        loop {
            if a.is_empty() {
                match left.next() {
                    Some(chunk) => {
                        a = chunk.as_bytes();
                        continue;
                    }
                    // Equal byte lengths and equal bytes consumed: exhausted.
                    None => return b.is_empty(),
                }
            }
            if b.is_empty() {
                match right.next() {
                    Some(chunk) => {
                        b = chunk.as_bytes();
                        continue;
                    }
                    None => return false,
                }
            }
            let common = a.len().min(b.len());
            // Same allocation implies the common prefix is identical; only
            // chunks that were copied by an edit need a byte comparison.
            if !std::ptr::eq(a.as_ptr(), b.as_ptr()) && a[..common] != b[..common] {
                return false;
            }
            a = &a[common..];
            b = &b[common..];
        }
    }

    /// Copy of the text in `range`, clamped to the buffer.
    pub fn slice(&self, range: Range<usize>) -> String {
        let len = self.rope.len_chars();
        let start = range.start.min(len);
        let end = range.end.min(len).max(start);
        if start == end {
            return String::new();
        }
        self.rope.slice(start..end).to_string()
    }

    /// Seek once to the leaf holding the line start. This workspace builds
    /// Ropey with LF-only line breaks, including when the line ends in CRLF.
    fn line_head(&self, line: usize) -> Option<LineHead<'_>> {
        if line >= self.len_lines() {
            return None;
        }
        let (chunk, byte, base, first) = self.rope.chunk_at_line_break(line);
        let (prefix, suffix) =
            chunk.split_at(ropey::str_utils::line_to_byte_idx(chunk, line - first));
        let next = byte + chunk.len();
        let (text, next_byte) = match suffix.split_once('\n') {
            Some((before, _)) => (before, None),
            None => (suffix, (next < self.len_bytes()).then_some(next)),
        };
        Some(LineHead {
            base,
            prefix,
            text,
            next_byte,
        })
    }

    /// Content of `line`, excluding its line break (and a trailing `\r` for
    /// CRLF), or `None` if out of range.
    pub fn line(&self, line: usize) -> Option<String> {
        let mut text = String::new();
        self.line_into(line, &mut text).then_some(text)
    }

    /// Write the content of `line` (same bytes as [`line`](Self::line)) into
    /// `out`, reusing its capacity, and return whether `line` is in range.
    ///
    /// The incremental scanner uses this for short reparses. A full scan
    /// streams chunks instead of repeatedly looking up individual lines.
    pub fn line_into(&self, line: usize, out: &mut String) -> bool {
        let Some(head) = self.line_head(line) else {
            return false;
        };
        out.clear();
        out.push_str(head.text);
        if let Some(next) = head.next_byte {
            for chunk in self.rope.chunks_at_byte(next).0 {
                if let Some((tail, _)) = chunk.split_once('\n') {
                    out.push_str(tail);
                    break;
                }
                out.push_str(chunk);
            }
        }
        if out.ends_with('\r') {
            out.pop();
        }
        true
    }

    /// Start reading at a character, returning its offset in the first chunk.
    pub(crate) fn chunks_at(&self, start: usize) -> (ropey::iter::Chunks<'_>, usize) {
        let (chunks, _, first, _) = self.rope.chunks_at_char(start);
        (chunks, start - first)
    }

    /// Start of the physical line containing a known character position.
    /// A backwards search in the current leaf usually avoids a second seek.
    pub(crate) fn line_start_at(&self, char_idx: usize) -> usize {
        let (chunk, _, first_char, first_line) = self.rope.chunk_at_char(char_idx);
        let byte = ropey::str_utils::char_to_byte_idx(chunk, char_idx - first_char);
        if let Some((_, body)) = chunk[..byte].rsplit_once('\n') {
            char_idx - body.chars().count()
        } else {
            self.rope.line_to_char(first_line)
        }
    }

    /// Line containing `char_idx` (clamped to the last line).
    pub fn char_to_line(&self, char_idx: usize) -> usize {
        self.rope.char_to_line(char_idx.min(self.len_chars()))
    }

    /// Char offset of the start of `line`, or `None` if out of range.
    pub fn line_to_char(&self, line: usize) -> Option<usize> {
        (line < self.rope.len_lines()).then(|| self.rope.line_to_char(line))
    }

    /// Char range of `line`'s content, excluding its line break (and a
    /// trailing `\r` for CRLF), or `None` if out of range.
    ///
    /// Always agrees with [`line`](Self::line): `slice(line_range(i))` equals
    /// `line(i)`.
    pub fn line_range(&self, line: usize) -> Option<Range<usize>> {
        let head = self.line_head(line)?;
        let start = head.base + head.prefix.chars().count();
        if head.next_byte.is_none() {
            let text = head.text.strip_suffix('\r').unwrap_or(head.text);
            return Some(start..start + text.chars().count());
        }
        let mut end = if line + 1 < self.rope.len_lines() {
            // The next line starts right after this line's `\n`.
            self.rope.line_to_char(line + 1) - 1
        } else {
            self.rope.len_chars()
        };
        // CRLF: drop the `\r` that belongs to the line break.
        if end > start && self.rope.char(end - 1) == '\r' {
            end -= 1;
        }
        Some(start..end)
    }

    /// UTF-8 byte offset of char `char_idx` (clamped).
    ///
    /// This is the bridge between char addressing (the block index) and byte
    /// addressing (the Markdown parsers' offset iterators).
    pub fn char_to_byte(&self, char_idx: usize) -> usize {
        self.rope.char_to_byte(char_idx.min(self.len_chars()))
    }

    /// Char offset of UTF-8 byte `byte_idx` (clamped), the inverse of
    /// [`char_to_byte`](Self::char_to_byte).
    pub fn byte_to_char(&self, byte_idx: usize) -> usize {
        self.rope.byte_to_char(byte_idx.min(self.len_bytes()))
    }

    /// UTF-16 code unit offset of char `char_idx` (clamped).
    pub fn char_to_utf16(&self, char_idx: usize) -> usize {
        self.rope.char_to_utf16_cu(char_idx.min(self.len_chars()))
    }

    /// Char offset of UTF-16 code unit `utf16_idx` (clamped).
    ///
    /// A UTF-16 index that falls in the middle of a surrogate pair maps to the
    /// char containing it.
    pub fn utf16_to_char(&self, utf16_idx: usize) -> usize {
        self.rope.utf16_cu_to_char(utf16_idx.min(self.len_utf16()))
    }
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl From<&str> for TextBuffer {
    fn from(text: &str) -> Self {
        Self::from_text(text)
    }
}

impl From<String> for TextBuffer {
    fn from(text: String) -> Self {
        Self::from_text(&text)
    }
}

impl std::str::FromStr for TextBuffer {
    type Err = std::convert::Infallible;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_text(text))
    }
}

impl fmt::Display for TextBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.rope.slice(..))
    }
}

impl fmt::Debug for TextBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextBuffer")
            .field("chars", &self.len_chars())
            .field("lines", &self.len_lines())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_chunks_and_line_boundaries_use_utf8_coordinates() {
        let s = format!("é한\r\n{}🖤\na", "xx한".repeat(1000));
        let b = TextBuffer::from_text(&s);
        for i in 0..=s.len() {
            let expected = s.as_bytes()[i..]
                .iter()
                .position(|&c| c == b'\n')
                .map(|k| i + k + 1);
            assert_eq!(b.next_line_byte(i), expected);
        }
        assert_eq!(b.next_line_byte(s.len() + 1), None);
        let reversed = 5..s.len().min(2);
        for r in [
            0..0,
            1..4,
            2..5,
            0..4,
            0..s.len(),
            2..s.len() - 1,
            reversed,
            0..s.len() + 1,
        ] {
            assert_eq!(
                b.chunks_in(r.clone()).map(|v| v.collect::<String>()),
                s.get(r).map(str::to_owned)
            );
        }
    }

    /// Walk every line and check that all line accessors agree.
    fn assert_line_accessors_agree(buffer: &TextBuffer) {
        for line in 0..buffer.len_lines() {
            let range = buffer
                .line_range(line)
                .unwrap_or_else(|| panic!("missing line range for line {line}"));
            let content = buffer
                .line(line)
                .unwrap_or_else(|| panic!("missing line {line}"));
            let start = buffer
                .line_to_char(line)
                .unwrap_or_else(|| panic!("missing line start for line {line}"));
            assert_eq!(
                range.start, start,
                "line {line}: range start vs line_to_char"
            );
            assert_eq!(
                buffer.slice(range.clone()),
                content,
                "line {line}: slice vs line"
            );
            assert_eq!(buffer.char_to_line(start), line, "line {line}: round trip");
            assert!(!content.ends_with('\n'), "line {line} kept its newline");
        }
        assert_eq!(buffer.line(buffer.len_lines()), None);
        assert_eq!(buffer.line_range(buffer.len_lines()), None);
        assert_eq!(buffer.line_to_char(buffer.len_lines()), None);
    }

    #[test]
    fn new_is_empty() {
        let buffer = TextBuffer::new();
        assert!(buffer.is_empty());
        assert_eq!(buffer.len_chars(), 0);
        assert_eq!(buffer.len_bytes(), 0);
        assert_eq!(buffer.len_utf16(), 0);
        assert_eq!(buffer.len_lines(), 1);
        assert_eq!(buffer.to_string(), "");
        assert_eq!(buffer.char_to_line(0), 0);
        assert_eq!(buffer.line_to_char(0), Some(0));
        assert_eq!(buffer.line(0).as_deref(), Some(""));
        assert_eq!(buffer.line_range(0), Some(0..0));
        assert_eq!(buffer.char_to_utf16(0), 0);
        assert_eq!(buffer.utf16_to_char(0), 0);
        assert_line_accessors_agree(&buffer);
    }

    #[test]
    fn insert_and_remove_ascii() {
        let mut buffer = TextBuffer::from("hello world");
        buffer.insert(5, ",");
        assert_eq!(buffer.to_string(), "hello, world");
        buffer.insert(0, ">> ");
        assert_eq!(buffer.to_string(), ">> hello, world");
        buffer.insert(buffer.len_chars(), "!");
        assert_eq!(buffer.to_string(), ">> hello, world!");

        let removed = buffer.remove(0..3);
        assert_eq!(removed, ">> ");
        assert_eq!(buffer.to_string(), "hello, world!");
        assert_line_accessors_agree(&buffer);
    }

    #[test]
    fn handles_multibyte_text() {
        let mut buffer = TextBuffer::new();
        buffer.insert(0, "aé中🙂");
        assert_eq!(buffer.len_chars(), 4);
        assert_eq!(buffer.len_bytes(), 1 + 2 + 3 + 4);
        assert_eq!(buffer.char_at(1), Some('é'));
        assert_eq!(buffer.char_at(4), None);

        let removed = buffer.remove(1..3);
        assert_eq!(removed, "é中");
        assert_eq!(buffer.to_string(), "a🙂");
    }

    #[test]
    fn utf16_conversions() {
        // '🙂' is a surrogate pair (2 UTF-16 code units).
        let buffer = TextBuffer::from("aé中🙂z");
        assert_eq!(buffer.len_utf16(), 1 + 1 + 1 + 2 + 1);
        assert_eq!(buffer.char_to_utf16(0), 0);
        assert_eq!(buffer.char_to_utf16(1), 1); // after 'a'
        assert_eq!(buffer.char_to_utf16(2), 2); // after 'é'
        assert_eq!(buffer.char_to_utf16(3), 3); // after '中'
        assert_eq!(buffer.char_to_utf16(4), 5); // after the surrogate pair
        assert_eq!(buffer.char_to_utf16(5), 6); // end

        assert_eq!(buffer.utf16_to_char(0), 0);
        assert_eq!(buffer.utf16_to_char(1), 1);
        assert_eq!(buffer.utf16_to_char(3), 3);
        // Inside the pair: maps to the char containing it.
        assert_eq!(buffer.utf16_to_char(4), 3);
        assert_eq!(buffer.utf16_to_char(5), 4);
        assert_eq!(buffer.utf16_to_char(6), 5);

        // Out of range clamps instead of panicking.
        assert_eq!(buffer.char_to_utf16(99), buffer.len_utf16());
        assert_eq!(buffer.utf16_to_char(99), buffer.len_chars());
    }

    #[test]
    fn char_to_byte_handles_multibyte_text() {
        let buffer = TextBuffer::from("aé中🙂z");
        assert_eq!(buffer.char_to_byte(0), 0);
        assert_eq!(buffer.char_to_byte(1), 1);
        assert_eq!(buffer.char_to_byte(2), 3);
        assert_eq!(buffer.char_to_byte(3), 6);
        assert_eq!(buffer.char_to_byte(4), 10);
        assert_eq!(buffer.char_to_byte(5), 11);
        // Clamps instead of panicking.
        assert_eq!(buffer.char_to_byte(99), buffer.len_bytes());

        // byte_to_char is its inverse at every char boundary.
        for char_idx in 0..=buffer.len_chars() {
            let byte = buffer.char_to_byte(char_idx);
            assert_eq!(buffer.byte_to_char(byte), char_idx);
        }
        // Bytes inside a multibyte char map to the char containing them.
        assert_eq!(buffer.byte_to_char(2), 1); // inside 'é' (bytes 1..3)
        assert_eq!(buffer.byte_to_char(99), buffer.len_chars());
    }

    #[test]
    fn clamps_out_of_range_positions() {
        let mut buffer = TextBuffer::from("abc");
        buffer.insert(99, "d");
        assert_eq!(buffer.to_string(), "abcd");
        let removed = buffer.remove(2..99);
        assert_eq!(removed, "cd");
        assert_eq!(buffer.to_string(), "ab");
        let (start, end) = (5, 2);
        assert_eq!(buffer.remove(start..end), "");
        assert_eq!(buffer.slice(1..99), "b");
    }

    #[test]
    fn line_conversions_round_trip() {
        let buffer = TextBuffer::from("alpha\nbeta\ngamma");
        assert_eq!(buffer.len_lines(), 3);
        assert_eq!(buffer.char_to_line(0), 0);
        assert_eq!(buffer.char_to_line(6), 1);
        assert_eq!(buffer.char_to_line(11), 2);
        assert_eq!(buffer.char_to_line(16), 2);

        for line in 0..3 {
            let start = buffer.line_to_char(line).unwrap();
            assert_eq!(buffer.char_to_line(start), line);
        }
        assert_eq!(buffer.line_to_char(3), None);
        assert_eq!(buffer.line(1).as_deref(), Some("beta"));
        assert_eq!(buffer.line(3), None);
        assert_line_accessors_agree(&buffer);
    }

    #[test]
    fn line_accessors_after_edits() {
        let mut buffer = TextBuffer::from("one\ntwo");
        assert_eq!(buffer.len_lines(), 2);
        assert_eq!(buffer.char_to_line(4), 1);

        buffer.insert(3, "\n1.5");
        assert_eq!(buffer.to_string(), "one\n1.5\ntwo");
        assert_eq!(buffer.len_lines(), 3);
        assert_eq!(buffer.char_to_line(4), 1);
        assert_eq!(buffer.char_to_line(8), 2);
        assert_eq!(buffer.line(1).as_deref(), Some("1.5"));
        assert_line_accessors_agree(&buffer);

        buffer.remove(3..7);
        assert_eq!(buffer.to_string(), "one\ntwo");
        assert_eq!(buffer.len_lines(), 2);
        assert_eq!(buffer.char_to_line(4), 1);
        assert_line_accessors_agree(&buffer);
    }

    #[test]
    fn line_ranges_stay_consistent_after_deletes() {
        let mut buffer = TextBuffer::from("a\nbb\nccc\ndddd");
        assert_eq!(buffer.remove(1..8), "\nbb\nccc");
        assert_eq!(buffer.to_string(), "a\ndddd");
        assert_eq!(buffer.len_lines(), 2);
        assert_eq!(buffer.line(0).as_deref(), Some("a"));
        assert_eq!(buffer.line(1).as_deref(), Some("dddd"));
        assert_eq!(buffer.line_range(1), Some(2..6));
        assert_line_accessors_agree(&buffer);

        // Delete the remaining newline: the document becomes one line.
        assert_eq!(buffer.remove(1..2), "\n");
        assert_eq!(buffer.len_lines(), 1);
        assert_eq!(buffer.line(0).as_deref(), Some("adddd"));
        assert_line_accessors_agree(&buffer);
    }

    #[test]
    fn len_lines_matches_iteration() {
        for text in [
            "",
            "a",
            "a\n",
            "a\nb",
            "a\n\n",
            "é中\n🙂",
            "a\r\nb\r\n",
            "a\rb",
            "a\r",
            "\n\n\n",
        ] {
            let buffer = TextBuffer::from(text);
            assert_eq!(
                buffer.len_lines(),
                text.matches('\n').count() + 1,
                "line count for {text:?}"
            );
            assert_line_accessors_agree(&buffer);
        }
    }

    #[test]
    fn crlf_and_cr_line_content() {
        let buffer = TextBuffer::from("a\r\nb");
        assert_eq!(buffer.len_lines(), 2);
        assert_eq!(buffer.line(0).as_deref(), Some("a"));
        assert_eq!(buffer.line(1).as_deref(), Some("b"));
        assert_line_accessors_agree(&buffer);

        // A lone `\r` is content, not a line break, under `\n` semantics.
        let buffer = TextBuffer::from("a\rb");
        assert_eq!(buffer.len_lines(), 1);
        assert_eq!(buffer.line(0).as_deref(), Some("a\rb"));
        assert_line_accessors_agree(&buffer);

        // Iterating every line must never panic.
        for line in 0..buffer.len_lines() {
            let _ = buffer.line(line);
            let _ = buffer.line_range(line);
            let _ = buffer.line_to_char(line);
        }
    }

    #[test]
    fn direct_line_reads_agree_with_ranges_across_chunks_and_edits() {
        let mut buffer = TextBuffer::from_text(&format!(
            "{}\r\n\n{}\n\r\nlast\r",
            "🙂한".repeat(350),
            "a\rb".repeat(1100)
        ));
        let mut out = String::from("old scratch");
        for edit in ["", "\n🙂", "\r\n", "\r\r\n"] {
            buffer.insert(512, edit);
            for n in 0..buffer.len_lines() {
                let expected = buffer.slice(buffer.line_range(n).unwrap());
                assert!(buffer.line_into(n, &mut out));
                assert_eq!(out, expected);
                assert_eq!(buffer.line(n).unwrap(), expected);
            }
            let saved = out.clone();
            assert!(!buffer.line_into(buffer.len_lines(), &mut out));
            assert_eq!(out, saved);
        }
    }

    #[test]
    fn line_starts_and_content_match_flat_text_after_edits_at_leaf_boundaries() {
        let mut buffer = TextBuffer::from_text(&"a🙂\r\n\n中\rb\nfoo bar\t\n".repeat(830));
        for n in [0, 1, 2, 3, 64, 480, 960, 1024, 1536, 4000] {
            let chunk_start = buffer.rope.chunk_at_char(n).2;
            buffer.insert(
                chunk_start,
                &format!("{}\r\n\n{}\r", "한".repeat(n), "Z".repeat(n % 13)),
            );
            if n > 0 {
                buffer.discard(chunk_start..chunk_start + 1);
            }
            let flat = buffer.rope.to_string();
            let mut start = 0;
            for (line, raw) in flat.split('\n').enumerate() {
                let body = raw.strip_suffix('\r').unwrap_or(raw);
                let end = start + raw.chars().count();
                assert_eq!(buffer.line(line).as_deref(), Some(body));
                assert_eq!(
                    buffer.line_range(line),
                    Some(start..start + body.chars().count())
                );
                for target in [start, start + (end - start) / 2, end] {
                    assert_eq!(buffer.line_start_at(target), start);
                }
                start = end + 1;
            }
        }
    }

    #[test]
    fn line_content_excludes_newline() {
        let buffer = TextBuffer::from("a\n\nb\n");
        assert_eq!(buffer.len_lines(), 4);
        assert_eq!(buffer.line(0).as_deref(), Some("a"));
        assert_eq!(buffer.line(1).as_deref(), Some(""));
        assert_eq!(buffer.line(2).as_deref(), Some("b"));
        assert_eq!(buffer.line(3).as_deref(), Some(""));
        assert_line_accessors_agree(&buffer);
    }

    #[test]
    fn unicode_line_content() {
        let buffer = TextBuffer::from("é中🙂\nsecond\n");
        assert_eq!(buffer.line(0).as_deref(), Some("é中🙂"));
        assert_eq!(buffer.line(1).as_deref(), Some("second"));
        assert_eq!(buffer.line(2).as_deref(), Some(""));
        assert_line_accessors_agree(&buffer);
    }

    #[test]
    fn snapshot_is_independent() {
        let mut buffer = TextBuffer::from("before");
        let snapshot = buffer.snapshot();
        buffer.insert(6, " after");
        assert_eq!(snapshot.to_string(), "before");
        assert_eq!(buffer.to_string(), "before after");
    }

    #[test]
    fn text_buffer_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<TextBuffer>();
        assert_send_sync::<Rope>();
    }

    #[test]
    fn eq_str_is_exact() {
        let buffer = TextBuffer::from("hello world\nsecond line");
        assert!(buffer.eq_str("hello world\nsecond line"));
        assert!(!buffer.eq_str("hello world\nsecond lin"));
        assert!(!buffer.eq_str("hello world\nsecond line!"));
        assert!(!buffer.eq_str("hello world\nsecond lan"));
        assert!(!buffer.eq_str("hello"));
        assert!(!buffer.eq_str(""));
        assert!(TextBuffer::new().eq_str(""));
        assert!(!TextBuffer::new().eq_str("x"));
    }

    #[test]
    fn eq_str_handles_multibyte_and_fragmented_ropes() {
        // Multi-byte text: the comparison is byte-wise, so a difference that
        // shares a prefix inside one char must still be detected.
        let buffer = TextBuffer::from("héllo ✓ 日本語");
        assert!(buffer.eq_str("héllo ✓ 日本語"));
        assert!(!buffer.eq_str("héllo ✓ 日本"));
        assert!(!buffer.eq_str("héllo ✓ 日本話"));
        assert!(!buffer.eq_str("hello ✓ 日本語"));

        // A rope fragmented by many small edits still compares exactly.
        let mut edited = TextBuffer::from("");
        for piece in ["alpha ", "beta ", "gamma ", "δelta ", "epsilon"] {
            let end = edited.len_chars();
            edited.insert(end, piece);
        }
        let expected = edited.to_string();
        assert!(edited.eq_str(&expected));
        assert!(!edited.eq_str(&expected.replace("gamma", "gama")));
    }

    #[test]
    fn equal_byte_ranges_across_different_leaf_boundaries() {
        let value = "한a🖤x".repeat(2000);
        let a = TextBuffer::from_text(&value);
        let mut b = a.clone();
        b.insert(2000, &"z".repeat(950));
        b.remove(2000..2950);
        assert!(a.eq_span(&b, 3..value.len() - 1));
        b.remove(2000..2001);
        b.insert(2000, "문");
        let at = a.char_to_byte(2000);
        assert!(!a.eq_span(&b, 3..value.len() - 1));
        assert!(a.eq_span(&b, 0..at));
        assert!(a.eq_span(&b, at + 3..value.len()));
        assert!(!a.eq_span(&b, at + 1..value.len()));
        assert!(!a.eq_span(&b, 0..value.len() + 1));
    }

    #[test]
    fn eq_buffer_is_exact_and_skips_shared_snapshot_chunks() {
        let mut buffer = TextBuffer::from("hello world\nsecond line");
        let saved = buffer.clone();
        assert!(buffer.eq_buffer(&saved));

        // A cancelled edit returns to the save point: the comparison is exact
        // even though the edited leaf is a new allocation.
        buffer.insert(5, " there");
        assert!(!buffer.eq_buffer(&saved));
        buffer.remove(5..11);
        assert!(buffer.eq_buffer(&saved));

        // A replacement with the same bytes is still equal, a different byte
        // is not.
        buffer.insert(5, "x");
        assert!(!buffer.eq_buffer(&saved));
        buffer.remove(5..6);
        assert!(buffer.eq_buffer(&saved));
        let mut changed = buffer.clone();
        changed.insert(0, "H");
        assert!(!changed.eq_buffer(&saved));

        // Separate allocations with equal text compare equal: the pointer
        // shortcut must never hide a real difference.
        let rebuilt = TextBuffer::from(buffer.to_string());
        assert!(buffer.eq_buffer(&rebuilt));
        assert!(rebuilt.eq_buffer(&buffer));

        // Multibyte and fragmented ropes keep the byte-exact contract.
        let mut unicode = TextBuffer::from("héllo ✓ 日本語");
        let unicode_saved = unicode.clone();
        unicode.insert(7, "!");
        assert!(!unicode.eq_buffer(&unicode_saved));
        unicode.remove(7..8);
        assert!(unicode.eq_buffer(&unicode_saved));
        let mut fragmented = TextBuffer::from("");
        for piece in ["alpha ", "beta ", "gamma ", "δelta ", "epsilon"] {
            let end = fragmented.len_chars();
            fragmented.insert(end, piece);
        }
        let fragmented_saved = fragmented.clone();
        assert!(fragmented.eq_buffer(&fragmented_saved));
        fragmented.remove(11..16);
        assert!(!fragmented.eq_buffer(&fragmented_saved));
        fragmented.insert(11, "gamma");
        assert!(fragmented.eq_buffer(&fragmented_saved));

        assert!(TextBuffer::new().eq_buffer(&TextBuffer::new()));
        assert!(!TextBuffer::new().eq_buffer(&TextBuffer::from("x")));
        assert!(!TextBuffer::from("x").eq_buffer(&TextBuffer::new()));
    }
}

#[cfg(test)]
mod grapheme_tests {
    use super::*;
    #[test]
    fn a_continuous_grapheme_walk_keeps_its_context_across_chunks() {
        for text in [
            String::new(),
            "ascii words\r\n".repeat(201),
            "a🇰🇷🇺🇸한👩🏽‍💻한e\u{301}\r\nनमस्ते. á b ".repeat(221),
            format!("abc{}xyz", "\u{301}".repeat(2800)),
        ] {
            let buffer = TextBuffer::from_text(&text);
            let forward = text
                .grapheme_indices(true)
                .map(|(i, g)| (i + g.len(), g.chars().next().unwrap()));
            let backward = text
                .grapheme_indices(true)
                .rev()
                .map(|(i, g)| (i, g.chars().next().unwrap()));
            assert_eq!(
                buffer.grapheme_heads_from_byte(0, true).collect::<Vec<_>>(),
                forward.collect::<Vec<_>>()
            );
            assert_eq!(
                buffer
                    .grapheme_heads_from_byte(text.len(), false)
                    .collect::<Vec<_>>(),
                backward.collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn rope_steps_match_contiguous_segmentation_across_chunk_boundaries() {
        let text = format!(
            "{}{}{}",
            "a🇰🇷한👩🏽‍💻한e\u{301}\r\n".repeat(80),
            "e\u{301}".repeat(250),
            "\u{301}".repeat(2800)
        );
        let buffer = TextBuffer::from_text(&text);
        let mut stops: Vec<_> = grapheme_starts(&text).collect();
        stops.push(text.len());
        for pair in stops.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert_eq!(buffer.grapheme_boundary(a, true, false), b, "next {a}");
            assert_eq!(buffer.grapheme_boundary(b, false, false), a, "previous {b}");
            assert_eq!(buffer.grapheme_boundary(a, false, true), a);
            let mid = a + text[a..].chars().next().unwrap().len_utf8();
            if mid < b {
                assert_eq!(buffer.grapheme_boundary(mid, false, true), a);
                assert_eq!(buffer.grapheme_boundary(mid, true, true), b);
            }
        }
    }
}
