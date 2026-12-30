//! Summarize independent block ranges after the sequential Markdown scan.
//! Each reader walks forward from its first block. Workers borrow the rope
//! and write disjoint parts of the final array without copying block text.

use super::{Block, BlockReader, TextBuffer, FNV_OFFSET_BASIS, FNV_PRIME};

pub(super) fn summarize(buffer: &TextBuffer, blocks: &mut [Block]) {
    let Some(first) = blocks.first() else { return };
    let start = first.range.start;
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
    fill(buffer, start, blocks);
}

fn split(buffer: &TextBuffer, blocks: &mut [Block], lanes: usize) -> bool {
    let start = blocks[0].range.start;
    let step = (blocks.last().unwrap().range.end - start) / lanes;
    std::thread::scope(|scope| {
        let mut rest = blocks;
        let mut previous_end = start;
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
            let from = previous_end;
            previous_end = group[cut - 1].range.end;
            if std::thread::Builder::new()
                .name("Kern index".into())
                .spawn_scoped(scope, move || fill(buffer, from, group))
                .is_err()
            {
                // The scope joins all outstanding writes before the caller
                // falls back to a serial pass over the original slice.
                return false;
            }
        }
        fill(buffer, previous_end, rest);
        true
    })
}

fn fill(buffer: &TextBuffer, start: usize, blocks: &mut [Block]) {
    let mut reader = BlockReader::new(buffer, start);
    for block in blocks {
        read_gap(&mut reader, block);
        if block.page.is_some() && block.semantic_leaf() == super::BlockKind::FencedCode {
            fill_block::<true>(&mut reader, block);
        } else {
            fill_block::<false>(&mut reader, block);
        }
    }
}

/// Update the gap in the same forward walk as the body. Missing quote
/// markers and depth changes end a callout. Ordinary blocks skip the gap.
fn read_gap(reader: &mut BlockReader<'_>, block: &mut Block) {
    let end = block.range.start;
    block.quote_interrupted = false;
    if reader.position == end {
        return;
    }
    let depth = block.quote_depth();
    if depth == 0 {
        reader.until(end, |_| {});
        return;
    }
    let mut count = 0;
    let mut interrupted = false;
    reader.until(end, |part| {
        if interrupted {
            return;
        }
        for b in part.bytes() {
            match b {
                b'>' => count += 1,
                b'\n' if count == depth => count = 0,
                b' ' | b'\r' | b'\t' => (),
                _ => {
                    interrupted = true;
                    break;
                }
            }
        }
    });
    block.quote_interrupted = interrupted || count != 0;
}

pub(super) fn refresh_boundary(buffer: &TextBuffer, blocks: &mut [Block], at: usize) {
    if at == 0 || at >= blocks.len() || blocks[at].quote_depth() == 0 {
        if at == 0 {
            if let Some(first) = blocks.first_mut() {
                first.quote_interrupted = false;
            }
        }
        return;
    }
    let prev = blocks[at - 1].range.end;
    let block = &mut blocks[at];
    if prev == block.range.start {
        block.quote_interrupted = false;
    } else {
        read_gap(&mut BlockReader::new(buffer, prev), block);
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
    let mut tag = false;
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
                b'!' if prev == b'[' && breaks == 0 => tag = true,
                _ => {}
            }
            // A definition marker can straddle rope chunks.
            prev = byte;
        }
    });
    block.content_hash = hash;
    block.callout_candidate = tag
        && block.starts_block()
        && block.semantic_leaf() == super::BlockKind::Paragraph
        && block.quote_depth() != 0;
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

    fn assert_quote_boundaries(index: &BlockIndex) {
        let mut previous_depth = 0;
        index
            .visit_block_sources(0..index.blocks().len(), |i, _, gap, source| {
                let b = &index.blocks()[i];
                let depth = b.quote_depth();
                let expected = i > 0
                    && depth > 0
                    && previous_depth == depth
                    && gap.lines().all(|line| {
                        line.matches('>').count() == depth
                            && line.trim_matches(['>', ' ', '\t']).is_empty()
                    });
                assert_eq!(
                    index.continues_quote(i, depth),
                    expected,
                    "{i} {gap:?} {source:?}"
                );
                let expected_title = depth > 0
                    && b.starts_block()
                    && b.semantic_leaf() == crate::BlockKind::Paragraph
                    && source.lines().next().is_some_and(|l| l.contains("[!"));
                assert_eq!(b.may_start_callout(), expected_title, "{i} {source:?}");
                previous_depth = depth;
                true
            })
            .unwrap();
    }

    #[test]
    fn quoted_separators_match_full_scans_at_splices_and_worker_boundaries() {
        let mut text = String::new();
        for i in 0..280 {
            text.push_str(match i % 7 {
                0 => "> [!Note] Head\r\n>\r\n",
                1 => "> body\r\n>   \r\n> \r\n",
                2 => "> [!warn] Title\r\n\r\n",
                3 => "> > inner\r\n> >\r\n",
                4 => "> > more\r\n>\r\n",
                5 => "> > [!tip] Title\r\n> >\r\n",
                _ => "> > end\r\n\r\n",
            });
        }
        let mut index = BlockIndex::interactive(&text, false);
        assert_quote_boundaries(&index);
        for lanes in [2, 3, 5, 8] {
            let mut check = index.clone();
            let mut blocks = check.blocks.clone();
            for b in &mut blocks {
                b.quote_interrupted = !b.quote_interrupted;
                b.callout_candidate = !b.callout_candidate;
            }
            assert!(split(check.text_buffer(), &mut blocks, lanes));
            check.blocks = blocks;
            assert_quote_boundaries(&check);
            assert_eq!(check.blocks, index.blocks);
        }
        let mut seed = 19u64;
        for _ in 0..100 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let candidates: Vec<_> = text.match_indices("\r\n").map(|(i, _)| i + 2).collect();
            let p = candidates[(seed >> 32) as usize % candidates.len()];
            let add = match seed % 5 {
                0 => "> \r\n",
                1 => "\r\n",
                2 => "> >\r\n",
                3 => "> [!TIP] inserted\r\n",
                _ => "> > [!warn] inserted\r\n",
            };
            index.apply_edit(p..p, add);
            text.insert_str(p, add);
            assert_quote_boundaries(&index);
            index.apply_edit(p..p + add.len(), "");
            text.replace_range(p..p + add.len(), "");
            assert_quote_boundaries(&index);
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
