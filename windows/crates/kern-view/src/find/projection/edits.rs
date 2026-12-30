//! Proof of which prefix and suffix a background reader can reuse. Recorded
//! on the editor thread only while a search holds a revision. A bounded
//! journal covers coalesced typing and grouped undo without retaining text.
use super::BlockIndex;
use std::{collections::VecDeque, sync::Arc};

#[derive(Debug, Clone, Default)]
pub(crate) struct History {
    identity: Arc<()>,
    edits: VecDeque<Bounds>,
}

#[derive(Debug, Clone)]
pub(super) struct Stamp {
    identity: Arc<()>,
    revision: u64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Bounds {
    pub prefix: usize,
    pub suffix: usize,
    pub head_bytes: usize,
    pub tail_bytes: usize,
}

impl History {
    // An arbitrarily old request can always build from the full snapshot.
    const LIMIT: usize = 128;

    pub(crate) fn record(slot: &mut Option<Self>, index: &BlockIndex, definitions_valid: bool) {
        let Some(history) = slot else { return };
        let Some((blocks, edit)) = index.last_reparse_range().zip(index.last_edit()) else {
            *slot = None;
            return;
        };
        if Arc::strong_count(&history.identity) == 1
            || index.is_source()
            || index.last_definition_context_changed()
            || !definitions_valid
        {
            *slot = None;
            return;
        }
        // The first untouched block can have a different leading gap. Each
        // section owns that gap, so rebuild through that block as well.
        if history.edits.len() == Self::LIMIT {
            history.edits.pop_front();
        }
        history.edits.push_back(Bounds {
            prefix: blocks.start,
            suffix: index.blocks().len().saturating_sub(blocks.end + 1),
            head_bytes: edit.byte_range.start,
            tail_bytes: index.text_buffer().len_bytes()
                - (edit.byte_range.start + edit.inserted.len()),
        });
    }

    pub(super) fn stamp(&self, revision: u64) -> Stamp {
        Stamp {
            identity: self.identity.clone(),
            revision,
        }
    }

    pub(super) fn unchanged(&self, stamp: &Stamp, revision: u64) -> Option<Bounds> {
        if !Arc::ptr_eq(&self.identity, &stamp.identity) {
            return None;
        }
        let count = usize::try_from(revision.checked_sub(stamp.revision)?).ok()?;
        if count > self.edits.len() {
            return None;
        }
        self.edits
            .iter()
            .rev()
            .take(count)
            .copied()
            .reduce(|a, b| Bounds {
                prefix: a.prefix.min(b.prefix),
                suffix: a.suffix.min(b.suffix),
                head_bytes: a.head_bytes.min(b.head_bytes),
                tail_bytes: a.tail_bytes.min(b.tail_bytes),
            })
    }
}
