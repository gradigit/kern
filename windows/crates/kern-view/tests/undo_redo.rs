//! Undo/redo: grouping, redo invalidation and parity with a replayed command
//! log.

mod common;

use common::{assert_valid, generate_markdown, random_command, state};
use kern_core::rng::SplitMix64;
use kern_view::{Caret, Command, EditorState, Motion, Selection};

fn typed(text: &str) -> Vec<Command> {
    text.chars()
        .map(|ch| Command::Insert(ch.to_string()))
        .collect()
}

fn run(state: &mut EditorState, commands: &[Command]) {
    for command in commands {
        state.apply(command.clone());
    }
}

fn check_run(mut editor: EditorState, commands: &[Command], expected: &str) {
    let before = editor.text();
    let from = editor.selection();
    let mut trace = Vec::new();
    for cmd in commands {
        editor.apply(cmd.clone());
        assert_eq!(editor.last_edits().len(), 1);
        trace.extend_from_slice(editor.last_edits());
    }
    assert_eq!(editor.history().undo_len(), 1);
    assert_eq!(editor.text(), expected);
    let to = editor.selection();
    for _ in 0..2 {
        let revision = editor.index().revision();
        editor.apply(Command::Undo);
        assert_eq!(
            editor.index().revision(),
            revision + 1,
            "single index update"
        );
        assert_eq!(editor.text(), before);
        assert_eq!(editor.selection(), from);
        assert_eq!(editor.last_edits().len(), trace.len());
        for (undo, forward) in editor.last_edits().iter().zip(trace.iter().rev()) {
            assert_eq!(undo.range.start, forward.range.start);
            assert_eq!(undo.range.len(), forward.inserted.chars().count());
            assert_eq!(undo.inserted, forward.removed);
            assert_eq!(undo.removed, forward.inserted);
        }
        assert_valid(&editor);
        editor.apply(Command::Redo);
        assert_eq!(editor.index().revision(), revision + 2);
        assert_eq!(editor.last_edits(), trace);
        assert_eq!(editor.text(), expected);
        assert_eq!(editor.selection(), to);
        assert_valid(&editor);
    }
    editor.seal_history();
    assert!(editor.last_edits().is_empty());
}

#[test]
fn unicode_runs_update_the_index_once_and_replay_in_both_directions() {
    let word = "한🙂檔éz";
    for source in [true, false] {
        let mut insert = state("A B");
        insert.set_source_mode(source);
        insert.set_caret(Caret::before(2));
        check_run(insert, &typed(word), &format!("A {word}B"));
        for backwards in [true, false] {
            let mut delete = state(&format!("A {word}B"));
            delete.set_source_mode(source);
            delete.set_caret(Caret::before(if backwards { 2 + word.len() } else { 2 }));
            let cmd = if backwards {
                Command::Backspace
            } else {
                Command::Delete
            };
            check_run(delete, &vec![cmd; word.chars().count()], "A B");
        }
    }
}

#[test]
fn styled_typing_replays_inside_the_first_marker_pair() {
    use kern_view::InlineFormat::*;
    for (style, marker) in [
        (Bold, "**"),
        (Italic, "*"),
        (Strike, "~~"),
        (Code, "\u{60}"),
    ] {
        let mut editor = state("");
        editor.set_reveal_syntax(false);
        editor.apply(Command::ToggleFormat(style));
        check_run(editor, &typed("한🖤aé"), &format!("{marker}한🖤aé{marker}"));
    }
}

#[test]
fn long_history_runs_keep_rebased_links_without_a_global_resolution() {
    let text = format!(
        "prefix\n\n{}[word][id]\n\n[id]: /page\n",
        "content\n\n".repeat(1024)
    );
    let mut editor = state(&text);
    for _ in 0..156 {
        editor.apply(Command::Insert("한".into()));
    }
    for command in [Command::Undo, Command::Redo] {
        editor.apply(command);
        assert_eq!(editor.last_edits().len(), 156);
        assert!(editor.index().cached_definitions().is_none());
        assert_eq!(
            editor.markdown_definitions().unwrap(),
            &kern_core::DefinitionMap::from_index(editor.index())
        );
    }
}

#[test]
fn a_typed_run_is_one_undo_step() {
    let mut state = state("");
    run(&mut state, &typed("abc"));
    assert_eq!(state.text(), "abc");
    assert_eq!(state.history().undo_len(), 1, "the run is one step");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "");
    state.apply(Command::Redo);
    assert_eq!(state.text(), "abc");
}

#[test]
fn a_motion_seals_the_run() {
    let mut state = state("");
    run(&mut state, &typed("ab"));
    state.apply(Command::Move(Motion::Left));
    run(&mut state, &typed("c"));
    assert_eq!(state.text(), "acb");
    assert_eq!(state.history().undo_len(), 2);
    state.apply(Command::Undo);
    assert_eq!(state.text(), "ab");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "");
}

#[test]
fn a_backspace_run_is_one_step() {
    let mut state = state("abcdef");
    state.set_caret(Caret::before(6));
    state.apply(Command::Backspace);
    state.apply(Command::Backspace);
    state.apply(Command::Backspace);
    assert_eq!(state.text(), "abc");
    assert_eq!(state.history().undo_len(), 1);
    state.apply(Command::Undo);
    assert_eq!(state.text(), "abcdef");
}

#[test]
fn a_delete_run_is_one_step_and_keeps_the_caret() {
    let mut state = state("abcdef");
    state.set_caret(Caret::before(2));
    state.apply(Command::Delete);
    state.apply(Command::Delete);
    assert_eq!(state.text(), "abef");
    assert_eq!(state.caret().offset, 2, "delete keeps the caret");
    assert_eq!(state.history().undo_len(), 1);
    state.apply(Command::Undo);
    assert_eq!(state.text(), "abcdef");
}

#[test]
fn a_multiline_insert_and_enter_are_their_own_steps() {
    let mut state = state("x");
    state.set_caret(Caret::before(1));
    state.apply(Command::Insert("a\nb".to_string()));
    state.apply(Command::Enter);
    state.apply(Command::Insert("c".to_string()));
    state.apply(Command::Insert("d".to_string()));
    assert_eq!(state.text(), "xa\nb\n\ncd");
    assert_eq!(state.history().undo_len(), 3);
    state.apply(Command::Undo);
    assert_eq!(state.text(), "xa\nb\n\n");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "xa\nb");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "x");
}

#[test]
fn a_new_edit_clears_redo() {
    let mut state = state("");
    run(&mut state, &typed("a"));
    state.apply(Command::Undo);
    assert!(state.can_redo());
    run(&mut state, &typed("b"));
    assert!(!state.can_redo(), "the redo branch is gone");
    assert_eq!(state.text(), "b");
}

#[test]
fn undo_restores_caret_and_selection() {
    let mut state = state("hello world");
    state.set_selection(Selection::new(Caret::before(6), Caret::before(11)));
    let selection = state.selection();
    state.apply(Command::Insert("there".to_string()));
    assert_eq!(state.text(), "hello there");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "hello world");
    assert_eq!(state.selection(), selection, "the selection came back");
    assert_eq!(state.caret().offset, 11);
}

#[test]
fn sealing_a_run_starts_a_new_undo_step() {
    let mut state = state("");
    state.apply(Command::Insert("a".to_string()));
    state.seal_history();
    state.apply(Command::Insert("b".to_string()));
    assert_eq!(state.text(), "ab");
    assert_eq!(state.history().undo_len(), 2, "the seal split the run");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "a");

    // The command form is the same boundary.
    state.apply(Command::Redo);
    state.apply(Command::Insert("c".to_string()));
    state.apply(Command::SealHistory);
    state.apply(Command::Insert("d".to_string()));
    assert_eq!(state.history().undo_len(), 4);
    state.apply(Command::Undo);
    assert_eq!(state.text(), "abc");
}

#[test]
fn undo_and_redo_at_the_ends_are_no_ops() {
    let mut state = state("abc");
    let text = state.text();
    state.apply(Command::Undo);
    assert_eq!(state.text(), text);
    state.apply(Command::Redo);
    assert_eq!(state.text(), text);
}

#[test]
fn undo_all_then_redo_all_restores_both_ends() {
    let mut rng = SplitMix64::new(0x0DD0_0014);
    for seed in 0..6u64 {
        let document = generate_markdown(&mut rng);
        let mut state = state(&document);
        let initial = state.text();
        let mut log = Vec::new();
        // Snapshots after every command: (undo depth, text).
        let mut snapshots: Vec<(usize, String)> = vec![(0, initial.clone())];
        for _ in 0..80 {
            let command = random_command(&mut rng, &state);
            log.push(command.clone());
            state.apply(command);
            assert_valid(&state);
            snapshots.push((state.history().undo_len(), state.text()));
        }
        let final_text = state.text();
        let final_caret = state.caret();

        // The redo branch tip: redo everything pending (the log may end in the
        // middle of an undo run).
        while state.can_redo() {
            state.apply(Command::Redo);
        }
        let tip_text = state.text();

        // Undo everything: the text walks back through the checkpoints, one
        // undo depth at a time, down to the initial document.
        while state.can_undo() {
            state.apply(Command::Undo);
            assert_valid(&state);
            let depth = state.history().undo_len();
            if let Some((_, expected)) = snapshots.iter().rev().find(|(undo, _)| *undo == depth) {
                assert_eq!(
                    &state.text(),
                    expected,
                    "seed {seed}: undo to depth {depth}"
                );
            }
        }
        assert_eq!(
            state.text(),
            initial,
            "seed {seed}: undo restores the start"
        );

        // Redo everything: back to the branch tip's text. The caret after a
        // redo is the last edit's, not a later motion's, so only text is
        // compared.
        while state.can_redo() {
            state.apply(Command::Redo);
            assert_valid(&state);
        }
        assert_eq!(state.text(), tip_text, "seed {seed}: redo restores the tip");

        // Replaying the same log from scratch is deterministic.
        let mut replay = state_from(&document);
        for command in &log {
            replay.apply(command.clone());
        }
        assert_eq!(replay.text(), final_text, "seed {seed}: replay parity");
        assert_eq!(replay.caret(), final_caret, "seed {seed}: replay caret");
    }
}

fn state_from(document: &str) -> EditorState {
    EditorState::from_text(document, 40.0, 200.0)
}
