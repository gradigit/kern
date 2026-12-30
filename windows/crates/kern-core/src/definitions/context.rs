//! Bound the parser input for large files with a reference section.
//! Only omit a prefix when the parser can restart with an empty stack.
//! Ambiguous markup stays in the parser input.

use memchr::{memchr, memchr3_iter, memmem};
use std::ops::Range;

pub(super) fn region(text: &str) -> Range<usize> {
    let bytes = text.as_bytes();
    if bytes.len() < 32 * 1024 {
        return 0..bytes.len();
    }
    bounds(bytes)
}

fn bounds(bytes: &[u8]) -> Range<usize> {
    if memchr(b'\r', bytes).is_some() {
        return 0..bytes.len();
    }
    let Some(last) = memmem::rfind(bytes, b"]:") else {
        return 0..bytes.len();
    };
    // A reference label, destination or title cannot cross an empty
    // physical line. Keep the blank itself, including both line endings.
    let end = memmem::find(&bytes[last..], b"\n\n").map_or(bytes.len(), |i| last + i + 2);
    prefix(&bytes[..end])..end
}

fn prefix(bytes: &[u8]) -> usize {
    // A blank followed by an unindented, non-container line ends lists,
    // quotes, tables, indented code and ordinary paragraphs. A raw HTML
    // block or a code fence could survive a blank. Stop skipping at the
    // first possible opener unless we can prove a complete fenced block.
    let mut markers = memmem::find_iter(bytes, b"]:");
    let Some(mut stop) = markers.next() else {
        return 0;
    };
    let mut floor = 0;
    for pos in memchr3_iter(b'`', b'~', b'<', bytes) {
        if pos >= stop {
            break;
        }
        if pos < floor {
            continue;
        }
        let rest = &bytes[pos..];
        if rest[0] == b'<' {
            // Common autolinks cannot open a raw HTML block. Keep every
            // other possible tag for the upstream parser.
            if rest.starts_with(b"<https://") || rest.starts_with(b"<http://") {
                continue;
            }
        } else {
            let fence = [rest[0]; 3];
            if !rest.starts_with(&fence) {
                continue;
            }
            if let Some(end) = closed_fence(bytes, pos, &fence) {
                floor = end;
                while stop < end {
                    let Some(next) = markers.next() else { return 0 };
                    stop = next;
                }
                continue;
            }
        }
        stop = pos;
        break;
    }
    // The closing fence consumed its own LF. It may be the first byte
    // of the empty-line boundary we want.
    let from = floor.saturating_sub(1);
    let Some(blank) = memmem::rfind(&bytes[from..stop], b"\n\n") else {
        return floor;
    };
    let start = from + blank + 2;
    match bytes[start] {
        b'[' | b'#' | b'a'..=b'z' | b'A'..=b'Z' => start,
        _ => floor,
    }
}

// Restrict this shortcut to standalone column-zero fences. A longer
// delimiter, an ambiguous info string, an indented close or a nested
// opener makes us keep the rest of the file in context.
fn closed_fence(bytes: &[u8], start: usize, fence: &[u8; 3]) -> Option<usize> {
    if start != 0 && !bytes[..start].ends_with(b"\n\n") {
        return None;
    }
    let after = start + 3;
    let eol = after + memchr(b'\n', &bytes[after..])?;
    if bytes[after..eol].contains(&fence[0]) {
        return None;
    }
    let close = eol + 1 + memmem::find(&bytes[eol + 1..], fence)?;
    let end = close + 3;
    (bytes[close - 1] == b'\n' && bytes.get(end) == Some(&b'\n')).then_some(end + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rng::SplitMix64, BlockIndex, DefinitionMap};

    fn compare(text: &str) {
        let span = bounds(text.as_bytes());
        let actual = DefinitionMap::build(&text[span.clone()], None, span.start);
        assert_eq!(
            actual,
            DefinitionMap::from_text(text),
            "{span:?} for {text:?}"
        );
    }

    #[test]
    fn retains_attribution_and_offsets_at_distant_reference_sections() {
        let plain = "한글🙂\n\n```python\ndef f() -> list[int]:\n    pass\n```\n\n";
        let prefix = plain.repeat(800);
        let section = "[f\n  oo]: /one\n  \"my title\"\n[F OO]: /two\n\n";
        let text = format!("{prefix}{section}{}", "read [F oo]\n\n".repeat(5000));
        assert_eq!(&text[region(&text)], section);
        let mut index = BlockIndex::interactive_for_layout(&text, false);
        assert_eq!(
            index.cached_definitions(),
            Some(&DefinitionMap::build(&text, Some(&index), 0))
        );
        assert!(BlockIndex::interactive_for_layout(&text, true)
            .cached_definitions()
            .is_none());
        assert!(BlockIndex::interactive_for_layout(&prefix, false)
            .cached_definitions()
            .is_none());
        for insertion in ["", "한글🙂", ">", "    ", "# ", "```\n"] {
            index.apply_edit(0..0, insertion);
            let current = index.text_buffer().to_string();
            assert_eq!(
                *index.definitions(),
                DefinitionMap::build(&current, Some(&index), 0),
                "inserted {insertion:?}"
            );
        }
    }

    #[test]
    fn every_spec_example_before_and_after_a_reference_preserves_the_map() {
        let mut tested = 0;
        for corpus in [
            include_str!("../../../../../test-fixtures/spec/commonmark-0.31.2.json"),
            include_str!("../../../../../test-fixtures/spec/gfm-0.29.0.gfm.13.json"),
        ] {
            let doc: serde_json::Value = serde_json::from_str(corpus).unwrap();
            for example in doc["examples"].as_array().unwrap() {
                let block = example["markdown"].as_str().unwrap();
                compare(&format!("{block}\n\n[한글]: /later\n\n[한글]\n"));
                compare(&format!("text\n\n[abc]: /a\n  \"title\"\n\n{block}"));
                tested += 1;
            }
        }
        assert_eq!(tested, 652 + 670);
    }

    #[test]
    fn multiline_labels_titles_containers_and_unclosed_blocks_keep_parser_context() {
        for prefix in [
            "before",
            ">",
            "- bullet",
            "1. ordered",
            "    code",
            "|table|\n|---|",
            "<script>",
            "<!--",
            "<textarea>",
            "<style>",
            "<?",
            "<![CDATA[",
            "~~~x",
            "  ```",
            "````",
            "```x`",
            "  > ```",
            "> - ```\n> - ```",
            "```\n```",
            "~~~js\ninline ```\n~~~",
            "```\n[a]: /code\n```",
            "```\n[a]: /code\n ```",
            "a\n\n<pre>",
            "a\r\n\r\n",
        ] {
            for definition in [
                "[x]: /url",
                "[x\ncontinued]: /url",
                "> [x]: /url",
                "- [x]: /url",
                "    [x]: /url",
                "[x]:\n /url\n \"a\nb\"",
                "[x]: <d>\n  \"multi\n\nline\"",
                "[x]: /one\n[x]: /two",
                "# Title\n\n[x]: /url",
                "[x]: /first\n----",
                "[x]: /first\n|---|",
            ] {
                compare(&format!("plain\n\n{prefix}\n\n{definition}\n\nouter\n"));
                compare(&format!("{prefix}\n{definition}\n\n[x]: /after\n"));
            }
        }
    }

    #[test]
    fn generated_reference_windows_match_whole_document_parser() {
        let lines = [
            "",
            "",
            " ",
            "x",
            ">",
            "- ",
            "    code",
            "  2. a",
            "   continued",
            "++",
            "## heading",
            "<https://a>",
            "<p>",
            "<PRE>",
            "</pre>",
            "?>",
            "<!--",
            "-->",
            "|---|",
            "[-",
            "label]: /to",
            "[id]: /url",
            "    [id]: /url",
            "[id]: <space here> \"two",
            "title\"",
            "]:",
            "[f",
            "  b]: /a",
            "```lang",
            "```",
            "```",
            "~~~",
            "~~~~",
            "> ```",
            "> [id]: /url",
            "語🙂",
            "\t",
        ];
        let mut rng = SplitMix64::new(13911);
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..rng.below(40) {
                text.push_str(lines[rng.below(lines.len())]);
                text.push('\n');
            }
            text.push_str("\n[A]: /final\n\n[id] and [A]\n");
            compare(&text);
        }
    }
}
