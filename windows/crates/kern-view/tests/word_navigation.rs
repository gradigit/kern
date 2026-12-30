//! Word commands should see what the user sees. The source view has
//! separate, literal word boundaries.
mod common;

use common::{assert_valid, state};
use kern_view::{Caret, Command, Motion};

#[test]
fn word_motion_crosses_a_link_without_stopping_inside_its_destination() {
    for link in [
        "[reader](https://example.org/hidden/path)",
        "[**reader**](other.md \"more info\")",
        "**reader**",
        "[reader][id]",
    ] {
        let source = format!("start {link} next\n\n[id]: https://example.org/test\n");
        let word = source.find("reader").unwrap();
        let next = source.find("next").unwrap();
        let mut editor = state(&source);
        editor.set_reveal_syntax(false);
        for (motion, expected) in [
            (Motion::WordRight, word),
            (Motion::WordRight, next),
            (Motion::WordLeft, word),
            (Motion::WordLeft, 0),
        ] {
            editor.apply(Command::Move(motion));
            assert_eq!(editor.caret().offset, expected, "{link} {motion:?}");
            assert_valid(&editor);
        }
    }
}

#[test]
fn word_delete_leaves_no_fragment_of_a_hidden_link_and_undo_is_exact() {
    for link in [
        "[reader](https://example.org/hidden/path)",
        "[**reader**](other.md \"more info\")",
        "**reader**",
        "[reader][id]",
    ] {
        let source = format!("start {link} next\n\n[id]: https://example.org/test\n");
        for (word, command) in [
            ("reader", Command::DeleteWordForward),
            ("next", Command::DeleteWordBackward),
        ] {
            let mut editor = state(&source);
            editor.set_reveal_syntax(false);
            editor.set_caret(Caret::before(source.find(word).unwrap()));
            let caret = editor.caret();
            editor.apply(command);
            assert_eq!(
                editor.text(),
                "start next\n\n[id]: https://example.org/test\n",
                "{link} {word}"
            );
            assert_valid(&editor);
            editor.apply(Command::Undo);
            assert_eq!(editor.text(), source);
            assert_eq!(editor.caret(), caret);
        }
    }
}

#[test]
fn objects_are_single_words_and_adjacent_syntax_survives() {
    for object in ["![picture](other.png)", "$x^2$"] {
        let source = format!("start {object} **next** end");
        let next = source.find("next").unwrap();
        for forward in [true, false] {
            let mut editor = state(&source);
            editor.set_reveal_syntax(false);
            editor.set_caret(Caret::before(if forward { 6 } else { next }));
            editor.apply(Command::Move(if forward {
                Motion::WordRight
            } else {
                Motion::WordLeft
            }));
            // A formula's visible unit starts immediately after the opening
            // dollar. Its dollar markers have zero display width.
            let start = 6 + usize::from(object.starts_with('$'));
            assert_eq!(
                editor.caret().offset,
                if forward { next } else { start },
                "{object} {forward}"
            );
            editor.set_caret(Caret::before(if forward { 6 } else { next }));
            editor.apply(if forward {
                Command::DeleteWordForward
            } else {
                Command::DeleteWordBackward
            });
            assert_eq!(editor.text(), "start **next** end", "{object} {forward}");
            editor.apply(Command::Undo);
            assert_eq!(editor.text(), source);
        }
    }
}

#[test]
fn an_empty_word_extent_at_a_line_boundary_uses_ordinary_line_joining() {
    for (pos, command) in [
        (3, Command::DeleteWordForward),
        (4, Command::DeleteWordBackward),
    ] {
        let mut editor = state("one\ntwo");
        editor.set_reveal_syntax(false);
        editor.set_caret(Caret::before(pos));
        editor.apply(command);
        assert_eq!(editor.text(), "onetwo");
        editor.apply(Command::Undo);
        assert_eq!(editor.text(), "one\ntwo");
    }
}

#[test]
fn a_single_long_word_crosses_layout_pages_in_both_directions() {
    let word = "a".repeat(101_000);
    let source = format!("lead {word} next");
    let mut editor = state(&source);
    editor.set_reveal_syntax(false);
    assert_eq!(editor.word_range_at(55_000), 5..5 + word.len());
    editor.set_caret(Caret::before(5));
    editor.apply(Command::Move(Motion::WordRight));
    assert_eq!(editor.caret().offset, 6 + word.len());
    editor.apply(Command::Move(Motion::WordLeft));
    assert_eq!(editor.caret().offset, 5);
    assert_valid(&editor);
}

#[test]
fn a_word_in_rendered_text_can_cross_inline_styling() {
    let source = "start pre**view**er next";
    let mut editor = state(source);
    editor.set_reveal_syntax(false);
    for needle in ["pre", "view", "er next"] {
        editor.select_word(source.find(needle).unwrap());
        assert_eq!(editor.selected_text(), "previewer", "{needle}");
        assert_eq!(editor.selected_source(), "pre**view**er");
    }
    editor.set_caret(Caret::before(6));
    editor.apply(Command::Move(Motion::WordRight));
    assert_eq!(editor.caret().offset, source.find("next").unwrap());
    editor.set_source_mode(true);
    editor.select_word(source.find("view").unwrap());
    assert_eq!(editor.selected_source(), "view");
}
