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

use std::{borrow::Cow, ops::Range};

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

/// Store the two byte streams once per run. The first edit starts at
/// offset zero in each stream. Subsequent edits need just their offsets
/// and their original document position. Only the outer selections and
/// carets can be reached by Undo or Redo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HistoryStep {
    pub record: EditRecord,
    more: Vec<Cut>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cut {
    start: usize,
    removed: usize,
    inserted: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Change<'a> {
    pub start: usize,
    pub removed: &'a str,
    pub inserted: &'a str,
}

impl HistoryStep {
    fn push(&mut self, next: EditRecord) {
        let run = &mut self.record;
        self.more.push(Cut {
            start: next.start,
            removed: run.removed.len(),
            inserted: run.inserted.len(),
        });
        run.removed.push_str(&next.removed);
        run.inserted.push_str(&next.inserted);
        run.caret_after = next.caret_after;
        run.selection_after = next.selection_after;
    }

    fn at(&self, n: usize) -> Change<'_> {
        let all = &self.record;
        let (start, r, i) = if n == 0 {
            (all.start, 0, 0)
        } else {
            let c = &self.more[n - 1];
            (c.start, c.removed, c.inserted)
        };
        let end = self.more.get(n);
        Change {
            start,
            removed: &all.removed[r..end.map_or(all.removed.len(), |c| c.removed)],
            inserted: &all.inserted[i..end.map_or(all.inserted.len(), |c| c.inserted)],
        }
    }

    pub fn changes(&self) -> impl DoubleEndedIterator<Item = Change<'_>> {
        (0..=self.more.len()).map(|i| self.at(i))
    }

    fn continues(&self, next: &EditRecord, kind: GroupKind) -> bool {
        self.at(self.more.len())
            .continues(next, kind, self.record.caret_after)
    }

    /// A contiguous run needs just one index update. Redo of formatted
    /// typing can place more text *inside* the preceding pair of markers.
    /// Never guess at the result of mixed deletions and replacements.
    pub fn combined(&self, undo: bool) -> Option<(Range<usize>, Cow<'_, str>)> {
        let r = &self.record;
        let start = r.start;
        let mut first = start;
        let (removed, inserted) = if undo {
            (&r.inserted, &r.removed)
        } else {
            (&r.removed, &r.inserted)
        };
        let mut replacement = Cow::Borrowed(inserted.as_str());
        let count = removed.chars().count();
        if !self.more.is_empty() {
            let last = self.at(self.more.len());
            if r.inserted.is_empty() {
                // Delete stays at one position. Backspace walks backwards.
                first = last.start;
                if undo && first < start {
                    let mut text = String::with_capacity(inserted.len());
                    for edit in self.changes().rev() {
                        text.push_str(edit.removed);
                    }
                    replacement = Cow::Owned(text);
                }
            } else if r.removed.is_empty() {
                if !undo
                    && last.start + last.inserted.chars().count()
                        != start + inserted.chars().count()
                {
                    let mut text = String::with_capacity(inserted.len());
                    let mut closing = Vec::new();
                    for (n, cut) in self.more.iter().enumerate() {
                        let edit = self.at(n);
                        let offset = cut.start - edit.start;
                        if let Some((at, _)) = edit.inserted.char_indices().nth(offset) {
                            text.push_str(&edit.inserted[..at]);
                            closing.push(&edit.inserted[at..]);
                        } else {
                            text.push_str(edit.inserted);
                        }
                    }
                    text.push_str(last.inserted);
                    text.extend(closing.into_iter().rev());
                    replacement = Cow::Owned(text);
                }
            } else {
                return None;
            }
        }
        Some((first..first + count, replacement))
    }
}

impl<'a> Change<'a> {
    pub fn operation(self, undo: bool) -> (Range<usize>, &'a str) {
        let (before, after) = if undo {
            (self.inserted, self.removed)
        } else {
            (self.removed, self.inserted)
        };
        (self.start..self.start + before.chars().count(), after)
    }

    fn applied(self, undo: bool) -> AppliedEdit {
        let (range, inserted) = self.operation(undo);
        AppliedEdit {
            range,
            removed: if undo { self.inserted } else { self.removed }.into(),
            inserted: inserted.into(),
        }
    }

    /// Whether `next` continues this record's run of `kind`.
    fn continues(self, next: &EditRecord, kind: GroupKind, caret_after: crate::Caret) -> bool {
        match kind {
            GroupKind::Insert => {
                self.removed.is_empty()
                    && next.removed.is_empty()
                    && !self.inserted.contains('\n')
                    && !next.inserted.contains('\n')
                    && (self.start + self.inserted.chars().count() == next.start
                        // The first styled character inserts both markers and
                        // parks the caret just before the closing delimiter.
                        || (self.start < next.start
                            && next.start < self.start + self.inserted.chars().count()
                            && caret_after == next.caret_before))
            }
            GroupKind::Backspace => {
                next.inserted.is_empty()
                    && !self.removed.contains('\n')
                    && !next.removed.contains('\n')
                    && next.start + next.removed.chars().count() == self.start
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

/// Reconstruct the public replay trace only for callers that request
/// one. Normal editing and Undo avoid an extra copy of each string.
#[derive(Default, Debug, Clone)]
struct Trace {
    forward: usize,
    undo: bool,
    edits: std::sync::OnceLock<Vec<AppliedEdit>>,
}

impl History {
    pub(crate) fn last_edits(&self) -> &[AppliedEdit] {
        let Trace {
            forward,
            undo,
            edits,
        } = &self.trace;
        if !*undo && *forward == 0 {
            return &[];
        }
        edits.get_or_init(|| {
            if *undo {
                return self
                    .redo
                    .last()
                    .expect("undone step")
                    .changes()
                    .rev()
                    .map(|e| e.applied(true))
                    .collect();
            }
            let mut out: Vec<_> = self
                .undo
                .iter()
                .rev()
                .flat_map(|step| step.changes().rev())
                .take(*forward)
                .map(|e| e.applied(false))
                .collect();
            out.reverse();
            out
        })
    }

    pub(crate) fn clear_trace(&mut self) {
        self.trace = Trace::default();
    }
}

/// Undo and redo stacks.
#[derive(Debug, Clone, Default)]
pub struct History {
    trace: Trace,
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
        self.trace.forward += 1;
        let continues = kind != GroupKind::None
            && self.open == Some(kind)
            && self
                .undo
                .last()
                .is_some_and(|previous| previous.continues(&record, kind));
        if continues {
            self.undo
                .last_mut()
                .expect("an open run has a step")
                .push(record);
        } else {
            self.undo.push(HistoryStep {
                record,
                more: Vec::new(),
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
        self.trace.undo = true;
        self.redo.push(step);
    }

    /// Move the newest redo step back to the undo stack, returning it.
    pub(crate) fn begin_redo(&mut self) -> Option<HistoryStep> {
        self.seal();
        self.redo.pop()
    }

    /// Push a redone step back onto the undo stack.
    pub(crate) fn finish_redo(&mut self, step: HistoryStep) {
        self.trace.forward = step.more.len() + 1;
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
        let typed = HistoryStep {
            record: record(3, "", "a"),
            more: Vec::new(),
        };
        assert!(typed.continues(&record(4, "", "b"), GroupKind::Insert));
        assert!(!typed.continues(&record(5, "", "b"), GroupKind::Insert));
        assert!(!typed.continues(&record(4, "", "b\n"), GroupKind::Insert));

        let deleted = HistoryStep {
            record: record(4, "a", ""),
            more: Vec::new(),
        };
        assert!(deleted.continues(&record(3, "b", ""), GroupKind::Backspace));
        assert!(!deleted.continues(&record(2, "b", ""), GroupKind::Backspace));
    }

    #[test]
    fn nested_insertions_and_mixed_removals_keep_the_primitive_order() {
        let mut history = History::new();
        for (at, text) in [(1, "**한**"), (4, "*x*"), (6, "🙂"), (7, "z")] {
            history.clear_trace();
            history.record(record(at, "", text), GroupKind::Insert);
            assert!(history.trace.edits.get().is_none());
            assert_eq!(history.last_edits()[0].inserted, text);
        }
        assert_eq!(history.undo_len(), 1);
        let run = &history.undo[0];
        let expected = "**한*x🙂z***";
        assert_eq!(
            run.combined(false).unwrap(),
            (1..1, Cow::Borrowed(expected))
        );
        assert_eq!(
            run.combined(true).unwrap(),
            (1..1 + expected.chars().count(), Cow::Borrowed(""))
        );
        let mut history = History::new();
        history.record(record(3, "**a**", "a"), GroupKind::Backspace);
        history.record(record(2, "x", ""), GroupKind::Backspace);
        let run = &history.undo[0];
        assert_eq!(history.undo_len(), 1);
        assert!(run.combined(true).is_none() && run.combined(false).is_none());
        let mut undo = run.changes().rev();
        assert_eq!(undo.next().unwrap().operation(true), (2..2, "x"));
        assert_eq!(undo.next().unwrap().operation(true), (3..4, "**a**"));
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
