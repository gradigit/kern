//! Seeded random command replay: after every command the state must satisfy
//! its invariants and its text must equal an independent `String` model, and a
//! full undo/redo cycle must return to both ends.

mod common;

use common::{
    assert_caret_legal, assert_layout_is_fresh, assert_valid, generate_markdown,
    generate_markdown_with_multiline_definitions, random_command, state_with,
};
use kern_core::rng::SplitMix64;
use kern_view::{AppliedEdit, Caret, Command};

/// Apply the state's primitive edits of one command to the reference model.
///
/// The edits' ranges are char offsets (the block index's addressing), the
/// model is a `String` indexed by bytes: convert through the model itself.
fn replay(model: &mut String, edits: &[AppliedEdit], context: &str) {
    for edit in edits {
        let to_byte = |char_offset: usize| {
            model
                .char_indices()
                .map(|(byte, _)| byte)
                .chain(std::iter::once(model.len()))
                .nth(char_offset)
                .unwrap_or_else(|| {
                    panic!(
                        "{context}: char offset {char_offset} is past the model end {}",
                        model.len()
                    )
                })
        };
        let range = to_byte(edit.range.start)..to_byte(edit.range.end);
        assert_eq!(
            &model[range.clone()],
            edit.removed.as_str(),
            "{context}: the reference model disagrees about the removed text at {:?}",
            edit.range
        );
        model.replace_range(range, &edit.inserted);
    }
}

#[test]
fn seeded_random_command_replay_keeps_invariants() {
    let mut rng = SplitMix64::new(0x2A4D_0014);
    let widths = [13.5f32, 40.0, 97.0];
    for seed in 0..6u64 {
        let document = generate_markdown(&mut rng);
        let mut state = state_with(&document, widths[seed as usize % widths.len()], 160.0);
        let initial = state.text();
        // Independent document model: a plain String fed with the primitive
        // edits the state reports after every command.
        let mut model = initial.clone();
        for step in 0..150 {
            let command = random_command(&mut rng, &state);
            state.apply(command.clone());
            replay(
                &mut model,
                state.last_edits(),
                &format!("seed {seed} step {step}"),
            );
            assert_eq!(
                model,
                state.text(),
                "seed {seed} step {step} after {command:?}"
            );
            assert_valid(&state);
            assert_caret_legal(&state, state.caret());
            assert_caret_legal(&state, state.selection().anchor);
            assert_caret_legal(&state, state.selection().head);
            let range = state.selection().range();
            assert!(range.start <= range.end, "selection ordered");
            assert!(state.caret().offset <= state.byte_len(), "caret in bounds");
            assert!(
                state.scroll() >= 0.0,
                "scroll is never negative: {}",
                state.scroll()
            );
            assert_layout_is_fresh(&state);
        }
        let final_text = state.text();
        assert_eq!(model, final_text, "seed {seed}: the model tracks the end");
        while state.can_undo() {
            state.apply(Command::Undo);
            replay(&mut model, state.last_edits(), &format!("seed {seed} undo"));
            assert_eq!(model, state.text(), "seed {seed}: undo model");
            assert_valid(&state);
        }
        assert_eq!(
            state.text(),
            initial,
            "seed {seed}: undo restores the start"
        );
        assert_eq!(model, initial, "seed {seed}: the model restores the start");
        while state.can_redo() {
            state.apply(Command::Redo);
            replay(&mut model, state.last_edits(), &format!("seed {seed} redo"));
            assert_eq!(model, state.text(), "seed {seed}: redo model");
            assert_valid(&state);
        }
        // Text parity holds; the caret after redo is the one of the last edit,
        // not of later (non-undoable) motions.
        assert_eq!(
            state.text(),
            final_text,
            "seed {seed}: redo restores the end"
        );
        assert_caret_legal(&state, state.caret());
    }
}

/// Same replay as the invariant test, on documents whose multi-line labels
/// make definition spans cross block boundaries - the class that
/// under-invalidated the old `]:`-based definitions stamp.
#[test]
fn seeded_replay_with_multiline_definitions_matches_a_fresh_layout() {
    let mut rng = SplitMix64::new(0x4D1F_0016);
    for _seed in 0..4u64 {
        let document = generate_markdown_with_multiline_definitions(&mut rng);
        let mut state = state_with(&document, 37.0, 160.0);
        for _ in 0..120 {
            let command = random_command(&mut rng, &state);
            state.apply(command);
            assert_valid(&state);
            assert_caret_legal(&state, state.caret());
            assert_layout_is_fresh(&state);
        }
    }
}

#[test]
fn seeded_random_motions_stay_on_legal_stops() {
    let mut rng = SplitMix64::new(0x3B3B_0014);
    for seed in 0..4u64 {
        let document = generate_markdown(&mut rng);
        let mut state = state_with(&document, 40.0, 120.0);
        state.set_caret(Caret::before(0));
        for _ in 0..120 {
            let command = match rng.below(10) {
                0..=7 => Command::Move(common::random_motion(&mut rng)),
                8 => Command::Select(common::random_motion(&mut rng)),
                _ => Command::Scroll(rng.below(400) as f32 - 200.0),
            };
            state.apply(command);
            assert_valid(&state);
            assert_caret_legal(&state, state.caret());
        }
        assert_eq!(
            state.index().blocks().len(),
            state.layout().block_count(),
            "seed {seed}: the layout tracks the index"
        );
    }
}
