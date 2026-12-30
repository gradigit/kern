//! Index heading positions, not text. Native list rows are read on demand.
use super::{heading_at, OutlineItem};
use kern_core::{BlockIndex, BlockKind, InlineCache};
use kern_view::{EditorState, TextMetrics};

#[derive(Default)]
pub(crate) struct HeadingIndex {
    positions: Vec<usize>,
    generation: Option<u64>,
    revision: u64,
    options: kern_core::DocumentOptions,
    blocks: usize,
    changed: Option<std::ops::Range<usize>>,
}

fn headings(index: &BlockIndex, span: std::ops::Range<usize>) -> impl Iterator<Item = usize> + '_ {
    span.filter(|&i| {
        let block = &index.blocks()[i];
        block.starts_block()
            && matches!(
                block.semantic_leaf(),
                BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_)
            )
    })
}

impl HeadingIndex {
    pub fn len(&self) -> usize {
        self.positions.len()
    }

    pub fn changed_rows(&self) -> Option<std::ops::Range<usize>> {
        self.changed.clone()
    }

    fn index<'a, M: TextMetrics + Clone>(
        &'a self,
        state: &'a EditorState<M>,
    ) -> Option<&'a BlockIndex> {
        if self.generation.is_none() || self.revision != state.index().revision() {
            return None;
        }
        state.markdown_index()
    }

    pub fn item<M: TextMetrics + Clone>(
        &self,
        state: &EditorState<M>,
        row: usize,
    ) -> Option<OutlineItem> {
        let index = self.index(state)?;
        let position = *self.positions.get(row)?;
        let definitions = state.markdown_definitions();
        heading_at(
            &mut InlineCache::with_capacity(1),
            index,
            position,
            definitions,
        )
    }

    pub fn level<M: TextMetrics + Clone>(&self, state: &EditorState<M>, row: usize) -> Option<u8> {
        match self
            .index(state)?
            .blocks()
            .get(*self.positions.get(row)?)?
            .semantic_leaf()
        {
            BlockKind::AtxHeading(level) | BlockKind::SetextHeading(level) => Some(level),
            _ => None,
        }
    }

    /// True if the native control's row count or labels may have changed.
    pub fn sync<M: TextMetrics + Clone>(
        &mut self,
        state: &mut EditorState<M>,
        generation: u64,
        enabled: bool,
    ) -> bool {
        self.changed = None;
        state.track_markdown_navigation(enabled);
        if !enabled {
            if self.generation.is_none() {
                return false;
            }
            *self = Self::default();
            return true;
        }
        let index = state.markdown_index().expect("enabled heading index");
        let same = self.generation == Some(generation);
        let options_changed = self.options != index.options();
        self.options = index.options();
        let revision = index.revision();
        if same && self.revision == revision && self.blocks == index.blocks().len() {
            return options_changed;
        }
        let incremental =
            same && !options_changed && self.revision.checked_add(1) == Some(revision);
        self.generation = Some(generation);
        self.revision = revision;
        let count = index.blocks().len();
        let old = std::mem::replace(&mut self.blocks, count);
        if let Some(span) = index.last_reparse_range().filter(|_| incremental) {
            // last_reparse_range uses new coordinates. The suffix keeps
            // all its block identities including heading levels.
            let added_end = span.end;
            let removed_end = old - (count - added_end);
            let start = self.positions.partition_point(|&i| i < span.start);
            let end = self.positions.partition_point(|&i| i < removed_end);
            let mut added = headings(index, span).peekable();
            let replace = start != end || added.peek().is_some();
            if old != count {
                for position in &mut self.positions[end..] {
                    *position = (*position - removed_end) + added_end;
                }
            }
            let definitions_changed = index.last_definition_context_changed();
            if replace {
                let previous = self.positions.len();
                self.positions.splice(start..end, added);
                if !definitions_changed && previous == self.positions.len() {
                    self.changed = Some(start..end);
                }
            }
            replace || definitions_changed
        } else {
            self.positions.clear();
            self.positions.extend(headings(index, 0..count));
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::outline_items;
    use kern_core::rng::SplitMix64;
    use kern_view::{Caret, Command, MockMetrics};

    fn check(index: &mut HeadingIndex, state: &mut EditorState<MockMetrics>, generation: u64) {
        index.sync(state, generation, true);
        assert!(!index.sync(state, generation, true));
        let expected = outline_items(&state.index().reindexed(false));
        assert_eq!(index.len(), expected.len());
        for (row, item) in expected.into_iter().enumerate() {
            assert_eq!(index.level(state, row), Some(item.level));
            assert_eq!(index.item(state, row), Some(item));
        }
        assert!(index.item(state, index.len()).is_none());
    }

    #[test]
    fn follows_multilingual_edits_history_and_source_projection() {
        let mut state = EditorState::from_text(
            &"# Alpha\n\n> ### **한국**\n\nSetext\n---\n\nA line\n\n".repeat(5),
            640.,
            480.,
        );
        let mut index = HeadingIndex::default();
        let mut rng = SplitMix64::new(0x8146);
        for i in 0..240 {
            check(&mut index, &mut state, 1);
            let buf = state.index().text_buffer();
            let offset = buf.char_to_byte(rng.below(buf.len_chars() + 1));
            state.set_caret(Caret::after(offset));
            if i % 11 == 0 {
                state.set_source_mode(!state.index().is_source());
            } else {
                let text = ["#", "\n\n## K\n\n", "`", "# 😀", "\n-", "\n", "`x`", "열"];
                state.apply(match i % 13 {
                    0 | 3 => Command::Undo,
                    1 => Command::Redo,
                    2 | 5 | 6 => Command::Backspace,
                    _ => Command::Insert(text[rng.below(text.len())].into()),
                });
            }
        }
        let mut replacement = EditorState::from_text("# New", 400., 300.);
        check(&mut index, &mut replacement, 2);
        assert!(index.sync(&mut replacement, 2, false));
        assert!(index.item(&replacement, 0).is_none());
        assert!(!index.sync(&mut replacement, 2, false));
        check(&mut index, &mut replacement, 2);
    }

    #[test]
    fn the_sidebar_returns_the_same_index_and_rebased_links_to_the_editor() {
        let text = format!(
            "# [Title][id]\n\n{}# Last\n\n[id]: /path\n",
            "sentence\n\n".repeat(2000)
        );
        let mut state = EditorState::from_text(&text, 720., 440.);
        let mut headings = HeadingIndex::default();
        check(&mut headings, &mut state, 1);
        let last = headings.item(&state, 1).unwrap().source;
        let original = state.index() as *const BlockIndex;
        state.set_source_mode(true);
        check(&mut headings, &mut state, 1);
        let at = text.find("sentence").unwrap();
        state.set_caret(Caret::before(at));
        for cmd in [
            Command::Insert("한글 ".into()),
            Command::Undo,
            Command::Redo,
        ] {
            state.apply(cmd);
            let nav = state.markdown_index().unwrap();
            assert_eq!(nav as *const _, original);
            assert_eq!(nav.revision(), state.index().revision());
            assert_eq!(nav.text_buffer(), state.index().text_buffer());
            assert!(nav.last_reparse_range().unwrap().len() < 100);
            assert!(nav.cached_definitions().is_none());
            assert_eq!(
                state.markdown_definitions().unwrap(),
                &kern_core::DefinitionMap::from_index(nav)
            );
            check(&mut headings, &mut state, 1);
        }
        assert_eq!(
            headings.item(&state, 1).unwrap().source,
            last + "한글 ".len()
        );
        state.set_source_mode(false);
        assert_eq!(state.index() as *const _, original);
        assert!(state.index().cached_definitions().is_none());
        check(&mut headings, &mut state, 1);
        state.set_source_mode(true);
        let last_id = state
            .index()
            .text_buffer()
            .to_string()
            .rfind("[id]")
            .unwrap();
        state.set_caret(Caret::before(last_id + 1));
        state.apply(Command::Insert("x".to_string()));
        check(&mut headings, &mut state, 1);
        assert_eq!(headings.item(&state, 0).unwrap().text, "[Title][id]");
        assert!(headings.sync(&mut state, 1, false));
        assert!(state.markdown_index().is_none());
        state.apply(Command::Undo);
        assert!(state.markdown_index().is_none());
        check(&mut headings, &mut state, 1);
        assert_eq!(headings.item(&state, 0).unwrap().text, "Title");
    }

    #[test]
    fn prose_only_edit_rebases_jump_without_repainting_headings() {
        let mut state = EditorState::from_text(&("body\n\n".repeat(1024) + "## End"), 640., 480.);
        let mut index = HeadingIndex::default();
        assert!(index.sync(&mut state, 0, true));
        let before = index.item(&state, 0).unwrap();
        state.apply(Command::Insert("new prose\n\n".into()));
        assert!(!index.sync(&mut state, 0, true));
        let after = index.item(&state, 0).unwrap();
        assert_eq!(before.text, after.text);
        assert_eq!(after.source, before.source + 11);
        state.apply(Command::Undo);
        state.apply(Command::Insert("# New\n\n".into()));
        check(&mut index, &mut state, 0);
    }

    #[test]
    fn drawing_and_following_headings_after_typing_reuses_rebased_references() {
        let mut state = EditorState::from_text("# [Alpha][id]\n\n[id]: /target\n", 640., 480.);
        let mut headings = HeadingIndex::default();
        for source in [false, true] {
            state.set_source_mode(source);
            state.set_caret(kern_view::Caret::after(4));
            headings.sync(&mut state, 1, true);
            let before = headings.item(&state, 0).unwrap();
            state.apply(Command::Insert("X".into()));
            assert!(headings.sync(&mut state, 1, true));
            assert_eq!(headings.changed_rows(), Some(0..1));
            let result = headings.item(&state, 0).unwrap();
            assert_eq!(result.text, before.text.replacen('A', "AX", 1));
            assert!(headings
                .index(&state)
                .unwrap()
                .cached_definitions()
                .is_none());
        }
    }
}
