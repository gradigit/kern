//! Undo/redo history with documented grouping.
//!
//! # Grouping
//!
//! One undo step is one *run* of the same kind of edit, not necessarily one
//! command:
//!
//! - consecutive single-line [`Insert`](crate::Command::Insert) commands that
//!   type forward (each starts where the previous insertion ended) form one
//!   step;
//! - consecutive [`Backspace`](crate::Command::Backspace) commands that delete
//!   backwards (each removes the unit right before the previous one) form one
//!   step;
//! - consecutive [`Delete`](crate::Command::Delete) commands at the same
//!   position form one step;
//! - every other edit - Enter, Join, a multi-line insert, an insert that
//!   replaced a selection - is its own step;
//! - any non-edit command (motion, select, scroll, ...), and undo/redo itself,
//!   seals the open run, so `type "ab", left, type "c"` is three steps:
//!   `ab`, `c`... and the `ab` is one.
//!
//! A new edit clears the redo stack.

use std::ops::Range;

/// One reversible primitive edit, in char offsets of the document at the time
/// it was applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditRecord {
    /// Char offset where the edit started.
    pub(crate) start: usize,
    /// Text the edit removed.
    pub(crate) removed: String,
    /// Text the edit inserted.
    pub(crate) inserted: String,
    /// Caret before the edit.
    pub(crate) caret_before: crate::Caret,
    /// Selection before the edit.
    pub(crate) selection_before: crate::Selection,
    /// Caret after the edit.
    pub(crate) caret_after: crate::Caret,
    /// Selection after the edit.
    pub(crate) selection_after: crate::Selection,
}

impl EditRecord {
    /// Number of chars the edit inserted.
    fn inserted_len(&self) -> usize {
        self.inserted.chars().count()
    }

    /// Number of chars the edit removed.
    fn removed_len(&self) -> usize {
        self.removed.chars().count()
    }

    /// The edit as applied forward: `removed` was replaced by `inserted`.
    pub(crate) fn applied(&self) -> AppliedEdit {
        AppliedEdit {
            range: self.start..self.start + self.removed_len(),
            removed: self.removed.clone(),
            inserted: self.inserted.clone(),
        }
    }

    /// The edit as applied by undo: `inserted` is replaced by `removed`.
    pub(crate) fn undone(&self) -> AppliedEdit {
        AppliedEdit {
            range: self.start..self.start + self.inserted_len(),
            removed: self.inserted.clone(),
            inserted: self.removed.clone(),
        }
    }

    /// The edit as applied by redo (the same as the forward application).
    pub(crate) fn redone(&self) -> AppliedEdit {
        self.applied()
    }

    /// Whether `next` continues this record's run of `kind`.
    pub(crate) fn continues(&self, next: &EditRecord, kind: GroupKind) -> bool {
        match kind {
            GroupKind::Insert => {
                self.removed.is_empty()
                    && next.removed.is_empty()
                    && !self.inserted.contains('\n')
                    && !next.inserted.contains('\n')
                    && (self.start + self.inserted_len() == next.start
                        // The first styled character inserts both markers and
                        // parks the caret just before the closing delimiter.
                        || (self.start < next.start
                            && next.start < self.start + self.inserted_len()
                            && self.caret_after == next.caret_before))
            }
            GroupKind::Backspace => {
                next.inserted.is_empty()
                    && !self.removed.contains('\n')
                    && !next.removed.contains('\n')
                    && next.start + next.removed_len() == self.start
            }
            GroupKind::Delete => {
                next.inserted.is_empty()
                    && !self.removed.contains('\n')
                    && !next.removed.contains('\n')
                    && next.start == self.start
            }
            GroupKind::None => false,
        }
    }
}

/// Which run an edit can extend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupKind {
    Insert,
    Backspace,
    Delete,
    /// Never grouped (Enter, Join, word delete, indent, multi-line insert,
    /// selection replacement).
    None,
}

/// One primitive edit a command applied to the document, as a replayable
/// trace.
///
/// `range` is a char range of the document at the moment the edit applied;
/// the model text there was `removed` and became `inserted`.
/// [`EditorState::last_edits`](crate::EditorState::last_edits) returns the
/// edits of the last command in application order, so a test can replay a
/// command trace against an independent `String` model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedEdit {
    /// Char range replaced in the document at that moment.
    pub range: Range<usize>,
    /// Text removed (the model's slice at `range`).
    pub removed: String,
    /// Text inserted.
    pub inserted: String,
}

/// One undo step: the primitive edits it reverses, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HistoryStep {
    pub(crate) records: Vec<EditRecord>,
}

/// Undo and redo stacks.
#[derive(Debug, Clone, Default)]
pub struct History {
    pub(crate) undo: Vec<HistoryStep>,
    pub(crate) redo: Vec<HistoryStep>,
    /// The run the next edit may extend.
    pub(crate) open: Option<GroupKind>,
}

impl History {
    /// An empty history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of undo steps.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Number of redo steps.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Whether an undo step exists.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether a redo step exists.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Seal the open run: the next edit starts a new step.
    pub(crate) fn seal(&mut self) {
        self.open = None;
    }

    /// Record one applied edit, extending the open run when `kind` allows.
    pub(crate) fn record(&mut self, record: EditRecord, kind: GroupKind) {
        self.redo.clear();
        let continues = kind != GroupKind::None
            && self.open == Some(kind)
            && self
                .undo
                .last()
                .and_then(|step| step.records.last())
                .is_some_and(|previous| previous.continues(&record, kind));
        if continues {
            self.undo
                .last_mut()
                .expect("an open run has a step")
                .records
                .push(record);
        } else {
            self.undo.push(HistoryStep {
                records: vec![record],
            });
        }
        self.open = if kind == GroupKind::None {
            None
        } else {
            Some(kind)
        };
    }

    /// Move the newest undo step to the redo stack, returning it.
    pub(crate) fn begin_undo(&mut self) -> Option<HistoryStep> {
        self.seal();
        let step = self.undo.pop()?;
        Some(step)
    }

    /// Push an undone step (or a redone one) onto the other stack.
    pub(crate) fn finish_undo(&mut self, step: HistoryStep) {
        self.redo.push(step);
    }

    /// Move the newest redo step back to the undo stack, returning it.
    pub(crate) fn begin_redo(&mut self) -> Option<HistoryStep> {
        self.seal();
        self.redo.pop()
    }

    /// Push a redone step back onto the undo stack.
    pub(crate) fn finish_redo(&mut self, step: HistoryStep) {
        self.undo.push(step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Caret, Selection};

    fn record(start: usize, removed: &str, inserted: &str) -> EditRecord {
        EditRecord {
            start,
            removed: removed.to_string(),
            inserted: inserted.to_string(),
            caret_before: Caret::before(0),
            selection_before: Selection::caret(Caret::before(0)),
            caret_after: Caret::before(0),
            selection_after: Selection::caret(Caret::before(0)),
        }
    }

    #[test]
    fn forward_typing_continues_and_backspacing_continues() {
        let typed = record(3, "", "a");
        assert!(typed.continues(&record(4, "", "b"), GroupKind::Insert));
        assert!(!typed.continues(&record(5, "", "b"), GroupKind::Insert));
        assert!(!typed.continues(&record(4, "", "b\n"), GroupKind::Insert));

        let deleted = record(4, "a", "");
        assert!(deleted.continues(&record(3, "b", ""), GroupKind::Backspace));
        assert!(!deleted.continues(&record(2, "b", ""), GroupKind::Backspace));
    }

    #[test]
    fn recording_groups_and_clears_redo() {
        let mut history = History::new();
        history.record(record(0, "", "a"), GroupKind::Insert);
        history.record(record(1, "", "b"), GroupKind::Insert);
        assert_eq!(history.undo_len(), 1, "a typed run is one step");
        history.record(record(2, "", "c"), GroupKind::None);
        assert_eq!(history.undo_len(), 2);
        let step = history.begin_undo().expect("a step");
        history.finish_undo(step);
        assert!(history.can_redo());
        history.record(record(3, "", "d"), GroupKind::Insert);
        assert!(!history.can_redo(), "a new edit clears redo");
    }
}
