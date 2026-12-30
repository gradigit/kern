//! Copying an entire logical code block is independent of its layout pages.
//! Use the scanner's container and indentation rules on the source. A tab
//! can finish a Markdown prefix and also supply indentation to the code.
use super::{fence_close, fence_open, BlockIndex, BlockKind, Container, Prefix};

/// The delimiter and indentation of an opening fence. Parsed with the
/// same rules as the block scanner, including nested list and quote paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeFence {
    marker: u8,
    width: usize,
    indent: usize,
}

impl CodeFence {
    /// Read the opening fence and the first word of its info string.
    pub fn parse<'a>(line: &'a str, path: &[Container]) -> Option<(Self, &'a str)> {
        let content = Prefix::content(line, path);
        let start = content.marker(line.as_bytes())?;
        let (marker, width) = fence_open(&line[start.byte..])?;
        let language = line[start.byte + width..]
            .split_whitespace()
            .next()
            .unwrap_or("");
        Some((
            Self {
                marker,
                width,
                indent: start.column - content.column,
            },
            language,
        ))
    }

    /// Does this physical line end the code block?
    pub fn closes(self, line: &str, path: &[Container]) -> bool {
        let line = line.trim_end_matches(['\r', '\n']);
        Prefix::content(line, path)
            .marker(line.as_bytes())
            .is_some_and(|p| fence_close(&line[p.byte..], self.marker, self.width))
    }
}

/// The first word of an opening fence's info string, with its original case.
pub fn fence_language<'a>(line: &'a str, path: &[Container]) -> Option<&'a str> {
    let (_, word) = CodeFence::parse(line, path)?;
    (!word.is_empty()).then_some(word)
}

impl BlockIndex {
    /// Return only the code. Exclude fences, structural indentation, list
    /// continuations and quote markers, retaining the original line endings.
    /// `at` may address any page of a code block.
    pub fn code_block_text(&self, at: usize) -> Option<String> {
        let pages = self.logical_blocks(at);
        let range = self.blocks.get(pages)?;
        let first = range.first()?;
        let path = first.container_path();
        let buffer = self.text_buffer();
        let mut start = first.range.start;
        let mut end = range.last()?.range.end;
        let indent = match first.semantic_leaf() {
            BlockKind::FencedCode => {
                let line = buffer.char_to_line(start);
                let header = buffer.line(line)?;
                let (fence, _) = CodeFence::parse(&header, path)?;
                let last = buffer.char_to_line(end.checked_sub(1)?);
                if line >= last {
                    return Some(String::new());
                }
                start = buffer.line_to_char(line + 1)?;
                let tail = buffer.line(last)?;
                if fence.closes(&tail, path) {
                    end = buffer.line_to_char(last)?;
                }
                fence.indent
            }
            BlockKind::IndentedCode => 4,
            _ => return None,
        };
        if path.is_empty() && indent == 0 {
            return Some(buffer.slice(start..end));
        }

        let bytes = buffer.char_to_byte(start)..buffer.char_to_byte(end);
        let mut body = String::with_capacity(bytes.len());
        let mut emit = |line: &str| {
            let pos = Prefix::content(line, path).indent(line.as_bytes(), indent);
            body.push_str(&"    "[..pos.extra]);
            body.push_str(&line[pos.byte..]);
        };
        // Most lines borrow one rope chunk. Reuse a single scratch string
        // for the occasional line crossing a chunk boundary.
        let mut partial = String::new();
        for chunk in buffer.chunks_in(bytes)? {
            for piece in chunk.split_inclusive('\n') {
                if !piece.ends_with('\n') {
                    partial.push_str(piece);
                } else if partial.is_empty() {
                    emit(piece);
                } else {
                    partial.push_str(piece);
                    emit(&partial);
                    partial.clear();
                }
            }
        }
        if !partial.is_empty() {
            emit(&partial);
        }
        Some(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_respects_quotes_list_widths_tabs_fence_length_and_final_break() {
        for (text, body, tag) in [
            (
                "~~~~Rust edition=2024\nfn main() {}\n~~~\n~~~~\n",
                "fn main() {}\n~~~\n",
                Some("Rust"),
            ),
            (
                "\x60\x60\x60C++ opt\r\n\tfoo\r\n\x60\x60\x60\r\n",
                "\tfoo\r\n",
                Some("C++"),
            ),
            (
                "  ~~~py\n    print(1)\n x\n \ty\n  ~~~",
                "  print(1)\nx\n  y\n",
                Some("py"),
            ),
            (
                "> ~~~ bash mode\n> echo 한글\n>   # code\n> ~~~",
                "echo 한글\n  # code\n",
                Some("bash"),
            ),
            (
                "- ~~~SQL\n  SELECT *\n    FROM t\n  ~~~",
                "SELECT *\n  FROM t\n",
                Some("SQL"),
            ),
            (
                "> 12. ~~~js\n>     let a=1;\n>     ~~~",
                "let a=1;\n",
                Some("js"),
            ),
            (
                "~~~txt\n  ~~~ not a closer\nno end",
                "  ~~~ not a closer\nno end",
                Some("txt"),
            ),
            (
                "    let x = 1\n\n\t\tlet y = 2\n",
                "let x = 1\n\n\tlet y = 2\n",
                None,
            ),
            (
                ">     print(1)\n>       print(2)",
                "print(1)\n  print(2)",
                None,
            ),
            ("~~~\n~~~", "", None),
            ("~~~", "", None),
        ] {
            let index = BlockIndex::interactive(text, false);
            assert_eq!(index.code_block_text(0).as_deref(), Some(body), "{text:?}");
            assert_eq!(
                fence_language(
                    text.lines().next().unwrap(),
                    index.blocks()[0].container_path()
                ),
                tag,
                "{text:?}"
            );
            assert_eq!(index.code_block_text(index.blocks().len()), None);
        }
        assert_eq!(BlockIndex::new("Prose\n").code_block_text(0), None);
    }

    #[test]
    fn page_and_rope_boundaries_do_not_restart_structural_indentation() {
        let long = "alphabet 한글 😀 ".repeat(12000);
        let mut raw = format!("> ~~~text\n> {long}\n");
        raw.push_str(&">   foo\n".repeat(11000));
        raw.push_str("> ~~~\n");
        let index = BlockIndex::interactive(&raw, false);
        assert!(index.blocks().len() > 2);
        let expected = format!("{long}\n{}", "  foo\n".repeat(11000));
        assert_eq!(
            index.code_block_text(index.blocks().len() - 1).unwrap(),
            expected
        );
    }
}
