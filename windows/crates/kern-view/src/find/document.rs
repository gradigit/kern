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

    fn chunk(&mut self, text: &str, offset: usize) {
        if text.is_empty() {
            return;
        }
        if text.is_ascii() {
            self.flush();
            if !self.needle[0].is_ascii() && self.prefix == 0 {
                return;
            }
            if self.needle.len() == 1 {
                let lower = self.needle[0] as u8;
                let upper = lower.to_ascii_uppercase();
                for i in memchr::memchr2_iter(lower, upper, text.as_bytes()) {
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
            for (i, &b) in text.as_bytes().iter().enumerate() {
                self.feed(b.to_ascii_lowercase() as char, offset + i, offset + i + 1);
                if self.truncated {
                    return;
                }
            }
        } else {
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
    }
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
    let mut offset = 0;
    for chunk in chunks {
        if cancelled() {
            return None;
        }
        s.chunk(chunk, offset);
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
