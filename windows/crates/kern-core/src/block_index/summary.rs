//! Summarize independent block ranges after the sequential Markdown scan.
//! Each reader walks forward from its first block. Workers borrow the rope
//! and write disjoint parts of the final array without copying block text.

use super::{Block, BlockReader, TextBuffer, FNV_OFFSET_BASIS, FNV_PRIME};

pub(super) fn summarize(buffer: &TextBuffer, blocks: &mut [Block]) {
    let Some(first) = blocks.first() else { return };
    let span = blocks.last().unwrap().range.end - first.range.start;
    // Use the reparsed span, not the document size. Ordinary edits never
    // need to query the system or start a thread.
    let max = (span / (512 * 1024)).min(blocks.len()).min(8);
    if max >= 2 {
        let lanes = std::thread::available_parallelism().map_or(1, |n| n.get().min(max));
        if lanes >= 2 && split(buffer, blocks, lanes) {
            return;
        }
    }
    fill(buffer, blocks);
}

fn split(buffer: &TextBuffer, blocks: &mut [Block], lanes: usize) -> bool {
    let start = blocks[0].range.start;
    let step = (blocks.last().unwrap().range.end - start) / lanes;
    std::thread::scope(|scope| {
        let mut rest = blocks;
        for part in 1..lanes {
            let cut = rest.partition_point(|block| block.range.start < start + step * part);
            if cut == rest.len() {
                break;
            }
            if cut == 0 {
                continue;
            }
            let (group, tail) = rest.split_at_mut(cut);
            rest = tail;
            if std::thread::Builder::new()
                .name("Kern index".into())
                .spawn_scoped(scope, move || fill(buffer, group))
                .is_err()
            {
                // The scope joins all outstanding writes before the caller
                // falls back to a serial pass over the original slice.
                return false;
            }
        }
        fill(buffer, rest);
        true
    })
}

fn fill(buffer: &TextBuffer, blocks: &mut [Block]) {
    let mut reader = BlockReader::new(buffer, blocks[0].range.start);
    for block in blocks {
        if block.page.is_some() && block.semantic_leaf() == super::BlockKind::FencedCode {
            fill_block::<true>(&mut reader, block);
        } else {
            fill_block::<false>(&mut reader, block);
        }
    }
}

// Recognize possible multiline delimiters while reading the same bytes
// as the hash. Each bit corresponds to a pair of adjacent bytes. A
// second pass over an entire listing on a direct scroll is unnecessary.
// False positives are safe. Keep the fence lexer and its tests in sync.
const POSSIBLE_OPEN: u16 = (1 << 10) - 1;
const PAIRS: ([u16; 256], [u16; 256]) = {
    let markers = [
        b"/*", b"(*", b"<!", b"<#", b"{-", b"-[", b"\"\"", b"''", b"\\\n", b"\\\r", b"*/", b"*)",
        b"->", b"-}", b"]]", b"#>",
    ];
    let mut first = [0; 256];
    let mut second = [0; 256];
    let mut n = 0;
    while n < markers.len() {
        first[markers[n][0] as usize] |= 1 << n;
        second[markers[n][1] as usize] |= 1 << n;
        n += 1;
    }
    (first, second)
};

fn fill_block<const CODE: bool>(reader: &mut BlockReader<'_>, block: &mut Block) {
    let mut flags = 0_u16;
    let mut template = false;
    let mut hash = FNV_OFFSET_BASIS;
    let mut marker = false;
    let mut depth = 0usize;
    let mut prev = 0u8;
    let mut breaks = 0usize;
    reader.until(block.range.start, |_| {});
    reader.until(block.range.end, |chunk| {
        for &byte in chunk.as_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME);
            if CODE {
                // A backtick can open a template string after any byte.
                template |= byte == b'`';
                flags |= PAIRS.0[prev as usize] & PAIRS.1[byte as usize];
            }
            match byte {
                b'\n' => breaks += 1,
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                b':' if prev == b']' => marker = true,
                _ => {}
            }
            // A definition marker can straddle rope chunks.
            prev = byte;
        }
    });
    block.content_hash = hash;
    block.has_definition_marker = marker;
    block.definition_relevant = marker || depth > 0;
    block.physical_lines = (breaks + usize::from(prev != b'\n')).min(u32::MAX as usize) as u32;
    if CODE {
        block.page.as_mut().unwrap().set_code_summary(
            !template && flags & POSSIBLE_OPEN == 0 && prev == b'\n',
            flags & !POSSIBLE_OPEN == 0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_index::{fnv1a64, BlockIndex};

    fn assert_summaries(index: &BlockIndex, blocks: &[Block]) {
        for block in blocks {
            let text = index.text_buffer().slice(block.range.clone());
            let mut depth = 0usize;
            for ch in text.chars() {
                if ch == '[' {
                    depth += 1;
                } else if ch == ']' {
                    depth = depth.saturating_sub(1);
                }
            }
            assert_eq!(block.content_hash, fnv1a64(text.as_bytes()));
            assert_eq!(block.physical_lines(), text.split_inclusive('\n').count());
            assert_eq!(block.has_definition_marker, text.contains("]:"));
            assert_eq!(block.definition_relevant, text.contains("]:") || depth > 0);
        }
    }

    #[test]
    fn partitions_match_raw_text_across_uneven_blocks_gaps_and_rope_seams() {
        let text = format!(
            "\n# 한글\r\n\r\n{}\n\n{}\n\n{}\n[ref]: /a\n\n> ][][open\n\nend🙂",
            "mixed café ][][open🙂 then more\n".repeat(2400),
            "\n".repeat(12_000),
            "- alpha\n- beta\n\n> quote\n\n[ref]: /a\n\n".repeat(75),
        );
        let mut buffer = TextBuffer::from_text(&text);
        buffer.insert(4, "é\u{301}");
        // Exercise even the cuts that land inside a single very long block,
        // also on a one-CPU runner where normal dispatch is serial.
        for index in [
            BlockIndex::new(&text),
            BlockIndex::interactive_snapshot(buffer.clone(), false),
            BlockIndex::interactive_snapshot(buffer.clone(), true),
        ] {
            assert_summaries(&index, index.blocks());
            for lanes in [2, 3, 5, 8] {
                let mut blocks = index.blocks().to_vec();
                for b in &mut blocks {
                    b.content_hash = 0;
                    b.physical_lines = 0;
                    b.has_definition_marker = !b.has_definition_marker;
                    b.definition_relevant = !b.definition_relevant;
                }
                assert!(split(index.text_buffer(), &mut blocks, lanes));
                assert_eq!(blocks, index.blocks());
            }
        }
    }

    #[test]
    fn local_page_edits_refresh_the_same_metadata_as_a_scan() {
        let mut source = BlockIndex::interactive(&"a long line of text\n".repeat(2400), true);
        for (range, replacement) in [(21..21, "한글 ]: ["), (21..28, ""), (120..8210, "🌐\n")] {
            source.apply_edit(range, replacement);
            assert_summaries(&source, source.blocks());
        }
    }
}
