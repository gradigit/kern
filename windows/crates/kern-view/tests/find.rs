//! Find matching and navigation: literal search, smart case, Unicode offsets,
//! non-overlap, the cap, next/previous wrapping and a seeded comparison with a
//! naive reference matcher.

use std::ops::Range;

use kern_core::rng::SplitMix64;
use kern_view::{find_matches, FindQuery, FindState};

fn query(text: &str) -> FindQuery {
    FindQuery::smart_case(text)
}

fn matches(haystack: &str, needle: &str, cap: usize) -> Vec<Range<usize>> {
    find_matches(haystack, &query(needle), cap)
}

#[test]
fn literal_matches_are_byte_ranges() {
    assert_eq!(matches("alpha beta alpha", "alpha", 10), vec![0..5, 11..16]);
    assert_eq!(matches("abc", "b", 10), vec![1..2]);
    assert!(matches("abc", "d", 10).is_empty());
}

#[test]
fn smart_case_is_sensitive_only_with_an_uppercase_char() {
    assert!(!query("abc").case_sensitive);
    assert!(!query("é中🙂").case_sensitive);
    assert!(query("Abc").case_sensitive);
    assert!(query("É").case_sensitive, "Unicode uppercase counts");

    assert_eq!(matches("Abc abc ABC", "abc", 10), vec![0..3, 4..7, 8..11]);
    assert_eq!(matches("Abc abc ABC", "Abc", 10), vec![0..3]);
}

#[test]
fn unicode_offsets_stay_on_char_boundaries() {
    let text = "café CAFÉ e\u{301} 🙂🙂 中";
    let found = matches(text, "é", 10);
    assert_eq!(found.len(), 2, "case-insensitive: é and É");
    assert_eq!(&text[found[0].clone()], "é");
    assert_eq!(&text[found[1].clone()], "É");
    for range in &found {
        assert!(text.is_char_boundary(range.start));
        assert!(text.is_char_boundary(range.end));
    }

    // A combining mark is its own char: searching the base letter does not
    // swallow it.
    assert_eq!(matches(text, "e", 10), vec![12..13]);

    // Emoji and CJK have no case: the exact source ranges come back.
    assert_eq!(matches(text, "🙂", 10), vec![16..20, 20..24]);
    assert_eq!(matches(text, "中", 10), vec![25..28]);

    // Multi-byte query text.
    assert_eq!(matches("a中b中", "中", 10), vec![1..4, 5..8]);
}

#[test]
fn simple_case_fold_is_documented_by_tests() {
    // The fold is one scalar per char (the first of the lowercase mapping):
    // İ folds to i and ẞ to ß. Full multi-scalar folding is out of scope.
    assert_eq!(matches("İ", "i", 10), vec![0..2]);
    assert_eq!(matches("ẞ", "ß", 10), vec![0..3]);
}

#[test]
fn matches_are_non_overlapping_left_to_right() {
    assert_eq!(matches("aaa", "aa", 10), vec![0..2]);
    assert_eq!(matches("aaaa", "aa", 10), vec![0..2, 2..4]);
    assert_eq!(matches("ababab", "aba", 10), vec![0..3]);
}

#[test]
fn empty_query_matches_nothing_and_cap_bounds_the_list() {
    assert!(matches("abc", "", 10).is_empty());
    assert!(matches("aaaa", "a", 0).is_empty());
    assert_eq!(matches("aaaaa", "a", 3), vec![0..1, 1..2, 2..3]);
}

#[test]
fn navigation_wraps_and_tracks_the_active_match() {
    let mut find = FindState::new(query("ab"), "ab ab ab", 100);
    assert_eq!(find.match_count(), 3);
    assert_eq!(find.active_index(), None);
    assert_eq!(find.select_active(), None);

    assert_eq!(find.next(), Some(0..2));
    assert_eq!(find.active_index(), Some(0));
    assert_eq!(find.select_active(), Some(0..2));
    assert_eq!(find.next(), Some(3..5));
    assert_eq!(find.next(), Some(6..8));
    assert_eq!(find.next(), Some(0..2), "next wraps");
    assert_eq!(find.prev(), Some(6..8), "prev wraps backwards");
    assert_eq!(find.prev(), Some(3..5));

    // A query change resets the active match; refresh keeps it when the exact
    // range still exists.
    find.set_query_text("ab ab", "ab ab ab", 100);
    assert_eq!(find.match_count(), 1);
    assert_eq!(find.active_index(), None);
    assert_eq!(find.next(), Some(0..5));
    find.refresh("ab ab ab", 100);
    assert_eq!(find.active_index(), Some(0), "the range survived");
    find.refresh("ab xx ab", 100);
    assert_eq!(
        find.active_index(),
        None,
        "the range disappeared, so nothing is active"
    );
}

#[test]
fn no_matches_navigation_is_a_no_op() {
    let mut find = FindState::new(query("zzz"), "abc", 10);
    assert_eq!(find.match_count(), 0);
    assert_eq!(find.next(), None);
    assert_eq!(find.prev(), None);
    assert_eq!(find.active_index(), None);
}

#[test]
fn search_from_an_offset_and_set_the_active_index() {
    let mut find = FindState::new(query("ab"), "ab xx ab", 100);
    assert_eq!(find.next_from(1), Some(6..8), "first match at/after 1");
    assert_eq!(find.active_index(), Some(1));
    assert_eq!(find.next_from(100), Some(0..2), "wraps past the end");
    assert_eq!(find.prev_from(6), Some(0..2), "last match ending by 6");
    assert_eq!(find.prev_from(0), Some(6..8), "wraps before the start");

    assert_eq!(find.set_active(1), Some(6..8));
    assert_eq!(find.active_index(), Some(1));
    assert_eq!(find.set_active(99), None, "out of range changes nothing");
    assert_eq!(find.active_index(), Some(1));

    let mut empty = FindState::new(query("zzz"), "abc", 10);
    assert_eq!(empty.next_from(0), None);
    assert_eq!(empty.prev_from(0), None);
}

#[test]
fn the_cap_reports_truncation() {
    let mut find = FindState::new(query("a"), "aaaa", 2);
    assert_eq!(find.match_count(), 2);
    assert!(find.truncated(), "2 of 4 is a lower bound");
    assert_eq!(find.next(), Some(0..1));
    assert_eq!(find.next(), Some(1..2));
    assert_eq!(find.next(), Some(0..1), "navigation wraps inside the cap");

    find.set_query_text("aa", "aaaa", 2);
    assert_eq!(find.match_count(), 2);
    assert!(!find.truncated(), "exactly the cap is not truncated");

    let exact = FindState::new(query("a"), "aa", 2);
    assert!(!exact.truncated());
    let zero = FindState::new(query("a"), "a", 0);
    assert_eq!(zero.match_count(), 0);
    assert!(zero.truncated(), "a match exists past a zero cap");
}

#[test]
fn matcher_edges() {
    assert!(matches("", "a", 10).is_empty(), "empty haystack");
    assert!(matches("ab", "abc", 10).is_empty(), "query longer");
    assert_eq!(matches("ab", "ab", 10), vec![0..2], "query == haystack");
    assert_eq!(matches("a.b", ".", 10), vec![1..2], "regex chars literal");
    assert_eq!(matches("aaa", "a", 3), vec![0..1, 1..2, 2..3]);
    assert_eq!(matches("aaaa", "a", 3), vec![0..1, 1..2, 2..3], "cap");
}

/// Naive reference matcher, independent of the implementation's fold:
/// case-sensitive uses plain substring search; case-insensitive lowercases
/// through `str::to_lowercase` (the full Unicode mapping) and searches that,
/// mapping each lowered scalar back to its whole source char.
///
/// The randomized alphabet below has no multi-scalar lowercase char, so the
/// full mapping and the implementation's one-scalar fold agree there; `İ` is
/// covered by the pinned tests instead.
fn reference(haystack: &str, query: &FindQuery, cap: usize) -> Vec<Range<usize>> {
    if cap == 0 || query.text.is_empty() {
        return Vec::new();
    }
    if query.case_sensitive {
        let mut out = Vec::new();
        let mut from = 0;
        while out.len() < cap {
            let Some(relative) = haystack[from..].find(&query.text) else {
                break;
            };
            let start = from + relative;
            let end = start + query.text.len();
            out.push(start..end);
            from = end;
        }
        return out;
    }
    let mut folded = String::new();
    let mut origins: Vec<(usize, usize, usize)> = Vec::new();
    for (start, ch) in haystack.char_indices() {
        for lower in ch.to_lowercase() {
            origins.push((folded.len(), start, start + ch.len_utf8()));
            folded.push(lower);
        }
    }
    let needle = query.text.to_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while out.len() < cap {
        let Some(relative) = folded[from..].find(&needle) else {
            break;
        };
        let start = from + relative;
        let end = start + needle.len();
        let first = origins.partition_point(|(offset, _, _)| *offset < start);
        let last = origins
            .partition_point(|(offset, _, _)| *offset < end)
            .saturating_sub(1);
        let (Some(first), Some(last)) = (origins.get(first), origins.get(last)) else {
            break;
        };
        out.push(first.1..last.2);
        from = end;
    }
    out
}

#[test]
fn seeded_random_documents_agree_with_the_reference_matcher() {
    // No multi-scalar lowercase char (`İ`): the reference uses the full
    // mapping, the implementation the first scalar.
    const ALPHABET: &[char] = &[
        'a', 'A', 'b', 'B', 'e', 'E', 'é', 'É', '中', '🙂', '\u{301}', 'ß', 'ẞ', 'i', 'I', ' ',
        '\n', '-',
    ];
    let mut rng = SplitMix64::new(0xF11D_2026);
    for round in 0..120u64 {
        let length = rng.below(70);
        let document: String = (0..length)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        // A sequence of queries over the same document, like a user editing
        // the find field.
        for step in 0..5 {
            let query_length = rng.below(5);
            let text: String = (0..query_length)
                .map(|_| ALPHABET[rng.below(ALPHABET.len())])
                .collect();
            let query = match rng.below(3) {
                0 => FindQuery::smart_case(&text),
                1 => FindQuery::new(&text, true),
                _ => FindQuery::new(&text, false),
            };
            let cap = rng.below(9);
            assert_eq!(
                find_matches(&document, &query, cap),
                reference(&document, &query, cap),
                "round {round} step {step}: document {document:?}, query {query:?}, cap {cap}"
            );
        }
    }
}
