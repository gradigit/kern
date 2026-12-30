//! Copy reads visible runs from a forward pass over the selected blocks.
//! All offsets are UTF-8 byte positions in the Markdown document.
use super::*;
use kern_core::decoration::DocumentDecorator;

mod markdown;

/// A read-only view of the selection, independent of the window and shaper.
#[derive(Clone)]
pub struct SelectedRuns<'a> {
    index: &'a BlockIndex,
    definitions: Option<&'a DefinitionMap>,
    range: Range<usize>,
    blocks: Range<usize>,
    document: bool,
}

impl<M: TextMetrics + Clone> EditorState<M> {
    /// Visit visible text, including blank lines and partial spans.
    pub fn visit_selected_text(&self, mut emit: impl FnMut(usize, BlockKind, StyleSet, &str)) {
        self.selected_runs()
            .visit(|at, leaf, styles, text, _| emit(at, leaf, styles, text));
    }

    /// Get the unrevealed selection with source positions and inline formatting.
    pub fn selected_runs(&self) -> SelectedRuns<'_> {
        let range = self.selection.range();
        let layout = self.layout();
        let first = layout.block_at_source(range.start).unwrap_or(0);
        let end = layout
            .block_at_source(range.end.saturating_sub(1))
            .map_or(0, |i| i + 1);
        SelectedRuns {
            index: self.index(),
            definitions: self.definitions_valid.then_some(&self.definitions),
            range,
            blocks: first..end,
            document: self.metrics().document_layout(),
        }
    }
}

impl SelectedRuns<'_> {
    /// Source byte extent, useful for sizing the destination.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// Collect large selections concurrently. Each section owns the blank
    /// lines before its first block. Joining is always in document order.
    pub fn collect<T: Send>(
        &self,
        build: impl Fn(&Self) -> T + Sync,
        mut join: impl FnMut(&mut T, T),
    ) -> T {
        let count = (self.range.len() / (256 * 1024))
            .min(8)
            .min(self.blocks.len());
        if count < 2 || self.index.is_source() {
            return build(self);
        }
        let parts = self.split(count);
        let mut result = None;
        crate::parallel::ordered(
            &parts,
            count,
            &|| false,
            |batch| Some(batch.iter().map(&build).collect()),
            |part| match &mut result {
                None => result = Some(part),
                Some(previous) => join(previous, part),
            },
        )
        .expect("uncancelled selection");
        result.expect("at least one section")
    }

    fn split(&self, count: usize) -> Vec<Self> {
        let blocks = self.index.blocks();
        let buffer = self.index.text_buffer();
        let step = self.range.len() / count;
        let mut parts = Vec::with_capacity(count);
        let mut rest = self.clone();
        for i in 1..count {
            let at = buffer.byte_to_char(self.range.start + i * step);
            let n = blocks[rest.blocks.clone()].partition_point(|b| b.range.end <= at);
            if n == 0 || n == rest.blocks.len() {
                continue;
            }
            let next = rest.blocks.start + n;
            let end = buffer.char_to_byte(blocks[next - 1].range.end);
            if end <= rest.range.start {
                continue;
            }
            parts.push(Self {
                range: rest.range.start..end,
                blocks: rest.blocks.start..next,
                ..rest
            });
            rest.range.start = end;
            rest.blocks.start = next;
        }
        parts.push(rest);
        parts
    }

    /// Visit each visible run with its absolute byte offset, block kind,
    /// style, text and borrowed link. Both clipboard representations share
    /// one inline parse. Hover state stays untouched.
    pub fn visit(&self, mut emit: impl FnMut(usize, BlockKind, StyleSet, &str, Option<&LinkInfo>)) {
        let range = self.range();
        if range.is_empty() {
            return;
        }
        let index = self.index;
        if index.is_source() {
            let text = index
                .text_buffer()
                .slice_bytes(range.clone())
                .expect("valid selection");
            emit(
                range.start,
                BlockKind::SourceLine,
                StyleSet::EMPTY,
                &text,
                None,
            );
            return;
        }
        let document = self.document;
        let definitions = self.definitions.unwrap_or_else(|| index.definitions());
        let mut decorator = if document {
            DocumentDecorator::default()
        } else {
            DocumentDecorator::without_extensions()
        };
        let mut pieces = Vec::new();
        let mut gap = String::new();
        let last = index
            .visit_block_sources(self.blocks.clone(), |i, start, leading, raw| {
                if document {
                    visit_gap(start - leading.len(), leading, &range, &mut gap, &mut emit);
                }
                let block = start..start + raw.len();
                let clipped = block.start.max(range.start)..block.end.min(range.end);
                if clipped.is_empty() {
                    return true;
                }
                let leaf = index.blocks()[i].semantic_leaf();
                let parsed = decorator.block(index, i, start, raw, definitions, &mut pieces);
                let mut links = parsed.links.as_slice();
                let run = |at, styles: StyleSet, text: &str| {
                    let link = if styles.contains(StyleSet::LINK) {
                        while links.first().is_some_and(|link| link.range.end <= at) {
                            links = &links[1..];
                        }
                        links
                            .iter()
                            .take_while(|link| link.range.start <= at)
                            .filter(|link| at < link.range.end)
                            .min_by_key(|link| link.range.len())
                    } else {
                        None
                    };
                    emit(at, leaf, styles, text, link);
                };
                visit_map(
                    &DisplayMap::from_pieces(raw, block, &pieces, 0),
                    clipped,
                    run,
                );
                true
            })
            .expect("valid selection blocks");
        if document && last < range.end {
            let start = last.max(range.start);
            if let Some(raw) = index.text_buffer().slice_bytes(start..range.end) {
                visit_gap(start, &raw, &range, &mut gap, &mut emit);
            }
        }
    }
}

fn visit_gap(
    start: usize,
    raw: &str,
    selected: &Range<usize>,
    scratch: &mut String,
    emit: &mut impl FnMut(usize, BlockKind, StyleSet, &str, Option<&LinkInfo>),
) {
    let begin = start.max(selected.start);
    let end = (start + raw.len()).min(selected.end);
    if begin >= end {
        return;
    }
    scratch.clear();
    scratch.extend(
        raw[begin - start..end - start]
            .chars()
            .filter(|c| matches!(c, '\r' | '\n')),
    );
    if !scratch.is_empty() {
        emit(begin, BlockKind::Paragraph, StyleSet::EMPTY, scratch, None);
    }
}

fn visit_map(map: &DisplayMap, clipped: Range<usize>, mut emit: impl FnMut(usize, StyleSet, &str)) {
    let base = map.block().start;
    let entries = map.entries();
    let first = entries.partition_point(|e| e.source.end <= clipped.start);
    for entry in &entries[first..] {
        if entry.source.start >= clipped.end {
            break;
        }
        if entry.display.is_empty() {
            continue;
        }
        let start = entry.source.start.max(clipped.start);
        let end = entry.source.end.min(clipped.end);
        let source = || &map.source()[start - base..end - base];
        match &entry.kind {
            DisplayKind::Text { styles } => emit(start, *styles, source()),
            DisplayKind::LineBreak => emit(start, StyleSet::EMPTY, source()),
            DisplayKind::MarkdownBreak { .. } if start == entry.source.start => {
                emit(start, StyleSet::EMPTY, "\n")
            }
            // Downstream affinity at both endpoints skips a partially
            // selected atom unless the selection includes its beginning.
            DisplayKind::Widget { .. } if start == entry.source.start => {
                emit(start, StyleSet::EMPTY, "\u{fffc}")
            }
            DisplayKind::Math { styles, text } if start == entry.source.start => {
                emit(start, *styles, text)
            }
            _ => {}
        }
    }
}
