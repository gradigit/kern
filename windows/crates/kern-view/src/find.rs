//! Find-in-document matching and navigation.
//!
//! # Matching semantics
//!
//! Matches are returned as **source byte ranges** of the haystack, in document
//! order and non-overlapping: after a match the scan resumes at its end, so
//! `"aa"` in `"aaa"` finds only `0..2` (left to right, no re-use of a byte).
//! Every range starts and ends on a char boundary. An empty query matches
//! nothing, and a `cap` bounds the result list (a huge document with a
//! one-character query must not build a match vector per keystroke).
//!
//! # Smart case
//!
//! [`FindQuery::smart_case`] makes a query case-sensitive exactly when it
//! contains an uppercase character ([`char::is_uppercase`]); an all-lowercase
//! (or caseless) query is case-insensitive. A caller can always force either
//! policy with the struct literal.
//!
//! # Case-insensitive comparison
//!
//! Each character is folded to the first scalar of its Unicode lowercase
//! mapping ([`char::to_lowercase`]) and compared character by character. The
//! fold keeps one folded character per source character, so every match starts
//! and ends on a source char boundary with no offset table to shift. `ẞ`
//! simply folds to `ß` (one scalar); `İ` (and a few context-dependent
//! SpecialCasing entries) expand to several scalars and compare by their first
//! one - documented and pinned by tests rather than pretending to be full
//! Unicode case folding.
//!
//! The scan streams the haystack: it keeps only the folded query and a KMP
//! failure table (O(query) memory), never a folded copy of the document or a
//! per-byte origin vector. ASCII folds with `to_ascii_lowercase` and a fully
//! ASCII haystack with an ASCII query scans bytes with
//! `eq_ignore_ascii_case`. Time is O(haystack + query) for the general path
//! and O(haystack) for the ASCII path.
//!
//! # Navigation
//!
//! [`FindState`] owns a query, its matches and an active match index. `next` /
//! `prev` move the active match with wrapping, `select_active` reports the
//! active range for a caller to turn into a selection.
//!
//! # Replacement
//!
//! [`replace_all`] matches on the **original** text and substitutes every
//! match once: a replacement is never searched again, so replacing `a` with
//! `aa` cannot cascade. [`replace_one`] replaces the active match and moves the
//! active index past the inserted text, so a replacement containing the query
//! does not immediately re-match itself.

use std::collections::VecDeque;
use std::ops::Range;

use kern_core::TextBuffer;
mod document;
mod projection;
pub(crate) use projection::History as SearchHistory;
pub use projection::SearchDocument;
mod index;
use index::Matches;

/// Default match cap: enough to navigate a real document, small enough that a
/// one-character query does not allocate unboundedly.
pub const DEFAULT_MATCH_CAP: usize = 10_000;

/// A find query: the literal text plus its case policy.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FindQuery {
    /// The literal text to search for (never a regex).
    pub text: String,
    /// Whether comparison is case-sensitive.
    pub case_sensitive: bool,
    /// Match the desktop editor's case- and accent-insensitive policy.
    pub diacritic_insensitive: bool,
}

impl FindQuery {
    /// A query with an explicit case policy.
    pub fn new(text: impl Into<String>, case_sensitive: bool) -> Self {
        Self {
            text: text.into(),
            case_sensitive,
            diacritic_insensitive: false,
        }
    }

    /// Default search of the desktop editor. Source byte ranges include
    /// combining accents on the matched text.
    pub fn document(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            case_sensitive: false,
            diacritic_insensitive: true,
        }
    }

    /// A query with smart case: sensitive exactly when `text` contains an
    /// uppercase character.
    pub fn smart_case(text: impl Into<String>) -> Self {
        let text = text.into();
        let case_sensitive = text.chars().any(char::is_uppercase);
        Self {
            text,
            case_sensitive,
            diacritic_insensitive: false,
        }
    }

    /// Whether the query has no text (it matches nothing).
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// The first scalar of `ch`'s lowercase mapping: the one-fold used for
/// case-insensitive comparison.
///
/// ASCII takes the allocation-free `to_ascii_lowercase` fast path.
fn fold(ch: char) -> char {
    if ch.is_ascii() {
        ch.to_ascii_lowercase()
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

/// Every occurrence of `query` in `haystack`, left to right and
/// non-overlapping, as source byte ranges, at most `cap` of them.
///
/// See the [module docs](self) for the matching and smart-case semantics.
pub fn find_matches(haystack: &str, query: &FindQuery, cap: usize) -> Vec<Range<usize>> {
    if cap == 0 || query.text.is_empty() {
        return Vec::new();
    }
    if query.diacritic_insensitive && !query.case_sensitive {
        let (matches, _) = document::scan(std::iter::once(haystack), query, cap, || false).unwrap();
        return matches.iter_from(0).collect();
    }
    if query.case_sensitive {
        return case_sensitive_matches(haystack, &query.text, cap);
    }
    case_insensitive_matches(haystack, &query.text, cap)
}

/// Literal case-sensitive scan.
fn case_sensitive_matches(haystack: &str, needle: &str, cap: usize) -> Vec<Range<usize>> {
    let mut matches = Vec::new();
    let mut from = 0;
    while matches.len() < cap {
        let Some(relative) = haystack[from..].find(needle) else {
            break;
        };
        let start = from + relative;
        let end = start + needle.len();
        matches.push(start..end);
        from = end;
    }
    matches
}

/// Case-insensitive scan.
///
/// A fully ASCII haystack with an ASCII query scans bytes directly; anything
/// else streams chars through a KMP automaton, so only O(query) memory is
/// held regardless of document size.
fn case_insensitive_matches(haystack: &str, needle: &str, cap: usize) -> Vec<Range<usize>> {
    if haystack.is_ascii() && needle.is_ascii() {
        return ascii_case_insensitive_matches(haystack, needle, cap);
    }
    let needle: Vec<char> = needle.chars().map(fold).collect();
    kmp_case_insensitive_matches(haystack, &needle, cap)
}

/// Byte scan for an ASCII haystack and query: every byte is one char and one
/// source offset, so `eq_ignore_ascii_case` is exact.
fn ascii_case_insensitive_matches(haystack: &str, needle: &str, cap: usize) -> Vec<Range<usize>> {
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    let mut matches = Vec::new();
    let mut start = 0;
    while matches.len() < cap && start + needle.len() <= haystack.len() {
        let window = &haystack[start..start + needle.len()];
        if window.eq_ignore_ascii_case(needle) {
            matches.push(start..start + needle.len());
            start += needle.len();
        } else {
            start += 1;
        }
    }
    matches
}

/// KMP over folded chars, streaming the haystack.
///
/// The window keeps the start byte of the last `needle.len()` chars, so a
/// completed match can report its exact source range without remembering the
/// folded document.
fn kmp_case_insensitive_matches(haystack: &str, needle: &[char], cap: usize) -> Vec<Range<usize>> {
    if needle.is_empty() || cap == 0 {
        return Vec::new();
    }
    let failure = kmp_failure(needle);
    let mut matches = Vec::new();
    let mut matched = 0;
    let mut window: VecDeque<usize> = VecDeque::with_capacity(needle.len());
    for (offset, ch) in haystack.char_indices() {
        window.push_back(offset);
        if window.len() > needle.len() {
            window.pop_front();
        }
        let folded = fold(ch);
        while matched > 0 && needle[matched] != folded {
            matched = failure[matched - 1];
        }
        if needle[matched] == folded {
            matched += 1;
        }
        if matched == needle.len() {
            let start = window.front().copied().unwrap_or(offset);
            matches.push(start..offset + ch.len_utf8());
            if matches.len() >= cap {
                break;
            }
            // Non-overlapping: the next match starts after this one.
            matched = 0;
            window.clear();
        }
    }
    matches
}

/// KMP failure table: `failure[i]` is the longest proper prefix of
/// `needle[..=i]` that is also its suffix.
fn kmp_failure(needle: &[char]) -> Vec<usize> {
    let mut failure = vec![0; needle.len()];
    let mut prefix = 0;
    for index in 1..needle.len() {
        while prefix > 0 && needle[index] != needle[prefix] {
            prefix = failure[prefix - 1];
        }
        if needle[index] == needle[prefix] {
            prefix += 1;
        }
        failure[index] = prefix;
    }
    failure
}

/// A find query with its matches and the active match index.
///
/// The active index is navigation state only: matching never moves the
/// editor's selection. A caller applies [`select_active`](Self::select_active)
/// to the editor when it wants the active match selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindState {
    query: FindQuery,
    matches: Matches,
    active: Option<usize>,
    truncated: bool,
}

impl FindState {
    /// Store a query while a separate worker prepares its results.
    pub fn empty(query: FindQuery) -> Self {
        Self {
            matches: Matches::new(query.text.len()),
            query,
            active: None,
            truncated: false,
        }
    }

    /// Search `haystack` for `query`, capped at `cap` matches, with no active
    /// match yet.
    pub fn new(query: FindQuery, haystack: &str, cap: usize) -> Self {
        let (matches, truncated) = search(haystack, &query, cap);
        Self {
            query,
            matches,
            active: None,
            truncated,
        }
    }

    /// The current query.
    pub fn query(&self) -> &FindQuery {
        &self.query
    }

    /// Retain the query on closing search, without keeping any results or
    /// cloning the text.
    pub fn into_query(self) -> FindQuery {
        self.query
    }

    /// Materialize a contiguous slice of all matches in document order.
    /// To paint a viewport use [`Self::intersecting`] instead.
    pub fn matches(&self) -> &[Range<usize>] {
        self.matches.as_slice()
    }

    /// Results overlapping this byte range, with their absolute ranks.
    pub fn intersecting(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (usize, Range<usize>)> + '_ {
        let first = self.matches.seek(range.start, true);
        (first..)
            .zip(self.matches.iter_from(first))
            .take_while(move |(_, m)| !range.is_empty() && m.start < range.end)
    }

    /// Heap storage for results, including any requested flat slice.
    pub fn result_bytes(&self) -> usize {
        self.matches.heap_bytes()
    }

    /// Number of matches (the capped count).
    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    /// Whether the match list hit the cap: `match_count` is then a lower
    /// bound, not the exact total.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Zero-based index of the active match, if one is selected for
    /// navigation.
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    /// The active match range, if any.
    pub fn active_range(&self) -> Option<Range<usize>> {
        self.active.and_then(|index| self.matches.get(index))
    }

    /// The active match range: what a caller should select.
    pub fn select_active(&self) -> Option<Range<usize>> {
        self.active_range()
    }

    /// Restore a still-matching range after the snapshot changed.
    pub fn retain_active(&mut self, range: Option<Range<usize>>) {
        self.active = range.and_then(|r| self.matches.position(r));
    }

    /// Make match `index` active and return it, or `None` (leaving the active
    /// match unchanged) when the index is out of range.
    pub fn set_active(&mut self, index: usize) -> Option<Range<usize>> {
        if index >= self.matches.len() {
            return None;
        }
        self.active = Some(index);
        self.matches.get(index)
    }

    /// Replace the query and recompute the matches; the active match resets.
    pub fn set_query(&mut self, query: FindQuery, haystack: &str, cap: usize) {
        self.query = query;
        let (matches, truncated) = search(haystack, &self.query, cap);
        self.matches = matches;
        self.truncated = truncated;
        self.active = None;
    }

    /// Replace the query text with smart case (see [`FindQuery::smart_case`]).
    pub fn set_query_text(&mut self, text: &str, haystack: &str, cap: usize) {
        self.set_query(FindQuery::smart_case(text), haystack, cap);
    }

    /// Like [`set_query_text`](Self::set_query_text), searching a rope
    /// snapshot chunk by chunk instead of a flattened string.
    pub fn set_query_text_in_buffer(&mut self, text: &str, haystack: &TextBuffer, cap: usize) {
        self.set_query_in_buffer(FindQuery::smart_case(text), haystack, cap);
    }

    /// [`set_query`](Self::set_query), searching a rope snapshot chunk by
    /// chunk instead of a flattened string.
    pub fn set_query_in_buffer(&mut self, query: FindQuery, haystack: &TextBuffer, cap: usize) {
        self.query = query;
        let (matches, truncated) = search_buffer(haystack, &self.query, cap);
        self.matches = matches;
        self.truncated = truncated;
        self.active = None;
    }

    /// Recompute the matches for the current query after the document
    /// changed, keeping the active match when its exact range still exists.
    pub fn refresh(&mut self, haystack: &str, cap: usize) {
        let active = self.active_range();
        let (matches, truncated) = search(haystack, &self.query, cap);
        self.matches = matches;
        self.truncated = truncated;
        self.active = active.and_then(|range| self.matches.position(range));
    }

    /// Like [`refresh`](Self::refresh), searching a rope snapshot by chunk.
    pub fn refresh_in_buffer(&mut self, haystack: &TextBuffer, cap: usize) {
        let active = self.active_range();
        let (matches, truncated) = search_buffer(haystack, &self.query, cap);
        self.matches = matches;
        self.truncated = truncated;
        self.active = active.and_then(|range| self.matches.position(range));
    }

    /// Move to the next match (wrapping) and return it; the first match when
    /// none is active yet.
    ///
    /// Not [`Iterator::next`]: navigation wraps forever and mutates the active
    /// index rather than consuming a sequence.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<Range<usize>> {
        if self.matches.is_empty() {
            self.active = None;
            return None;
        }
        let index = match self.active {
            Some(index) => (index + 1) % self.matches.len(),
            None => 0,
        };
        self.active = Some(index);
        self.matches.get(index)
    }

    /// Move to the previous match (wrapping) and return it; the last match
    /// when none is active yet.
    pub fn prev(&mut self) -> Option<Range<usize>> {
        if self.matches.is_empty() {
            self.active = None;
            return None;
        }
        let index = match self.active {
            Some(index) => (index + self.matches.len() - 1) % self.matches.len(),
            None => self.matches.len() - 1,
        };
        self.active = Some(index);
        self.matches.get(index)
    }

    /// Make the first match starting at or after source byte `offset` active
    /// and return it, wrapping to the first match when none is that late.
    ///
    /// This is search-from-caret (and, after a replacement, search-from-the-
    /// replaced-end), which plain [`next`](Self::next) cannot express because
    /// it always continues from the active index.
    pub fn next_from(&mut self, offset: usize) -> Option<Range<usize>> {
        self.next_from_avoiding(offset, offset..offset)
    }

    /// [`next_from`](Self::next_from) that never lands on a match overlapping
    /// `avoid`.
    ///
    /// `avoid` is the text a replacement just inserted: wrapping must not
    /// re-match the replacement's own output. A candidate overlapping
    /// `avoid` leaves no active match (`None`) instead of wrapping into it;
    /// matches entirely before or after it still wrap normally.
    pub fn next_from_avoiding(
        &mut self,
        offset: usize,
        avoid: Range<usize>,
    ) -> Option<Range<usize>> {
        if self.matches.is_empty() {
            self.active = None;
            return None;
        }
        let index = self.matches.seek(offset, false);
        let index = if index >= self.matches.len() {
            0
        } else {
            index
        };
        let candidate = self.matches.get(index)?;
        if candidate.start < avoid.end && candidate.end > avoid.start {
            self.active = None;
            return None;
        }
        self.active = Some(index);
        Some(candidate)
    }

    /// Make the last match ending at or before source byte `offset` active
    /// and return it, wrapping to the last match when none is that early.
    pub fn prev_from(&mut self, offset: usize) -> Option<Range<usize>> {
        if self.matches.is_empty() {
            self.active = None;
            return None;
        }
        let count = self.matches.seek(offset, true);
        let index = if count == 0 {
            self.matches.len() - 1
        } else {
            count - 1
        };
        self.active = Some(index);
        self.matches.get(index)
    }
}

/// One replacement to apply to the editor: put `text` at `range`.
///
/// Returned by [`replace_one`]; `range` is a source byte range of the text the
/// replacement was computed against (always on char boundaries).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    /// The matched source range to replace.
    pub range: Range<usize>,
    /// The replacement text (may be empty: a deletion).
    pub text: String,
}

/// The result of [`replace_all`] over one document text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaceResult {
    /// The text with every (capped) match replaced.
    pub text: String,
    /// How many matches were replaced.
    pub replaced: usize,
    /// Whether more matches existed beyond `cap`: the text then holds a
    /// partial replacement of the first `cap` matches, and the caller decides
    /// whether to apply it or refuse.
    pub truncated: bool,
}

/// Replace every match of `query` in `text` with `replacement`.
///
/// Matches are computed on the **original** `text` and applied exactly once
/// each, so the output is never searched: replacing `a` with `aa` in `aaa`
/// gives `aaaaaa`, not an unbounded cascade. The result equals applying the
/// matches right-to-left with [`String::replace_range`] on the original text
/// (earlier ranges stay valid); this implementation assembles the same string
/// in one left-to-right pass, which is O(text) instead of O(matches * text).
///
/// At most `cap` matches are replaced ([`DEFAULT_MATCH_CAP`] is the editor's
/// cap); `truncated` reports that the list was cut. An empty query replaces
/// nothing.
pub fn replace_all(text: &str, query: &FindQuery, replacement: &str, cap: usize) -> ReplaceResult {
    let (matches, truncated) = search(text, query, cap);
    let mut result = String::with_capacity(text.len());
    let mut cursor = 0;
    for range in matches.iter_from(0) {
        result.push_str(&text[cursor..range.start]);
        result.push_str(replacement);
        cursor = range.end;
    }
    result.push_str(&text[cursor..]);
    ReplaceResult {
        text: result,
        replaced: matches.len(),
        truncated,
    }
}

/// Replace the active match of `state` in `text` with `replacement`.
///
/// `text` must be the haystack `state` was computed against; the active range
/// is checked against it (it must be a match of the query in `text`) and a
/// mismatch returns `None` instead of replacing unrelated source. The returned
/// [`Replacement`] is what the caller applies to its document - by source
/// range, not by turning it into a selection (a selection normalizes to widget
/// and CRLF edges and can cover more than the match). `state` is updated to
/// the **resulting** text with the active match advanced to the first match
/// starting at or after the end of the inserted replacement, wrapping only to
/// a match that does not overlap the inserted text (so a replacement
/// containing the query is never immediately re-matched).
///
/// Returns `None` when no match is active, the active range is not valid in
/// `text`, or `text` does not start with a match there; the state is then
/// unchanged.
pub fn replace_one(
    state: &mut FindState,
    text: &str,
    replacement: &str,
    cap: usize,
) -> Option<Replacement> {
    let range = state.active_range()?;
    let matched = text.get(range.clone())?;
    // Cheap necessary condition: the range must start with a match of the
    // query. A stale or unrelated caller text usually fails here. The range
    // end cannot be fully verified from the slice alone; debug builds check the
    // full match list of the prefix.
    let starts_with_match = find_matches(matched, &state.query, 1)
        .first()
        .is_some_and(|m| m.start == 0);
    if !starts_with_match {
        return None;
    }
    debug_assert!(
        {
            let prefix = &text[..range.end];
            let probe = FindState::new(
                state.query.clone(),
                prefix,
                state.matches.len().saturating_add(1),
            );
            probe.matches.position(range.clone()).is_some()
        },
        "replace_one: {range:?} is not a match of {:?} in the given text",
        state.query
    );
    let offset = range.start + replacement.len();
    let mut replaced = String::with_capacity(text.len() - range.len() + replacement.len());
    replaced.push_str(&text[..range.start]);
    replaced.push_str(replacement);
    replaced.push_str(&text[range.end..]);
    let (matches, truncated) = search(&replaced, &state.query, cap);
    state.matches = matches;
    state.truncated = truncated;
    state.active = None;
    state.next_from_avoiding(offset, range.start..offset);
    Some(Replacement {
        range,
        text: replacement.to_string(),
    })
}

/// Replace the active match of `state` in a rope snapshot, without copying
/// the document.
///
/// Semantics and the returned [`Replacement`] are identical to [`replace_one`]
/// over the flattened text. The match is validated against the snapshot's byte
/// range, and the post-replacement match list is recomputed over a
/// copy-on-write rope with only the matched range substituted.
pub fn replace_one_in_buffer(
    state: &mut FindState,
    haystack: &TextBuffer,
    replacement: &str,
    cap: usize,
) -> Option<Replacement> {
    let range = state.active_range()?;
    let matched = haystack.slice_bytes(range.clone())?;
    let starts_with_match = find_matches(&matched, &state.query, 1)
        .first()
        .is_some_and(|m| m.start == 0);
    if !starts_with_match {
        return None;
    }
    debug_assert!(
        {
            let prefix = haystack
                .replace_byte_range_copy(range.end..haystack.len_bytes(), "")
                .expect("active match end is on a char boundary within bounds");
            let probe = find_matches_in_buffer(
                &prefix,
                &state.query,
                state.matches.len().saturating_add(1),
            );
            probe.contains(&range)
        },
        "replace_one_in_buffer: {range:?} is not a match of {:?} in the given text",
        state.query
    );
    let replaced = haystack.replace_byte_range_copy(range.clone(), replacement)?;
    let offset = range.start + replacement.len();
    let (matches, truncated) = search_buffer(&replaced, &state.query, cap);
    state.matches = matches;
    state.truncated = truncated;
    state.active = None;
    state.next_from_avoiding(offset, range.start..offset);
    Some(Replacement {
        range,
        text: replacement.to_string(),
    })
}

/// Search with a truncation signal: one extra match is requested to tell a
/// list that exactly hit the cap from one that was cut.
fn search(haystack: &str, query: &FindQuery, cap: usize) -> (Matches, bool) {
    if query.diacritic_insensitive && !query.case_sensitive {
        return document::scan(std::iter::once(haystack), query, cap, || false).unwrap();
    }
    if cap == usize::MAX {
        return (find_matches(haystack, query, cap).into(), false);
    }
    let mut matches = find_matches(haystack, query, cap + 1);
    let truncated = matches.len() > cap;
    matches.truncate(cap);
    (matches.into(), truncated)
}

/// [`search`] over a rope snapshot, streaming its chunks.
fn search_buffer(haystack: &TextBuffer, query: &FindQuery, cap: usize) -> (Matches, bool) {
    if query.diacritic_insensitive && !query.case_sensitive {
        return document::scan(haystack.chunks(), query, cap, || false).unwrap();
    }
    if cap == usize::MAX {
        return (find_matches_in_buffer(haystack, query, cap).into(), false);
    }
    let mut matches = find_matches_in_buffer(haystack, query, cap + 1);
    let truncated = matches.len() > cap;
    matches.truncate(cap);
    (matches.into(), truncated)
}

/// Every occurrence of `query` in a rope snapshot, without flattening it.
fn find_matches_in_buffer(
    haystack: &TextBuffer,
    query: &FindQuery,
    cap: usize,
) -> Vec<Range<usize>> {
    if cap == 0 || query.text.is_empty() {
        return Vec::new();
    }
    if query.diacritic_insensitive && !query.case_sensitive {
        let (matches, _) = document::scan(haystack.chunks(), query, cap, || false).unwrap();
        return matches.iter_from(0).collect();
    }
    if query.case_sensitive {
        return case_sensitive_chunk_matches(haystack.chunks(), &query.text, cap);
    }
    if query.text.is_ascii() {
        if let Some(matches) =
            ascii_case_insensitive_chunk_matches(haystack.chunks(), &query.text, cap)
        {
            return matches;
        }
    }
    let needle: Vec<char> = query.text.chars().map(fold).collect();
    kmp_case_insensitive_chunk_matches(haystack.chunks(), &needle, cap)
}

/// Byte-level KMP failure table for exact/ASCII-folded streaming searches.
fn byte_kmp_failure(needle: &[u8]) -> Vec<usize> {
    let mut failure = vec![0; needle.len()];
    let mut prefix = 0;
    for index in 1..needle.len() {
        while prefix > 0 && needle[index] != needle[prefix] {
            prefix = failure[prefix - 1];
        }
        if needle[index] == needle[prefix] {
            prefix += 1;
        }
        failure[index] = prefix;
    }
    failure
}

/// Exact byte match streaming over chunks; UTF-8 needles only match on char
/// boundaries, so byte ranges are source ranges.
fn case_sensitive_chunk_matches<'a>(
    chunks: impl Iterator<Item = &'a str>,
    needle: &str,
    cap: usize,
) -> Vec<Range<usize>> {
    let needle = needle.as_bytes();
    if needle.is_empty() || cap == 0 {
        return Vec::new();
    }
    let failure = byte_kmp_failure(needle);
    let mut matches = Vec::new();
    let mut matched = 0;
    let mut base = 0;
    'outer: for chunk in chunks {
        for (index, &byte) in chunk.as_bytes().iter().enumerate() {
            while matched > 0 && needle[matched] != byte {
                matched = failure[matched - 1];
            }
            if needle[matched] == byte {
                matched += 1;
            }
            if matched == needle.len() {
                let end = base + index + 1;
                matches.push(end - needle.len()..end);
                if matches.len() >= cap {
                    break 'outer;
                }
                matched = 0;
            }
        }
        base += chunk.len();
    }
    matches
}

/// ASCII case-insensitive byte streaming over chunks; returns `None` if the
/// haystack has a non-ASCII byte so the caller falls back to Unicode folding.
fn ascii_case_insensitive_chunk_matches<'a>(
    chunks: impl Iterator<Item = &'a str>,
    needle: &str,
    cap: usize,
) -> Option<Vec<Range<usize>>> {
    let needle: Vec<u8> = needle
        .bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .collect();
    if needle.is_empty() || cap == 0 {
        return Some(Vec::new());
    }
    let failure = byte_kmp_failure(&needle);
    let mut matches = Vec::new();
    let mut matched = 0;
    let mut base = 0;
    'outer: for chunk in chunks {
        for (index, &byte) in chunk.as_bytes().iter().enumerate() {
            if !byte.is_ascii() {
                return None;
            }
            let folded = byte.to_ascii_lowercase();
            while matched > 0 && needle[matched] != folded {
                matched = failure[matched - 1];
            }
            if needle[matched] == folded {
                matched += 1;
            }
            if matched == needle.len() {
                let end = base + index + 1;
                matches.push(end - needle.len()..end);
                if matches.len() >= cap {
                    break 'outer;
                }
                matched = 0;
            }
        }
        base += chunk.len();
    }
    Some(matches)
}

/// Case-insensitive KMP folding chars while streaming chunks.
fn kmp_case_insensitive_chunk_matches<'a>(
    chunks: impl Iterator<Item = &'a str>,
    needle: &[char],
    cap: usize,
) -> Vec<Range<usize>> {
    if needle.is_empty() || cap == 0 {
        return Vec::new();
    }
    let failure = kmp_failure(needle);
    let mut matches = Vec::new();
    let mut matched = 0;
    let mut window: VecDeque<usize> = VecDeque::with_capacity(needle.len());
    let mut base = 0;
    'outer: for chunk in chunks {
        for (offset, ch) in chunk.char_indices() {
            let global = base + offset;
            window.push_back(global);
            if window.len() > needle.len() {
                window.pop_front();
            }
            let folded = fold(ch);
            while matched > 0 && needle[matched] != folded {
                matched = failure[matched - 1];
            }
            if needle[matched] == folded {
                matched += 1;
            }
            if matched == needle.len() {
                let start = window.front().copied().unwrap_or(global);
                matches.push(start..global + ch.len_utf8());
                if matches.len() >= cap {
                    break 'outer;
                }
                matched = 0;
                window.clear();
            }
        }
        base += chunk.len();
    }
    matches
}
