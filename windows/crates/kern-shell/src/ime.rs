//! The IME side of the message loop, independent of Win32.
//!
//! The host translates `WM_IME_*` and character messages into [`ImeMessage`]s
//! and asks [`ImeState`] what to do. Keeping the message state here - and not
//! in the window procedure - makes the message-order policy, the part that
//! decides whether a character is inserted twice or lost, testable on any
//! platform.
//!
//! # Why a separate state
//!
//! The view's composition is cleared synchronously by a `GCS_RESULTSTR`
//! commit, but the IME may still deliver the matching `WM_IME_CHAR`/`WM_CHAR`
//! afterwards, before `WM_IME_ENDCOMPOSITION`. Guarding character messages on
//! the view's composition would let those through (double insert) or swallow
//! them while composing (loss). [`ImeState`] tracks the *message* origin
//! instead: every character message between the first composition message
//! and `WM_IME_ENDCOMPOSITION` is IME-originated and suppressed, and the text
//! itself is delivered once through the composition/commit path.

/// One IME-relevant window message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeMessage {
    /// `WM_IME_STARTCOMPOSITION`.
    StartComposition,
    /// `WM_IME_COMPOSITION`, with the `GCS_*` flags it carried.
    Composition {
        /// The message carried `GCS_COMPSTR` (provisional string).
        update: bool,
        /// The message carried `GCS_RESULTSTR` (final string).
        commit: bool,
    },
    /// `WM_IME_ENDCOMPOSITION`.
    EndComposition,
    /// `WM_CHAR`.
    Char,
    /// `WM_IME_CHAR`.
    ImeChar,
}

/// What the host does with one IME message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeTransition {
    /// Dispatch `CompositionEvent::Start`.
    Start,
    /// Dispatch `CompositionEvent::Update` with the `GCS_COMPSTR` text.
    Update,
    /// Dispatch `CompositionEvent::Commit` with the `GCS_RESULTSTR` text.
    Commit,
    /// Finalize the prior string, then display the next composition.
    CommitAndUpdate,
    /// Dispatch `CompositionEvent::Cancel`.
    Cancel,
    /// Swallow the character message: the IME already delivered its text.
    SuppressChar,
    /// Let the message through (the default window procedure).
    Pass,
}

/// The IME message state: whether a composition is in flight and whether a
/// committed result may still echo character messages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImeState {
    /// Between the first composition message and `EndComposition`.
    composing: bool,
    /// A `GCS_RESULTSTR` commit happened: the IME may still echo the same
    /// text as `WM_IME_CHAR`/`WM_CHAR` before `EndComposition`.
    result_pending: bool,
}

impl ImeState {
    /// Feed one message and get the action for it.
    pub fn handle(&mut self, message: ImeMessage) -> ImeTransition {
        match message {
            ImeMessage::StartComposition => {
                self.composing = true;
                ImeTransition::Start
            }
            ImeMessage::Composition { update, commit } => {
                // A composition message without an explicit start still
                // means a composition is live.
                if commit {
                    self.composing = true;
                    self.result_pending = true;
                    if update {
                        ImeTransition::CommitAndUpdate
                    } else {
                        ImeTransition::Commit
                    }
                } else if update {
                    self.composing = true;
                    ImeTransition::Update
                } else {
                    ImeTransition::Pass
                }
            }
            ImeMessage::EndComposition => {
                let was_live = self.composing || self.result_pending;
                self.composing = false;
                self.result_pending = false;
                if was_live {
                    ImeTransition::Cancel
                } else {
                    ImeTransition::Pass
                }
            }
            ImeMessage::Char | ImeMessage::ImeChar => {
                if self.composing || self.result_pending {
                    ImeTransition::SuppressChar
                } else {
                    ImeTransition::Pass
                }
            }
        }
    }

    /// Whether a composition is in flight.
    pub fn is_composing(&self) -> bool {
        self.composing
    }

    /// Whether a committed result may still echo a character message.
    pub fn result_pending(&self) -> bool {
        self.result_pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_passes_characters() {
        let mut state = ImeState::default();
        assert_eq!(state.handle(ImeMessage::Char), ImeTransition::Pass);
        assert_eq!(state.handle(ImeMessage::ImeChar), ImeTransition::Pass);
        assert_eq!(
            state.handle(ImeMessage::EndComposition),
            ImeTransition::Pass,
            "ending nothing dispatches nothing"
        );
    }
}
