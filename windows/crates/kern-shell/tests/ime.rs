//! Headless IME message state machine: the message origin decides what is
//! suppressed, so the committed text is never inserted twice (and never lost
//! on the composition path).

use kern_shell::{ImeMessage, ImeState, ImeTransition};

fn run(state: &mut ImeState, messages: &[ImeMessage]) -> Vec<ImeTransition> {
    messages
        .iter()
        .map(|&message| state.handle(message))
        .collect()
}

#[test]
fn result_commit_suppresses_character_echoes_until_end() {
    let mut state = ImeState::default();
    assert_eq!(
        state.handle(ImeMessage::StartComposition),
        ImeTransition::Start
    );
    assert_eq!(
        state.handle(ImeMessage::Composition {
            update: true,
            commit: false
        }),
        ImeTransition::Update
    );
    assert_eq!(
        state.handle(ImeMessage::Composition {
            update: false,
            commit: true
        }),
        ImeTransition::Commit
    );
    // The view's composition is already cleared by the commit, but the IME's
    // character echoes follow it: they are suppressed by message origin.
    assert_eq!(
        state.handle(ImeMessage::ImeChar),
        ImeTransition::SuppressChar
    );
    assert_eq!(state.handle(ImeMessage::Char), ImeTransition::SuppressChar);
    assert_eq!(
        state.handle(ImeMessage::EndComposition),
        ImeTransition::Cancel
    );
    assert_eq!(state.handle(ImeMessage::Char), ImeTransition::Pass);
}

#[test]
fn provisional_composition_suppresses_characters() {
    let mut state = ImeState::default();
    state.handle(ImeMessage::StartComposition);
    state.handle(ImeMessage::Composition {
        update: true,
        commit: false,
    });
    assert_eq!(state.handle(ImeMessage::Char), ImeTransition::SuppressChar);
    assert_eq!(
        state.handle(ImeMessage::ImeChar),
        ImeTransition::SuppressChar
    );
    state.handle(ImeMessage::EndComposition);
    assert_eq!(state.handle(ImeMessage::Char), ImeTransition::Pass);
}

#[test]
fn a_result_without_start_still_suppresses() {
    // Some IMEs deliver the result without an explicit start message.
    let mut state = ImeState::default();
    assert_eq!(
        state.handle(ImeMessage::Composition {
            update: false,
            commit: true
        }),
        ImeTransition::Commit
    );
    assert!(state.result_pending());
    assert_eq!(state.handle(ImeMessage::Char), ImeTransition::SuppressChar);
    assert_eq!(
        state.handle(ImeMessage::EndComposition),
        ImeTransition::Cancel
    );
    assert!(!state.result_pending());
    assert_eq!(state.handle(ImeMessage::ImeChar), ImeTransition::Pass);
}

#[test]
fn a_result_and_the_next_composition_can_share_a_message() {
    let mut state = ImeState::default();
    assert_eq!(
        state.handle(ImeMessage::Composition {
            update: true,
            commit: true
        }),
        ImeTransition::CommitAndUpdate,
        "commit first, then show any nonempty provisional string"
    );
}

#[test]
fn a_composition_message_without_flags_dispatches_nothing() {
    let mut state = ImeState::default();
    assert_eq!(
        state.handle(ImeMessage::Composition {
            update: false,
            commit: false
        }),
        ImeTransition::Pass
    );
    assert!(!state.is_composing());
}

#[test]
fn end_without_composition_dispatches_nothing() {
    let mut state = ImeState::default();
    assert_eq!(
        state.handle(ImeMessage::EndComposition),
        ImeTransition::Pass
    );
    assert!(!state.is_composing());
    assert!(!state.result_pending());
}

#[test]
fn a_full_sequence_is_classified_message_by_message() {
    // The documented order: start, provisional updates, result, character
    // echoes, end, then ordinary typing.
    let messages = [
        ImeMessage::StartComposition,
        ImeMessage::Composition {
            update: true,
            commit: false,
        },
        ImeMessage::Composition {
            update: true,
            commit: false,
        },
        ImeMessage::Composition {
            update: false,
            commit: true,
        },
        ImeMessage::ImeChar,
        ImeMessage::Char,
        ImeMessage::EndComposition,
        ImeMessage::Char,
    ];
    let mut state = ImeState::default();
    assert_eq!(
        run(&mut state, &messages),
        vec![
            ImeTransition::Start,
            ImeTransition::Update,
            ImeTransition::Update,
            ImeTransition::Commit,
            ImeTransition::SuppressChar,
            ImeTransition::SuppressChar,
            ImeTransition::Cancel,
            ImeTransition::Pass,
        ]
    );
}
