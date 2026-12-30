//! Read a run of complete logical blocks independently of the editor.
//! The private copy has no mutable parser state or local definition table.
//! Both its rope and its definition offsets still use document coordinates.
use super::*;
use crate::{decoration::DocumentDecorator, DecorationPiece, InlineParse};
use std::borrow::Cow;

/// A whole borrowed document or an owned, read-only section of it.
pub struct DocumentSection<'a> {
    index: Cow<'a, BlockIndex>,
    first: usize,
    last: bool,
}

/// One rendered block. Inline markup spanning several layout pages is
/// delivered in full on the first page and omitted from subsequent pages.
pub struct DocumentBlock<'a> {
    pub start: usize,
    pub leading: &'a str,
    pub source: &'a str,
    pub pieces: &'a [DecorationPiece],
    pub shared_syntax: bool,
    pub markup: Option<&'a InlineParse>,
}

impl DocumentSection<'_> {
    /// Borrow the complete document for an uninterrupted read.
    pub fn whole(index: &BlockIndex) -> DocumentSection<'_> {
        DocumentSection {
            index: Cow::Borrowed(index),
            first: 0,
            last: true,
        }
    }

    /// Take only the metadata for this section, plus its leading gap.
    /// Stop borrowing the live index before any inline parsing begins.
    pub fn detached(
        index: &BlockIndex,
        positions: Range<usize>,
    ) -> Option<DocumentSection<'static>> {
        let blocks = index.blocks.get(positions.clone())?;
        if !blocks.first()?.starts_block() || !blocks.last()?.ends_block() {
            return None;
        }
        let start = positions.start.saturating_sub(1);
        let section = BlockIndex {
            buffer: index.buffer.clone(),
            options: index.options,
            interactive: index.interactive,
            source_mode: index.source_mode,
            blocks: index.blocks[start..positions.end].to_vec(),
            revision: index.revision,
            page_groups: index.section_groups(positions.clone(), start),
            // Only visit_block_sources and decoration can see this index.
            convergeable: Vec::new(),
            checkpoints: Vec::new(),
            next_id: index.next_id,
            definitions: OnceLock::new(),
            last_edit: None,
            last_reparse: None,
            definition_candidates: 0,
            definition_context_changed: false,
        };
        Some(DocumentSection {
            index: Cow::Owned(section),
            first: positions.start - start,
            last: positions.end == index.blocks.len(),
        })
    }

    /// Whether to include trailing document whitespace after this section.
    pub fn ends_document(&self) -> bool {
        self.last
    }

    /// Visit each block using definitions from the complete document.
    /// Returns the absolute byte past the final block, or None on cancellation.
    pub fn visit(
        &self,
        definitions: &DefinitionMap,
        mut cancelled: impl FnMut() -> bool,
        mut visit: impl FnMut(DocumentBlock<'_>),
    ) -> Option<usize> {
        let mut decorator = DocumentDecorator::default();
        let mut pieces = Vec::new();
        let index = &*self.index;
        index.visit_block_sources(
            self.first..index.blocks.len(),
            |position, start, leading, source| {
                if cancelled() {
                    return false;
                }
                let parsed =
                    decorator.block(index, position, start, source, definitions, &mut pieces);
                let block = &index.blocks[position];
                let markup = block.starts_block().then(|| {
                    index
                        .shared_inline_tree(position, definitions)
                        .unwrap_or(&parsed)
                });
                visit(DocumentBlock {
                    start,
                    leading,
                    source,
                    pieces: &pieces,
                    shared_syntax: block.shared_syntax(),
                    markup,
                });
                true
            },
        )
    }
}
