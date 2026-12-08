//! Edit round-trips: against a reference `String` model on plain text, and
//! insert/delete/enter/join round trips on marked documents.

mod common;

use std::ops::Range;

use common::{assert_valid, generate_markdown, generate_plain_text, state, state_with};
use kern_core::rng::SplitMix64;
use kern_view::{Caret, Command, EditorState, Motion};

/// A naive document model: a `String`, a byte caret and a byte selection.
///
/// It implements only the plain-text semantics (no Markdown markers, no
/// widgets), and the caret/selection are synced from the view before every
/// edit, so motions need no model here.
struct Reference {
    text: String,
    caret: usize,
    selection: Range<usize>,
}

impl Reference {
    fn new(state: &EditorState) -> Self {
        Self {
            text: state.text(),
            caret: state.caret().offset,
            selection: state.selection().range(),
        }
    }

    fn sync(&mut self, state: &EditorState) {
        self.caret = state.caret().offset;
        self.selection = state.selection().range();
    }

    /// Start of the char (or CRLF pair) before `at`.
    fn prev_char(&self, at: usize) -> usize {
        if at == 0 {
            return 0;
        }
        let mut start = at - 1;
        while start > 0 && !self.text.is_char_boundary(start) {
            start -= 1;
        }
        if self.text.as_bytes()[start] == b'\n'
            && start > 0
            && self.text.as_bytes()[start - 1] == b'\r'
        {
            start -= 1;
        }
        start
    }

    /// End of the char (or CRLF pair) after `at`.
    fn next_char(&self, at: usize) -> usize {
        if at >= self.text.len() {
            return at;
        }
        let mut end = at + 1;
        while end < self.text.len() && !self.text.is_char_boundary(end) {
            end += 1;
        }
        if self.text.as_bytes()[at] == b'\r'
            && end < self.text.len()
            && self.text.as_bytes()[end] == b'\n'
        {
            end += 1;
        }
        end
    }

    fn apply(&mut self, command: &Command) {
        match command {
            Command::Insert(text) => {
                let range = if self.selection.is_empty() {
                    self.caret..self.caret
                } else {
                    self.selection.clone()
                };
                self.text.replace_range(range.clone(), text);
                self.caret = range.start + text.len();
            }
            Command::Backspace => {
                let range = if !self.selection.is_empty() {
                    self.selection.clone()
                } else {
                    let start = self.prev_char(self.caret);
                    start..self.caret
                };
                self.text.replace_range(range.clone(), "");
                self.caret = range.start;
            }
            Command::Delete => {
                let range = if !self.selection.is_empty() {
                    self.selection.clone()
                } else {
                    self.caret..self.next_char(self.caret)
                };
                self.text.replace_range(range.clone(), "");
                self.caret = range.start;
            }
            Command::Enter => {
                let range = if self.selection.is_empty() {
                    self.caret..self.caret
                } else {
                    self.selection.clone()
                };
                self.text.replace_range(range.clone(), "\n\n");
                self.caret = range.start + 2;
            }
            _ => return,
        }
        self.selection = self.caret..self.caret;
    }
}

fn is_edit(command: &Command) -> bool {
    matches!(
        command,
        Command::Insert(_) | Command::Backspace | Command::Delete | Command::Enter
    )
}

/// Short plain insert text (letters, spaces, sometimes a line break).
fn plain_insert(rng: &mut SplitMix64) -> String {
    const CHARS: &[char] = &['a', 'b', 'c', 'x', 'y', ' ', '\n'];
    let len = 1 + rng.below(3);
    (0..len).map(|_| CHARS[rng.below(CHARS.len())]).collect()
}

#[test]
fn edits_match_a_reference_string_model() {
    let mut rng = SplitMix64::new(0xED17_0014);
    for seed in 0..12u64 {
        let document = generate_plain_text(&mut rng);
        let mut state = state_with(&document, 40.0, 200.0);
        let mut reference = Reference::new(&state);
        for step in 0..250 {
            let command = match rng.below(100) {
                0..=39 => Command::Insert(plain_insert(&mut rng)),
                40..=59 => Command::Backspace,
                60..=74 => Command::Delete,
                75..=79 => Command::Enter,
                80..=89 => Command::Move(match rng.below(8) {
                    0 => Motion::Left,
                    1 => Motion::Right,
                    2 => Motion::Up,
                    3 => Motion::Down,
                    4 => Motion::WordLeft,
                    5 => Motion::WordRight,
                    6 => Motion::LineStart,
                    _ => Motion::LineEnd,
                }),
                _ => Command::Select(match rng.below(4) {
                    0 => Motion::Left,
                    1 => Motion::Right,
                    2 => Motion::WordLeft,
                    _ => Motion::WordRight,
                }),
            };
            if is_edit(&command) {
                reference.sync(&state);
            }
            state.apply(command.clone());
            if is_edit(&command) {
                reference.apply(&command);
                assert_eq!(
                    reference.text,
                    state.text(),
                    "seed {seed} step {step} after {command:?}"
                );
                if reference.caret != state.caret().offset {
                    let text = state.text();
                    let at = reference.caret.min(text.len());
                    let mut lo = at.saturating_sub(24);
                    while lo > 0 && !text.is_char_boundary(lo) {
                        lo -= 1;
                    }
                    let mut hi = (at + 24).min(text.len());
                    while hi < text.len() && !text.is_char_boundary(hi) {
                        hi += 1;
                    }
                    panic!(
                        "seed {seed} step {step} after {command:?}: reference caret {} vs view {:?}; selection {:?}; context {:?}",
                        reference.caret,
                        state.caret(),
                        state.selection(),
                        &text[lo..hi]
                    );
                }
            }
            assert_valid(&state);
        }
    }
}

#[test]
fn insert_then_backspace_round_trips_on_marked_documents() {
    let mut rng = SplitMix64::new(0x14B4_CC01);
    for seed in 0..10u64 {
        let document = generate_markdown(&mut rng);
        let mut state = state(&document);
        for _ in 0..40 {
            let text = state.text();
            let at = text
                .char_indices()
                .map(|(offset, _)| offset)
                .nth(rng.below(text.chars().count() + 1))
                .unwrap_or(text.len());
            state.set_caret(Caret::before(at));
            let before = state.text();
            state.apply(Command::Insert("x".to_string()));
            state.apply(Command::Backspace);
            assert_eq!(state.text(), before, "seed {seed} at {at}");
            assert_valid(&state);
        }
    }
}

#[test]
fn enter_then_two_backspaces_round_trips() {
    let mut state = state("ab");
    state.set_caret(Caret::before(1));
    state.apply(Command::Enter);
    assert_eq!(state.text(), "a\n\nb");
    state.apply(Command::Backspace);
    state.apply(Command::Backspace);
    assert_eq!(state.text(), "ab");
    assert_eq!(state.caret().offset, 1);
}

#[test]
fn enter_inside_code_inserts_one_break() {
    let mut state = state("```\nab\n```\n");
    state.set_caret(Caret::before(5)); // between `a` and `b` in the code
    state.apply(Command::Enter);
    assert_eq!(state.text(), "```\na\nb\n```\n");
}

#[test]
fn join_merges_lines_and_blocks() {
    let mut state = state("a\nb\n");
    state.set_caret(Caret::before(0));
    state.apply(Command::Join);
    assert_eq!(state.text(), "ab\n");
    assert_eq!(state.caret().offset, 1);

    let mut joined = common::state("a\n\nb\n");
    joined.set_caret(Caret::before(0));
    joined.apply(Command::Join);
    assert_eq!(joined.text(), "a\nb\n", "one break removed: one paragraph");
    joined.apply(Command::Join);
    assert_eq!(
        joined.text(),
        "ab\n",
        "the second join merges the paragraph"
    );
}

#[test]
fn backspace_at_block_start_joins_with_the_previous_block() {
    let mut state = state("one\n\ntwo\n");
    let start = state.index().block_byte_range(1).unwrap().start;
    state.set_caret(Caret::before(start));
    state.apply(Command::Backspace);
    assert_eq!(state.text(), "one\ntwo\n");
    assert_valid(&state);
}

#[test]
fn delete_at_block_end_joins_the_next_block() {
    let mut state = state("one\n\ntwo\n");
    let end = state.index().block_byte_range(0).unwrap().end;
    state.set_caret(Caret::before(end));
    state.apply(Command::Delete);
    assert_eq!(state.text(), "one\ntwo\n");
    assert_valid(&state);
}

#[test]
fn backspace_deletes_a_crlf_as_one_unit() {
    let mut state = state("a\r\nb\r\n");
    state.set_caret(Caret::before(3));
    state.apply(Command::Backspace);
    assert_eq!(state.text(), "ab\r\n");
    assert_eq!(state.caret().offset, 1);
}

#[test]
fn backspace_deletes_a_hidden_marker_atomically() {
    // `**b**`: the opening marker is two chars, so a one-char deletion would
    // leave half of it.
    let mut marker = state("**b**\n");
    marker.set_caret(Caret::before(2));
    marker.apply(Command::Backspace);
    assert_eq!(marker.text(), "b**\n", "the whole marker went, not half");
    assert_eq!(marker.caret().offset, 0);

    // A reference definition is never revealed: delete removes it whole.
    let mut definition = state("[ref]: /url\nnext\n");
    definition.apply(Command::Delete);
    assert!(
        !definition.text().contains("[ref]"),
        "{}",
        definition.text()
    );
}

#[test]
fn backspace_and_delete_remove_a_widget_whole() {
    let text = "x ![alt](pic.png) y\n";
    let widget = 2..17;
    assert_eq!(&text[widget.clone()], "![alt](pic.png)");

    // Backspace at the widget end: the caret reveals the widget as text, but
    // deletion still removes the whole construct.
    let mut at_end = state(text);
    at_end.set_caret(Caret::before(widget.end));
    at_end.apply(Command::Backspace);
    assert_eq!(at_end.text(), "x  y\n");
    assert_eq!(at_end.caret().offset, widget.start);

    // Delete at the widget start, same policy.
    let mut at_start = state(text);
    at_start.set_caret(Caret::before(widget.start));
    at_start.apply(Command::Delete);
    assert_eq!(at_start.text(), "x  y\n");
    assert_eq!(at_start.caret().offset, widget.start);
}

#[test]
fn delete_removes_the_selection_before_anything_else() {
    let mut state = state("hello world");
    state.set_selection(kern_view::Selection::new(
        Caret::before(0),
        Caret::before(5),
    ));
    state.apply(Command::Delete);
    assert_eq!(state.text(), " world");
    assert_eq!(state.caret().offset, 0);
    assert!(state.selection().is_collapsed());
}
