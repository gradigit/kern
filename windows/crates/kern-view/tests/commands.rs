//! The wider command surface: select-all, word delete, indent/outdent,
//! clipboard flavors and composition policy, plus document-boundary policy.

mod common;

use common::{assert_valid, state};
use kern_view::{Caret, Command, Composition, CopyFlavor, Motion, Selection};

#[test]
fn select_all_covers_the_document() {
    let mut state = state("one two\n\nthree");
    state.apply(Command::Move(Motion::Down));
    state.apply(Command::SelectAll);
    assert_eq!(state.selection().range(), 0..state.byte_len());
    assert_eq!(state.caret().offset, state.byte_len());
    state.apply(Command::Backspace);
    assert_eq!(state.text(), "");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "one two\n\nthree");
}

#[test]
fn word_delete_removes_whole_words() {
    let mut state = state("alpha beta gamma");
    state.set_caret(Caret::before(16)); // end of "gamma"
    state.apply(Command::DeleteWordBackward);
    assert_eq!(state.text(), "alpha beta ");
    state.apply(Command::DeleteWordBackward);
    assert_eq!(state.text(), "alpha ");
    state.set_caret(Caret::before(0));
    state.apply(Command::DeleteWordForward);
    assert_eq!(state.text(), "", "the word and its trailing separator");
    assert_valid(&state);
}

#[test]
fn word_delete_deletes_the_selection_first() {
    let mut state = state("alpha beta gamma");
    state.set_selection(Selection::new(Caret::before(0), Caret::before(5)));
    state.apply(Command::DeleteWordForward);
    assert_eq!(state.text(), " beta gamma");
}

#[test]
fn indent_and_outdent_change_the_caret_line() {
    let mut state = state("one\n  two\nthree\n");
    state.set_caret(Caret::before(6)); // at 't' of "two"
    state.apply(Command::Indent);
    assert_eq!(state.text(), "one\n      two\nthree\n");
    state.apply(Command::Outdent);
    assert_eq!(state.text(), "one\n  two\nthree\n");

    state.set_caret(Caret::before(0));
    state.apply(Command::Outdent);
    assert_eq!(
        state.text(),
        "one\n  two\nthree\n",
        "no leading spaces: no-op"
    );
    assert_valid(&state);
}

#[test]
fn copy_flavors_agree_with_source_and_display() {
    let mut state = state("a *em* b\n");
    // The head at 8 is outside the emphasis, so its markers stay hidden.
    state.set_selection(Selection::new(Caret::before(0), Caret::before(8)));
    assert_eq!(state.copy_text(CopyFlavor::Markdown), "a *em* b");
    assert_eq!(state.copy_text(CopyFlavor::Plain), "a em b");
    assert_eq!(state.selected_source(), "a *em* b");
    assert_eq!(state.selected_display_text(), "a em b");

    // Multibyte and astral text slice by UTF-16 units.
    let mut multibyte = common::state("é中🙂 x\n");
    multibyte.set_selection(Selection::new(Caret::before(0), Caret::before(11)));
    assert_eq!(multibyte.copy_text(CopyFlavor::Plain), "é中🙂 x");
}

#[test]
fn selection_covering_a_hidden_run_uses_its_ends_affinity() {
    // A reference definition is never revealed: all of it is hidden source,
    // its line break included, so the hidden span is the first 12 bytes.
    let text = "[ref]: /url\nnext\n";
    let hidden_end = 12;
    assert_eq!(&text[..hidden_end], "[ref]: /url\n");
    let mut state = state(text);
    state.set_selection(Selection::new(Caret::before(0), Caret::after(hidden_end)));
    assert_eq!(state.selection().range(), 0..hidden_end);
    assert_eq!(state.copy_text(CopyFlavor::Markdown), text[..hidden_end]);
    assert_eq!(state.copy_text(CopyFlavor::Plain), "");

    // Reversed selection: same range.
    state.set_selection(Selection::new(Caret::after(hidden_end), Caret::before(0)));
    assert_eq!(state.selection().range(), 0..hidden_end);
}

#[test]
fn composition_is_stored_and_cleared_by_edits() {
    let mut state = state("ab");
    state.set_caret(Caret::before(1));
    state.apply(Command::SetComposition(Some(Composition {
        display_range: 1..1,
        text: "に".to_string(),
    })));
    assert_eq!(state.composition().unwrap().text, "に");

    // A motion keeps it, an edit clears it.
    state.apply(Command::Move(Motion::Left));
    assert!(state.composition().is_some());
    state.apply(Command::Insert("x".to_string()));
    assert!(
        state.composition().is_none(),
        "an edit clears the composition"
    );

    state.apply(Command::SetComposition(Some(Composition {
        display_range: 0..0,
        text: "か".to_string(),
    })));
    state.apply(Command::SetComposition(None));
    assert!(state.composition().is_none(), "the shell can clear it");
}

#[test]
fn document_end_is_after_a_trailing_hidden_marker() {
    let text = "x *em*";
    let mut state = state(text);
    // `Before` at a hidden run normalizes to the run's start.
    state.set_caret(Caret::before(text.len()));
    assert_eq!(state.caret().offset, 5);
    // DocumentEnd asks for the true end, after the marker.
    state.apply(Command::Move(Motion::DocumentEnd));
    assert_eq!(state.caret().offset, text.len());
    state.apply(Command::Insert("!".to_string()));
    assert_eq!(state.text(), "x *em*!");
}

#[test]
fn a_gap_caret_acts_on_the_line_it_is_painted_on() {
    // A caret on a blank line is painted at the end of the previous block's
    // last line, and Join/Enter follow that painting.
    let mut state = state("a\n\nb\n");
    state.set_caret(Caret::before(2));
    state.apply(Command::Join);
    assert_eq!(state.text(), "a\nb\n");

    // Enter in the gap after a code block uses the code policy (one break).
    let mut code = common::state("```\nx\n```\n\npara\n");
    let gap = code.index().block_byte_range(0).unwrap().end;
    code.set_caret(Caret::after(gap));
    code.apply(Command::Enter);
    assert_eq!(code.text(), "```\nx\n```\n\n\npara\n");
}
