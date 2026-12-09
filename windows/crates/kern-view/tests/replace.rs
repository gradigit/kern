//! Replace and replace-all: non-cascading matching on the original text, the
//! cap signal, replace-one advancing past its own output, one-undo
//! replace-all, and a seeded comparison against a naive independent model.

mod common;

use std::ops::Range;

use common::state;
use kern_core::rng::SplitMix64;
use kern_view::{
    replace_all, replace_one, Caret, Command, FindQuery, FindState, Selection, DEFAULT_MATCH_CAP,
};

fn query(text: &str) -> FindQuery {
    FindQuery::smart_case(text)
}

/// Naive independent matcher: case-sensitive scans with `str::find`; the
/// case-insensitive path lowercases the whole haystack with the full Unicode
/// mapping and maps every lowered scalar back to its source char.
fn naive_matches(haystack: &str, query: &FindQuery, cap: usize) -> Vec<Range<usize>> {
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

/// Naive replace-all: matches on the original text, applied right-to-left with
/// `String::replace_range` (the classic safe order), plus the cap signal.
fn naive_replace_all(
    text: &str,
    query: &FindQuery,
    replacement: &str,
    cap: usize,
) -> (String, usize, bool) {
    let extra = cap.saturating_add(1);
    let mut matches = naive_matches(text, query, extra);
    let truncated = matches.len() > cap;
    matches.truncate(cap);
    let mut result = text.to_string();
    for range in matches.iter().rev() {
        result.replace_range(range.clone(), replacement);
    }
    (result, matches.len(), truncated)
}

#[test]
fn replace_all_never_re_matches_its_own_output() {
    // Replacing `a` with `aa` is the classic cascade: a mutated haystack would
    // keep matching the inserted text.
    let result = replace_all("aaa", &query("a"), "aa", 100);
    assert_eq!(result.text, "aaaaaa", "each of the 3 original matches once");
    assert_eq!(result.replaced, 3);
    assert!(!result.truncated);
}

#[test]
fn replace_all_matches_the_naive_model() {
    let cases: &[(&str, &str, &str, usize)] = &[
        ("hello world", "o", "0", 100),
        ("abc", "x", "y", 100),
        ("aaa", "aa", "-", 100),
        ("éé", "é", "e", 100),
        ("a.b", ".", "$&", 100),
        ("abc", "", "x", 100),
        ("", "a", "b", 100),
        ("aaaa", "a", "b", 2),
        ("aaaa", "a", "b", 0),
        ("AaA", "a", "x", 100),
        ("AaA", "A", "x", 100),
        ("a🙂b🙂", "🙂", "中", 100),
        ("abab", "ab", "", 100),
    ];
    for &(text, needle, replacement, cap) in cases {
        let expected = naive_replace_all(text, &query(needle), replacement, cap);
        let actual = replace_all(text, &query(needle), replacement, cap);
        assert_eq!(
            (actual.text, actual.replaced, actual.truncated),
            expected,
            "replace_all({text:?}, {needle:?}, {replacement:?}, {cap})"
        );
    }
}

#[test]
fn replace_all_reports_the_cap_as_truncation() {
    let result = replace_all("aaaa", &query("a"), "b", 2);
    assert_eq!(result.text, "bbaa", "the first capped matches are replaced");
    assert_eq!(result.replaced, 2);
    assert!(result.truncated, "more matches existed beyond the cap");

    let exact = replace_all("aa", &query("a"), "b", 2);
    assert!(!exact.truncated, "exactly the cap is not truncated");
    assert_eq!(exact.text, "bb");
}

#[test]
fn replace_one_replaces_the_active_match_and_advances() {
    let mut find = FindState::new(query("ab"), "ab ab ab", 100);
    find.set_active(1);
    let replacement = replace_one(&mut find, "ab ab ab", "XY", 100).expect("a replacement");
    assert_eq!(replacement.range, 3..5);
    assert_eq!(replacement.text, "XY");
    assert_eq!(
        find.active_range(),
        Some(6..8),
        "the next match after the replacement is active"
    );
    // "ab XY ab ab": the two other original matches remain.
    assert_eq!(
        find.match_count(),
        2,
        "the state was recomputed on 'ab XY ab ab'"
    );
    assert_eq!(find.matches(), &[0..2, 6..8][..]);
}

#[test]
fn replace_one_wraps_to_the_first_match() {
    let mut find = FindState::new(query("a"), "a a", 100);
    find.set_active(1);
    let replacement = replace_one(&mut find, "a a", "b", 100).expect("a replacement");
    assert_eq!(replacement.range, 2..3);
    assert_eq!(find.active_range(), Some(0..1), "wraps to the first match");
}

#[test]
fn replace_one_does_not_immediately_re_match_its_own_output() {
    let mut find = FindState::new(query("a"), "a a", 100);
    find.set_active(0);
    replace_one(&mut find, "a a", "aa", 100).expect("a replacement");
    assert_eq!(
        find.active_range(),
        Some(3..4),
        "after the inserted 'aa', not its first char"
    );
}

#[test]
fn replace_one_with_empty_replacement_deletes_and_still_advances() {
    let mut find = FindState::new(query("x"), "axbxc", 100);
    find.set_active(0);
    let replacement = replace_one(&mut find, "axbxc", "", 100).expect("a replacement");
    assert_eq!(replacement.range, 1..2);
    assert_eq!(replacement.text, "");
    assert_eq!(
        find.active_range(),
        Some(2..3),
        "on 'abxc' the next x is at 2"
    );
}

#[test]
fn replace_one_without_an_active_match_is_none_and_keeps_the_state() {
    let mut find = FindState::new(query("a"), "a", 100);
    assert_eq!(replace_one(&mut find, "a", "b", 100), None);
    assert_eq!(find.active_index(), None);
    assert_eq!(find.match_count(), 1);
    assert_eq!(find.matches().first(), Some(&(0..1)));
}

#[test]
fn replace_all_command_is_one_undo_step_restoring_text_and_selection() {
    let mut editor = state("one two one");
    editor.set_selection(Selection::new(Caret::before(4), Caret::after(7)));
    let steps = editor.history().undo_len();

    let outcome = editor.apply(Command::ReplaceAll {
        query: query("one"),
        replacement: "X".into(),
    });
    assert!(outcome.document_changed);
    assert_eq!(editor.text(), "X two X");
    assert_eq!(editor.history().undo_len(), steps + 1, "exactly one step");

    let undo = editor.apply(Command::Undo);
    assert!(undo.document_changed);
    assert_eq!(editor.text(), "one two one");
    assert_eq!(
        editor.selection().range(),
        4..7,
        "the exact selection is back"
    );

    editor.apply(Command::Redo);
    assert_eq!(editor.text(), "X two X");
    common::assert_valid(&editor);
}

#[test]
fn replace_all_command_with_no_matches_records_nothing() {
    let mut editor = state("abc");
    let steps = editor.history().undo_len();
    let outcome = editor.apply(Command::ReplaceAll {
        query: query("zzz"),
        replacement: "y".into(),
    });
    assert!(!outcome.document_changed);
    assert_eq!(editor.text(), "abc");
    assert_eq!(editor.history().undo_len(), steps);
}

#[test]
fn replace_all_command_with_an_empty_replacement_deletes() {
    let mut editor = state("one two one");
    editor.apply(Command::ReplaceAll {
        query: query("one"),
        replacement: String::new(),
    });
    assert_eq!(editor.text(), " two ");
    editor.apply(Command::Undo);
    assert_eq!(editor.text(), "one two one");
}

#[test]
fn replace_all_command_handles_unicode_and_dollar_literally() {
    let mut editor = state("a🙂 a🙂");
    editor.apply(Command::ReplaceAll {
        query: query("🙂"),
        replacement: "$1é".into(),
    });
    assert_eq!(editor.text(), "a$1é a$1é");
    editor.apply(Command::Undo);
    assert_eq!(editor.text(), "a🙂 a🙂");
}

#[test]
fn seeded_replace_all_agrees_with_the_naive_model_and_undo_restores() {
    // No multi-scalar lowercase char (`İ`): the naive model uses the full
    // Unicode lowercase mapping, the implementation the first scalar.
    const ALPHABET: &[char] = &[
        'a', 'A', 'b', 'B', 'e', 'E', 'é', 'É', '中', '🙂', '\u{301}', 'ß', 'ẞ', 'i', 'I', ' ',
        '\n', '-', '$',
    ];
    let mut rng = SplitMix64::new(0x2E91_2026);
    for round in 0..80u64 {
        let length = rng.below(50);
        let document: String = (0..length)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let query_length = rng.below(4);
        let query_text: String = (0..query_length)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let replacement_length = rng.below(4);
        let replacement: String = (0..replacement_length)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let find_query = match rng.below(3) {
            0 => FindQuery::smart_case(&query_text),
            1 => FindQuery::new(&query_text, true),
            _ => FindQuery::new(&query_text, false),
        };
        let cap = rng.below(9);

        let expected = naive_replace_all(&document, &find_query, &replacement, cap);
        let actual = replace_all(&document, &find_query, &replacement, cap);
        assert_eq!(
            (actual.text, actual.replaced, actual.truncated),
            expected,
            "round {round}: document {document:?}, query {find_query:?}, \
             replacement {replacement:?}, cap {cap}"
        );

        // The editor command at the default cap, then one undo.
        let mut editor = state(&document);
        let boundaries: Vec<usize> = document
            .char_indices()
            .map(|(offset, _)| offset)
            .chain(std::iter::once(document.len()))
            .collect();
        let a = boundaries[rng.below(boundaries.len())];
        let b = boundaries[rng.below(boundaries.len())];
        editor.set_selection(Selection::new(Caret::before(a), Caret::after(b)));
        let selection = editor.selection();
        let steps = editor.history().undo_len();

        editor.apply(Command::ReplaceAll {
            query: find_query.clone(),
            replacement: replacement.clone(),
        });
        let full = naive_replace_all(&document, &find_query, &replacement, DEFAULT_MATCH_CAP);
        assert_eq!(
            editor.text(),
            full.0,
            "round {round}: editor text after replace-all"
        );
        common::assert_valid(&editor);

        // An identical replacement is not an edit (nothing recorded) and
        // keeps the selection; otherwise one undo restores text and the exact
        // selection.
        if full.0 != document {
            assert_eq!(editor.history().undo_len(), steps + 1);
            editor.apply(Command::Undo);
            assert_eq!(editor.text(), document, "round {round}: undo restores text");
            assert_eq!(
                editor.selection(),
                selection,
                "round {round}: undo restores the exact selection"
            );
            assert_eq!(editor.history().undo_len(), steps);
            common::assert_valid(&editor);
        } else {
            assert_eq!(
                editor.selection(),
                selection,
                "round {round}: an identity replacement keeps the selection"
            );
        }
    }
}

#[test]
fn seeded_replace_one_advances_like_the_naive_model() {
    const ALPHABET: &[char] = &['a', 'A', 'b', 'é', '中', '🙂', ' ', 'ß', '-'];
    let mut rng = SplitMix64::new(0x2E92_2026);
    for round in 0..120u64 {
        let document: String = (0..rng.below(40))
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let query_text: String = (0..1 + rng.below(3))
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let find_query = match rng.below(2) {
            0 => FindQuery::smart_case(&query_text),
            _ => FindQuery::new(&query_text, false),
        };
        let replacement: String = (0..rng.below(3))
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let mut find = FindState::new(find_query.clone(), &document, DEFAULT_MATCH_CAP);
        if find.match_count() == 0 {
            continue;
        }
        let active = rng.below(find.match_count());
        find.set_active(active);
        let expected_range = find.matches()[active].clone();

        let replacement_result = replace_one(&mut find, &document, &replacement, DEFAULT_MATCH_CAP)
            .expect("an active match");

        assert_eq!(replacement_result.range, expected_range, "round {round}");
        assert_eq!(replacement_result.text, replacement);

        // The naive model: apply the range, re-match the new text, take the
        // first match at/after the inserted end (wrapping).
        let mut expected_text = document.clone();
        expected_text.replace_range(expected_range.clone(), &replacement);
        let naive = naive_matches(&expected_text, &find_query, DEFAULT_MATCH_CAP);
        let offset = expected_range.start + replacement.len();
        let expected_active = if naive.is_empty() {
            None
        } else {
            let index = naive.partition_point(|m| m.start < offset);
            let index = if index >= naive.len() { 0 } else { index };
            let candidate = naive[index].clone();
            // Wrapping never re-matches the inserted text (F-AR-004).
            let inserted = expected_range.start..offset;
            if candidate.start < inserted.end && candidate.end > inserted.start {
                None
            } else {
                Some(candidate)
            }
        };
        assert_eq!(
            find.active_range(),
            expected_active,
            "round {round}: document {document:?}, query {find_query:?}, \
             replacement {replacement:?}, active {active}"
        );
        assert_eq!(find.matches(), naive.as_slice(), "round {round}");
    }
}

#[test]
fn replace_one_rejects_a_mismatched_text() {
    // F-AR-005: the active range must actually match the given text.
    let mut find = FindState::new(query("abc"), "abc abc", 100);
    find.set_active(0);
    assert_eq!(replace_one(&mut find, "XYZQRS", "!", 100), None);
    assert_eq!(find.active_index(), Some(0), "the state is unchanged");
    assert_eq!(find.match_count(), 2);
    assert_eq!(find.matches(), &[0..3, 4..7][..]);
}

#[test]
fn replace_one_at_the_last_match_does_not_wrap_into_its_own_output() {
    // F-AR-004: `a` -> `aa` must not keep inflating the document.
    let mut find = FindState::new(query("a"), "a", 100);
    find.set_active(0);
    let replacement = replace_one(&mut find, "a", "aa", 100).expect("a replacement");
    assert_eq!(replacement.range, 0..1);
    assert_eq!(find.match_count(), 2);
    assert_eq!(
        find.active_index(),
        None,
        "the inserted text is not re-matched by the wrap"
    );
    // A later match still wraps normally: `a b` replacing the `a` after `b`.
    let mut find = FindState::new(query("a"), "a b a", 100);
    find.set_active(1);
    replace_one(&mut find, "a b a", "x", 100).expect("a replacement");
    assert_eq!(find.active_range(), Some(0..1), "wraps to a real match");
}

#[test]
fn replace_range_edits_inside_a_widget_exactly() {
    // F-AR-001 / F-TR-001: a selection normalizes to the widget's edges; the
    // range command must not.
    let document = "i ![image](pic.png) tail";
    let mut editor = state(document);
    let start = document.find("image").expect("the label is in the source");
    let outcome = editor.apply(Command::ReplaceRange {
        range: start..start + 1,
        text: "XX".into(),
    });
    assert!(outcome.document_changed);
    assert_eq!(editor.text(), "i ![XXmage](pic.png) tail");
    assert_eq!(editor.last_edits().len(), 1, "one primitive edit");
    assert_eq!(
        editor.last_edits()[0].range,
        start..start + 1,
        "char offsets"
    );
    common::assert_valid(&editor);

    editor.apply(Command::Undo);
    assert_eq!(editor.text(), document);
}

#[test]
fn replace_range_edits_inside_a_crlf_pair_exactly() {
    // A selection normalizes 2..3 to the CRLF pair 1..3; the range command
    // replaces exactly the requested char.
    let mut editor = state("a\r\nb\r\n");
    editor.apply(Command::ReplaceRange {
        range: 2..3,
        text: "X".into(),
    });
    assert_eq!(editor.text(), "a\rXb\r\n");
    assert_eq!(editor.last_edits().len(), 1);
    assert_eq!(editor.last_edits()[0].range, 2..3, "char offsets");
    assert_eq!(editor.last_edits()[0].removed, "\n");
    editor.apply(Command::Undo);
    assert_eq!(editor.text(), "a\r\nb\r\n");
}

#[test]
fn replace_all_command_is_one_primitive_edit() {
    let mut editor = state("one two one");
    editor.apply(Command::ReplaceAll {
        query: query("one"),
        replacement: "1".into(),
    });
    assert_eq!(editor.text(), "1 two 1");
    assert_eq!(editor.last_edits().len(), 1, "one primitive edit");
    common::assert_valid(&editor);
}

#[test]
fn identity_replace_all_keeps_the_selection_and_records_nothing() {
    // F-AR-003: replacing matches with their own text is a no-op, not a
    // reported success that drops the selection.
    let mut editor = state("one two one");
    editor.set_selection(Selection::new(Caret::before(1), Caret::after(4)));
    let selection = editor.selection();
    let outcome = editor.apply(Command::ReplaceAll {
        query: query("one"),
        replacement: "one".into(),
    });
    assert!(!outcome.document_changed);
    assert_eq!(editor.text(), "one two one");
    assert_eq!(editor.selection(), selection, "the selection is kept");
    assert_eq!(editor.history().undo_len(), 0);
}

#[test]
fn replace_all_command_refuses_a_truncated_match_list() {
    // F-TR-003: the command itself is safe, not just the shell's guard.
    let text = "a".repeat(DEFAULT_MATCH_CAP + 5);
    let mut editor = state(&text);
    let outcome = editor.apply(Command::ReplaceAll {
        query: query("a"),
        replacement: "b".into(),
    });
    assert!(!outcome.document_changed);
    assert_eq!(editor.text(), text, "nothing is replaced");
    assert_eq!(editor.history().undo_len(), 0);
}

#[test]
fn replace_all_redo_restores_the_parked_caret() {
    // F-TR-004: forward and redo agree on the caret.
    let mut editor = state("x one two one");
    editor.apply(Command::ReplaceAll {
        query: query("one"),
        replacement: "1".into(),
    });
    assert_eq!(editor.caret().offset, 2, "parked at the first match");
    editor.apply(Command::Undo);
    editor.apply(Command::Redo);
    assert_eq!(editor.caret().offset, 2, "redo restores the parked caret");
    assert_eq!(editor.selection().range(), 2..2);
}

#[test]
fn undo_restores_the_exact_selection() {
    // F-AR-002: the anchor's affinity must not be renormalized on undo.
    let mut editor = state("*em* **strong** plain text ");
    editor.set_selection(Selection::new(Caret::after(13), Caret::before(3)));
    let selection = editor.selection();
    editor.apply(Command::ReplaceAll {
        query: query("g"),
        replacement: "é中".into(),
    });
    assert_eq!(editor.history().undo_len(), 1);
    editor.apply(Command::Undo);
    assert_eq!(editor.selection(), selection, "exact, affinity included");
    assert_eq!(editor.caret(), selection.head);
    common::assert_valid(&editor);
}
