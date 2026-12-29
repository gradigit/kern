//! Literal document search. Offsets always address the original UTF-8,
//! including trailing combining accents, even across rope leaves.
use super::{index::Matches, FindQuery};
use std::ops::Range;
use unicode_normalization::char::{canonical_combining_class, decompose_canonical};

/// A single source scalar represents a single base for matching. Dropping
/// only non-starters preserves joiners, variation selectors and keycaps.
/// Keep a multi-base decomposition (notably Hangul syllables) as a unit.
#[inline]
fn base(c: char) -> Option<char> {
    if c.is_ascii() {
        return Some(c.to_ascii_lowercase());
    }
    if canonical_combining_class(c) != 0 {
        return None;
    }
    let mut first = None;
    decompose_canonical(c, |part| {
        if canonical_combining_class(part) == 0 {
            first = Some(if first.is_none() { part } else { c });
        }
    });
    first.map(|ch| match super::fold(ch) {
        'ς' => 'σ',
        folded => folded,
    })
}

/// The pattern and failure links are constructed just once for the whole
/// rope. The ring of source starts records where each folded scalar began.
struct Search {
    needle: Vec<char>,
    failure: Vec<usize>,
    starts: Vec<usize>,
    write: usize,
    prefix: usize,
    pending: Option<Range<usize>>,
    matches: Matches,
    cap: usize,
    truncated: bool,
}

impl Search {
    fn new(query: &str, cap: usize) -> Self {
        let needle: Vec<_> = query.chars().filter_map(base).collect();
        let failure = super::kmp_failure(&needle);
        let starts = vec![0; needle.len()];
        Self {
            needle,
            failure,
            starts,
            write: 0,
            prefix: 0,
            pending: None,
            matches: Matches::new(query.len()),
            cap,
            truncated: false,
        }
    }

    #[inline]
    fn flush(&mut self) {
        if let Some(range) = self.pending.take() {
            self.matches.push(range);
        }
    }

    #[inline]
    fn hit(&mut self, range: Range<usize>) {
        self.flush();
        if self.matches.len() == self.cap {
            self.truncated = true;
        } else {
            // Delay just this last hit until we know there are no trailing
            // combining marks belonging to its final letter.
            self.pending = Some(range);
        }
    }

    #[inline]
    fn feed(&mut self, c: char, at: usize, end: usize) {
        self.flush();
        if self.prefix == 0 && c != self.needle[0] {
            return;
        }
        self.starts[self.write] = at;
        self.write += 1;
        if self.write == self.starts.len() {
            self.write = 0;
        }
        while self.prefix > 0 && self.needle[self.prefix] != c {
            self.prefix = self.failure[self.prefix - 1];
        }
        if self.needle[self.prefix] == c {
            self.prefix += 1;
        }
        if self.prefix == self.needle.len() {
            self.hit(self.starts[self.write]..end);
            self.prefix = 0;
        }
    }

    fn scalar(&mut self, text: &str, offset: usize) {
        for (i, c) in text.char_indices() {
            let at = offset + i;
            if let Some(key) = base(c) {
                self.feed(key, at, at + c.len_utf8());
                if self.truncated {
                    return;
                }
            } else if let Some(p) = &mut self.pending {
                p.end = at + c.len_utf8();
            }
        }
    }

    // Use the platform's vectorized byte search on ordinary prose. Keep
    // KMP for both edges. An accent on the next leaf still belongs to the
    // previous hit, and a partial match can span any number of leaves.
    fn ascii(&mut self, text: &[u8], offset: usize, fast: &mut Ascii<'_>) {
        if text.is_empty() {
            return;
        }
        self.flush();
        let width = self.needle.len();
        if width == 1 {
            let c = self.needle[0];
            if !c.is_ascii() {
                return;
            }
            let lower = c as u8;
            for i in memchr::memchr2_iter(lower, lower.to_ascii_uppercase(), text) {
                self.hit(offset + i..offset + i + 1);
                if self.truncated {
                    return;
                }
            }
            if self
                .pending
                .as_ref()
                .is_some_and(|p| p.end < offset + text.len())
            {
                self.flush();
            }
            return;
        }
        let mut i = 0;
        // Resolve any match started outside this ASCII run. If periodic
        // input keeps a prefix active, the standard linear scan is enough.
        while self.prefix != 0 && i < text.len() {
            self.feed(
                text[i].to_ascii_lowercase() as char,
                offset + i,
                offset + i + 1,
            );
            if self.truncated {
                return;
            }
            i += 1;
        }
        if text.len() - i >= 64 && width <= text.len() - i {
            if let Some(finder) = &fast.finder {
                let temp = &mut fast.folded[..text.len() - i];
                temp.copy_from_slice(&text[i..]);
                temp.make_ascii_lowercase();
                let base = i;
                for p in finder.find_iter(temp) {
                    let from = base + p;
                    i = from + width;
                    self.hit(offset + from..offset + i);
                    if self.truncated {
                        return;
                    }
                }
            }
            // A non-ASCII pattern cannot fit wholly inside the span. Only
            // the unconsumed suffix can participate in the next match.
            i = i.max(text.len() - (width - 1));
        }
        while i < text.len() {
            self.feed(
                text[i].to_ascii_lowercase() as char,
                offset + i,
                offset + i + 1,
            );
            if self.truncated {
                return;
            }
            i += 1;
        }
    }

    fn chunk(&mut self, mut text: &str, mut offset: usize, fast: &mut Ascii<'_>) {
        while !text.is_empty() && !self.truncated {
            let n = ascii_prefix(&text.as_bytes()[..text.len().min(WINDOW)]);
            if n > 0 {
                self.ascii(&text.as_bytes()[..n], offset, fast);
                text = &text[n..];
                offset += n;
            }
            if n != WINDOW && !text.is_empty() && !self.truncated {
                // Amortize the transition in mixed scripts. Stop at a
                // complete scalar, even for a multi-byte cluster.
                let mut n = text.len().min(32);
                while !text.is_char_boundary(n) {
                    n += 1;
                }
                self.scalar(&text[..n], offset);
                text = &text[n..];
                offset += n;
            }
        }
    }
}

const WINDOW: usize = 8192;
struct Ascii<'a> {
    finder: Option<memchr::memmem::Finder<'a>>,
    folded: [u8; WINDOW],
}

fn ascii_prefix(bytes: &[u8]) -> usize {
    if bytes.is_ascii() {
        return bytes.len();
    }
    let mut start = 0;
    for part in bytes.chunks_exact(8) {
        let high = u64::from_le_bytes(part.try_into().unwrap()) & 0x8080_8080_8080_8080;
        if high != 0 {
            return start + (high.trailing_zeros() as usize >> 3);
        }
        start += 8;
    }
    start + bytes[start..].iter().take_while(|b| b.is_ascii()).count()
}

pub(super) fn scan<'a>(
    chunks: impl Iterator<Item = &'a str>,
    query: &FindQuery,
    cap: usize,
    mut cancelled: impl FnMut() -> bool,
) -> Option<(Matches, bool)> {
    let mut s = Search::new(&query.text, cap);
    if s.needle.is_empty() {
        return Some((s.matches, false));
    }
    let needle =
        (s.needle.len() > 1 && s.needle.len() <= WINDOW && s.needle.iter().all(char::is_ascii))
            .then(|| s.needle.iter().map(|&c| c as u8).collect::<Vec<u8>>());
    let mut fast = Ascii {
        finder: needle.as_deref().map(memchr::memmem::Finder::new),
        folded: [0; WINDOW],
    };
    let mut offset = 0;
    for chunk in chunks {
        if cancelled() {
            return None;
        }
        s.chunk(chunk, offset, &mut fast);
        if s.truncated {
            break;
        }
        offset += chunk.len();
    }
    s.flush();
    Some((s.matches, s.truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FindState;
    use kern_core::TextBuffer;

    #[test]
    fn ascii_acceleration_matches_the_scalar_stream_for_every_boundary() {
        for (source, queries) in [
            (
                format!(
                    "{}Cafe\u{301} CAFÉ Σ ας {}xÉNEEDLE\u{308}",
                    "aB".repeat(500),
                    "eNeedl".repeat(55)
                ),
                &[
                    "ab", "ba", "ABab", "e", "aBC", "cafe", "eneedle", "άΣ", "ée",
                ] as &[&str],
            ),
            (
                format!("{}z{}y", "a".repeat(8200), "á".repeat(323)),
                &["a", "aaa", "aaaz", "az", "aY", "zááa", "δ"],
            ),
            (
                "abc123_🖤💙공 cafe\u{301} αΣ\u{308} ".repeat(42),
                &["123", "abc", "공", "cafe", "Σ", " ", "abc1", "🖤💙공"],
            ),
        ] {
            for &q in queries {
                let query = FindQuery::document(q);
                for cap in [0, 1, 7, usize::MAX] {
                    let mut scalar = Search::new(q, cap);
                    scalar.scalar(&source, 0);
                    scalar.flush();
                    for size in [1, 2, 3, 7, 11, 32, 63, 64, 65, 97, 220, 1024, 8192, 22000] {
                        let mut rest = source.as_str();
                        let chunks = std::iter::from_fn(|| {
                            if rest.is_empty() {
                                return None;
                            }
                            let mut end = rest.len().min(size);
                            while !rest.is_char_boundary(end) {
                                end += 1;
                            }
                            let (a, b) = rest.split_at(end);
                            rest = b;
                            Some(a)
                        });
                        let (fast, more) = scan(chunks, &query, cap, || false).unwrap();
                        assert_eq!(fast, scalar.matches, "{q:?} {size} (cap {cap})");
                        assert_eq!(more, scalar.truncated);
                    }
                }
            }
        }
    }

    #[test]
    fn the_entire_match_includes_the_decomposed_accent_even_on_the_next_leaf() {
        for (text, pattern, expected) in [
            (
                "Cafe Café CAFÉ Cafe\u{301}",
                "CaFÉ",
                vec![0..4, 5..10, 11..16, 17..23],
            ),
            ("Alpha alpha ALPHA", "ALPHA", vec![0..5, 6..11, 12..17]),
            ("banana", "ANA", std::iter::once(1..4).collect()),
            ("αΣ, ας", "ΑΣ", vec![0..4, 6..10]),
            ("빵가 가", "가", vec![3..6, 7..10]),
            ("a\u{301}\u{308}a\u{301} b", "a", vec![0..5, 5..8]),
            ("e\u{301}eé", "ée", std::iter::once(0..4).collect()),
            ("xyZZ", "", vec![]),
        ] {
            let query = FindQuery::document(pattern);
            for split in (0..=text.len()).filter(|&i| text.is_char_boundary(i)) {
                let (a, b) = text.split_at(split);
                let (m, truncated) =
                    scan([a, b].into_iter(), &query, usize::MAX, || false).unwrap();
                assert!(!truncated);
                assert_eq!(m.as_slice(), expected, "{text:?} {split}");
            }
            let mut state = FindState::new(query.clone(), text, usize::MAX);
            assert_eq!(state.matches(), expected);
            state.refresh_in_buffer(&TextBuffer::from_text(text), usize::MAX);
            assert_eq!(state.matches(), expected);
        }
    }

    #[test]
    fn find_can_jump_and_paint_after_the_millionth_hit_without_listing_every_range() {
        let text = TextBuffer::from_text(&"a".repeat(1_000_007));
        let mut state = FindState::new(FindQuery::document("a"), "", usize::MAX);
        state.refresh_in_buffer(&text, usize::MAX);
        assert_eq!(state.match_count(), 1_000_007);
        assert!(!state.truncated());
        assert_eq!(state.next_from(1_000_004), Some(1_000_004..1_000_005));
        assert_eq!(state.prev_from(0), Some(1_000_006..1_000_007));
        assert_eq!(state.next(), Some(0..1));
        assert_eq!(
            state.intersecting(1_000_005..1_000_007).collect::<Vec<_>>(),
            [
                (1_000_005, 1_000_005..1_000_006),
                (1_000_006, 1_000_006..1_000_007)
            ]
        );
        assert!(state.result_bytes() < 256 * 1024);
    }
}
