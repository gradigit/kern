//! The generic list overlay: items, a filter query, the ranked visible order,
//! the selection and accept/cancel.
//!
//! [`ListOverlay`] is the reusable headless part of every picker (quick open,
//! the outline and the command palette): it owns no geometry and draws
//! nothing, it only decides *which* items are visible, in what order, and which
//! one is selected. The app turns it into an `OverlayPaint` for the painter.
//!
//! # Filter policy
//!
//! A query matches an item when it is a **case-insensitive subsequence** of the
//! item's haystack - its label followed by its detail (`"label detail"`), so
//! typing part of a directory matches too. Matching is per character over the
//! Unicode lowercase of both sides. That is lowercase, not full case folding or
//! normalization, so a few equivalent spellings do not match: `Σ` lowers to
//! `σ` while a word-final sigma stays `ς`, `café` (NFC) does not match
//! `cafe` + combining acute (NFD), and `İ` lowers to `i` plus a combining dot.
//! Separators are interchangeable: a `/` or `\` in the query matches either in
//! the haystack, and vice versa, so a path can be typed with either.
//!
//! Matching items are ranked by, in order:
//!
//! 1. an exact (case-insensitive) match of the item's detail: typing the
//!    shortcut chord a row shows (`ctrl+s`) selects the row whose detail is
//!    exactly that chord before rows that merely contain the same characters
//!    scattered over their label and detail;
//! 2. the character index of the first matched character in the haystack (an
//!    early match - a file name over its directory - comes first);
//! 3. the label's character length (shorter names first);
//! 4. the label (Unicode order);
//! 5. the id (the final tie-break, so the order is total and deterministic -
//!    a caller whose ids are decimal offsets must zero-pad them, as the
//!    outline does, or `"16"` sorts before `"8"`).
//!
//! An **empty query shows every item in input order** (the caller's order - for
//! quick open, most recent first - is not re-sorted). A query with no matches
//! leaves an empty list.
//!
//! Fold the needle once, then stream ASCII names and details without
//! building a combined string or a character array per result. Unicode
//! names retain the contextual case conversion of `str::to_lowercase`.
//!
//! # Selection policy
//!
//! The selection is an index into the *filtered* order, not into the items:
//! moving down means "the next visible row". After a query change the selected
//! item stays selected when it still matches (identified by its id) and the
//! best match is selected otherwise, so typing narrows around the current
//! target instead of jumping away from it. The selection is always clamped to
//! the filtered rows: with no matches there is no selection and moving does
//! nothing.
//!
//! [`ListOverlay::move_by`] **wraps** at both ends (Down on the last row is the
//! first, Up on the first is the last); [`ListOverlay::move_page`] is the
//! viewport step: it **clamps** at the ends and does nothing when the whole
//! list already fits one page. [`ListOverlay::move_clamped`] (the wheel) and
//! [`ListOverlay::select`] (a mouse row) are clamped direct positioning.

use std::sync::Arc;

/// One row of a list overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    /// Stable identity: what dedupes and what keeps the selection across a
    /// query change. Callers keep it unique (quick open uses the path).
    pub id: String,
    /// The primary text, drawn left-aligned and matched first.
    pub label: String,
    /// Secondary text (a directory, a kind), drawn right-aligned and matched
    /// after the label.
    pub detail: Option<String>,
}

impl ListItem {
    /// An item with a label and no detail.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            detail: None,
        }
    }

    /// This item with a detail line.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// The text the filter matches against: the label, then the detail.
    pub fn haystack(&self) -> String {
        match &self.detail {
            Some(detail) => format!("{} {detail}", self.label),
            None => self.label.clone(),
        }
    }
}

/// The list overlay's headless state.
///
/// `filtered` holds indices into `items` in ranked order; `selected` is a
/// position in `filtered`. The `open` flag is the overlay's own lifecycle -
/// [`accept`](Self::accept) and [`cancel`](Self::cancel) close it - so the app
/// can keep one value and ask [`is_open`](Self::is_open) instead of juggling an
/// `Option` and a state machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListOverlay {
    // A published accessibility snapshot borrows the immutable order.
    // Moving the selection should never copy thousands of heading labels.
    items: Arc<Vec<ListItem>>,
    query: Arc<String>,
    filtered: Arc<Vec<usize>>,
    selected: usize,
    open: bool,
}

impl ListOverlay {
    /// An open overlay over `items` with an empty query (everything visible,
    /// in input order, first row selected).
    pub fn new(items: Vec<ListItem>) -> Self {
        let mut overlay = Self::default();
        overlay.open_with(items);
        overlay
    }

    /// Replace the items, clear the query and open the overlay.
    pub fn open_with(&mut self, items: Vec<ListItem>) {
        self.items = Arc::new(items);
        self.query = Arc::default();
        self.open = true;
        // Nothing survives from the previous session: `filtered` indexes the
        // old items, so keeping the selected id would read a stale row and
        // reopen on the wrong item (F-AR-001).
        self.apply_filter(None);
    }

    /// Whether the overlay is shown and owns the keyboard.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Every item, in input order.
    pub fn items(&self) -> &[ListItem] {
        &self.items
    }

    #[cfg(any(test, all(windows, feature = "uia")))]
    pub(crate) fn same_items(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.items, &other.items)
    }

    /// The current query, as typed.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Indices into [`items`](Self::items) that match the query, ranked.
    pub fn filtered(&self) -> &[usize] {
        &self.filtered
    }

    /// The number of matching rows.
    pub fn len(&self) -> usize {
        self.filtered.len()
    }

    /// Whether no row matches.
    pub fn is_empty(&self) -> bool {
        self.filtered.is_empty()
    }

    /// The selected position in [`filtered`](Self::filtered), if any row
    /// matches.
    pub fn selected(&self) -> Option<usize> {
        if self.filtered.is_empty() {
            None
        } else {
            Some(self.selected)
        }
    }

    /// The selected item, if any.
    pub fn selected_item(&self) -> Option<&ListItem> {
        self.filtered
            .get(self.selected)
            .map(|index| &self.items[*index])
    }

    /// Replace the items, keeping the query and (by id) the selected item.
    ///
    /// For dynamic pickers (headings or commands rebuilt while the list is
    /// open): the user's query survives and the target stays selected when it
    /// is still in the list.
    pub fn set_items(&mut self, items: Vec<ListItem>) {
        let keep = self.selected_item().map(|item| item.id.clone());
        self.items = Arc::new(items);
        self.apply_filter(keep);
    }

    /// Replace the query and re-rank. The previously selected item stays
    /// selected when it still matches.
    pub fn set_query(&mut self, query: impl Into<String>) {
        // The query is one line: control characters (a pasted newline, a tab)
        // are dropped here so every path - keys, text, the dedicated event -
        // agrees. A host with a real text field keeps its own filtering.
        let mut query = query.into();
        query.retain(|ch| !ch.is_control());
        if *self.query == query {
            return;
        }
        self.query = Arc::new(query);
        self.refilter();
    }

    /// Append one character to the query.
    pub fn push_query(&mut self, ch: char) {
        if !ch.is_control() {
            Arc::make_mut(&mut self.query).push(ch);
            self.refilter();
        }
    }

    /// One input method result can contain many characters. Re-rank once so
    /// a partial prefix never changes the selection during the commit.
    pub(crate) fn append_query(&mut self, text: &str) {
        let query = Arc::make_mut(&mut self.query);
        let old_len = query.len();
        query.extend(text.chars().filter(|c| !c.is_control()));
        if query.len() != old_len {
            self.refilter();
        }
    }

    /// Remove one visible character, including combining marks and joined emoji.
    pub fn pop_query(&mut self) {
        let last = kern_core::buffer::grapheme_starts(&self.query).next_back();
        if let Some(start) = last {
            Arc::make_mut(&mut self.query).truncate(start);
            self.refilter();
        }
    }

    /// Remove the last word of the query (trailing whitespace first, then the
    /// word before it) - Ctrl+Backspace.
    pub fn pop_query_word(&mut self) {
        let query = Arc::make_mut(&mut self.query);
        while query.chars().last().is_some_and(char::is_whitespace) {
            query.pop();
        }
        while query.chars().last().is_some_and(|ch| !ch.is_whitespace()) {
            query.pop();
        }
        self.refilter();
    }

    /// Move the selection `delta` rows, wrapping at both ends. No-op when
    /// nothing matches.
    pub fn move_by(&mut self, delta: i32) {
        self.move_by_i64(i64::from(delta));
    }

    /// Move the selection `delta` rows, **clamping** at both ends instead of
    /// wrapping: the wheel gesture, where running off the end must stop rather
    /// than jump to the other end of the list.
    ///
    /// Returns whether the selection moved. No-op (and `false`) when nothing
    /// matches or the selection is already at the end it would move toward.
    pub fn move_clamped(&mut self, delta: i32) -> bool {
        if self.filtered.is_empty() || delta == 0 {
            return false;
        }
        let last = (self.filtered.len() - 1) as i64;
        let next = (self.selected as i64)
            .saturating_add(i64::from(delta))
            .clamp(0, last) as usize;
        let moved = next != self.selected;
        self.selected = next;
        moved
    }

    /// Select the row at `position` in the filtered order, clamped to the
    /// last row (a mouse hit test resolves a position, the list may have
    /// shrunk since).
    ///
    /// Returns whether the selection changed. No-op (and `false`) when
    /// nothing matches.
    pub fn select(&mut self, position: usize) -> bool {
        if self.filtered.is_empty() {
            return false;
        }
        let position = position.min(self.filtered.len() - 1);
        let changed = position != self.selected;
        self.selected = position;
        changed
    }

    /// Move the selection `pages` whole pages of `page_rows` rows.
    ///
    /// Unlike [`move_by`](Self::move_by), which wraps, a page step is
    /// **clamped**: PageDown stops at the last row and PageUp at the first, and
    /// a list that already fits one page does not move at all. A page is a
    /// viewport step - wrapping from the end to the start (or moving by a
    /// remainder when the list is shorter than a page) is disorienting.
    pub fn move_page(&mut self, pages: i32, page_rows: usize) {
        if self.filtered.is_empty() || pages == 0 || page_rows == 0 {
            return;
        }
        let len = self.filtered.len();
        if len <= page_rows {
            // Everything is visible: there is no page to go to.
            return;
        }
        let step = (pages.unsigned_abs() as usize).saturating_mul(page_rows);
        self.selected = if pages > 0 {
            self.selected.saturating_add(step).min(len - 1)
        } else {
            self.selected.saturating_sub(step)
        };
    }

    fn move_by_i64(&mut self, delta: i64) {
        if self.filtered.is_empty() {
            return;
        }
        let len = self.filtered.len() as i64;
        // Saturating: callers can pass an exhausted delta (`i32::MAX` pages of
        // `usize::MAX` rows); the sum must stay total instead of panicking in
        // a debug build.
        self.selected = (self.selected as i64).saturating_add(delta).rem_euclid(len) as usize;
    }

    /// Select the first row.
    pub fn select_first(&mut self) {
        self.selected = 0;
    }

    /// Select the last row.
    pub fn select_last(&mut self) {
        self.selected = self.filtered.len().saturating_sub(1);
    }

    /// Accept the selected item: close the overlay and return the item.
    ///
    /// `None` (and still open) when nothing matches: Enter on an empty list
    /// does nothing. A closed overlay accepts nothing.
    pub fn accept(&mut self) -> Option<ListItem> {
        if !self.open {
            return None;
        }
        let item = self.selected_item()?.clone();
        self.open = false;
        Some(item)
    }

    /// Cancel: close the overlay. Returns whether it was open.
    pub fn cancel(&mut self) -> bool {
        std::mem::replace(&mut self.open, false)
    }

    /// Recompute the ranked filtered list and keep the selection in bounds.
    fn refilter(&mut self) {
        let keep = self.selected_item().map(|item| item.id.clone());
        self.apply_filter(keep);
    }

    /// Recompute the ranked list; `keep` is the id that stays selected when it
    /// survives the new ranking.
    fn apply_filter(&mut self, keep: Option<String>) {
        self.filtered = Arc::new(filter(&self.items, &self.query));
        self.selected = keep
            .and_then(|id| {
                self.filtered
                    .iter()
                    .position(|index| self.items[*index].id == id)
            })
            .unwrap_or(0);
        if self.filtered.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.filtered.len() - 1);
        }
    }
}

/// The ranked indices of the items matching `query` (see the module docs for
/// the policy).
pub fn filter(items: &[ListItem], query: &str) -> Vec<usize> {
    if query.is_empty() {
        return (0..items.len()).collect();
    }
    let folded = query.to_lowercase();
    let needle: Vec<_> = folded.chars().collect();
    let mut matches: Vec<_> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let detail = item.detail.as_deref();
            let ascii = item.label.is_ascii() && detail.is_none_or(str::is_ascii);
            let start = if ascii {
                let bytes = item
                    .label
                    .bytes()
                    .chain(detail.map(|_| b' '))
                    .chain(detail.unwrap_or_default().bytes());
                subsequence(&needle, bytes.map(|b| char::from(b.to_ascii_lowercase())))?
            } else {
                let text = item.haystack().to_lowercase();
                subsequence(&needle, text.chars())?
            };
            let exact = detail.is_some_and(|s| {
                if ascii {
                    s.eq_ignore_ascii_case(&folded)
                } else {
                    s.to_lowercase() == folded
                }
            });
            let length = if ascii {
                item.label.len()
            } else {
                item.label.chars().count()
            };
            Some((index, !exact, start, length))
        })
        .collect();
    // Preserve the input order for duplicate ids as well as duplicate
    // labels, without allocating a second sort buffer.
    matches.sort_unstable_by(|a, b| {
        (a.1, a.2, a.3)
            .cmp(&(b.1, b.2, b.3))
            .then_with(|| items[a.0].label.cmp(&items[b.0].label))
            .then_with(|| items[a.0].id.cmp(&items[b.0].id))
            .then_with(|| a.0.cmp(&b.0))
    });
    matches.into_iter().map(|row| row.0).collect()
}

/// Whether `query` is a case-insensitive subsequence of `haystack`, and the
/// character index of its first matched character.
pub fn subsequence_match(query: &str, haystack: &str) -> Option<usize> {
    let query: Vec<_> = query.to_lowercase().chars().collect();
    subsequence(&query, haystack.to_lowercase().chars())
}

fn subsequence(query: &[char], chars: impl Iterator<Item = char>) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let (mut wanted, mut first) = (0, 0);
    for (index, ch) in chars.enumerate() {
        if chars_match(query[wanted], ch) {
            if wanted == 0 {
                first = index;
            }
            wanted += 1;
            if wanted == query.len() {
                return Some(first);
            }
        }
    }
    None
}

/// Whether a query character matches a haystack character: equal, or both a
/// path separator.
fn chars_match(query: char, haystack: char) -> bool {
    query == haystack || (matches!(query, '/' | '\\') && matches!(haystack, '/' | '\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_lists_share_rows_and_preserve_the_filter_at_capture_time() {
        let mut list = ListOverlay::new(vec![
            ListItem::new("1", "Alpha"),
            ListItem::new("2", "άλλος"),
            ListItem::new("3", "Another"),
        ]);
        let original = list.clone();
        list.select(2);
        assert!(list.same_items(&original));
        assert!(Arc::ptr_eq(&original.filtered, &list.filtered));
        assert_eq!(original.selected(), Some(0));
        list.set_query("a");
        let narrowed = list.clone();
        list.push_query('l');
        assert_eq!(narrowed.query(), "a");
        assert_eq!(narrowed.len(), 2);
        assert_eq!(list.len(), 1);
        assert_eq!(original.len(), 3);
        assert!(list.same_items(&original));
        list.cancel();
        list.open_with(original.items().to_owned());
        assert!(!list.same_items(&original));
    }
    use kern_core::rng::SplitMix64;

    fn items(labels: &[&str]) -> Vec<ListItem> {
        labels
            .iter()
            .map(|label| ListItem::new(*label, *label))
            .collect()
    }

    fn labels(overlay: &ListOverlay) -> Vec<&str> {
        overlay
            .filtered()
            .iter()
            .map(|index| overlay.items()[*index].label.as_str())
            .collect()
    }

    #[test]
    fn empty_query_shows_everything_in_input_order() {
        let overlay = ListOverlay::new(items(&["zeta", "alpha", "mid"]));
        assert!(overlay.is_open());
        assert_eq!(overlay.query(), "");
        assert_eq!(labels(&overlay), ["zeta", "alpha", "mid"]);
        assert_eq!(overlay.selected(), Some(0));
        assert_eq!(overlay.selected_item().unwrap().label, "zeta");
    }

    #[test]
    fn matching_is_a_case_insensitive_subsequence() {
        assert_eq!(subsequence_match("", "anything"), Some(0));
        assert_eq!(subsequence_match("abc", "a-b-c"), Some(0));
        assert_eq!(subsequence_match("ABC", "xxabc"), Some(2));
        // Not a substring match: the letters may be far apart.
        assert_eq!(subsequence_match("kt", "Kern Toolkit"), Some(0));
        // Out of order is no match, and a repeated letter needs two.
        assert_eq!(subsequence_match("ba", "ab"), None);
        assert_eq!(subsequence_match("aa", "a"), None);
        // Unicode lowercase, not full folding.
        assert_eq!(subsequence_match("É", "café"), Some(3));
        assert_eq!(subsequence_match("世界", "hello 世界"), Some(6));
        // The documented gaps: a final sigma is not a capital sigma, and NFC
        // does not match NFD (no normalization).
        assert_eq!(subsequence_match("Σ", "ΟΣ"), None);
        assert_eq!(subsequence_match("café", "cafe\u{301}"), None);
        // Separators are interchangeable in both directions.
        assert_eq!(subsequence_match("a/b", r"a\b"), Some(0));
        assert_eq!(subsequence_match(r"a\b", "a/b"), Some(0));
        assert_eq!(subsequence_match("a||b", "a/b"), None);
    }

    #[test]
    fn ranking_is_match_start_then_label_length_then_label_then_id() {
        // Same match start: the shorter label wins.
        let list = items(&["abcd", "ab", "abc"]);
        assert_eq!(filter(&list, "ab"), [1, 2, 0]);
        // A later match start loses even with a shorter label.
        let list = items(&["xxab", "ab"]);
        assert_eq!(filter(&list, "ab"), [1, 0]);
        // Equal label: the id decides, deterministically.
        let list = vec![ListItem::new("z", "same"), ListItem::new("a", "same")];
        assert_eq!(filter(&list, "same"), [1, 0]);
        // The detail matches after the label, so a label match ranks first.
        let list = vec![
            ListItem::new("dir", "readme.md").with_detail("C:/docs"),
            ListItem::new("src", "docs.md"),
        ];
        assert_eq!(filter(&list, "docs"), [1, 0]);
        // A query that only exists in the detail still matches the item.
        assert_eq!(filter(&list[..1], "c:/docs"), [0]);
    }

    #[test]
    fn an_exact_detail_match_outranks_a_scattered_one() {
        // Typing the chord a row shows selects that row: the detail is
        // secondary text, but an exact detail match is the user naming it -
        // even when its row is long and another row matches earlier.
        let list = vec![
            ListItem::new("outline", "Outline").with_detail("Ctrl+Shift+O"),
            ListItem::new("save-as", "Save as").with_detail("Ctrl+Shift+S"),
            ListItem::new("save", "A very long label for a save command").with_detail("Ctrl+S"),
        ];
        assert_eq!(filter(&list, "ctrl+s"), [2, 0, 1]);
        // Case-insensitive, like the match itself.
        assert_eq!(filter(&list, "CTRL+S"), [2, 0, 1]);
        // A partial chord has no exact match: the old keys decide.
        assert_eq!(filter(&list, "ctrl+"), [0, 1, 2]);
    }

    #[test]
    fn no_matches_leave_an_empty_selection() {
        let mut overlay = ListOverlay::new(items(&["alpha", "beta"]));
        overlay.set_query("zzz");
        assert!(overlay.is_empty());
        assert_eq!(overlay.len(), 0);
        assert_eq!(overlay.selected(), None);
        assert_eq!(overlay.selected_item(), None);
        // Moving and accepting do nothing; the overlay stays open.
        overlay.move_by(3);
        overlay.move_page(1, 7);
        assert_eq!(overlay.accept(), None);
        assert!(overlay.is_open());
        // A query that matches again restores the rows.
        overlay.set_query("al");
        assert_eq!(labels(&overlay), ["alpha"]);
        assert_eq!(overlay.selected(), Some(0));
    }

    #[test]
    fn the_selected_item_survives_a_still_matching_query() {
        let mut overlay = ListOverlay::new(items(&["alpha", "beta", "gamma"]));
        overlay.move_by(1);
        assert_eq!(overlay.selected_item().unwrap().label, "beta");
        // beta still matches "a" (ranked first or not): it stays selected.
        overlay.set_query("a");
        assert_eq!(overlay.selected_item().unwrap().label, "beta");
        // A query beta does not match clamps the selection to the best row.
        overlay.set_query("g");
        assert_eq!(labels(&overlay), ["gamma"]);
        assert_eq!(overlay.selected_item().unwrap().label, "gamma");
        // Clearing keeps gamma, now at its input-order position.
        overlay.set_query("");
        assert_eq!(overlay.selected_item().unwrap().label, "gamma");
    }

    #[test]
    fn selection_clamps_when_rows_shrink() {
        let list = vec![
            ListItem::new("a", "a"),
            ListItem::new("b", "b"),
            ListItem::new("c", "c"),
        ];
        let mut overlay = ListOverlay::new(list);
        overlay.select_last();
        assert_eq!(overlay.selected(), Some(2));
        // Every row still matches, so the selection is kept.
        overlay.set_query("c");
        assert_eq!(overlay.selected(), Some(0));
        // Nothing matches: the index is reset, not left dangling.
        overlay.set_query("zzz");
        assert_eq!(overlay.selected(), None);
        overlay.set_query("");
        assert_eq!(overlay.selected(), Some(0));
    }

    #[test]
    fn movement_wraps_and_pages() {
        let mut overlay = ListOverlay::new(items(&["a", "b", "c", "d", "e"]));
        overlay.move_by(-1);
        assert_eq!(overlay.selected_item().unwrap().label, "e", "Up wraps");
        overlay.move_by(1);
        assert_eq!(overlay.selected_item().unwrap().label, "a", "Down wraps");
        // A page is a clamped viewport step, not a wrap.
        overlay.move_page(1, 2);
        assert_eq!(overlay.selected_item().unwrap().label, "c");
        overlay.move_page(2, 2);
        assert_eq!(
            overlay.selected_item().unwrap().label,
            "e",
            "clamped at the end"
        );
        overlay.move_page(-1, 2);
        assert_eq!(overlay.selected_item().unwrap().label, "c");
        // Huge deltas stay in range.
        overlay.move_by(i32::MAX);
        assert!(overlay.selected().unwrap() < overlay.len());
        overlay.select_first();
        assert_eq!(overlay.selected(), Some(0));
        overlay.select_last();
        assert_eq!(overlay.selected(), Some(4));
        // A zero page is no movement.
        let before = overlay.selected();
        overlay.move_page(0, 10);
        assert_eq!(overlay.selected(), before);
    }

    #[test]
    fn clamped_movement_stops_at_the_ends() {
        // The wheel gesture: never wraps, always stays in range.
        let mut overlay = ListOverlay::new(items(&["a", "b", "c"]));
        assert!(!overlay.move_clamped(-1), "already at the first row");
        assert_eq!(overlay.selected(), Some(0));
        assert!(overlay.move_clamped(2));
        assert_eq!(overlay.selected(), Some(2));
        assert!(!overlay.move_clamped(1), "clamped at the last row");
        assert_eq!(overlay.selected(), Some(2));
        assert!(overlay.move_clamped(-3));
        assert_eq!(overlay.selected(), Some(0));
        // Huge deltas saturate instead of overflowing.
        assert!(overlay.move_clamped(i32::MAX));
        assert_eq!(overlay.selected(), Some(2));
        assert!(overlay.move_clamped(i32::MIN));
        assert_eq!(overlay.selected(), Some(0));
        // No matches: nothing to move.
        overlay.set_query("zzz");
        assert!(!overlay.move_clamped(1));
        assert_eq!(overlay.selected(), None);
    }

    #[test]
    fn select_clamps_to_the_rows() {
        let mut overlay = ListOverlay::new(items(&["a", "b", "c"]));
        assert!(!overlay.select(0), "already selected");
        assert!(overlay.select(2));
        assert_eq!(overlay.selected_item().unwrap().label, "c");
        assert!(!overlay.select(99), "clamped to the last row");
        assert_eq!(overlay.selected(), Some(2));
        // A filter re-ranks: the position is in the filtered order. `a` is
        // already selected (the selection survives by id), so selecting its
        // position changes nothing.
        overlay.set_query("a");
        assert_eq!(overlay.filtered(), [0]);
        assert!(!overlay.select(0));
        assert_eq!(overlay.selected_item().unwrap().label, "a");
        // No matches: nothing to select.
        overlay.set_query("zzz");
        assert!(!overlay.select(0));
        assert_eq!(overlay.selected(), None);
    }

    #[test]
    fn page_movement_does_not_move_a_one_page_list() {
        // F-AR-008: a full page over a short list used to wrap by a remainder.
        let mut overlay = ListOverlay::new(items(&["a", "b", "c"]));
        overlay.move_page(1, 10);
        assert_eq!(overlay.selected(), Some(0));
        overlay.move_page(-1, 10);
        assert_eq!(overlay.selected(), Some(0));
        // Exactly one page also has nowhere to go.
        overlay.move_page(1, 3);
        assert_eq!(overlay.selected(), Some(0));
        // One row more than a page starts moving, clamped at the end.
        let mut overlay = ListOverlay::new(items(&["a", "b", "c", "d"]));
        overlay.move_page(1, 3);
        assert_eq!(overlay.selected(), Some(3));
        overlay.move_page(1, 3);
        assert_eq!(overlay.selected(), Some(3));
    }

    #[test]
    fn saturated_movement_stays_total() {
        // F-AR-004: `selected + delta` overflowed i64 in debug builds.
        let mut overlay = ListOverlay::new(items(&["a", "b", "c"]));
        overlay.move_by(1);
        overlay.move_by_i64(i64::MAX);
        assert!(overlay.selected().unwrap() < overlay.len());
        overlay.move_by_i64(i64::MIN);
        assert!(overlay.selected().unwrap() < overlay.len());
        overlay.move_page(i32::MAX, usize::MAX);
        assert!(overlay.selected().unwrap() < overlay.len());
        overlay.move_page(i32::MIN, usize::MAX);
        assert!(overlay.selected().unwrap() < overlay.len());
    }

    #[test]
    fn the_query_is_one_line() {
        // F-AR-006: every path into the query drops control characters.
        let mut overlay = ListOverlay::new(items(&["ab"]));
        overlay.set_query("a\nb\tc\r");
        assert_eq!(overlay.query(), "abc");
        overlay.push_query('\n');
        assert_eq!(overlay.query(), "abc");
    }

    #[test]
    fn accept_returns_the_selected_item_and_closes() {
        let mut overlay = ListOverlay::new(items(&["alpha", "beta"]));
        overlay.move_by(1);
        assert_eq!(overlay.accept().unwrap().label, "beta");
        assert!(!overlay.is_open());
        // Accepting a closed overlay does nothing.
        assert_eq!(overlay.accept(), None);
        // Cancel closes and reports it once.
        let mut overlay = ListOverlay::new(items(&["alpha"]));
        assert!(overlay.cancel());
        assert!(!overlay.is_open());
        assert!(!overlay.cancel());
        // Reopening resets the query and the selection.
        overlay.set_query("zzz");
        overlay.open_with(items(&["one", "two"]));
        assert!(overlay.is_open());
        assert_eq!(overlay.query(), "");
        assert_eq!(overlay.selected(), Some(0));
    }

    #[test]
    fn reopening_starts_at_the_first_row_not_a_stale_one() {
        // F-AR-001: a non-empty filter leaves `filtered` holding item indices;
        // reopening must not reuse them as a selection in the new list.
        let list: Vec<ListItem> = (0..10)
            .map(|index| ListItem::new(format!("id-{index}"), format!("file-{index:02}.md")))
            .collect();
        let mut overlay = ListOverlay::new(list.clone());
        overlay.set_query("file-09");
        assert_eq!(overlay.filtered(), [9]);
        assert_eq!(overlay.selected_item().unwrap().id, "id-9");
        assert!(overlay.cancel());
        overlay.open_with(list);
        assert_eq!(overlay.query(), "");
        assert_eq!(overlay.selected(), Some(0));
        assert_eq!(overlay.selected_item().unwrap().id, "id-0");
    }

    #[test]
    fn set_items_keeps_the_query_and_the_selected_item() {
        // F-TR-006: a dynamic picker refreshes its rows under the user.
        let mut overlay = ListOverlay::new(items(&["alpha", "beta", "gamma"]));
        overlay.set_query("a");
        overlay.move_by(1);
        let selected = overlay.selected_item().unwrap().id.clone();
        overlay.set_items(items(&["beta.md", "gamma", "alpha.md"]));
        assert_eq!(overlay.query(), "a");
        assert_eq!(overlay.selected_item().unwrap().id, selected);
        // Items that vanish from the new list clamp the selection.
        overlay.set_items(items(&["zzz"]));
        assert_eq!(overlay.len(), 0);
        assert_eq!(overlay.selected(), None);
        assert_eq!(overlay.query(), "a");
    }

    #[test]
    fn query_editing_pops_chars_and_words() {
        let mut overlay = ListOverlay::new(items(&["alpha beta", "gamma"]));
        for ch in "alpha be".chars() {
            overlay.push_query(ch);
        }
        assert_eq!(overlay.query(), "alpha be");
        overlay.pop_query();
        assert_eq!(overlay.query(), "alpha b");
        overlay.pop_query_word();
        assert_eq!(overlay.query(), "alpha ");
        overlay.pop_query_word();
        assert_eq!(overlay.query(), "");
        // Popping an empty query stays empty.
        overlay.pop_query();
        overlay.pop_query_word();
        assert_eq!(overlay.query(), "");
        assert_eq!(overlay.len(), 2);
    }

    /// The query alphabet of the randomized test: matchable, non-matchable,
    /// a separator and a space.
    const QUERY_CHARS: [char; 8] = ['a', 'b', '/', '\\', ' ', 'A', 'é', 'x'];

    /// Random item set: shared prefixes, duplicate labels with distinct ids,
    /// mixed case, separators and unicode.
    fn random_items(rng: &mut SplitMix64) -> Vec<ListItem> {
        const LABELS: [&str; 10] = [
            "alpha.md",
            "Alpha.md",
            "notes/alpha.md",
            "beta.md",
            "BETA.md",
            "café.md",
            "dir/sub/alpha.md",
            "x",
            "",
            "世界.md",
        ];
        const DETAILS: [&str; 4] = ["C:/notes", "c:/Notes", "src", ""];
        (0..1 + rng.below(8))
            .map(|index| {
                let label = LABELS[rng.below(LABELS.len())];
                let detail = DETAILS[rng.below(DETAILS.len())];
                let mut item = ListItem::new(format!("id-{index}"), label);
                if !detail.is_empty() {
                    item = item.with_detail(detail);
                }
                item
            })
            .collect()
    }

    /// An independent, deliberately naive oracle: for every possible start,
    /// require the query's first character there and greedily match the rest
    /// after it. It shares no code with the implementation.
    fn oracle_match(query: &str, haystack: &str) -> Option<usize> {
        let query: Vec<char> = query.to_lowercase().chars().collect();
        let haystack: Vec<char> = haystack.to_lowercase().chars().collect();
        if query.is_empty() {
            return Some(0);
        }
        let same =
            |a: char, b: char| a == b || (matches!(a, '/' | '\\') && matches!(b, '/' | '\\'));
        for start in 0..haystack.len() {
            if !same(query[0], haystack[start]) {
                continue;
            }
            let mut wanted = 1;
            for ch in &haystack[start + 1..] {
                if wanted == query.len() {
                    break;
                }
                if same(query[wanted], *ch) {
                    wanted += 1;
                }
            }
            if wanted == query.len() {
                return Some(start);
            }
        }
        None
    }

    #[test]
    fn seeded_randomized_overlay_events_keep_invariants() {
        let mut rng = SplitMix64::new(0x5EED_0031);
        for round in 0..40 {
            let items = random_items(&mut rng);
            let mut overlay = ListOverlay::new(items.clone());
            let mut query = String::new();
            for step in 0..60 {
                let context = format!("round {round} step {step} query {query:?}");
                match rng.below(6) {
                    0 | 1 => {
                        let ch = QUERY_CHARS[rng.below(QUERY_CHARS.len())];
                        overlay.push_query(ch);
                        query.push(ch);
                    }
                    2 => {
                        overlay.pop_query();
                        query.pop();
                    }
                    3 => {
                        overlay.pop_query_word();
                        while query.chars().last().is_some_and(char::is_whitespace) {
                            query.pop();
                        }
                        while query.chars().last().is_some_and(|ch| !ch.is_whitespace()) {
                            query.pop();
                        }
                    }
                    4 => {
                        let delta = rng.below(7) as i32 - 3;
                        let before = overlay.selected();
                        overlay.move_by(delta);
                        if !overlay.is_empty() {
                            let expected = (before.unwrap_or(0) as i64 + i64::from(delta))
                                .rem_euclid(overlay.len() as i64)
                                as usize;
                            assert_eq!(overlay.selected(), Some(expected), "{context}");
                        }
                    }
                    _ => {
                        let pages = rng.below(5) as i32 - 2;
                        let rows = rng.below(8);
                        overlay.move_page(pages, rows);
                    }
                }
                assert_eq!(overlay.query(), query, "{context}");

                // The filtered order is exactly the oracle's, ranked by the
                // documented key (recomputed here from scratch).
                let query_lower = query.to_lowercase();
                let mut expected: Vec<(usize, usize, usize, usize, String, String)> = items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| {
                        let haystack = item.haystack();
                        let start = oracle_match(&query, &haystack)?;
                        let exact_detail = match item.detail.as_deref() {
                            Some(detail) if detail.to_lowercase() == query_lower => 0,
                            _ => 1,
                        };
                        Some((
                            index,
                            exact_detail,
                            start,
                            item.label.chars().count(),
                            item.label.clone(),
                            item.id.clone(),
                        ))
                    })
                    .collect();
                if query.is_empty() {
                    expected.sort_by_key(|row| row.0);
                } else {
                    expected.sort_by(|a, b| {
                        (a.1, a.2, a.3, &a.4, &a.5).cmp(&(b.1, b.2, b.3, &b.4, &b.5))
                    });
                }
                let expected: Vec<usize> = expected.into_iter().map(|row| row.0).collect();
                assert_eq!(
                    overlay.filtered(),
                    expected.as_slice(),
                    "{context} (now query {:?}, items {:?})",
                    overlay.query(),
                    items
                        .iter()
                        .map(|item| (item.label.clone(), item.haystack()))
                        .collect::<Vec<_>>()
                );

                // Selection invariants: in range, and the selected item really
                // matches the query.
                match overlay.selected() {
                    None => assert!(overlay.is_empty(), "{context}"),
                    Some(selected) => {
                        assert!(selected < overlay.len(), "{context}");
                        let item = overlay.selected_item().expect("selected row exists");
                        assert!(
                            oracle_match(&query, &item.haystack()).is_some(),
                            "{context}: selected {:?} does not match",
                            item.label
                        );
                    }
                }

                // The paint-facing view never exceeds the item list.
                assert!(overlay.len() <= items.len(), "{context}");
            }

            // Accept returns exactly the selected row; with a selection it
            // closes, with an empty list it stays open for a new query.
            let selected = overlay.selected_item().cloned();
            assert_eq!(overlay.accept(), selected);
            if selected.is_some() {
                assert!(!overlay.is_open());
                assert_eq!(overlay.accept(), None, "a closed overlay accepts nothing");
            } else {
                assert!(overlay.is_open(), "Enter on an empty list stays open");
                assert!(overlay.cancel());
            }
            assert!(!overlay.cancel());
        }
    }
}
