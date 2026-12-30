//! The status line: one bottom row describing the document and the caret.
//!
//! [`StatusInfo`] is the model half - path, dirty flag, 1-based caret
//! position, selection size, encoding and line ending - computed from the app
//! on demand, so it can never disagree with the editor it describes. The
//! paint plan projects it into a [`StatusPaint`](crate::paint::StatusPaint)
//! strip; a painter draws that strip with the active palette.
//!
//! Everything here is platform-neutral and headless-testable: the Win32 host
//! only draws the row.

use std::ops::Range;
use std::path::PathBuf;

use kern_core::TextBuffer;

use crate::encoding::{Encoding, LineEnding};

/// Characters of a path kept before the middle is elided.
///
/// A path is the one status item with no natural bound; keeping the head (the
/// drive or mount) and a longer tail (the file name) makes it recognizable
/// without letting it push the other items off the row.
pub const STATUS_PATH_BUDGET: usize = 64;

/// One frame's status content, computed from the app's live state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusInfo {
    /// The document's file, `None` for an untitled buffer.
    pub path: Option<PathBuf>,
    /// Whether the document differs from its save point.
    pub dirty: bool,
    /// 1-based source line of the caret.
    pub line: usize,
    /// 1-based character column of the caret in that line.
    pub column: usize,
    /// Number of characters the selection covers (0 when collapsed).
    pub selection_chars: usize,
    /// The encoding the next save writes.
    pub encoding: Encoding,
    /// The line-ending style the next save writes.
    pub line_ending: LineEnding,
    /// A transient message (a refused link, a warning): shown after the
    /// regular items.
    pub message: Option<String>,
}

impl StatusInfo {
    /// The file item: the path (middle-elided when long) or `Untitled`, with
    /// a `*` dirty marker in front.
    pub fn file_label(&self) -> String {
        let name = self
            .path
            .as_ref()
            .map_or_else(|| "Untitled".to_string(), |path| path.display().to_string());
        let name = elide_middle(&name, STATUS_PATH_BUDGET);
        if self.dirty {
            format!("*{name}")
        } else {
            name
        }
    }

    /// The caret position item: `Ln <line>, Col <column>`, both 1-based.
    pub fn position_label(&self) -> String {
        format!("Ln {}, Col {}", self.line, self.column)
    }

    /// The selection item: `<n> sel` (always shown, `0 sel` included).
    pub fn selection_label(&self) -> String {
        format!("{} sel", self.selection_chars)
    }

    /// The labelled values of the row, in display order.
    ///
    /// The first item is the file (drawn at the left edge); the rest are
    /// right-aligned as one group by a painter. Labels are stable semantic
    /// keys, values are the display text.
    pub fn items(&self) -> Vec<(String, String)> {
        let mut items = vec![
            ("file".to_string(), self.file_label()),
            ("position".to_string(), self.position_label()),
            ("selection".to_string(), self.selection_label()),
            ("encoding".to_string(), self.encoding.label().to_string()),
            ("eol".to_string(), self.line_ending.label().to_string()),
        ];
        if let Some(message) = &self.message {
            items.push(("message".to_string(), message.clone()));
        }
        items
    }
}

/// 1-based line and character column of a source byte offset.
///
/// Columns count characters (Unicode scalar values), not bytes or UTF-16
/// units: a tab is one column and an astral character is one column. The
/// offset is clamped to the document and to a char boundary.
///
/// An offset inside a CRLF pair (between the `\r` and the `\n`) belongs to the
/// next line: the buffer keeps raw `\r`s even though the app normalizes line
/// endings before text reaches the editor, so this is defensive, not a state
/// the status line normally sees.
pub fn caret_line_column(buffer: &TextBuffer, offset: usize) -> (usize, usize) {
    let char_offset = buffer.byte_to_char(offset);
    let line = buffer.char_to_line(char_offset);
    if char_offset > 0
        && buffer.char_at(char_offset - 1) == Some('\r')
        && buffer.char_at(char_offset) == Some('\n')
    {
        return (line + 2, 1);
    }
    let line_start = buffer.line_to_char(line).unwrap_or(0);
    (line + 1, char_offset - line_start + 1)
}

/// Number of characters in a source byte range (0 for an empty range).
pub fn range_chars(buffer: &TextBuffer, range: Range<usize>) -> usize {
    let start = buffer.byte_to_char(range.start);
    let end = buffer.byte_to_char(range.end.max(range.start));
    end - start
}

/// `text` shortened to `max_chars` characters by replacing the middle with
/// `…`.
///
/// The tail keeps more characters than the head (paths end in the file name).
/// A budget too small for head, ellipsis and tail returns the ellipsis alone;
/// text that fits is returned unchanged.
pub fn elide_middle(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let keep = max_chars - 1;
    if keep == 0 {
        return "…".to_string();
    }
    let head = keep / 3;
    let tail = keep - head;
    // The budget counts scalars. Snap inward at both cuts so that even
    // a long decomposed syllable or emoji sequence stays whole. Most file
    // names need no segmentation, and we can skip the elided middle.
    let (left, right) = if text.is_ascii() && !text.contains('\r') {
        (head, text.len() - tail)
    } else {
        let mut left = 0;
        let mut remaining = head;
        for cluster in kern_core::buffer::graphemes(text) {
            let Some(next) = remaining.checked_sub(cluster.chars().count()) else {
                break;
            };
            remaining = next;
            left += cluster.len();
        }
        let mut right = text.len();
        let mut remaining = tail;
        for start in kern_core::buffer::grapheme_starts(text).rev() {
            let Some(next) = remaining.checked_sub(text[start..right].chars().count()) else {
                break;
            };
            remaining = next;
            right = start;
        }
        (left, right)
    };
    let mut out = String::with_capacity(left + '…'.len_utf8() + text.len() - right);
    out.push_str(&text[..left]);
    out.push('…');
    out.push_str(&text[right..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> StatusInfo {
        StatusInfo {
            path: None,
            dirty: false,
            line: 1,
            column: 1,
            selection_chars: 0,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
            message: None,
        }
    }

    #[test]
    fn an_untitled_clean_document_shows_its_defaults() {
        let info = info();
        assert_eq!(info.file_label(), "Untitled");
        assert_eq!(info.position_label(), "Ln 1, Col 1");
        assert_eq!(info.selection_label(), "0 sel");
        assert_eq!(
            info.items(),
            vec![
                ("file".to_string(), "Untitled".to_string()),
                ("position".to_string(), "Ln 1, Col 1".to_string()),
                ("selection".to_string(), "0 sel".to_string()),
                ("encoding".to_string(), "UTF-8".to_string()),
                ("eol".to_string(), "LF".to_string()),
            ]
        );
    }

    #[test]
    fn the_dirty_marker_and_message_are_part_of_the_row() {
        let mut info = info();
        info.path = Some(PathBuf::from("/docs/notes.md"));
        info.dirty = true;
        info.message = Some("refused".to_string());
        assert_eq!(info.file_label(), "*/docs/notes.md");
        let items = info.items();
        assert_eq!(items.last().unwrap().0, "message");
        assert_eq!(items.last().unwrap().1, "refused");
    }

    #[test]
    fn line_and_column_are_one_based_characters() {
        let buffer = TextBuffer::from_text("ab\nc中d\n");
        // Start of the document.
        assert_eq!(caret_line_column(&buffer, 0), (1, 1));
        // After "ab" on the first line.
        assert_eq!(caret_line_column(&buffer, 2), (1, 3));
        // The second line's first char (after the '\n').
        assert_eq!(caret_line_column(&buffer, 3), (2, 1));
        // After the two-byte CJK char: one column, not two.
        assert_eq!(caret_line_column(&buffer, 3 + 1 + 3), (2, 3));
        // Clamped past the end.
        assert_eq!(caret_line_column(&buffer, 999), (3, 1));
    }

    #[test]
    fn an_offset_inside_a_raw_crlf_break_belongs_to_the_next_line() {
        // The buffer keeps raw `\r`s even though the app normalizes endings:
        // a position between `\r` and `\n` must not report a column past the
        // visible line.
        let buffer = TextBuffer::from_text("a\r\nb");
        assert_eq!(caret_line_column(&buffer, 0), (1, 1));
        assert_eq!(caret_line_column(&buffer, 1), (1, 2));
        assert_eq!(caret_line_column(&buffer, 2), (2, 1), "between \\r and \\n");
        assert_eq!(caret_line_column(&buffer, 3), (2, 1));
        assert_eq!(caret_line_column(&buffer, 4), (2, 2));
    }

    #[test]
    fn range_chars_counts_characters() {
        let buffer = TextBuffer::from_text("a中🙂b");
        // "中" is 3 bytes, "🙂" 4: four characters, nine bytes.
        assert_eq!(buffer.len_bytes(), 9);
        assert_eq!(range_chars(&buffer, 0..9), 4);
        assert_eq!(range_chars(&buffer, 1..4), 1);
        assert_eq!(range_chars(&buffer, 4..4), 0);
        // An inverted range is empty, not a panic.
        let (start, end) = (6, 2);
        assert_eq!(range_chars(&buffer, start..end), 0);
    }

    #[test]
    fn elide_path_preserves_graphemes_at_both_cuts() {
        for path in [
            "🙂/a\u{301}/b\u{308}/👩‍💻/한글.md",
            "C:/🇰🇷🇬🇧/부산/👨‍👧‍👧.md",
            "C:/🌴/a\r\nb/👍🏽",
        ] {
            let boundaries: Vec<_> = kern_core::buffer::grapheme_starts(path)
                .chain([path.len()])
                .collect();
            for count in 1..=path.chars().count() {
                let elided = elide_middle(path, count);
                assert!(elided.chars().count() <= count);
                if elided != path {
                    let (start, end) = elided.split_once('…').unwrap();
                    assert!(path.starts_with(start) && path.ends_with(end));
                    assert!(boundaries.contains(&start.len()), "{count}: {elided}");
                    assert!(
                        boundaries.contains(&(path.len() - end.len())),
                        "{count}: {elided}"
                    );
                }
            }
        }
    }

    #[test]
    fn elide_keeps_the_ends_and_never_exceeds_the_budget() {
        assert_eq!(elide_middle("short", 10), "short");
        assert_eq!(elide_middle("abcdefghij", 5), "a…hij");
        assert_eq!(elide_middle("abcdefghij", 0), "");
        assert_eq!(elide_middle("abcdefghij", 1), "…");
        assert_eq!(elide_middle("abcdefghij", 2), "…j");
        for budget in 0..12 {
            let elided = elide_middle("C:/very/long/path/to/file.md", budget);
            assert!(
                elided.chars().count() <= budget.max(1),
                "budget {budget}: {elided:?}"
            );
        }
        let path = elide_middle("C:/very/long/path/to/file.md", 12);
        assert!(path.contains('…'), "{path:?}");
        assert!(
            path.ends_with("file.md"),
            "the file name survives: {path:?}"
        );
    }
}
