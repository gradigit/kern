//! Source mode lays out literal text, but the heading sidebar needs a
//! current Markdown index. It can inherit the last rendered index on the
//! first edit and give it back when returning to rendered mode.
use super::*;
use std::cell::OnceCell;

#[derive(Debug)]
pub(super) struct Navigation {
    pub index: Arc<BlockIndex>,
    definitions: OnceCell<Arc<DefinitionMap>>,
}

impl Navigation {
    pub fn from_rendered(index: Arc<BlockIndex>, definitions: Arc<DefinitionMap>) -> Self {
        Self {
            index,
            definitions: OnceCell::from(definitions),
        }
    }

    fn definitions(&self) -> &Arc<DefinitionMap> {
        self.definitions
            .get_or_init(|| Arc::new(DefinitionMap::from_index(&self.index)))
    }

    fn advance(&mut self, current: &BlockIndex) {
        let edit = current.last_edit().expect("just applied a source edit");
        let index = Arc::make_mut(&mut self.index);
        index.apply_edit(edit.char_range.clone(), &edit.inserted);
        debug_assert_eq!(index.revision(), current.revision());
        if self
            .definitions
            .get_mut()
            .is_some_and(|d| !Arc::make_mut(d).rebase_index(index))
        {
            self.definitions.take();
        }
    }
}

impl<M: TextMetrics + Clone> EditorState<M> {
    /// Maintain the Markdown index across source edits while a heading
    /// sidebar uses it. With no sidebar an edit just drops the old view.
    pub fn track_markdown_navigation(&mut self, enabled: bool) {
        self.track_navigation = enabled;
        if !enabled {
            self.navigation = None;
        } else if self.index.is_source() && self.alternate.is_none() && self.navigation.is_none() {
            self.navigation = Some(Navigation {
                index: Arc::new(self.index.reindexed(false)),
                definitions: OnceCell::new(),
            });
        }
    }

    /// Markdown index for the current revision. Source mode can reuse
    /// either a complete alternate layout or just its Markdown index.
    pub fn markdown_index(&self) -> Option<&BlockIndex> {
        if !self.index.is_source() {
            return Some(&self.index);
        }
        self.alternate
            .as_ref()
            .map(|p| p.index.as_ref())
            .or_else(|| self.navigation.as_ref().map(|n| n.index.as_ref()))
    }

    /// Link targets and definition spans in the current Markdown index.
    pub fn markdown_definitions(&self) -> Option<&DefinitionMap> {
        if !self.index.is_source() {
            return self.definitions_valid.then_some(&self.definitions);
        }
        self.alternate
            .as_ref()
            .map(|p| p.definitions.as_ref())
            .or_else(|| self.navigation.as_ref().map(|n| n.definitions().as_ref()))
    }

    pub(super) fn release_alternate(&mut self) {
        if let Some(other) = self.alternate.take() {
            if self.track_navigation && self.index.is_source() {
                self.navigation = Some(Navigation::from_rendered(other.index, other.definitions));
            }
        }
    }

    pub(super) fn update_navigation(&mut self) {
        self.release_alternate();
        if let Some(n) = &mut self.navigation {
            n.advance(&self.index);
        }
    }

    pub(super) fn project_mode(&mut self, source: bool) -> Box<Projection<M>> {
        if let Some(p) = self.alternate.take() {
            debug_assert!(self.navigation.is_none());
            return p;
        }
        let (index, known) = if let Some(n) = self.navigation.take() {
            debug_assert!(!source);
            (n.index, n.definitions.into_inner())
        } else {
            (Arc::new(self.index.reindexed(source)), None)
        };
        let engine = EditorLayout::new_with_definitions(
            &index,
            self.width,
            self.metrics().clone(),
            self.inset,
            known.as_deref(),
        );
        let definitions = known
            .unwrap_or_else(|| Arc::new(index.cached_definitions().cloned().unwrap_or_default()));
        Box::new(Projection {
            index,
            engine,
            definitions,
            empty_rows: EmptyRows::default(),
        })
    }
}
