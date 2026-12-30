//! The platform-neutral accessibility model: what assistive technology reads
//! and what changed since it last read it.
//!
//! [`A11ySnapshot`] is the editor state a provider publishes: the document
//! text, the selection's two ends (UTF-8 byte offsets, like every other offset
//! in the app) and the keyboard-focus flag. [`A11yChanges`] is the diff that
//! drives focus/selection/text-change notifications.
//!
//! The UIA text model works in UTF-16 code units (its text is a BSTR), while
//! the editor works in UTF-8 bytes: [`byte_to_utf16`], [`utf16_to_byte`] and
//! [`utf16_slice`] convert between them on char boundaries, and [`TextSpan`]
//! is a range in UTF-16 units with the range arithmetic a text provider needs
//! (compare, expand, move, find).
//!
//! Everything here is pure and tested on every host; the COM provider
//! ([`crate::uia`], Windows only) is a thin layer over it.

#[cfg(any(all(windows, feature = "uia"), test))]
pub(crate) mod visible;

#[cfg(any(all(windows, feature = "uia"), test))]
mod navigation;

use std::ops::Range;

use kern_view::TextMetrics;

use crate::app::App;

/// The accessible name of the editor's document element.
pub const DOCUMENT_NAME: &str = "Kern document";

/// The element's UIA control type id: `UIA_DocumentControlTypeId`.
pub const DOCUMENT_CONTROL_TYPE: i32 = 50030;

/// The editor element's UIA identity, independent of the COM API.
///
/// The COM provider maps these answers onto `IRawElementProviderSimple`
/// properties; keeping them here makes the identity testable without a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DocumentElement;

impl DocumentElement {
    /// The editor element.
    pub const fn new() -> Self {
        Self
    }

    /// The accessible name.
    pub const fn name(self) -> &'static str {
        DOCUMENT_NAME
    }

    /// The UIA control type id (a Document).
    pub const fn control_type(self) -> i32 {
        DOCUMENT_CONTROL_TYPE
    }

    /// Whether the element can take keyboard focus (it is the editor).
    pub const fn is_keyboard_focusable(self) -> bool {
        true
    }

    /// Whether the element is a control element (a content element too: it
    /// holds the document text).
    pub const fn is_control_element(self) -> bool {
        true
    }

    /// Whether the element is a content element.
    pub const fn is_content_element(self) -> bool {
        true
    }
}

/// The editor state published to assistive technology.
///
/// `anchor` and `active` are UTF-8 byte offsets into `text` (source offsets,
/// as everywhere else in the app): the fixed end of the selection and the
/// moving end (the caret). `anchor == active` is a caret.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct A11ySnapshot {
    /// The whole document text.
    pub text: String,
    /// The selection's fixed end, a byte offset.
    pub anchor: usize,
    /// The selection's moving end (the caret), a byte offset.
    pub active: usize,
    /// Whether the window has keyboard focus.
    pub focused: bool,
}

impl A11ySnapshot {
    /// The ordered selection range in byte offsets.
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.active)..self.anchor.max(self.active)
    }

    /// The caret offset in bytes (the active end).
    pub fn caret(&self) -> usize {
        self.active
    }
}

impl<M: TextMetrics + Clone> App<M> {
    /// The editor state assistive technology reads.
    ///
    /// The selection ends are source byte offsets; a provider converts them
    /// to its own text units (UIA uses UTF-16) with the helpers in this module.
    pub fn a11y_snapshot(&self) -> A11ySnapshot {
        let selection = self.state().selection();
        A11ySnapshot {
            text: self.text(),
            anchor: selection.anchor.offset,
            active: selection.head.offset,
            focused: self.is_focused(),
        }
    }
}

/// What changed since the last published snapshot: the notifications to
/// raise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct A11yChanges {
    /// The document text changed.
    pub text: bool,
    /// The selection or the caret moved.
    pub selection: bool,
    /// The keyboard focus changed.
    pub focus: bool,
}

impl A11yChanges {
    /// Whether nothing changed (no notification to raise).
    pub fn is_empty(self) -> bool {
        !(self.text || self.selection || self.focus)
    }

    /// The changes between two complete snapshots.
    pub fn between(old: &A11ySnapshot, new: &A11ySnapshot) -> Self {
        Self {
            text: old.text != new.text,
            selection: old.anchor != new.anchor || old.active != new.active,
            focus: old.focused != new.focused,
        }
    }

    /// The changes from a previous snapshot's cheap fields plus whether the
    /// document revision changed.
    ///
    /// This is the one-shot form of [`A11yTracker::update`]: a host that does
    /// not keep a tracker can answer "did the text change" from the revision
    /// without materializing the document text.
    pub fn from_state(
        old: &A11ySnapshot,
        text_changed: bool,
        anchor: usize,
        active: usize,
        focused: bool,
    ) -> Self {
        Self {
            text: text_changed,
            selection: old.anchor != anchor || old.active != active,
            focus: old.focused != focused,
        }
    }
}

/// Whether the document text changed between two published states.
///
/// The block index revision alone is not enough: a fresh index (after an
/// open or a new document) starts again at zero, so a host must also compare
/// the app's document generation.
pub fn text_changed(
    previous_revision: u64,
    revision: u64,
    previous_generation: u64,
    generation: u64,
) -> bool {
    revision != previous_revision || generation != previous_generation
}

// -- UTF-16 <-> UTF-8 --------------------------------------------------------

/// The number of UTF-16 code units in `text`.
pub fn utf16_len(text: &str) -> usize {
    str_indices::utf16::count(text)
}

/// The UTF-16 offset of the UTF-8 byte offset `byte` (clamped to a char
/// boundary).
pub fn byte_to_utf16(text: &str, byte: usize) -> usize {
    str_indices::utf16::from_byte_idx(text, byte)
}

/// The UTF-8 byte offset of the UTF-16 offset `offset` (clamped; an offset
/// inside a surrogate pair snaps to the start of that character).
pub fn utf16_to_byte(text: &str, offset: usize) -> usize {
    str_indices::utf16::to_byte_idx(text, offset)
}

/// The substring between two UTF-16 offsets, clamped to the text and snapped
/// to char boundaries (never splits a surrogate pair).
pub fn utf16_slice(text: &str, start: usize, end: usize) -> &str {
    let start = utf16_to_byte(text, start);
    let end = utf16_to_byte(text, end).max(start);
    &text[start..end]
}

// -- text ranges ------------------------------------------------------------

/// The cheap fields of the last published snapshot, for change detection.
///
/// The document text is not kept here: its change is answered by the document
/// revision, so a host never holds two copies of a large document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct A11yTracker {
    anchor: usize,
    active: usize,
    focused: bool,
}

impl A11yTracker {
    /// A tracker already in sync with `snapshot`: the next
    /// [`update`](Self::update) reports only what changed after it.
    pub fn from_snapshot(snapshot: &A11ySnapshot) -> Self {
        Self {
            anchor: snapshot.anchor,
            active: snapshot.active,
            focused: snapshot.focused,
        }
    }

    /// Record the current state and return what changed since the last call.
    ///
    /// `text_changed` is the caller's revision comparison; the selection and
    /// focus flags are compared with the previous call.
    pub fn update(
        &mut self,
        text_changed: bool,
        anchor: usize,
        active: usize,
        focused: bool,
    ) -> A11yChanges {
        let changes = A11yChanges {
            text: text_changed,
            selection: self.anchor != anchor || self.active != active,
            focus: self.focused != focused,
        };
        self.anchor = anchor;
        self.active = active;
        self.focused = focused;
        changes
    }
}

/// One end of a text range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeEndpoint {
    /// The range's start.
    Start,
    /// The range's end.
    End,
}

/// A UIA text unit, the editor's answer to `TextUnit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextUnitKind {
    /// One character (a Unicode scalar, not a UTF-16 unit).
    Character,
    /// A formatting run. There is no formatting model, so the next larger
    /// supported unit ([`Word`](Self::Word)) is used, as the UIA contract
    /// asks for an unsupported unit.
    Format,
    /// A whitespace-delimited word.
    Word,
    /// One line (up to `\n`).
    Line,
    /// One paragraph: for plain text the same as a line.
    Paragraph,
    /// A page: no pages, so the whole document.
    Page,
    /// The whole document.
    Document,
}

/// A range of text in UTF-16 code units (the UIA text model's unit).
///
/// The model keeps the UIA invariant that `start <= end` for every range that
/// is moved through its methods ([`set_endpoint`](Self::set_endpoint),
/// [`move_by_unit`](Self::move_by_unit),
/// [`move_endpoint_by_unit`](Self::move_endpoint_by_unit),
/// [`expand_to_unit`](Self::expand_to_unit)); only the raw constructor
/// [`new`](Self::new) can build an inverted one, and reads normalize it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextSpan {
    /// The start offset.
    pub start: usize,
    /// The end offset.
    pub end: usize,
}

impl TextSpan {
    /// A raw range: the ends are kept exactly as given (reads normalize it;
    /// use the movement methods for contract-normalized ranges).
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    /// The range covering all of `text`.
    pub fn document(text: &str) -> Self {
        Self::new(0, utf16_len(text))
    }

    /// The same range with start <= end.
    pub fn normalized(self) -> Self {
        if self.start <= self.end {
            self
        } else {
            Self::new(self.end, self.start)
        }
    }

    /// Whether both ends are at the same offset.
    pub fn is_collapsed(self) -> bool {
        self.start == self.end
    }

    /// One endpoint's offset.
    pub fn endpoint(self, endpoint: RangeEndpoint) -> usize {
        match endpoint {
            RangeEndpoint::Start => self.start,
            RangeEndpoint::End => self.end,
        }
    }

    /// Move one endpoint to `offset`, keeping the range ordered.
    ///
    /// When the endpoint crosses the other one, the other follows it, leaving
    /// a degenerate range - the UIA contract for `MoveEndpointByRange` and
    /// `MoveEndpointByUnit` ("the other endpoint is also moved, resulting in a
    /// degenerate range and ensuring the correct ordering").
    pub fn set_endpoint(&mut self, endpoint: RangeEndpoint, offset: usize) {
        match endpoint {
            RangeEndpoint::Start => {
                self.start = offset;
                if self.start > self.end {
                    self.end = self.start;
                }
            }
            RangeEndpoint::End => {
                self.end = offset;
                if self.end < self.start {
                    self.start = self.end;
                }
            }
        }
    }

    /// The range's text, at most `max_length` UTF-16 units (`< 0`: all of it).
    ///
    /// The slice never splits a surrogate pair: a cut inside one returns the
    /// whole pair (one unit more than requested), and offsets are clamped to
    /// the text.
    pub fn text(self, text: &str, max_length: i32) -> &str {
        let span = self.normalized();
        let end = if max_length < 0 {
            span.end
        } else {
            span.start.saturating_add(max_length as usize).min(span.end)
        };
        utf16_slice(text, span.start, complete_pair(text, end))
    }

    /// The sign of `self`'s endpoint minus `target`'s endpoint (-1, 0 or 1),
    /// the UIA `CompareEndpoints` answer.
    pub fn compare_endpoints(
        self,
        endpoint: RangeEndpoint,
        target: Self,
        target_endpoint: RangeEndpoint,
    ) -> i32 {
        match self
            .endpoint(endpoint)
            .cmp(&target.endpoint(target_endpoint))
        {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        }
    }

    /// Normalize to exactly one unit: the unit containing the range's start.
    ///
    /// The UIA contract for `ExpandToEnclosingUnit` is "expanded if it is
    /// smaller than the specified unit, or shortened if it is longer": if more
    /// than one unit boundary lies between the endpoints, the range becomes
    /// one unit long. Format falls back to Word (no formatting model); Page
    /// and Document are the whole document.
    pub fn expand_to_unit(&mut self, text: &str, unit: TextUnitKind) {
        let byte = utf16_to_byte(text, self.start);
        let (start, end) = match unit {
            TextUnitKind::Character => (byte, char_forward(text, byte)),
            TextUnitKind::Format | TextUnitKind::Word => {
                let start = word_start_byte(text, byte);
                (start, word_end_byte(text, start))
            }
            TextUnitKind::Line | TextUnitKind::Paragraph => {
                let start = line_start_byte(text, byte);
                (start, line_end_byte(text, start))
            }
            TextUnitKind::Page | TextUnitKind::Document => (0, text.len()),
        };
        *self = Self::new(byte_to_utf16(text, start), byte_to_utf16(text, end));
    }

    /// Move the range `count` units and return the number actually moved.
    ///
    /// The UIA contract for a non-degenerate range: collapse to the starting
    /// endpoint, normalize to that unit's start, move `count` units, then
    /// expand the end by one unit. A caret range stays a caret. `count == 0`
    /// changes nothing (not even a reversed range).
    pub fn move_by_unit(&mut self, text: &str, unit: TextUnitKind, count: i32) -> i32 {
        self.move_with(
            count,
            |offset| {
                byte_to_utf16(
                    text,
                    unit_start_byte(text, utf16_to_byte(text, offset), unit),
                )
            },
            |point, steps| step_many(text, point, unit, steps),
        )
    }

    // Shared by the public string model and the native rope navigator.
    fn move_with(
        &mut self,
        count: i32,
        unit_start: impl FnOnce(usize) -> usize,
        step: impl Fn(usize, i32) -> (usize, i32),
    ) -> i32 {
        if count == 0 {
            return 0;
        }
        let span = self.normalized();
        let degenerate = span.is_collapsed();
        let point = if degenerate {
            span.start
        } else {
            unit_start(span.start)
        };
        let (moved_to, moved) = step(point, count);
        if moved == 0 {
            // Nothing moved (the point was at a document edge): the range
            // stays as it was.
            *self = span;
            return 0;
        }
        self.start = moved_to;
        self.end = if degenerate {
            moved_to
        } else {
            step(moved_to, 1).0
        };
        moved
    }

    /// Move one endpoint `count` units and return the number actually moved.
    ///
    /// Crossing the other endpoint drags it along (see
    /// [`set_endpoint`](Self::set_endpoint)).
    pub fn move_endpoint_by_unit(
        &mut self,
        text: &str,
        endpoint: RangeEndpoint,
        unit: TextUnitKind,
        count: i32,
    ) -> i32 {
        let (offset, moved) = step_many(text, self.endpoint(endpoint), unit, count);
        self.set_endpoint(endpoint, offset);
        moved
    }
}

/// Move `offset` up to `|count|` units, stopping at the text's ends.
///
/// The work is linear in the document plus the steps: the UTF-16 offset is
/// converted to a byte offset once, the steps run on byte offsets, and the
/// result is converted back once - a client-chosen `count` (even `i32::MIN`)
/// cannot make this quadratic.
fn step_many(text: &str, offset: usize, unit: TextUnitKind, count: i32) -> (usize, i32) {
    let direction = if count < 0 { -1 } else { 1 };
    let mut byte = utf16_to_byte(text, offset);
    let mut moved = 0;
    for _ in 0..count.unsigned_abs() {
        let next = step_byte(text, byte, unit, direction > 0);
        if next == byte {
            break;
        }
        byte = next;
        moved += direction;
    }
    (byte_to_utf16(text, byte), moved)
}

/// One unit step from a byte offset, clamped to the text.
fn step_byte(text: &str, byte: usize, unit: TextUnitKind, forward: bool) -> usize {
    match unit {
        TextUnitKind::Character => {
            if forward {
                char_forward(text, byte)
            } else {
                char_backward(text, byte)
            }
        }
        // No formatting model: the next larger supported unit.
        TextUnitKind::Format | TextUnitKind::Word => {
            if forward {
                word_forward(text, byte)
            } else {
                word_backward(text, byte)
            }
        }
        TextUnitKind::Line | TextUnitKind::Paragraph => {
            if forward {
                line_forward(text, byte)
            } else {
                line_backward(text, byte)
            }
        }
        TextUnitKind::Page | TextUnitKind::Document => {
            if forward {
                text.len()
            } else {
                0
            }
        }
    }
}

/// The start of the unit containing `byte`.
fn unit_start_byte(text: &str, byte: usize, unit: TextUnitKind) -> usize {
    match unit {
        TextUnitKind::Character => byte,
        TextUnitKind::Format | TextUnitKind::Word => word_start_byte(text, byte),
        TextUnitKind::Line | TextUnitKind::Paragraph => line_start_byte(text, byte),
        TextUnitKind::Page | TextUnitKind::Document => 0,
    }
}

/// Widen `end` to the end of the character it falls inside, so a UTF-16 slice
/// never splits a surrogate pair.
fn complete_pair(text: &str, end: usize) -> usize {
    let byte = utf16_to_byte(text, end);
    let Some(ch) = text[byte..].chars().next() else {
        return end;
    };
    let start = byte_to_utf16(text, byte);
    if start < end && start + ch.len_utf16() > end {
        start + ch.len_utf16()
    } else {
        end
    }
}

// -- unit boundaries in bytes ----------------------------------------------
//
// The range arithmetic works on byte offsets internally (one UTF-16
// conversion per call instead of one per step) and these helpers are local
// scans from the given offset, never from the start of the text.

/// The next char boundary after `byte`.
fn char_forward(text: &str, byte: usize) -> usize {
    text[byte..]
        .chars()
        .next()
        .map_or(byte, |ch| byte + ch.len_utf8())
}

/// The previous char boundary before `byte`.
fn char_backward(text: &str, byte: usize) -> usize {
    text[..byte]
        .chars()
        .next_back()
        .map_or(byte, |ch| byte - ch.len_utf8())
}

/// The start of the next word: the rest of this word, then its trailing
/// whitespace.
fn word_forward(text: &str, byte: usize) -> usize {
    let mut chars = text[byte..].chars().peekable();
    let mut consumed = 0;
    while let Some(ch) = chars.peek() {
        if ch.is_whitespace() {
            break;
        }
        consumed += ch.len_utf8();
        chars.next();
    }
    while let Some(ch) = chars.peek() {
        if !ch.is_whitespace() {
            break;
        }
        consumed += ch.len_utf8();
        chars.next();
    }
    byte + consumed
}

/// The start of the word before `byte`: its leading whitespace, then the
/// word.
fn word_backward(text: &str, byte: usize) -> usize {
    let mut chars = text[..byte].chars().rev().peekable();
    let mut consumed = 0;
    while let Some(ch) = chars.peek() {
        if !ch.is_whitespace() {
            break;
        }
        consumed += ch.len_utf8();
        chars.next();
    }
    while let Some(ch) = chars.peek() {
        if ch.is_whitespace() {
            break;
        }
        consumed += ch.len_utf8();
        chars.next();
    }
    byte - consumed
}

/// The start of the line containing `byte`.
fn line_start_byte(text: &str, byte: usize) -> usize {
    text[..byte].rfind('\n').map_or(0, |index| index + 1)
}

/// The end of the line containing `byte` (before its `\n`).
fn line_end_byte(text: &str, byte: usize) -> usize {
    text[byte..]
        .find('\n')
        .map_or(text.len(), |index| byte + index)
}

/// The start of the next line (after the next `\n`).
fn line_forward(text: &str, byte: usize) -> usize {
    match text[byte..].find('\n') {
        Some(index) => byte + index + 1,
        None => text.len(),
    }
}

/// The start of the previous line.
fn line_backward(text: &str, byte: usize) -> usize {
    let before = &text[..byte];
    let before = before.strip_suffix('\n').unwrap_or(before);
    before.rfind('\n').map_or(0, |index| index + 1)
}

/// The start of the word containing `byte`.
fn word_start_byte(text: &str, byte: usize) -> usize {
    let mut start = byte;
    for (index, ch) in text[..byte].char_indices().rev() {
        if ch.is_whitespace() {
            break;
        }
        start = index;
    }
    start
}

/// The end of the word containing `byte`.
fn word_end_byte(text: &str, byte: usize) -> usize {
    let mut end = byte;
    for (index, ch) in text[byte..].char_indices() {
        if ch.is_whitespace() {
            break;
        }
        end = byte + index + ch.len_utf8();
    }
    end
}

/// Find `needle` inside `within` and return its range, or `None`.
///
/// Case-insensitive matching folds ASCII only (documented): non-ASCII text is
/// compared exactly. Memory is constant in the search range: the case-sensitive
/// search is the standard library's, and the folded one compares character
/// iterators in place (no buffers over the document).
pub fn find_text(
    text: &str,
    within: TextSpan,
    needle: &str,
    backward: bool,
    ignore_case: bool,
) -> Option<TextSpan> {
    if needle.is_empty() {
        return None;
    }
    let within = within.normalized();
    let hay = utf16_slice(text, within.start, within.end);
    let byte = if ignore_case {
        folded_find(hay, needle, backward)
    } else if backward {
        hay.rfind(needle)
    } else {
        hay.find(needle)
    }?;
    let start = within.start + byte_to_utf16(hay, byte);
    let len: usize = needle.chars().map(char::len_utf16).sum();
    Some(TextSpan::new(start, start + len))
}

/// ASCII-case-insensitive search: the first match, or the last one when
/// `backward`.
fn folded_find(hay: &str, needle: &str, backward: bool) -> Option<usize> {
    let mut found = None;
    for (byte, _) in hay.char_indices() {
        if matches_ignore_ascii_case(&hay[byte..], needle) {
            if !backward {
                return Some(byte);
            }
            found = Some(byte);
        }
    }
    found
}

/// Whether `hay` starts with `needle`, folding ASCII case.
fn matches_ignore_ascii_case(hay: &str, needle: &str) -> bool {
    let mut hay = hay.chars();
    needle.chars().all(|needle| match hay.next() {
        Some(ch) => ch == needle || ch.eq_ignore_ascii_case(&needle),
        None => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_view::MockMetrics;

    /// An app over `text` with a caret at `caret` (byte offset).
    fn app_at(text: &str, caret: usize) -> App<MockMetrics> {
        let mut app = App::from_text(MockMetrics::monospace(), text, 400.0, 240.0);
        app.state_mut().set_caret(kern_view::Caret::before(caret));
        app
    }

    #[test]
    fn a_replaced_document_counts_as_a_text_change() {
        // A fresh block index restarts its revision at zero, so the document
        // generation must be part of the comparison.
        assert!(text_changed(3, 3, 1, 2));
        assert!(text_changed(3, 4, 1, 1));
        assert!(!text_changed(3, 3, 1, 1));
    }

    #[test]
    fn opening_a_second_document_advances_the_generation() {
        let mut app = app_at("one\n", 0);
        let before = app.generation();
        app.open_text(std::path::PathBuf::from("two.md"), "two\n");
        assert_ne!(app.generation(), before);
    }

    #[test]
    fn the_document_element_identity_is_a_document() {
        let element = DocumentElement::new();
        assert_eq!(element.name(), "Kern document");
        assert_eq!(element.control_type(), DOCUMENT_CONTROL_TYPE);
        assert!(element.is_keyboard_focusable());
        assert!(element.is_control_element());
        assert!(element.is_content_element());
    }

    #[test]
    fn a_snapshot_carries_text_caret_and_focus() {
        let app = app_at("hello world", 6);
        let snapshot = app.a11y_snapshot();
        assert_eq!(snapshot.text, "hello world");
        assert_eq!(snapshot.anchor, 6);
        assert_eq!(snapshot.active, 6);
        assert_eq!(snapshot.caret(), 6);
        assert_eq!(snapshot.range(), 6..6);
        assert!(snapshot.focused, "the app starts focused");
    }

    #[test]
    fn a_selection_snapshot_orders_its_range_but_keeps_the_active_end() {
        let mut app = app_at("hello world", 0);
        // Select "hello" backwards: the anchor at 5, the caret at 0.
        app.state_mut()
            .set_selection_ends(kern_view::Caret::before(5), kern_view::Caret::before(0));
        let snapshot = app.a11y_snapshot();
        assert_eq!(snapshot.anchor, 5);
        assert_eq!(snapshot.active, 0);
        assert_eq!(snapshot.range(), 0..5);
        assert_eq!(snapshot.caret(), 0);
    }

    #[test]
    fn utf16_offsets_count_surrogate_pairs() {
        // 'a' (1 unit) + '😀' (2 units) + 'é' (1 unit).
        let text = "a😀é";
        assert_eq!(utf16_len(text), 4);
        // Byte offsets: a=0..1, 😀=1..5, é=5..7.
        assert_eq!(byte_to_utf16(text, 0), 0);
        assert_eq!(byte_to_utf16(text, 1), 1);
        assert_eq!(byte_to_utf16(text, 5), 3);
        assert_eq!(byte_to_utf16(text, 7), 4);
        assert_eq!(utf16_to_byte(text, 0), 0);
        assert_eq!(utf16_to_byte(text, 1), 1);
        assert_eq!(utf16_to_byte(text, 3), 5);
        // Inside the surrogate pair: snapped to the pair's start.
        assert_eq!(utf16_to_byte(text, 2), 1);
        assert_eq!(utf16_to_byte(text, 99), text.len());
        assert_eq!(utf16_slice(text, 1, 3), "😀");
        assert_eq!(utf16_slice(text, 2, 4), "😀é");
        // A non-boundary byte snaps down.
        assert_eq!(byte_to_utf16(text, 3), 1);
    }

    #[test]
    fn utf16_positions_match_scalar_boundaries_for_every_alignment() {
        let raw = "A".repeat(32) + &"文🙂 e\u{301}한😊abcd".repeat(20);
        for pad in 0..32 {
            let text = &raw[pad..];
            let mut units = 0;
            for (byte, ch) in text.char_indices() {
                for i in 0..ch.len_utf8() {
                    assert_eq!(byte_to_utf16(text, byte + i), units);
                }
                for i in 0..ch.len_utf16() {
                    assert_eq!(utf16_to_byte(text, units + i), byte);
                }
                units += ch.len_utf16();
            }
            assert_eq!(utf16_len(text), units);
            assert_eq!(byte_to_utf16(text, usize::MAX), units);
            assert_eq!(utf16_to_byte(text, usize::MAX), text.len());
        }
    }

    #[test]
    fn a_range_reads_and_compares_its_text() {
        let text = "hello world";
        let range = TextSpan::new(6, 11);
        assert_eq!(range.text(text, -1), "world");
        assert_eq!(range.text(text, 2), "wo");
        assert_eq!(range.text(text, 0), "");
        // Inverted ranges are read in order.
        assert_eq!(TextSpan::new(11, 6).text(text, -1), "world");
        let document = TextSpan::document(text);
        assert_eq!(document, TextSpan::new(0, 11));
        assert_eq!(
            range.compare_endpoints(RangeEndpoint::Start, document, RangeEndpoint::Start),
            1
        );
        assert_eq!(
            range.compare_endpoints(RangeEndpoint::End, document, RangeEndpoint::End),
            0
        );
        assert_eq!(
            document.compare_endpoints(RangeEndpoint::Start, range, RangeEndpoint::End),
            -1
        );
    }

    #[test]
    fn an_empty_document_has_an_empty_document_range() {
        let app = App::from_text(MockMetrics::monospace(), "", 400.0, 240.0);
        let snapshot = app.a11y_snapshot();
        assert_eq!(snapshot.text, "");
        assert_eq!(TextSpan::document(&snapshot.text), TextSpan::new(0, 0));
        let mut range = TextSpan::new(0, 0);
        range.expand_to_unit("", TextUnitKind::Character);
        assert!(range.is_collapsed());
        assert_eq!(step_many("", 0, TextUnitKind::Character, 3), (0, 0));
    }

    #[test]
    fn expanding_to_a_unit_covers_it() {
        let text = "one two\nthree";
        // Character: a caret becomes one character.
        let mut range = TextSpan::new(4, 4);
        range.expand_to_unit(text, TextUnitKind::Character);
        assert_eq!(range, TextSpan::new(4, 5));
        // Word: covers the whole word.
        let mut range = TextSpan::new(5, 5);
        range.expand_to_unit(text, TextUnitKind::Word);
        assert_eq!(range.text(text, -1), "two");
        // Line: from the start to just before the newline.
        let mut range = TextSpan::new(2, 2);
        range.expand_to_unit(text, TextUnitKind::Line);
        assert_eq!(range.text(text, -1), "one two");
        // Document: everything.
        let mut range = TextSpan::new(3, 4);
        range.expand_to_unit(text, TextUnitKind::Document);
        assert_eq!(range, TextSpan::document(text));
        // Format: no formatting model, so the next larger unit (Word).
        let mut range = TextSpan::new(3, 4);
        range.expand_to_unit(text, TextUnitKind::Format);
        assert_eq!(range, TextSpan::new(0, 3));
    }

    #[test]
    fn moving_steps_by_unit_and_clamps() {
        let text = "ab cd";
        let mut range = TextSpan::new(0, 0);
        assert_eq!(range.move_by_unit(text, TextUnitKind::Character, 2), 2);
        assert_eq!(range, TextSpan::new(2, 2));
        assert_eq!(range.move_by_unit(text, TextUnitKind::Character, -1), -1);
        assert_eq!(range, TextSpan::new(1, 1));
        // Clamped at the ends: no movement reported past them.
        assert_eq!(range.move_by_unit(text, TextUnitKind::Character, -5), -1);
        assert_eq!(range, TextSpan::new(0, 0));
        assert_eq!(range.move_by_unit(text, TextUnitKind::Document, 1), 1);
        assert_eq!(range, TextSpan::new(5, 5));
        assert_eq!(range.move_by_unit(text, TextUnitKind::Document, -1), -1);
        assert_eq!(range, TextSpan::new(0, 0));
        // A word step from the start lands at the start of the next word.
        let mut range = TextSpan::new(0, 0);
        range.move_by_unit(text, TextUnitKind::Word, 1);
        assert_eq!(range, TextSpan::new(3, 3));
        // ... and back to the start of the previous one.
        range.move_by_unit(text, TextUnitKind::Word, -1);
        assert_eq!(range, TextSpan::new(0, 0));
        // Endpoint-only movement.
        let mut range = TextSpan::new(0, 1);
        assert_eq!(
            range.move_endpoint_by_unit(text, RangeEndpoint::End, TextUnitKind::Line, 1),
            1
        );
        assert_eq!(range, TextSpan::new(0, 5));
        assert_eq!(
            range.move_endpoint_by_unit(text, RangeEndpoint::Start, TextUnitKind::Line, -1),
            0
        );
    }

    #[test]
    fn moving_across_lines_and_surrogates() {
        let text = "a\nb\nc";
        let mut range = TextSpan::new(0, 0);
        range.move_by_unit(text, TextUnitKind::Line, 3);
        assert_eq!(range, TextSpan::new(5, 5));
        range.move_by_unit(text, TextUnitKind::Line, -2);
        assert_eq!(range, TextSpan::new(2, 2));
        // A character step over an astral char moves two UTF-16 units.
        let text = "a😀b";
        let mut range = TextSpan::new(1, 1);
        range.move_by_unit(text, TextUnitKind::Character, 1);
        assert_eq!(range, TextSpan::new(3, 3));
        range.move_by_unit(text, TextUnitKind::Character, -1);
        assert_eq!(range, TextSpan::new(1, 1));
    }

    #[test]
    fn find_text_searches_forward_backward_and_ascii_case() {
        let text = "one Two two\nthree";
        let all = TextSpan::document(text);
        assert_eq!(
            find_text(text, all, "two", false, false),
            Some(TextSpan::new(8, 11))
        );
        assert_eq!(
            find_text(text, all, "two", true, false),
            Some(TextSpan::new(8, 11))
        );
        assert_eq!(
            find_text(text, all, "TWO", false, true),
            Some(TextSpan::new(4, 7))
        );
        assert_eq!(
            find_text(text, all, "TWO", true, true),
            Some(TextSpan::new(8, 11))
        );
        assert_eq!(find_text(text, all, "nope", false, false), None);
        assert_eq!(find_text(text, all, "", false, false), None);
        // The search stays inside the given range.
        let within = TextSpan::new(0, 7);
        assert_eq!(
            find_text(text, within, "two", false, true),
            Some(TextSpan::new(4, 7))
        );
        // Astral needles keep UTF-16 offsets.
        let text = "a😀b😀";
        assert_eq!(
            find_text(text, TextSpan::document(text), "😀", false, false),
            Some(TextSpan::new(1, 3))
        );
    }

    #[test]
    fn endpoint_moves_never_invert_the_range() {
        // The UIA contract: an endpoint moved past the other drags it along,
        // leaving a degenerate range.
        let text = "abcdef";
        let mut range = TextSpan::new(0, 1);
        assert_eq!(
            range.move_endpoint_by_unit(text, RangeEndpoint::Start, TextUnitKind::Character, 5),
            5
        );
        assert_eq!(range, TextSpan::new(5, 5));
        let mut range = TextSpan::new(0, 1);
        range.set_endpoint(RangeEndpoint::Start, 5);
        assert_eq!(range, TextSpan::new(5, 5));
        let mut range = TextSpan::new(4, 6);
        range.set_endpoint(RangeEndpoint::End, 2);
        assert_eq!(range, TextSpan::new(2, 2));
    }

    #[test]
    fn expand_normalizes_to_exactly_one_unit() {
        let text = "one two\nthree";
        // A range longer than one unit is shortened, not kept.
        let mut range = TextSpan::new(0, 12);
        range.expand_to_unit(text, TextUnitKind::Word);
        assert_eq!(range, TextSpan::new(0, 3));
        let mut range = TextSpan::new(0, 3);
        range.expand_to_unit("abc", TextUnitKind::Character);
        assert_eq!(range, TextSpan::new(0, 1));
        // A caret inside a unit snaps back to its start.
        let mut range = TextSpan::new(5, 5);
        range.expand_to_unit(text, TextUnitKind::Word);
        assert_eq!(range.text(text, -1), "two");
    }

    #[test]
    fn move_on_a_selection_collapses_moves_and_expands() {
        let text = "abcdef";
        let mut range = TextSpan::new(2, 4);
        assert_eq!(range.move_by_unit(text, TextUnitKind::Character, 1), 1);
        assert_eq!(range, TextSpan::new(3, 4));
        // count 0 has no effect, not even on a reversed range.
        let mut range = TextSpan::new(5, 0);
        assert_eq!(range.move_by_unit(text, TextUnitKind::Character, 0), 0);
        assert_eq!(range, TextSpan::new(5, 0));
        // A caret range stays collapsed.
        let mut range = TextSpan::new(2, 2);
        assert_eq!(range.move_by_unit(text, TextUnitKind::Character, 2), 2);
        assert_eq!(range, TextSpan::new(4, 4));
        // A huge count is clamped by the document, not by the count.
        let mut range = TextSpan::new(3, 3);
        assert_eq!(
            range.move_by_unit(text, TextUnitKind::Character, i32::MIN),
            -3
        );
        assert_eq!(range, TextSpan::new(0, 0));
    }

    #[test]
    fn text_never_splits_a_surrogate_pair() {
        let text = "😀x";
        assert_eq!(TextSpan::new(0, 2).text(text, 1), "😀");
        assert_eq!(TextSpan::new(0, 2).text(text, 2), "😀");
        assert_eq!(TextSpan::new(0, 3).text(text, 3), "😀x");
        // A mid-pair offset snaps down to the pair start before stepping, and
        // never steps past the document.
        let text = "a😀";
        let mut range = TextSpan::new(2, 2);
        assert_eq!(range.move_by_unit(text, TextUnitKind::Character, 1), 1);
        assert_eq!(range, TextSpan::new(3, 3));
        let mut range = TextSpan::new(2, 2);
        assert_eq!(range.move_by_unit(text, TextUnitKind::Character, -1), -1);
        assert_eq!(range, TextSpan::new(0, 0));
    }

    #[test]
    fn format_falls_back_to_the_next_larger_unit() {
        // No formatting model: Format behaves as Word, consistently for both
        // expansion and movement.
        let mut range = TextSpan::new(1, 1);
        range.expand_to_unit("one two", TextUnitKind::Format);
        assert_eq!(range, TextSpan::new(0, 3));
        let mut range = TextSpan::new(1, 1);
        range.move_by_unit("one two", TextUnitKind::Format, 1);
        assert_eq!(range, TextSpan::new(4, 4));
    }

    #[test]
    fn changes_name_the_notification_triggers() {
        let old = A11ySnapshot {
            text: "abc".into(),
            anchor: 1,
            active: 1,
            focused: true,
        };
        let same = old.clone();
        assert!(A11yChanges::between(&old, &same).is_empty());
        let mut typed = old.clone();
        typed.text = "abcd".into();
        assert_eq!(
            A11yChanges::between(&old, &typed),
            A11yChanges {
                text: true,
                selection: false,
                focus: false
            }
        );
        let moved = A11ySnapshot {
            active: 2,
            ..old.clone()
        };
        assert_eq!(
            A11yChanges::between(&old, &moved),
            A11yChanges {
                text: false,
                selection: true,
                focus: false
            }
        );
        let blurred = A11ySnapshot {
            focused: false,
            ..old.clone()
        };
        assert_eq!(
            A11yChanges::between(&old, &blurred),
            A11yChanges {
                text: false,
                selection: false,
                focus: true
            }
        );
        // The revision-based form agrees without reading the text.
        assert!(A11yChanges::from_state(&old, false, 1, 1, true).is_empty());
        assert_eq!(
            A11yChanges::from_state(&old, true, 1, 1, true),
            A11yChanges {
                text: true,
                ..A11yChanges::default()
            }
        );
        assert!(A11yChanges::from_state(&old, false, 1, 2, true).selection);
        assert!(A11yChanges::from_state(&old, false, 1, 1, false).focus);
    }

    #[test]
    fn the_tracker_reports_each_change_once() {
        let mut tracker = A11yTracker::default();
        // The first update compares against the default state.
        assert_eq!(tracker.update(false, 0, 0, false), A11yChanges::default());
        assert_eq!(
            tracker.update(true, 0, 0, false),
            A11yChanges {
                text: true,
                ..A11yChanges::default()
            }
        );
        assert!(tracker.update(false, 0, 0, false).is_empty());
        assert!(tracker.update(false, 2, 2, false).selection);
        assert!(tracker.update(false, 2, 2, true).focus);
        assert!(tracker.update(false, 2, 2, true).is_empty());
        // A backwards selection still compares by the two ends.
        assert!(tracker.update(false, 5, 1, true).selection);
        assert!(tracker.update(false, 1, 5, true).selection);
        // Seeded from a live snapshot, the first update reports nothing.
        let snapshot = A11ySnapshot {
            text: "x".into(),
            anchor: 3,
            active: 5,
            focused: true,
        };
        let mut seeded = A11yTracker::from_snapshot(&snapshot);
        assert!(seeded.update(false, 3, 5, true).is_empty());
        assert!(seeded.update(false, 3, 6, true).selection);
    }
}
