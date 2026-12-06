//! Seeded randomized tests: the rope-backed `TextBuffer` must behave exactly
//! like a naive `String` oracle, operation by operation.

use kern_core::rng::SplitMix64;
use kern_core::TextBuffer;

/// Mixed ASCII/multibyte alphabet, including newlines (and `\r` for CRLF) so
/// the line tree is exercised too.
const ALPHABET: &[char] = &['a', 'b', 'c', 'x', ' ', '\n', '\r', 'é', '中', '🙂'];

const OPS: usize = 2000;

fn random_text(rng: &mut SplitMix64, max_len: usize) -> String {
    let len = 1 + rng.below(max_len);
    (0..len)
        .map(|_| ALPHABET[rng.below(ALPHABET.len())])
        .collect()
}

/// Byte offset of char `char_idx` in `text` (saturating at the end).
fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// Line starts of a flat string, using the same convention as `LineIndex`
/// (`\n` separators; a trailing `\n` opens a final empty line).
fn oracle_line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (char_idx, ch) in text.chars().enumerate() {
        if ch == '\n' {
            starts.push(char_idx + 1);
        }
    }
    starts
}

/// Compare the buffer against the oracle after every operation, and do the
/// (more expensive) full line-index comparison periodically.
fn check(buffer: &TextBuffer, oracle: &str, step: usize, full_line_check: bool) {
    assert_eq!(buffer.to_string(), oracle, "text diverged at step {step}");
    assert_eq!(
        buffer.len_chars(),
        oracle.chars().count(),
        "char length diverged at step {step}"
    );
    assert_eq!(
        buffer.len_bytes(),
        oracle.len(),
        "byte length diverged at step {step}"
    );

    let expected_starts = oracle_line_starts(oracle);
    assert_eq!(
        buffer.len_lines(),
        expected_starts.len(),
        "line count diverged at step {step}"
    );
    for (line, start) in expected_starts.iter().enumerate() {
        assert_eq!(
            buffer.line_to_char(line),
            Some(*start),
            "line {line} start diverged at step {step}"
        );
    }

    if full_line_check {
        for (line, start) in expected_starts.iter().enumerate() {
            assert_eq!(buffer.line_to_char(line), Some(*start));
            assert_eq!(buffer.char_to_line(*start), line);
        }
    } else {
        // Cheap spot checks between full comparisons.
        for char_idx in [0, buffer.len_chars() / 2, buffer.len_chars()] {
            let expected_line = expected_starts
                .partition_point(|start| *start <= char_idx)
                .saturating_sub(1);
            assert_eq!(
                buffer.char_to_line(char_idx),
                expected_line,
                "char_to_line({char_idx}) diverged at step {step}"
            );
        }
    }
}

#[test]
fn randomized_edits_match_string_oracle() {
    const SEED: u64 = 0x005E_ED1B_ADC0_FFEE;
    let mut rng = SplitMix64::new(SEED);
    let mut buffer = TextBuffer::new();
    let mut oracle = String::new();
    let mut inserts = 0usize;
    let mut deletes = 0usize;

    for step in 0..OPS {
        let len = oracle.chars().count();
        let do_insert = len == 0 || rng.below(100) < 55;

        if do_insert {
            let at = rng.below(len + 1);
            let text = random_text(&mut rng, 5);
            buffer.insert(at, &text);
            let byte = char_to_byte(&oracle, at);
            oracle.insert_str(byte, &text);
            inserts += 1;
        } else {
            let at = rng.below(len + 1);
            let max = len - at;
            let count = if max == 0 {
                0
            } else {
                1 + rng.below(max.min(7))
            };
            let removed = buffer.remove(at..at + count);

            let start_byte = char_to_byte(&oracle, at);
            let end_byte = char_to_byte(&oracle, at + count);
            let expected = oracle[start_byte..end_byte].to_string();
            assert_eq!(removed, expected, "removed text diverged at step {step}");
            oracle.replace_range(start_byte..end_byte, "");
            deletes += 1;
        }

        // The oracle comparison runs after EVERY operation, not just at the end.
        check(&buffer, &oracle, step, step % 25 == 0);
    }

    // Sanity: the run really mixed both operation kinds.
    assert!(inserts > 500, "too few inserts: {inserts}");
    assert!(deletes > 500, "too few deletes: {deletes}");
    assert_eq!(buffer.to_string(), oracle);
}

#[test]
fn randomized_edits_match_oracle_with_delete_heavy_seed() {
    const SEED: u64 = 0xDEAD_BEEF_1234;
    let mut rng = SplitMix64::new(SEED);
    let mut buffer = TextBuffer::new();
    let mut oracle = String::new();

    // Seed the document so deletes dominate early.
    let seed_text = "line one\nline two\né中🙂\n";
    buffer.insert(0, seed_text);
    oracle.push_str(seed_text);

    for step in 0..OPS {
        let len = oracle.chars().count();
        if rng.below(100) < 30 || len == 0 {
            let at = rng.below(len + 1);
            let text = random_text(&mut rng, 3);
            buffer.insert(at, &text);
            let byte = char_to_byte(&oracle, at);
            oracle.insert_str(byte, &text);
        } else {
            let at = rng.below(len);
            let count = 1 + rng.below((len - at).min(5));
            let removed = buffer.remove(at..at + count);
            let start_byte = char_to_byte(&oracle, at);
            let end_byte = char_to_byte(&oracle, at + count);
            assert_eq!(removed, oracle[start_byte..end_byte], "step {step}");
            oracle.replace_range(start_byte..end_byte, "");
        }
        check(&buffer, &oracle, step, step % 50 == 0);
    }
    assert_eq!(buffer.to_string(), oracle);
}

#[test]
fn line_accessors_match_oracle() {
    let mut rng = SplitMix64::new(0xA11CE);
    let mut buffer = TextBuffer::from("first\nsecond\nthird\n");
    for _ in 0..200 {
        let len = buffer.len_chars();
        let at = rng.below(len + 1);
        buffer.insert(at, &random_text(&mut rng, 4));
    }
    let text = buffer.to_string();
    let len_chars = text.chars().count();
    let chars: Vec<char> = text.chars().collect();
    let starts = oracle_line_starts(&text);

    for line in 0..starts.len() {
        let start = starts[line];
        let mut end = starts
            .get(line + 1)
            .map(|next| next - 1)
            .unwrap_or(len_chars);
        // CRLF: `line()` excludes the `\r` that belongs to the line break.
        if end > start && chars[end - 1] == '\r' {
            end -= 1;
        }
        let expected: String = text.chars().skip(start).take(end - start).collect();
        assert_eq!(buffer.line(line), Some(expected), "line {line}");
        assert_eq!(buffer.line_range(line), Some(start..end), "range {line}");
    }
    assert_eq!(buffer.line(starts.len()), None);
}
