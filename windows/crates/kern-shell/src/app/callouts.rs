//! A callout may span multiple Markdown blocks or layout pages. Work
//! backwards to its title only the first time we see a continuation.
//! This is presentation state: changing a title must not invalidate the
//! text or wrapping of every following paragraph.
use super::{App, TextMetrics};
use kern_core::{BlockMarkerRole, CalloutKind, PieceKind};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
struct Group {
    start: usize,
    through: usize,
    kind: Option<CalloutKind>,
    closed: bool,
}

#[derive(Default)]
pub(super) struct Cache {
    stamp: (u64, u64, Option<usize>),
    groups: VecDeque<Group>,
}

pub(super) struct Card {
    pub kind: CalloutKind,
    pub first: bool,
    pub last: bool,
}

impl<M: TextMetrics + Clone> App<M> {
    /// A title outside the layout window must pass the same link,
    /// reference and reveal checks as one on screen.
    fn callout_title(&self, at: usize) -> Option<CalloutKind> {
        let index = self.state.index();
        let block = &index.blocks()[at];
        if !block.may_start_callout() {
            return None;
        }
        if let Some(map) = self.state.layout().block_display_map(at) {
            return map.callout_kind();
        }
        let mut kind = None;
        index.visit_block_sources(at..at + 1, |_, start, _, raw| {
            let line = raw.split(['\n', '\r']).next().unwrap_or_default();
            if line.contains("[!")
                && !self
                    .state
                    .reveal()
                    .caret
                    .is_some_and(|c| (start..=start + line.len()).contains(&c))
            {
                let mut pieces = Vec::new();
                kern_core::decoration::DocumentDecorator::default().block(
                    index,
                    at,
                    start,
                    raw,
                    index.definitions(),
                    &mut pieces,
                );
                kind = pieces.into_iter().find_map(|p| match p.kind {
                    PieceKind::HiddenBlock {
                        role: BlockMarkerRole::Callout(k),
                    } => Some(k),
                    _ => None,
                });
            }
            true
        })?;
        kind
    }

    pub(super) fn callout_card(&self, at: usize) -> Option<Card> {
        let index = self.state.index();
        let here = &index.blocks()[at];
        let level = here.quote_depth();
        if level == 0 {
            return None;
        }
        let stamp = (self.generation, index.revision(), self.state.reveal().caret);
        let mut cache = self.callouts.borrow_mut();
        if cache.stamp != stamp {
            cache.stamp = stamp;
            cache.groups.clear();
        }
        // Find the nearest known prefix once, outside the backward walk.
        // A jump can cross thousands of ordinary paragraphs.
        let mut prefix = None;
        for (i, group) in cache.groups.iter().copied().enumerate() {
            if group.start > at {
                continue;
            }
            if at <= group.through {
                return group.kind.map(|kind| Card {
                    kind,
                    first: group.start == at,
                    last: group.through == at && group.closed,
                });
            }
            if prefix.is_none_or(|(_, old): (usize, Group)| old.through < group.through) {
                prefix = Some((i, group));
            }
        }
        let mut pos = at;
        let (start, kind) = loop {
            if let Some((i, group)) = prefix.filter(|(_, g)| g.through == pos) {
                cache.groups.remove(i);
                break (group.start, group.kind);
            }
            if !index.blocks()[pos].starts_block() {
                pos = index.logical_blocks(pos).start;
            }
            if let Some(kind) = self.callout_title(pos) {
                break (pos, Some(kind));
            }
            if !index.continues_quote(pos, level) {
                break (pos, None);
            }
            pos -= 1;
        };
        let closed = kind.is_some()
            && here.ends_block()
            && (!index.continues_quote(at + 1, level) || self.callout_title(at + 1).is_some());
        if cache.groups.len() == 32 {
            cache.groups.pop_back();
        }
        cache.groups.push_front(Group {
            start,
            through: at,
            kind,
            closed,
        });
        kind.map(|kind| Card {
            kind,
            first: start == at,
            last: closed,
        })
    }
}
