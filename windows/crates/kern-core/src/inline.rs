//! Inline parse over a block's source range.
//!
//! [`parse_inline_tree`] runs `pulldown-cmark` (the same explicit GFM option
//! set as [`crate::parser`]) over one block's source slice with
//! [`pulldown_cmark::Parser::into_offset_iter`], so every event carries the
//! byte range of the source it came from. The events are folded into an
//! [`InlineParse`]: an arena tree of [`InlineNode`]s that keeps every construct
//! with its ancestors, a flat list of [`InlineSpan`]s derived from that tree,
//! and the resolved [`LinkInfo`] of every link/image/autolink.
//!
//! # Span model
//!
//! Spans are a flat, ordered, **non-overlapping** partition of the block's
//! inline syntax:
//!
//! - A construct with no nested construct (for example `*em*`) is one span
//!   covering its whole source range, delimiters included.
//! - A nested construct splits its parent: in `**a *b* c**` the strong span
//!   is emitted as the regions around the inner emphasis, so both kinds are
//!   visible and no two spans overlap.
//! - Escapes are leaf spans covering the two bytes of `\X`; they split an
//!   enclosing construct the same way a nested construct does.
//!
//! Text that belongs to no inline construct is not covered by any span.
//! Ranges are absolute UTF-8 **byte** offsets into the document indexed by
//! the [`BlockIndex`] (not offsets into the block), so `&document[span.range]`
//! is always the source of that span.
//!
//! # Node tree
//!
//! Unlike spans, nodes are nested: `***x***` is an [`InlineKind::Emphasis`]
//! node containing an [`InlineKind::Strong`] node, so a decoration layer can
//! compose every style that applies to `x` by walking the parent chain.
//! `nodes` is an arena in document order (a parent always precedes its
//! children); each node's `content` lists the sub-ranges that render as text,
//! and the delimiters are the rest of its range.
//!
//! # Reference links
//!
//! Link reference definitions are document-global, so a block parsed in
//! isolation cannot resolve `[foo]` against `[foo]: /url` in another block.
//! The tree entry points therefore resolve against the document's
//! [`DefinitionMap`](crate::DefinitionMap) (cached on the [`BlockIndex`]) and
//! hand the labels the block could not resolve to pulldown-cmark's
//! broken-link callback: full (`[foo][bar]`), collapsed (`[foo][]`), shortcut
//! (`[foo]`) and image (`![alt][ref]`) references become ordinary
//! [`InlineKind::Link`] / [`InlineKind::Image`] nodes over the whole reference
//! construct, and a label with no definition produces no node. A resolved
//! reference keeps its [`LinkTarget::Reference`] with the definition epoch
//! when a map was supplied. Callers that already hold a map can share it with
//! [`parse_inline_tree_with`].
//!
//! The span-only entry points ([`parse_inlines`] and friends) are thin
//! wrappers over the tree ones and return [`InlineParse::spans`].

use std::ops::Range;

use pulldown_cmark::{
    BrokenLink, BrokenLinkCallback, CowStr, Event, LinkType, Parser, Tag, TagEnd,
};

use crate::block_index::BlockIndex;
use crate::definitions::{normalize_label, DefinitionMap};
use crate::parser::GFM_OPTIONS;

/// Kind of inline construct a span or node belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InlineKind {
    /// `*em*` / `_em_`.
    Emphasis,
    /// `**strong**` / `__strong__`.
    Strong,
    /// Code span, backticks included.
    Code,
    /// Link, inline `[label](dest "title")` or reference `[label][ref]` /
    /// `[label][]` / `[label]`.
    Link,
    /// Image, inline `![alt](src "title")` or reference `![alt][ref]` /
    /// `![alt][]` / `![alt]`.
    Image,
    /// Autolink `<https://example.com>` or `<user@example.com>`.
    Autolink,
    /// GFM strikethrough `~~gone~~`.
    Strikethrough,
    /// Inline math `$...$` (Kern extension, the pulldown-cmark math rules).
    Math,
    /// Display math `$$...$$` (Kern extension; may span several lines).
    MathBlock,
    /// Backslash escape `\X` (both bytes).
    Escape,
}

/// One source region owned by an inline construct.
///
/// `range` is an absolute byte range into the document (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    pub kind: InlineKind,
    pub range: Range<usize>,
}

impl InlineSpan {
    /// Byte length of the span.
    pub fn len(&self) -> usize {
        self.range.end - self.range.start
    }

    /// Whether the span covers no source (construction never emits these).
    pub fn is_empty(&self) -> bool {
        self.range.start == self.range.end
    }
}

const NO_CHILD: usize = usize::MAX;

/// Child node indices of one [`InlineNode`], stored inline for the common
/// single-child case.
///
/// Iterate with [`iter`](Self::iter) (or `for &child in &node.children`);
/// children are in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineChildren {
    /// `NO_CHILD` when empty, otherwise the first child index.
    first: usize,
    rest: Vec<usize>,
}

impl Default for InlineChildren {
    fn default() -> Self {
        Self::new()
    }
}

impl InlineChildren {
    pub(crate) fn new() -> Self {
        Self {
            first: NO_CHILD,
            rest: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, child: usize) {
        debug_assert!(child != NO_CHILD);
        if self.first == NO_CHILD {
            self.first = child;
        } else {
            self.rest.push(child);
        }
    }

    /// Number of children.
    pub fn len(&self) -> usize {
        self.rest.len() + usize::from(self.first != NO_CHILD)
    }

    /// Whether the node has no children.
    pub fn is_empty(&self) -> bool {
        self.first == NO_CHILD
    }

    /// Whether `child` is one of the children.
    pub fn contains(&self, child: &usize) -> bool {
        self.first == *child || self.rest.contains(child)
    }

    /// Children in document order.
    pub fn iter(&self) -> impl Iterator<Item = &usize> {
        let first = (self.first != NO_CHILD).then_some(&self.first);
        first.into_iter().chain(self.rest.iter())
    }
}

impl<'a> IntoIterator for &'a InlineChildren {
    type Item = &'a usize;
    type IntoIter = std::iter::Chain<std::option::IntoIter<&'a usize>, std::slice::Iter<'a, usize>>;

    fn into_iter(self) -> Self::IntoIter {
        let first = (self.first != NO_CHILD).then_some(&self.first);
        first.into_iter().chain(self.rest.iter())
    }
}

impl PartialEq<Vec<usize>> for InlineChildren {
    fn eq(&self, other: &Vec<usize>) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

/// Content byte ranges of one [`InlineNode`], stored inline for the common
/// single-range case.
///
/// Every stored range is non-empty; ranges are in document byte offsets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InlineRanges {
    /// Empty `0..0` when there is no content range yet.
    first: Range<usize>,
    rest: Vec<Range<usize>>,
}

impl InlineRanges {
    pub(crate) fn new() -> Self {
        Self {
            first: 0..0,
            rest: Vec::new(),
        }
    }

    pub(crate) fn one(range: Range<usize>) -> Self {
        debug_assert!(range.start < range.end);
        Self {
            first: range,
            rest: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, range: Range<usize>) {
        if range.start >= range.end {
            return;
        }
        if self.first.start >= self.first.end {
            self.first = range;
        } else {
            self.rest.push(range);
        }
    }

    /// Number of content ranges.
    pub fn len(&self) -> usize {
        self.rest.len() + usize::from(self.first.start < self.first.end)
    }

    /// Whether there is no content range.
    pub fn is_empty(&self) -> bool {
        self.first.start >= self.first.end
    }

    /// Content ranges in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &Range<usize>> {
        let first = (self.first.start < self.first.end).then_some(&self.first);
        first.into_iter().chain(self.rest.iter())
    }

    /// Shift every range by `offset` and merge overlapping/adjacent ranges in
    /// place (ordered event content stays allocation-free).
    pub(crate) fn shift_and_merge(&mut self, offset: usize) {
        if self.is_empty() {
            return;
        }
        self.first = (self.first.start + offset)..(self.first.end + offset);
        for range in &mut self.rest {
            *range = (range.start + offset)..(range.end + offset);
        }
        if self.rest.is_empty() {
            return;
        }
        // Event content arrives in document order; keep the merge correct for
        // any other order with one rare sorting fallback.
        let sorted = self
            .rest
            .windows(2)
            .all(|pair| pair[0].start <= pair[1].start)
            && self.first.start <= self.rest[0].start;
        if !sorted {
            let mut all = Vec::with_capacity(self.rest.len() + 1);
            all.push(self.first.clone());
            all.append(&mut self.rest);
            all.sort_by_key(|range| range.start);
            self.first = all.remove(0);
            self.rest = all;
        }
        let len = self.rest.len();
        let mut current = self.first.clone();
        let mut emitted_first = false;
        let mut out = 0usize;
        for read in 0..len {
            let range = self.rest[read].clone();
            if range.start <= current.end {
                if range.end > current.end {
                    current.end = range.end;
                }
            } else {
                if emitted_first {
                    self.rest[out] = current;
                    out += 1;
                } else {
                    self.first = current.clone();
                    emitted_first = true;
                }
                current = range;
            }
        }
        if emitted_first {
            self.rest[out] = current;
            out += 1;
            self.rest.truncate(out);
        } else {
            self.first = current;
            self.rest.clear();
        }
    }
}

impl<'a> IntoIterator for &'a InlineRanges {
    type Item = &'a Range<usize>;
    type IntoIter = std::iter::Chain<
        std::option::IntoIter<&'a Range<usize>>,
        std::slice::Iter<'a, Range<usize>>,
    >;

    fn into_iter(self) -> Self::IntoIter {
        let first = (self.first.start < self.first.end).then_some(&self.first);
        first.into_iter().chain(self.rest.iter())
    }
}

impl PartialEq<Vec<Range<usize>>> for InlineRanges {
    fn eq(&self, other: &Vec<Range<usize>>) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

/// One construct of the inline tree.
///
/// Nodes form an arena: `children` index other nodes and `parent` points back
/// (`None` and empty for a root). `range` is the construct's full source
/// range, delimiters included; `content` holds the sub-ranges that render as
/// text (text events assigned to this construct, code span interiors, escaped
/// characters that are real text). A construct's Markdown markers are `range`
/// minus `content` minus the children's ranges.
///
/// An escape's content is context-dependent: the escaped character is content
/// only where an enclosing construct renders text around it. In a hidden
/// marker (a link/image destination, title or reference label) it is syntax,
/// so the escape has no content and its whole range is a marker.
///
/// Nodes are in document order: sorted by `range.start`, with a parent before
/// its children (equal starts sort the longer range first), so a child's index
/// is always greater than its parent's. `range` and `content` are absolute
/// document byte offsets, like [`InlineSpan::range`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineNode {
    pub kind: InlineKind,
    pub range: Range<usize>,
    pub parent: Option<usize>,
    pub children: InlineChildren,
    pub content: InlineRanges,
}

impl InlineNode {
    /// The span between a node's opening and closing syntax. A parent's own
    /// text events need not include its nested constructs.
    pub fn body_range(&self, nodes: &[InlineNode]) -> Option<Range<usize>> {
        let mut start = self.range.end;
        let mut end = self.range.start;
        for part in self
            .content
            .iter()
            .chain(self.children.iter().map(|&i| &nodes[i].range))
        {
            start = start.min(part.start);
            end = end.max(part.end);
        }
        (start < end && start >= self.range.start && end <= self.range.end).then_some(start..end)
    }
}

/// Where a link or image points, with the definition epoch for references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// Inline link/image destination (`[x](dest "title")`) or an autolink.
    Inline {
        destination: String,
        title: Option<String>,
    },
    /// Reference link/image resolved against a [`DefinitionMap`]:
    /// `[x][label]`, `[label][]` or `[label]`.
    Reference {
        /// Normalized reference label (see [`normalize_label`]).
        label: String,
        destination: String,
        title: Option<String>,
        /// [`Definition::epoch`](crate::Definition::epoch) of `label` when the
        /// parse had a definition map, so a cache can tell when the target
        /// changes.
        def_epoch: Option<u64>,
    },
}

/// A link, image or autolink node with its resolved target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkInfo {
    /// Full source range of the construct, same as its node's range.
    pub range: Range<usize>,
    /// Source between the label brackets or autolink angle brackets.
    /// Includes any nested Markdown, unlike the flattened `text`.
    pub label: Range<usize>,
    /// Where it points.
    pub target: LinkTarget,
    /// Display text of the construct: the link label or image alt text,
    /// flattened from the parser's text events (nested constructs flattened,
    /// escapes resolved). Entities stay encoded. Syntax, including code
    /// padding and the destination, is excluded.
    pub text: String,
}

/// One block's inline parse: flat spans, the construct tree and link targets.
///
/// `spans` is derived from `nodes` (each node's range minus its children), so
/// the two views can never disagree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InlineParse {
    /// Flat, non-overlapping spans (see the module docs).
    pub spans: Vec<InlineSpan>,
    /// Construct tree in document order (see [`InlineNode`]).
    pub nodes: Vec<InlineNode>,
    /// Resolved link/image/autolink targets, in document order.
    pub links: Vec<LinkInfo>,
}

impl InlineParse {
    /// Preserve the full source range of enclosing nodes and links so the
    /// caret can reveal either delimiter and editing a link has its whole
    /// destination. Content and flat spans cover only this layout page.
    pub(crate) fn for_page(&self, page: Range<usize>) -> Self {
        let mut out = Self::default();
        if self.nodes.is_empty() {
            return out;
        }
        let overlap = |r: &Range<usize>| r.end > page.start && r.start < page.end;
        let clip = |r: &Range<usize>| r.start.max(page.start)..r.end.min(page.end);
        let from = self.spans.partition_point(|s| s.range.end <= page.start);
        for s in self.spans[from..]
            .iter()
            .take_while(|s| s.range.start < page.end)
        {
            out.spans.push(InlineSpan {
                kind: s.kind,
                range: clip(&s.range),
            });
        }
        // Nodes are in document order, parent before child. Walk up from
        // the insertion point to catch all enclosing nodes. Earlier siblings
        // cannot intersect the page.
        let at = self
            .nodes
            .partition_point(|node| node.range.start < page.start);
        let mut enclosing = Vec::new();
        let mut previous = at.checked_sub(1);
        while let Some(i) = previous {
            if self.nodes[i].range.end > page.start {
                enclosing.push(i);
            }
            previous = self.nodes[i].parent;
        }
        let mut ancestors = Vec::<(usize, usize)>::new();
        for i in enclosing.into_iter().rev().chain(at..self.nodes.len()) {
            let node = &self.nodes[i];
            if node.range.start >= page.end {
                break;
            }
            if !overlap(&node.range) {
                continue;
            }
            while ancestors
                .last()
                .is_some_and(|&(old, _)| Some(old) != node.parent)
            {
                ancestors.pop();
            }
            let parent = ancestors.last().map(|&(_, n)| n);
            let idx = out.nodes.len();
            if let Some(parent) = parent {
                out.nodes[parent].children.push(idx);
            }
            let mut content = InlineRanges::new();
            if overlap(&node.content.first) {
                content.push(clip(&node.content.first));
            }
            let start = node.content.rest.partition_point(|r| r.end <= page.start);
            for r in node.content.rest[start..]
                .iter()
                .take_while(|r| r.start < page.end)
            {
                content.push(clip(r));
            }
            out.nodes.push(InlineNode {
                kind: node.kind,
                range: node.range.clone(),
                parent,
                children: InlineChildren::new(),
                content,
            });
            if !node.children.is_empty() {
                ancestors.push((i, idx));
            }
        }
        let first_link = out
            .nodes
            .iter()
            .take_while(|node| node.range.start < page.start)
            .find(|node| {
                matches!(
                    node.kind,
                    InlineKind::Link | InlineKind::Autolink | InlineKind::Image
                )
            })
            .map_or(page.start, |node| node.range.start);
        let start = self
            .links
            .partition_point(|link| link.range.start < first_link);
        out.links.extend(
            self.links[start..]
                .iter()
                .take_while(|link| link.range.start < page.end)
                .filter(|link| overlap(&link.range))
                .cloned(),
        );
        out
    }
}

/// Parse block `block_index` of `index` into the inline tree.
///
/// Returns an empty parse when the index has no such block. `block_index`
/// addresses [`BlockIndex::blocks`] (the block's position in document order);
/// ranges are document byte offsets.
///
/// The document's reference definitions come from
/// [`BlockIndex::definitions`], which builds them once per document revision:
/// walking every block costs one map build, not one per block.
pub fn parse_inline_tree(index: &BlockIndex, block_index: usize) -> InlineParse {
    parse_inline_tree_with(index, block_index, index.definitions())
}

/// [`parse_inline_tree`] with a prebuilt definition map.
///
/// `definitions` must have been built from the same document as `index`
/// (see [`DefinitionMap::from_index`]); a stale map resolves against old
/// labels, which is exactly what [`Definition::epoch`](crate::Definition::epoch)
/// lets a cache detect.
pub fn parse_inline_tree_with(
    index: &BlockIndex,
    block_index: usize,
    definitions: &DefinitionMap,
) -> InlineParse {
    if index.is_source() {
        return InlineParse::default();
    }
    let Some(block) = index.blocks().get(block_index) else {
        return InlineParse::default();
    };
    if block.leaf.is_page() {
        return index.page_tree(block_index, definitions);
    }
    let buffer = index.text_buffer();
    let source = buffer.slice(block.range.clone());
    let start_byte = buffer.char_to_byte(block.range.start);
    if index.interactive_syntax() && block.leaf == crate::BlockKind::Table {
        parse_inline_tree_in_table_with(&source, start_byte, definitions)
    } else {
        parse_inline_tree_in_block_with(&source, start_byte, definitions)
    }
}

impl BlockIndex {
    /// Convenience for [`parse_inline_tree`] on this index.
    pub fn parse_inline_tree(&self, block_index: usize) -> InlineParse {
        parse_inline_tree(self, block_index)
    }

    /// Convenience for [`parse_inline_tree_with`] on this index.
    pub fn parse_inline_tree_with(
        &self,
        block_index: usize,
        definitions: &DefinitionMap,
    ) -> InlineParse {
        parse_inline_tree_with(self, block_index, definitions)
    }
}

/// Parse the inline tree of `source`, a block's source slice that starts at
/// document byte offset `start_byte`.
///
/// Ranges are shifted by `start_byte`, so the result is already in document
/// coordinates. This is the block-independent half of [`parse_inline_tree`],
/// exposed for callers that hold a slice of the document rather than a
/// [`BlockIndex`]. Reference definitions are unknown here, so reference links
/// stay unresolved; use [`parse_inline_tree_in_block_with`] to supply them.
pub fn parse_inline_tree_in_block(source: &str, start_byte: usize) -> InlineParse {
    fold_parse(
        source,
        Parser::new_ext(source, GFM_OPTIONS),
        start_byte,
        None,
    )
}

/// [`parse_inline_tree_in_block`] resolving reference links against
/// `definitions`.
pub fn parse_inline_tree_in_block_with(
    source: &str,
    start_byte: usize,
    definitions: &DefinitionMap,
) -> InlineParse {
    let mut frames = Vec::new();
    parse_inline_tree_in_block_with_scratch(source, start_byte, definitions, &mut frames)
}

/// Like [`parse_inline_tree_in_block_with`], with the interactive editor's
/// table rules. Used to check edits before applying them to the document.
pub fn parse_inline_tree_in_table_with(
    source: &str,
    start_byte: usize,
    definitions: &DefinitionMap,
) -> InlineParse {
    parse_table_tree(source, start_byte, definitions, &mut Vec::new())
}

/// The native editor treats a pipe inside a code span as text. The GFM
/// parser normally splits before resolving those spans. Substitute one
/// ASCII byte only in the parser's input. Every range and all displayed
/// content still come from the unmodified Markdown.
pub(crate) fn parse_table_tree(
    source: &str,
    start_byte: usize,
    definitions: &DefinitionMap,
    frames: &mut Vec<Frame>,
) -> InlineParse {
    let mut masked: Option<Vec<u8>> = None;
    if source.contains('`') {
        let mut offset = 0;
        for line in source.split_inclusive('\n') {
            if line.contains('`') {
                crate::block_index::table_pipes(line, |at, protected| {
                    if protected {
                        masked.get_or_insert_with(|| source.as_bytes().to_owned())[offset + at] =
                            b'x';
                    }
                });
            }
            offset += line.len();
        }
    }
    let Some(masked) = masked else {
        return parse_inline_tree_in_block_with_scratch(source, start_byte, definitions, frames);
    };
    let input = std::str::from_utf8(&masked).expect("ASCII replacement preserves UTF-8");
    let callback = |link: BrokenLink<'_>| -> Option<(CowStr<'_>, CowStr<'_>)> {
        definitions
            .get(link.reference.as_ref())
            .map(|_| (CowStr::from(""), CowStr::from("")))
    };
    fold_parse_into(
        source,
        Parser::new_with_broken_link_callback(input, GFM_OPTIONS, Some(callback)),
        start_byte,
        Some(definitions),
        frames,
    )
}

/// [`parse_inline_tree_in_block_with`] reusing `frames` as the temporary
/// fold buffer.
///
/// The cache keeps one buffer for the whole document, so the frame vector
/// (and its transient growth reallocations) is allocated once instead of
/// once per block. The buffer is left empty (capacity retained) on return.
pub(crate) fn parse_inline_tree_in_block_with_scratch(
    source: &str,
    start_byte: usize,
    definitions: &DefinitionMap,
    frames: &mut Vec<Frame>,
) -> InlineParse {
    // All inline node kinds require at least one of the opening bytes
    // recognized by layout paging. Lists and headings still go through
    // block decoration even when their bodies have no inline syntax.
    if !crate::block_index::has_markup(source) {
        return InlineParse::default();
    }
    let callback = |link: BrokenLink<'_>| -> Option<(CowStr<'_>, CowStr<'_>)> {
        definitions
            .get(link.reference.as_ref())
            .map(|_| (CowStr::from(""), CowStr::from("")))
    };
    fold_parse_into(
        source,
        Parser::new_with_broken_link_callback(source, GFM_OPTIONS, Some(callback)),
        start_byte,
        Some(definitions),
        frames,
    )
}

/// Parse the inline spans of block `block_index` in `index`.
///
/// Returns an empty vector when the index has no such block. This is
/// [`parse_inline_tree`]'s [`InlineParse::spans`].
pub fn parse_inlines(index: &BlockIndex, block_index: usize) -> Vec<InlineSpan> {
    parse_inlines_with(index, block_index, index.definitions())
}

/// [`parse_inlines`] with a prebuilt definition map.
pub fn parse_inlines_with(
    index: &BlockIndex,
    block_index: usize,
    definitions: &DefinitionMap,
) -> Vec<InlineSpan> {
    if index.is_source() {
        return Vec::new();
    }
    let Some(block) = index.blocks().get(block_index) else {
        return Vec::new();
    };
    if block.leaf.is_page() {
        return index.page_tree(block_index, definitions).spans;
    }
    let buffer = index.text_buffer();
    let source = buffer.slice(block.range.clone());
    let start_byte = buffer.char_to_byte(block.range.start);
    if index.interactive_syntax() && block.leaf == crate::BlockKind::Table {
        parse_inline_tree_in_table_with(&source, start_byte, definitions).spans
    } else {
        parse_inlines_in_block_with(&source, start_byte, definitions)
    }
}

impl BlockIndex {
    /// Convenience for [`parse_inlines`] on this index.
    pub fn parse_inlines(&self, block_index: usize) -> Vec<InlineSpan> {
        parse_inlines(self, block_index)
    }

    /// Convenience for [`parse_inlines_with`] on this index.
    pub fn parse_inlines_with(
        &self,
        block_index: usize,
        definitions: &DefinitionMap,
    ) -> Vec<InlineSpan> {
        parse_inlines_with(self, block_index, definitions)
    }
}

/// Parse inline spans in `source`, a block's source slice that starts at
/// document byte offset `start_byte`.
///
/// Ranges are shifted by `start_byte`, so the result is already in document
/// coordinates. This is [`parse_inline_tree_in_block`]'s
/// [`InlineParse::spans`].
pub fn parse_inlines_in_block(source: &str, start_byte: usize) -> Vec<InlineSpan> {
    fold_spans(source, Parser::new_ext(source, GFM_OPTIONS), start_byte)
}

/// [`parse_inlines_in_block`] resolving reference links against `definitions`.
pub fn parse_inlines_in_block_with(
    source: &str,
    start_byte: usize,
    definitions: &DefinitionMap,
) -> Vec<InlineSpan> {
    let callback = |link: BrokenLink<'_>| -> Option<(CowStr<'_>, CowStr<'_>)> {
        // Resolution is handled from the definition map in `link_target` and
        // span derivation only needs to know whether the label resolves, so
        // the callback returns empty borrowed destinations/titles instead of
        // cloning the definition strings into the parser event.
        definitions
            .get(link.reference.as_ref())
            .map(|_| (CowStr::from(""), CowStr::from("")))
    };
    fold_spans(
        source,
        Parser::new_with_broken_link_callback(source, GFM_OPTIONS, Some(callback)),
        start_byte,
    )
}

/// Small stack of node indices: inline for the common shallow nesting and
/// spilled to the heap only for deeply nested input.
struct IndexStack {
    len: usize,
    inline: [usize; 8],
    spill: Vec<usize>,
}

impl IndexStack {
    fn new() -> Self {
        Self {
            len: 0,
            inline: [0; 8],
            spill: Vec::new(),
        }
    }

    fn last(&self) -> Option<usize> {
        if let Some(&top) = self.spill.last() {
            Some(top)
        } else if self.len > 0 {
            Some(self.inline[self.len - 1])
        } else {
            None
        }
    }

    fn push(&mut self, value: usize) {
        if self.len < self.inline.len() {
            self.inline[self.len] = value;
            self.len += 1;
        } else {
            self.spill.push(value);
        }
    }

    fn pop(&mut self) -> Option<usize> {
        if let Some(top) = self.spill.pop() {
            Some(top)
        } else {
            self.len = self.len.checked_sub(1)?;
            Some(self.inline[self.len])
        }
    }
}

/// Fold the events of `parser` into the inline frame tree.
///
/// `collect` selects the parse mode: when true, text content, code-span
/// interiors and link targets are recorded for the tree API; when false only
/// construct ranges and nesting are kept, which is all [`spans_from_frames`]
/// needs. Both modes share this one event loop, so a span can never come from
/// a different reading of the events than a node.
fn fold_frames<'a, F: BrokenLinkCallback<'a>>(
    source: &str,
    parser: Parser<'a, F>,
    definitions: Option<&DefinitionMap>,
    collect: bool,
) -> Vec<Frame> {
    let mut frames = Vec::new();
    fold_frames_into(source, parser, definitions, collect, &mut frames);
    frames
}

/// Pulldown 0.13.6 consumes the empty suffix of a collapsed reference but
/// ends its offset at the label's closing bracket. Include those two bytes
/// in the source owned by this link or image. Literal brackets after a full
/// reference or an inline link belong to the surrounding text.
fn link_range(source: &str, kind: LinkType, mut range: Range<usize>) -> Range<usize> {
    if matches!(kind, LinkType::Collapsed | LinkType::CollapsedUnknown)
        && source[range.end..].starts_with("[]")
        && !source[range.clone()].ends_with("][]")
    {
        range.end += 2;
    }
    range
}

fn fold_frames_into<'a, F: BrokenLinkCallback<'a>>(
    source: &str,
    parser: Parser<'a, F>,
    definitions: Option<&DefinitionMap>,
    collect: bool,
    frames: &mut Vec<Frame>,
) {
    let mut stack = IndexStack::new();
    // Regions where Markdown does not process backslash escapes are only
    // needed when the source actually contains a backslash.
    let has_backslash = source.as_bytes().contains(&b'\\');
    let mut raw: Vec<Range<usize>> = Vec::new();
    // Start offsets of the open code/HTML blocks, closed by their `End`.
    let mut raw_blocks = IndexStack::new();

    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(tag) => match tag {
                Tag::CodeBlock(_) | Tag::HtmlBlock => {
                    if has_backslash {
                        raw_blocks.push(range.start);
                    }
                }
                Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                } => {
                    let kind = if matches!(link_type, LinkType::Autolink | LinkType::Email) {
                        // `<...>` is raw: escapes inside it are not escapes.
                        if has_backslash {
                            raw.push(range.clone());
                        }
                        InlineKind::Autolink
                    } else {
                        InlineKind::Link
                    };
                    let range = link_range(source, link_type, range);
                    if let Some(idx) = push_frame(frames, &mut stack, kind, range) {
                        if collect {
                            frames[idx].link =
                                Some(link_target(link_type, dest_url, title, id, definitions));
                        }
                    }
                }
                Tag::Image {
                    link_type,
                    dest_url,
                    title,
                    id,
                } => {
                    let range = link_range(source, link_type, range);
                    if let Some(idx) = push_frame(frames, &mut stack, InlineKind::Image, range) {
                        if collect {
                            frames[idx].link =
                                Some(link_target(link_type, dest_url, title, id, definitions));
                        }
                    }
                }
                _ => {
                    if let Some(kind) = start_kind(&tag) {
                        push_frame(frames, &mut stack, kind, range);
                    }
                }
            },
            Event::End(tag) => {
                if matches!(tag, TagEnd::CodeBlock | TagEnd::HtmlBlock) {
                    if has_backslash {
                        if let Some(start) = raw_blocks.pop() {
                            raw.push(start..range.end);
                        }
                    }
                } else if let Some(kind) = end_kind(&tag) {
                    pop_frame(frames, &mut stack, kind);
                }
            }
            Event::Code(_) => {
                if has_backslash {
                    raw.push(range.clone());
                }
                if let Some(idx) = push_leaf(frames, &stack, InlineKind::Code, range) {
                    if collect {
                        let full = frames[idx].full.clone();
                        frames[idx].content = InlineRanges::one(code_content(source, &full));
                    }
                }
            }
            Event::Text(_) | Event::SoftBreak | Event::HardBreak => {
                if collect {
                    push_content(frames, &stack, range);
                }
            }
            Event::InlineHtml(_) => {
                if has_backslash {
                    raw.push(range.clone());
                }
                if collect {
                    push_content(frames, &stack, range);
                }
            }
            Event::InlineMath(_) => {
                if has_backslash {
                    raw.push(range.clone());
                }
                if let Some(idx) = push_leaf(frames, &stack, InlineKind::Math, range) {
                    if collect {
                        let full = frames[idx].full.clone();
                        frames[idx].content = InlineRanges::one(math_content(source, &full));
                    }
                }
            }
            Event::DisplayMath(_) => {
                if has_backslash {
                    raw.push(range.clone());
                }
                if let Some(idx) = push_leaf(frames, &stack, InlineKind::MathBlock, range) {
                    if collect {
                        let full = frames[idx].full.clone();
                        frames[idx].content = InlineRanges::one(math_content(source, &full));
                    }
                }
            }
            _ => {}
        }
    }

    // Escapes are not events: pulldown-cmark resolves them and the backslash
    // is outside every returned range. Scan the raw source instead, skipping
    // code, HTML and math. Math owns its own escapes (including row breaks).
    // Each Markdown escape becomes a
    // leaf in its innermost enclosing construct (or a root) and splits that
    // construct's span.
    if has_backslash {
        // Sort and coalesce the raw regions in place, then scan the source.
        raw.sort_by_key(|range| (range.start, range.end));
        let mut write = 0usize;
        for read in 0..raw.len() {
            let next = raw[read].clone();
            if write > 0 && next.start <= raw[write - 1].end {
                if next.end > raw[write - 1].end {
                    raw[write - 1].end = next.end;
                }
            } else {
                raw[write] = next;
                write += 1;
            }
        }
        raw.truncate(write);

        // The scan appends escape leaves. Only parser events can own
        // an escape, so keep this prefix fixed even as frames grows.
        let event_count = frames.len();
        let mut parents = None;
        let bytes = source.as_bytes();
        let mut raw_idx = 0usize;
        let mut pos = 0usize;
        while pos + 1 < bytes.len() {
            while raw_idx < raw.len() && raw[raw_idx].end <= pos {
                raw_idx += 1;
            }
            if raw_idx < raw.len() && raw[raw_idx].start <= pos && pos < raw[raw_idx].end {
                pos = raw[raw_idx].end;
                continue;
            }
            if bytes[pos] == b'\\' && is_escapable(bytes[pos + 1]) {
                let escape = pos..pos + 2;
                let events = &mut frames[..event_count];
                let parent = parents
                    .get_or_insert_with(|| EscapeCursor::new(events))
                    .owner(events, &escape);
                // The escaped character is renderable text only when it is
                // real text of an enclosing construct. In a hidden marker
                // (link/image destination, title, reference label) pulldown
                // emits no text event, so the escape is syntax like the bytes
                // around it and stays a marker: keeping its content would leak
                // destination characters into the display and into link/alt
                // text.
                let content = if collect && escape_is_text(frames, parent, &escape) {
                    InlineRanges::one((escape.start + 1)..escape.end)
                } else {
                    InlineRanges::new()
                };
                let idx = frames.len();
                frames.push(Frame {
                    kind: InlineKind::Escape,
                    full: escape,
                    parent,
                    children: InlineChildren::new(),
                    content,
                    link: None,
                });
                if let Some(parent) = parent {
                    frames[parent].children.push(idx);
                }
                pos += 2;
            } else {
                pos += 1;
            }
        }
    }
}

/// Whether an escape's escaped character is text of an enclosing construct.
///
/// True when no construct encloses it (top-level `\*` is literal text) or when
/// it overlaps a content range of the innermost frame or one of its ancestors.
/// An escape inside a marker region overlaps no content and is not text.
fn escape_is_text(frames: &[Frame], parent: Option<usize>, escape: &Range<usize>) -> bool {
    let byte = escape.start + 1;
    let mut current = parent;
    while let Some(idx) = current {
        let frame = &frames[idx];
        let ranges = &frame.content;
        // Markdown only escapes ASCII. Test containment of that single
        // byte in the sorted, merged text ranges of each ancestor.
        if ranges.first.contains(&byte)
            || ranges
                .rest
                .get(ranges.rest.partition_point(|r| r.end <= byte))
                .is_some_and(|r| r.contains(&byte))
        {
            return true;
        }
        current = frame.parent;
    }
    parent.is_none()
}

/// Span-only fold: the fast path of the `parse_inlines*` entry points.
fn fold_spans<'a, F: BrokenLinkCallback<'a>>(
    source: &str,
    parser: Parser<'a, F>,
    start_byte: usize,
) -> Vec<InlineSpan> {
    let frames = fold_frames(source, parser, None, false);
    spans_from_frames(&frames, start_byte)
}

/// Tree fold: the `parse_inline_tree*` entry points.
fn fold_parse<'a, F: BrokenLinkCallback<'a>>(
    source: &str,
    parser: Parser<'a, F>,
    start_byte: usize,
    definitions: Option<&DefinitionMap>,
) -> InlineParse {
    let mut frames = Vec::new();
    fold_parse_into(source, parser, start_byte, definitions, &mut frames)
}

fn fold_parse_into<'a, F: BrokenLinkCallback<'a>>(
    source: &str,
    parser: Parser<'a, F>,
    start_byte: usize,
    definitions: Option<&DefinitionMap>,
    frames: &mut Vec<Frame>,
) -> InlineParse {
    frames.clear();
    fold_frames_into(source, parser, definitions, true, frames);
    let spans = spans_from_frames(frames, start_byte);
    let parse = build_parse(frames, spans, source, start_byte);
    // Drop the consumed frame shells now so the next block starts clean while
    // the vector's allocation is retained for reuse.
    frames.clear();
    parse
}

/// The flat span view of a frame tree: each frame's range minus its children.
fn spans_from_frames(frames: &[Frame], start_byte: usize) -> Vec<InlineSpan> {
    let mut spans = Vec::with_capacity(frames.len());
    // Scratch for the rare construct with two or more nested children.
    let mut children: Vec<Range<usize>> = Vec::new();
    let mut regions: Vec<Range<usize>> = Vec::new();
    for frame in frames {
        let mut child_count = 0usize;
        let mut only_child = 0usize;
        for &child in &frame.children {
            if child_count == 0 {
                only_child = child;
            }
            child_count += 1;
            if child_count == 2 {
                break;
            }
        }
        if child_count == 0 {
            if frame.full.start < frame.full.end {
                spans.push(InlineSpan {
                    kind: frame.kind,
                    range: shift(&frame.full, start_byte),
                });
            }
            continue;
        }
        if child_count == 1 {
            let child = &frames[only_child].full;
            if child.start < child.end
                && frame.full.start <= child.start
                && child.end <= frame.full.end
            {
                if frame.full.start < child.start {
                    spans.push(InlineSpan {
                        kind: frame.kind,
                        range: shift(&(frame.full.start..child.start), start_byte),
                    });
                }
                if child.end < frame.full.end {
                    spans.push(InlineSpan {
                        kind: frame.kind,
                        range: shift(&(child.end..frame.full.end), start_byte),
                    });
                }
            } else if frame.full.start < frame.full.end {
                spans.push(InlineSpan {
                    kind: frame.kind,
                    range: shift(&frame.full, start_byte),
                });
            }
            continue;
        }
        children.clear();
        for &child in &frame.children {
            children.push(frames[child].full.clone());
        }
        own_regions_into(&frame.full, &mut children, &mut regions);
        for range in &regions {
            spans.push(InlineSpan {
                kind: frame.kind,
                range: shift(range, start_byte),
            });
        }
    }
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans
}

/// One inline construct: its full source range, its parent and the constructs
/// nested in it.
#[derive(Debug)]
pub(crate) struct Frame {
    kind: InlineKind,
    full: Range<usize>,
    parent: Option<usize>,
    children: InlineChildren,
    /// Ranges inside this construct that render as text.
    content: InlineRanges,
    /// Resolved target for link/image/autolink frames.
    link: Option<LinkTarget>,
}

fn start_kind(tag: &Tag<'_>) -> Option<InlineKind> {
    match tag {
        Tag::Emphasis => Some(InlineKind::Emphasis),
        Tag::Strong => Some(InlineKind::Strong),
        Tag::Strikethrough => Some(InlineKind::Strikethrough),
        _ => None,
    }
}

fn end_kind(tag: &TagEnd) -> Option<InlineKind> {
    match tag {
        TagEnd::Emphasis => Some(InlineKind::Emphasis),
        TagEnd::Strong => Some(InlineKind::Strong),
        TagEnd::Strikethrough => Some(InlineKind::Strikethrough),
        TagEnd::Link => Some(InlineKind::Link),
        TagEnd::Image => Some(InlineKind::Image),
        _ => None,
    }
}

/// Push a frame with a matching `End` event, returning its index.
fn push_frame(
    frames: &mut Vec<Frame>,
    stack: &mut IndexStack,
    kind: InlineKind,
    full: Range<usize>,
) -> Option<usize> {
    if full.start >= full.end {
        return None;
    }
    let idx = frames.len();
    let parent = stack.last();
    frames.push(Frame {
        kind,
        full: full.clone(),
        parent,
        children: InlineChildren::new(),
        content: InlineRanges::new(),
        link: None,
    });
    if let Some(parent) = parent {
        frames[parent].children.push(idx);
    }
    stack.push(idx);
    Some(idx)
}

/// Push an atomic frame (a code span) that has no `End` event.
fn push_leaf(
    frames: &mut Vec<Frame>,
    stack: &IndexStack,
    kind: InlineKind,
    full: Range<usize>,
) -> Option<usize> {
    if full.start >= full.end {
        return None;
    }
    let idx = frames.len();
    let parent = stack.last();
    frames.push(Frame {
        kind,
        full: full.clone(),
        parent,
        children: InlineChildren::new(),
        content: InlineRanges::new(),
        link: None,
    });
    if let Some(parent) = parent {
        frames[parent].children.push(idx);
    }
    Some(idx)
}

/// Assign a text-bearing event's range to the innermost open construct.
fn push_content(frames: &mut [Frame], stack: &IndexStack, range: Range<usize>) {
    if range.start >= range.end {
        return;
    }
    if let Some(frame) = stack.last() {
        frames[frame].content.push(range);
    }
}

/// Close the frame opened by the `Start` that this `End` matches.
///
/// `pulldown-cmark` emits properly nested inline events, so the frame at the
/// top of the stack is always the construct being closed - including an
/// autolink, whose frame kind is [`InlineKind::Autolink`] even though its end
/// event is `TagEnd::Link`. Popping by position (not by searching for a kind)
/// is what keeps autolinks from leaving stale frames behind.
fn pop_frame(frames: &[Frame], stack: &mut IndexStack, end: InlineKind) {
    let Some(idx) = stack.pop() else {
        return;
    };
    debug_assert!(
        frames[idx].kind == end
            || (end == InlineKind::Link && frames[idx].kind == InlineKind::Autolink),
        "unbalanced inline frame: {:?} ended as {end:?}",
        frames[idx].kind
    );
}

/// Both escapes and parser events arrive in source order. Visit each
/// opening and closing boundary once, even in escape-heavy paragraphs.
struct EscapeCursor {
    next: usize,
    active: IndexStack,
    ordered: bool,
}

impl EscapeCursor {
    fn new(events: &mut [Frame]) -> Self {
        let ordered = events
            .windows(2)
            .all(|w| w[0].full.start <= w[1].full.start);
        for frame in events {
            if !frame.content.rest.is_empty() {
                frame.content.shift_and_merge(0);
            }
        }
        Self {
            next: 0,
            active: IndexStack::new(),
            ordered,
        }
    }

    fn owner(&mut self, events: &[Frame], range: &Range<usize>) -> Option<usize> {
        if !self.ordered {
            // Preserve opening-order precedence if the parser ever emits
            // a nonmonotone offset (for instance after resolving a link).
            return events
                .iter()
                .rposition(|f| f.full.start <= range.start && range.end <= f.full.end);
        }
        while self.next < events.len() && events[self.next].full.start <= range.start {
            if range.end <= events[self.next].full.end {
                self.active.push(self.next);
            }
            self.next += 1;
        }
        while let Some(top) = self.active.last() {
            if range.end <= events[top].full.end {
                return Some(top);
            }
            self.active.pop();
        }
        None
    }
}

/// Write the parts of `full` not covered by any child range into `regions`.
fn own_regions_into(
    full: &Range<usize>,
    children: &mut Vec<Range<usize>>,
    regions: &mut Vec<Range<usize>>,
) {
    regions.clear();
    children.retain(|child| {
        child.start < child.end && full.start <= child.start && child.end <= full.end
    });
    children.sort_by_key(|child| (child.start, child.end));

    let mut cursor = full.start;
    for child in children.iter() {
        if child.start > cursor {
            regions.push(cursor..child.start);
        }
        cursor = cursor.max(child.end);
    }
    if cursor < full.end {
        regions.push(cursor..full.end);
    }
}

/// CommonMark ASCII punctuation that a backslash can escape.
fn is_escapable(byte: u8) -> bool {
    matches!(
        byte,
        b'!'..=b'/' | b':'..=b'@' | b'['..=b'`' | b'{'..=b'~'
    )
}

/// The expression range of a math event: everything between the `$` runs.
///
/// `pulldown-cmark` reports the whole construct (delimiters included) as the
/// event range, so the content is derived from the source like a code span's.
/// The closing run is counted from the end honoring escapes (`\$` is content,
/// not a delimiter). When the range is not dollar-delimited (a different
/// pulldown behavior), the whole range is content - nothing is hidden rather
/// than hiding everything.
fn math_content(source: &str, range: &Range<usize>) -> Range<usize> {
    let text = &source[range.clone()];
    let open = text.bytes().take_while(|&byte| byte == b'$').count().min(2);
    let mut close = 0usize;
    let bytes = text.as_bytes();
    let mut pos = bytes.len();
    while pos > open && close < 2 {
        if bytes[pos - 1] != b'$' {
            break;
        }
        let mut backslashes = 0usize;
        let mut before = pos - 1;
        while before > 0 && bytes[before - 1] == b'\\' {
            backslashes += 1;
            before -= 1;
        }
        if backslashes % 2 == 1 {
            // An escaped dollar is content, not a closing delimiter.
            break;
        }
        close += 1;
        pos -= 1;
    }
    if open > 0 && close > 0 && open + close <= text.len() {
        let content = (range.start + open)..(range.end - close);
        if content.start < content.end {
            return content;
        }
    }
    range.clone()
}

/// The text range of a code span, excluding fences and paired padding.
///
/// `pulldown-cmark` reports the whole code span (backticks included) as the
/// event range, so the content is derived from the source. When the range is
/// not backtick-delimited (a different pulldown behavior), the whole range is
/// content - nothing is hidden rather than hiding everything.
fn code_content(source: &str, range: &Range<usize>) -> Range<usize> {
    let text = &source[range.clone()];
    let open = text.bytes().take_while(|&byte| byte == b'`').count();
    let close = text.bytes().rev().take_while(|&byte| byte == b'`').count();
    if open > 0 && close >= open && open + close <= text.len() {
        let mut content = (range.start + open)..(range.end - close);
        // Padding lets literal backticks and leading or trailing spaces
        // survive a Markdown round trip. Keep whitespace-only spans intact.
        let inner = &source[content.clone()];
        if inner.starts_with(' ') && inner.ends_with(' ') && !inner.trim().is_empty() {
            content.start += 1;
            content.end -= 1;
        }
        if content.start < content.end {
            return content;
        }
    }
    range.clone()
}

/// Resolved [`LinkTarget`] of a link/image start event.
fn link_target(
    link_type: LinkType,
    destination: CowStr<'_>,
    title: CowStr<'_>,
    id: CowStr<'_>,
    definitions: Option<&DefinitionMap>,
) -> LinkTarget {
    // For an owned/inlined CowStr (the broken-link callback can produce
    // one) `into_string` moves it out with no second copy.
    let destination = destination.into_string();
    let event_title = (!title.is_empty()).then(|| title.into_string());
    match link_type {
        LinkType::Inline => LinkTarget::Inline {
            destination,
            title: event_title,
        },
        LinkType::Autolink | LinkType::Email => LinkTarget::Inline {
            destination,
            title: None,
        },
        _ => {
            let label = normalize_label(id.as_ref());
            let definition = definitions.and_then(|map| map.get(&label));
            LinkTarget::Reference {
                // The callback resolves against this same map, so the
                // definition is authoritative when present; fall back to the
                // event strings for callers without a definition map.
                destination: definition
                    .map(|definition| definition.destination.clone())
                    .unwrap_or(destination),
                // The map keeps absent and empty titles distinct; the event
                // cannot, so prefer the definition's exact title.
                title: definition
                    .and_then(|definition| definition.title.clone())
                    .or(event_title),
                label,
                def_epoch: definition.map(|definition| definition.epoch),
            }
        }
    }
}

/// Document-order comparison of two frames: by start, longer first.
fn frame_precedes(a: &Frame, b: &Frame) -> bool {
    (a.full.start, std::cmp::Reverse(a.full.end)) <= (b.full.start, std::cmp::Reverse(b.full.end))
}

/// Sort the folded frames into the arena and attach link info.
///
/// `spans` is the already-derived flat view of the same frames (see
/// [`spans_from_frames`]), so the tree and span views share one derivation.
fn build_parse(
    frames: &mut [Frame],
    spans: Vec<InlineSpan>,
    source: &str,
    start_byte: usize,
) -> InlineParse {
    let len = frames.len();
    let mut nodes: Vec<InlineNode> = Vec::with_capacity(len);
    let ordered = frames
        .windows(2)
        .all(|pair| frame_precedes(&pair[0], &pair[1]));
    let mut order: Option<Vec<usize>> = None;
    let mut new_of_old: Option<Vec<usize>> = None;

    if ordered {
        // The common case: frames were pushed in opening order, which is
        // document order, so no permutation or remap allocation is needed.
        for (idx, frame) in frames.iter_mut().enumerate() {
            let mut content = std::mem::replace(&mut frame.content, InlineRanges::new());
            content.shift_and_merge(start_byte);
            let parent = frame.parent;
            nodes.push(InlineNode {
                kind: frame.kind,
                range: shift(&frame.full, start_byte),
                parent,
                children: InlineChildren::new(),
                content,
            });
            if let Some(parent) = parent {
                nodes[parent].children.push(idx);
            }
        }
    } else {
        // Document order: by start, longer first (a parent before its
        // children), then by construction order for determinism.
        let mut ord: Vec<usize> = (0..len).collect();
        ord.sort_by_key(|&idx| {
            (
                frames[idx].full.start,
                std::cmp::Reverse(frames[idx].full.end),
                idx,
            )
        });
        let mut map = vec![0usize; len];
        for (new, &old) in ord.iter().enumerate() {
            map[old] = new;
        }
        for &old in &ord {
            let frame = &mut frames[old];
            let mut content = std::mem::replace(&mut frame.content, InlineRanges::new());
            content.shift_and_merge(start_byte);
            let parent = frame.parent.map(|parent| map[parent]);
            let idx = nodes.len();
            nodes.push(InlineNode {
                kind: frame.kind,
                range: shift(&frame.full, start_byte),
                parent,
                children: InlineChildren::new(),
                content,
            });
            if let Some(parent) = parent {
                nodes[parent].children.push(idx);
            }
        }
        order = Some(ord);
        new_of_old = Some(map);
    }

    let link_count = frames.iter().filter(|frame| frame.link.is_some()).count();
    let mut links = Vec::with_capacity(link_count);
    if let (Some(ord), Some(map)) = (&order, &new_of_old) {
        for &old in ord {
            if let Some(target) = frames[old].link.take() {
                let idx = map[old];
                links.push(LinkInfo {
                    range: nodes[idx].range.clone(),
                    label: link_label(idx, &nodes),
                    target,
                    text: subtree_text(idx, &nodes, source, start_byte),
                });
            }
        }
    } else {
        for (idx, frame) in frames.iter_mut().enumerate() {
            if let Some(target) = frame.link.take() {
                links.push(LinkInfo {
                    range: nodes[idx].range.clone(),
                    label: link_label(idx, &nodes),
                    target,
                    text: subtree_text(idx, &nodes, source, start_byte),
                });
            }
        }
    }

    InlineParse {
        spans,
        nodes,
        links,
    }
}

/// Link content and direct descendants end at the final label character.
/// Only escape nodes can occur in the destination or a reference suffix,
/// and those have no content. Scanning for a closing bracket would misread
/// literal brackets inside code, HTML, escapes, and nested images.
fn link_label(idx: usize, nodes: &[InlineNode]) -> Range<usize> {
    let link = &nodes[idx];
    let start = link.range.start + if link.kind == InlineKind::Image { 2 } else { 1 };
    let mut end = (&link.content)
        .into_iter()
        .next_back()
        .map_or(start, |r| r.end);
    for &child in &link.children {
        let node = &nodes[child];
        if node.kind != InlineKind::Escape || !node.content.is_empty() {
            end = end.max(node.range.end);
        }
    }
    start..end
}

/// Shift a local range by the block's document byte offset.
fn shift(range: &Range<usize>, start_byte: usize) -> Range<usize> {
    (range.start + start_byte)..(range.end + start_byte)
}

/// A one-element range list (test helper for node content assertions).
#[cfg(test)]
fn range_list(range: Range<usize>) -> Vec<Range<usize>> {
    vec![range]
}

/// The parts of `full` not covered by any child range (test helper).
#[cfg(test)]
fn own_regions(full: &Range<usize>, children: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut children = children.to_vec();
    let mut regions = Vec::new();
    own_regions_into(full, &mut children, &mut regions);
    regions
}

/// Inline range buffer: four slots on the stack, spilling to the heap only
/// when a subtree has more content ranges than that.
struct RangeBuf {
    inline: [Range<usize>; 4],
    len: usize,
    spill: Vec<Range<usize>>,
}

impl RangeBuf {
    fn new() -> Self {
        Self {
            inline: [0..0, 0..0, 0..0, 0..0],
            len: 0,
            spill: Vec::new(),
        }
    }

    fn push(&mut self, range: Range<usize>) {
        if self.spill.is_empty() && self.len < self.inline.len() {
            self.inline[self.len] = range;
            self.len += 1;
        } else {
            if self.spill.is_empty() {
                self.spill.extend(self.inline[..self.len].iter().cloned());
                self.len = 0;
            }
            self.spill.push(range);
        }
    }

    fn ranges(&mut self) -> &mut [Range<usize>] {
        if self.spill.is_empty() {
            &mut self.inline[..self.len]
        } else {
            &mut self.spill
        }
    }

    fn truncate(&mut self, len: usize) {
        if self.spill.is_empty() {
            self.len = len;
        } else {
            self.spill.truncate(len);
        }
    }
}

/// Concatenated content text of `node` and its descendants.
///
/// Content ranges can overlap across a node and an escape child (the escaped
/// character is text of both), so ranges are merged before slicing.
fn subtree_text(node: usize, nodes: &[InlineNode], source: &str, start_byte: usize) -> String {
    let root = &nodes[node];
    if root.children.is_empty() {
        let mut content = root.content.iter();
        let Some(first) = content.next() else {
            return String::new();
        };
        if content.next().is_none() {
            debug_assert!(start_byte <= first.start && first.end <= start_byte + source.len());
            return source[(first.start - start_byte)..(first.end - start_byte)].to_string();
        }
    }

    let mut buf = RangeBuf::new();
    let mut stack = IndexStack::new();
    stack.push(node);
    while let Some(idx) = stack.pop() {
        let node = &nodes[idx];
        for range in &node.content {
            buf.push(range.clone());
        }
        for &child in &node.children {
            stack.push(child);
        }
    }

    let write = {
        let ranges = buf.ranges();
        ranges.sort_by_key(|range| (range.start, range.end));
        let mut write = 0usize;
        for read in 0..ranges.len() {
            let next = ranges[read].clone();
            if write > 0 && next.start <= ranges[write - 1].end {
                if next.end > ranges[write - 1].end {
                    ranges[write - 1].end = next.end;
                }
            } else {
                ranges[write] = next;
                write += 1;
            }
        }
        write
    };
    buf.truncate(write);

    let ranges = buf.ranges();
    let total: usize = ranges.iter().map(|range| range.end - range.start).sum();
    if total == 0 {
        return String::new();
    }
    let mut text = String::with_capacity(total);
    for range in ranges.iter() {
        debug_assert!(start_byte <= range.start && range.end <= start_byte + source.len());
        text.push_str(&source[(range.start - start_byte)..(range.end - start_byte)]);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_index::{BlockIndex, BlockKind};

    fn spans(source: &str) -> Vec<InlineSpan> {
        parse_inlines_in_block(source, 0)
    }

    fn span_text<'a>(source: &'a str, span: &InlineSpan) -> &'a str {
        &source[span.range.clone()]
    }

    fn tree(source: &str) -> InlineParse {
        parse_inline_tree_in_block(source, 0)
    }

    /// Structural invariants: non-empty, sorted, non-overlapping, in source,
    /// on char boundaries.
    fn assert_valid(source: &str, spans: &[InlineSpan]) {
        let mut previous_end = 0;
        for span in spans {
            assert!(
                span.range.start < span.range.end,
                "empty span in {source:?}"
            );
            assert!(
                span.range.end <= source.len(),
                "span {:?} out of {source:?}",
                span.range
            );
            assert!(
                previous_end <= span.range.start,
                "overlapping spans in {source:?}: {spans:?}"
            );
            assert!(source.is_char_boundary(span.range.start));
            assert!(source.is_char_boundary(span.range.end));
            previous_end = span.range.end;
        }
    }

    fn kinds(source: &str) -> Vec<InlineKind> {
        spans(source).into_iter().map(|span| span.kind).collect()
    }

    #[test]
    fn emphasis_is_one_span_over_the_whole_construct() {
        let source = "a *em* b";
        let spans = spans(source);
        assert_eq!(
            spans,
            vec![InlineSpan {
                kind: InlineKind::Emphasis,
                range: 2..6,
            }]
        );
        assert_eq!(span_text(source, &spans[0]), "*em*");
        assert_valid(source, &spans);
    }

    #[test]
    fn strong_is_one_span_over_the_whole_construct() {
        let source = "**strong**";
        let spans = spans(source);
        assert_eq!(
            spans,
            vec![InlineSpan {
                kind: InlineKind::Strong,
                range: 0..10,
            }]
        );
        assert_valid(source, &spans);
    }

    #[test]
    fn nested_emphasis_splits_the_strong_span() {
        // `**a *b* c**`: strong 0..4 and 7..11 around emphasis 4..7.
        let source = "**a *b* c**";
        let spans = spans(source);
        assert_eq!(
            spans,
            vec![
                InlineSpan {
                    kind: InlineKind::Strong,
                    range: 0..4,
                },
                InlineSpan {
                    kind: InlineKind::Emphasis,
                    range: 4..7,
                },
                InlineSpan {
                    kind: InlineKind::Strong,
                    range: 7..11,
                },
            ]
        );
        assert_valid(source, &spans);
        assert_eq!(span_text(source, &spans[1]), "*b*");
    }

    /// Recovered by replaying the adversarial fuzz RNG (seed `0xFEED_5EED`,
    /// doc 57, step 86): an email autolink followed by an escape and a code
    /// span. Before the frame-pop fix the strikethrough span overlapped the
    /// code span.
    #[test]
    fn autolink_regression_from_fuzz_seed_feed5eed() {
        let source = "~[h\" <b\\*'p_h|[*🙂)@_x.*.t`t1[)@-\".!-==__)[|`1\n中🙂\"<!<h@h>'/x[\r=a (h-🙂\"(p中pa'\\:=`x)//\nb'~\r<中🙂中\n)`\\.é~中(é!中中/&|aé中]]~";
        assert_eq!(source.len(), 145);
        let spans = spans(source);
        assert_valid(source, &spans);
        assert!(spans.iter().any(|span| span.kind == InlineKind::Autolink));
        assert!(spans.iter().any(|span| span.kind == InlineKind::Code));
        assert!(spans.iter().any(|span| span.kind == InlineKind::Escape));
    }

    #[test]
    fn code_span_with_backticks_is_one_span() {
        let source = "a ``co`de`` b";
        let spans = spans(source);
        assert_eq!(
            spans,
            vec![InlineSpan {
                kind: InlineKind::Code,
                range: 2..11,
            }]
        );
        assert_eq!(span_text(source, &spans[0]), "``co`de``");
        assert_valid(source, &spans);
    }

    #[test]
    fn link_and_image_include_their_title() {
        let link = "[text](https://x \"title\")";
        let link_spans = spans(link);
        assert_eq!(link_spans.len(), 1);
        assert_eq!(link_spans[0].kind, InlineKind::Link);
        assert_eq!(span_text(link, &link_spans[0]), link);
        assert_valid(link, &link_spans);

        let image = "![alt](img.png \"title\")";
        let image_spans = spans(image);
        assert_eq!(image_spans.len(), 1);
        assert_eq!(image_spans[0].kind, InlineKind::Image);
        assert_eq!(span_text(image, &image_spans[0]), image);
        assert_valid(image, &image_spans);
    }

    #[test]
    fn link_with_nested_emphasis_keeps_both_kinds() {
        let source = "[a *b*](u)";
        let spans = spans(source);
        assert_eq!(
            kinds(source),
            vec![InlineKind::Link, InlineKind::Emphasis, InlineKind::Link]
        );
        assert_eq!(span_text(source, &spans[1]), "*b*");
        assert_valid(source, &spans);
    }

    #[test]
    fn autolinks_are_recognized_for_urls_and_email() {
        for source in ["<https://example.com>", "<a@b.c>"] {
            let spans = spans(source);
            assert_eq!(spans.len(), 1, "{source}");
            assert_eq!(spans[0].kind, InlineKind::Autolink, "{source}");
            assert_eq!(span_text(source, &spans[0]), source);
            assert_valid(source, &spans);
        }
    }

    /// An autolink's `End` is a `TagEnd::Link`; it must close the autolink
    /// frame by position, never leave it on the stack. The repros are from
    /// the KU-win-005 adversarial/technical reviews (F-AR-001/F-TR-001).
    #[test]
    fn autolink_frames_are_popped_at_their_end() {
        type ExpectedSpan = (InlineKind, Range<usize>);
        type Case<'a> = (&'a str, &'a [ExpectedSpan]);
        let cases: &[Case<'_>] = &[
            (
                r"<https://x> *a\*b*",
                &[
                    (InlineKind::Autolink, 0..11),
                    (InlineKind::Emphasis, 12..14),
                    (InlineKind::Escape, 14..16),
                    (InlineKind::Emphasis, 16..18),
                ],
            ),
            (
                "~~<https://x> `c`~~",
                &[
                    (InlineKind::Strikethrough, 0..2),
                    (InlineKind::Autolink, 2..13),
                    (InlineKind::Strikethrough, 13..14),
                    (InlineKind::Code, 14..17),
                    (InlineKind::Strikethrough, 17..19),
                ],
            ),
            (
                "[a <https://x> *b*](u)",
                &[
                    (InlineKind::Link, 0..3),
                    (InlineKind::Autolink, 3..14),
                    (InlineKind::Link, 14..15),
                    (InlineKind::Emphasis, 15..18),
                    (InlineKind::Link, 18..22),
                ],
            ),
            (
                "[a <a@b.c> *b*](u)",
                &[
                    (InlineKind::Link, 0..3),
                    (InlineKind::Autolink, 3..10),
                    (InlineKind::Link, 10..11),
                    (InlineKind::Emphasis, 11..14),
                    (InlineKind::Link, 14..18),
                ],
            ),
        ];
        for (source, expected) in cases {
            let spans = spans(source);
            let actual: Vec<(InlineKind, Range<usize>)> = spans
                .iter()
                .map(|span| (span.kind, span.range.clone()))
                .collect();
            assert_eq!(&actual, expected, "{source:?}");
            assert_valid(source, &spans);
        }
    }

    #[test]
    fn strikethrough_is_recognized() {
        let source = "~~gone~~";
        let spans = spans(source);
        assert_eq!(
            spans,
            vec![InlineSpan {
                kind: InlineKind::Strikethrough,
                range: 0..8,
            }]
        );
        assert_valid(source, &spans);
    }

    #[test]
    fn escapes_are_leaf_spans_over_both_bytes() {
        let source = r"a \*not em\* b";
        let spans = spans(source);
        assert_eq!(kinds(source), vec![InlineKind::Escape; 2]);
        assert_eq!(span_text(source, &spans[0]), r"\*");
        assert_eq!(span_text(source, &spans[1]), r"\*");
        assert_valid(source, &spans);
    }

    #[test]
    fn escape_owners_match_a_full_scan_of_nested_and_adjacent_events() {
        let fragments = [
            r"\* ",
            r"**a \* _b \!_ \* end** ",
            r#"[x \] word](a\(b\) "t\!") "#,
            r"~~hello \& **text \_**~~ ",
            r"![\*](x\(y\)) ",
            r"`\`` [a](b) ",
            r"[outer ![inner \*](pic\!)](link\!) ",
            r"\! $x\_y$ \* ",
            r"\\",
        ];
        for a in fragments {
            for b in fragments {
                let s = format!("{a} {b} {a} {b}");
                let frames = fold_frames(&s, Parser::new_ext(&s, GFM_OPTIONS), None, true);
                for leaf in frames.iter().filter(|f| f.kind == InlineKind::Escape) {
                    let expected = frames.iter().rposition(|f| {
                        f.kind != InlineKind::Escape
                            && f.full.start <= leaf.full.start
                            && leaf.full.end <= f.full.end
                    });
                    assert_eq!(leaf.parent, expected, "{s}");
                    let mut parent = expected;
                    let mut visible = expected.is_none();
                    while let Some(id) = parent {
                        let f = &frames[id];
                        visible |= f.content.iter().any(|r| r.contains(&(leaf.full.start + 1)));
                        parent = f.parent;
                    }
                    assert_eq!(!leaf.content.is_empty(), visible, "{s}");
                }
            }
        }
    }

    #[test]
    fn many_escapes_stay_inside_bold_or_link_text_and_out_of_destinations() {
        let n = 12000;
        let source = format!("**{}end** {}", r"\! ".repeat(n), r"[x\!](c\() ".repeat(n));
        let parsed = tree(&source);
        let mut totals = [0; 3];
        for leaf in parsed.nodes.iter().filter(|p| p.kind == InlineKind::Escape) {
            let owner = &parsed.nodes[leaf.parent.unwrap()];
            let bucket = match (owner.kind, leaf.content.is_empty()) {
                (InlineKind::Strong, false) => 0,
                (InlineKind::Link, false) => 1,
                (InlineKind::Link, true) => 2,
                pair => panic!("unexpected owner {pair:?}"),
            };
            totals[bucket] += 1;
        }
        assert_eq!(totals, [n; 3]);
        assert_eq!(parsed.spans, spans(&source));
    }

    #[test]
    fn escapes_are_not_reported_inside_code() {
        assert_eq!(kinds("`a \\* b`"), vec![InlineKind::Code]);
        assert!(spans("```\n\\* not an escape\n```\n").is_empty());
    }

    #[test]
    fn math_owns_its_escapes_and_keeps_row_separators() {
        for (source, kind) in [
            (r"\* $a\&b\_\{1\}$ \*", InlineKind::Math),
            (r"\* $$a &= b \\ x &= y$$ \*", InlineKind::MathBlock),
        ] {
            assert_valid(source, &spans(source));
            assert_eq!(
                kinds(source),
                vec![InlineKind::Escape, kind, InlineKind::Escape]
            );
            let parsed = tree(source);
            assert_eq!(parsed.spans, spans(source));
            assert_eq!(parsed.nodes.len(), 3);
            assert_eq!(parsed.nodes[1].kind, kind);
            assert!(parsed.nodes[1].children.is_empty());
        }
    }

    #[test]
    fn escape_inside_a_construct_splits_it() {
        let source = r"[x](a\*b)";
        let spans = spans(source);
        assert!(spans.iter().any(|span| span.kind == InlineKind::Escape));
        assert!(spans.iter().any(|span| span.kind == InlineKind::Link));
        assert_valid(source, &spans);
    }

    #[test]
    fn plain_text_has_no_spans() {
        assert!(spans("").is_empty());
        assert!(spans("plain text, no constructs").is_empty());
        assert!(spans("just [brackets] and (parens)").is_empty());
    }

    #[test]
    fn multiline_blocks_keep_document_order() {
        let source = "para *em*\nmore **strong**\n";
        let spans = spans(source);
        assert_eq!(
            kinds(source),
            vec![InlineKind::Emphasis, InlineKind::Strong]
        );
        assert_valid(source, &spans);
    }

    #[test]
    fn spans_are_document_byte_offsets_over_multibyte_text() {
        // 'é' is two bytes, so the block starts at byte 5 while its char
        // offset is 4: the span must be a byte offset into the document.
        let text = "# é\n\npara *em* and `code`\n";
        let index = BlockIndex::new(text);
        let (block_index, block) = index
            .blocks()
            .iter()
            .enumerate()
            .find(|(_, block)| block.leaf == BlockKind::Paragraph)
            .expect("paragraph block");
        let spans = parse_inlines(&index, block_index);
        assert!(!spans.is_empty());

        let block_start = index.text_buffer().char_to_byte(block.range.start);
        let block_end = block_start + index.text_buffer().slice(block.range.clone()).len();
        for span in &spans {
            assert!(block_start <= span.range.start, "{span:?}");
            assert!(span.range.end <= block_end, "{span:?}");
            assert!(text.is_char_boundary(span.range.start));
            assert!(text.is_char_boundary(span.range.end));
        }
        let emphasis = spans
            .iter()
            .find(|span| span.kind == InlineKind::Emphasis)
            .expect("emphasis span");
        assert_eq!(&text[emphasis.range.clone()], "*em*");
        let code = spans
            .iter()
            .find(|span| span.kind == InlineKind::Code)
            .expect("code span");
        assert_eq!(&text[code.range.clone()], "`code`");
    }

    #[test]
    fn out_of_range_block_is_empty() {
        let index = BlockIndex::new("para\n");
        assert!(parse_inlines(&index, 99).is_empty());
        assert_eq!(parse_inline_tree(&index, 99), InlineParse::default());
    }

    // -----------------------------------------------------------------------
    // Node tree
    // -----------------------------------------------------------------------

    /// Every node is reachable from a root, parents precede children, and
    /// parent/child links agree.
    fn assert_tree_valid(parse: &InlineParse) {
        for (idx, node) in parse.nodes.iter().enumerate() {
            assert!(node.range.start < node.range.end, "empty node {idx}");
            if let Some(parent) = node.parent {
                assert!(parent < idx, "parent after child: {idx} in {parent}");
                assert!(
                    parse.nodes[parent].children.contains(&idx),
                    "node {idx} missing from parent {parent}'s children"
                );
                assert!(
                    parse.nodes[parent].range.start <= node.range.start
                        && node.range.end <= parse.nodes[parent].range.end,
                    "child {idx} outside parent {parent}"
                );
            }
            for &child in &node.children {
                assert!(child > idx, "child {child} before parent {idx}");
                assert_eq!(
                    parse.nodes[child].parent,
                    Some(idx),
                    "child {child} disagrees about its parent"
                );
            }
        }
    }

    #[test]
    fn triple_emphasis_keeps_both_kinds_in_the_tree() {
        let parse = tree("***x***");
        assert_tree_valid(&parse);
        let strong = parse
            .nodes
            .iter()
            .position(|node| node.kind == InlineKind::Strong)
            .expect("strong node");
        let parent = parse.nodes[strong].parent.expect("strong has a parent");
        assert_eq!(parse.nodes[parent].kind, InlineKind::Emphasis);
        assert_eq!(parse.nodes[parent].parent, None);
        assert_eq!(parse.nodes[parent].range, 0..7);
        assert_eq!(parse.nodes[strong].range, 1..6);
        // The text `x` belongs to the strong node.
        assert_eq!(parse.nodes[strong].content, range_list(3..4));
    }

    #[test]
    fn code_hides_one_padding_space_on_each_side_only_for_nonblank_content() {
        for (source, expected) in [
            ("` abc `", "abc"),
            ("`  한🙂  `", " 한🙂 "),
            ("`` `edge` ``", "`edge`"),
            ("`   `", "   "),
            ("` x`", " x"),
            ("`x `", "x "),
        ] {
            let parsed = tree(source);
            let content = parsed.nodes[0].body_range(&parsed.nodes).unwrap();
            assert_eq!(&source[content], expected, "{source:?}");
        }
        let parsed = tree("[`` `edge` ``](url)");
        assert_eq!(parsed.links[0].text, "`edge`");
    }

    #[test]
    fn nested_strong_and_emphasis_form_a_chain() {
        let parse = tree("**a *b* c**");
        assert_tree_valid(&parse);
        let strong = parse
            .nodes
            .iter()
            .position(|node| node.kind == InlineKind::Strong)
            .expect("strong");
        let emphasis = parse
            .nodes
            .iter()
            .position(|node| node.kind == InlineKind::Emphasis)
            .expect("emphasis");
        assert_eq!(parse.nodes[emphasis].parent, Some(strong));
        assert_eq!(parse.nodes[strong].children, vec![emphasis]);
        assert_eq!(parse.nodes[strong].content, vec![2..4, 7..9]);
        assert_eq!(parse.nodes[emphasis].content, range_list(5..6));
    }

    #[test]
    fn link_with_nested_strong_keeps_the_chain() {
        let parse = tree("[**a**](u)");
        assert_tree_valid(&parse);
        let link = parse
            .nodes
            .iter()
            .position(|node| node.kind == InlineKind::Link)
            .expect("link");
        let strong = parse
            .nodes
            .iter()
            .position(|node| node.kind == InlineKind::Strong)
            .expect("strong");
        assert_eq!(parse.nodes[link].parent, None);
        assert_eq!(parse.nodes[strong].parent, Some(link));
        assert_eq!(parse.nodes[link].range, 0..10);
        assert_eq!(parse.nodes[strong].range, 1..6);
        assert_eq!(parse.nodes[strong].content, range_list(3..4));
    }

    #[test]
    fn nodes_are_in_document_order_and_spans_derive_from_them() {
        for source in [
            "a *b* **c** `d` [e](f) ![g](h) <https://i> ~~j~~ \\* k",
            "**a *b* c** and [x](y)",
            "> quoted *em* and `code`\n",
        ] {
            let parse = tree(source);
            assert_tree_valid(&parse);
            let mut previous = 0;
            for node in &parse.nodes {
                assert!(
                    previous <= node.range.start,
                    "{source:?}: {:?}",
                    parse.nodes
                );
                previous = node.range.start;
            }
            // The flat view is exactly the tree's own regions.
            let mut derived = Vec::new();
            for node in &parse.nodes {
                let children: Vec<Range<usize>> = node
                    .children
                    .iter()
                    .map(|&child| parse.nodes[child].range.clone())
                    .collect();
                for range in own_regions(&node.range, &children) {
                    derived.push(InlineSpan {
                        kind: node.kind,
                        range,
                    });
                }
            }
            derived.sort_by_key(|span| (span.range.start, span.range.end));
            assert_eq!(parse.spans, derived, "{source:?}");
        }
    }

    // -----------------------------------------------------------------------
    // Link targets
    // -----------------------------------------------------------------------

    #[test]
    fn label_sources_use_the_parser_at_nonzero_absolute_offsets() {
        for (text, label) in [
            ("[**강조**](url)", "**강조**"),
            ("[`]`](url)", "`]`"),
            (r"[last\]](a\*b)", r"last\]"),
            ("<user@example.org>", "user@example.org"),
            ("[![Alt](img.jpg)](url)", "![Alt](img.jpg)"),
            ("![a [b]](url)", "a [b]"),
            ("![](img)", ""),
            (r#"[](foo "a\*b")"#, ""),
            (r#"[a <b title="]">](foo "a\*b")"#, r#"a <b title="]">"#),
        ] {
            let parsed = parse_inline_tree_in_block(text, 27);
            let at = &parsed.links[0].label;
            assert_eq!(&text[at.start - 27..at.end - 27], label, "{text}");
        }
    }

    #[test]
    fn inline_link_keeps_destination_and_title() {
        let parse = tree("[x](u \"t\")");
        assert_eq!(parse.links.len(), 1);
        assert_eq!(parse.links[0].range, 0..10);
        assert_eq!(
            parse.links[0].target,
            LinkTarget::Inline {
                destination: "u".to_string(),
                title: Some("t".to_string()),
            }
        );
        assert_eq!(parse.links[0].text, "x");
    }

    #[test]
    fn inline_link_without_title_has_none() {
        let parse = tree("[x](u)");
        assert_eq!(
            parse.links[0].target,
            LinkTarget::Inline {
                destination: "u".to_string(),
                title: None,
            }
        );
    }

    #[test]
    fn autolink_keeps_its_destination() {
        let parse = tree("<https://x>");
        assert_eq!(parse.links.len(), 1);
        assert_eq!(
            parse.links[0].target,
            LinkTarget::Inline {
                destination: "https://x".to_string(),
                title: None,
            }
        );
        assert_eq!(parse.links[0].text, "https://x");
    }

    #[test]
    fn collapsed_references_own_exactly_one_empty_bracket_pair() {
        for prefix in ["", "!"] {
            let paragraph =
                format!("한 {prefix}[ref][][] {prefix}[ref][] {prefix}[x][ref][] {prefix}[ref]");
            let document = format!("[ref]: /url\n\n{paragraph}\n");
            let index = BlockIndex::new(&document);
            let tree = parse_inline_tree(&index, 1);
            let expected =
                ["[ref][]", "[ref][]", "[x][ref]", "[ref]"].map(|s| format!("{prefix}{s}"));
            assert_eq!(tree.links.len(), expected.len());
            for (link, wanted) in tree.links.iter().zip(&expected) {
                assert_eq!(&document[link.range.clone()], wanted);
                assert_eq!(&document[link.label.clone()], link.text);
                assert!(tree.nodes.iter().any(|n| n.range == link.range));
            }
            assert_eq!(tree.spans, parse_inlines(&index, 1));

            // Definitions can also be local to the parser's input.
            let tree = parse_inline_tree_in_block(&document, 12);
            assert_eq!(tree.links.len(), expected.len());
            for (link, wanted) in tree.links.iter().zip(&expected) {
                assert_eq!(
                    &document[link.range.start - 12..link.range.end - 12],
                    wanted
                );
            }
        }
    }

    #[test]
    fn reference_forms_keep_label_and_definition_epoch() {
        let index = BlockIndex::new("[ref]: /url \"t\"\n\n[x][ref] [ref][] [ref]\n");
        let block = index
            .blocks()
            .iter()
            .position(|block| block.leaf == BlockKind::Paragraph)
            .expect("paragraph");
        let epoch = index.definitions().epoch("ref").expect("epoch");
        let parse = parse_inline_tree(&index, block);
        assert_eq!(parse.links.len(), 3, "{:?}", parse.links);
        for info in &parse.links {
            assert_eq!(
                info.target,
                LinkTarget::Reference {
                    label: "ref".to_string(),
                    destination: "/url".to_string(),
                    title: Some("t".to_string()),
                    def_epoch: Some(epoch),
                }
            );
        }
        let texts: Vec<&str> = parse.links.iter().map(|info| info.text.as_str()).collect();
        assert_eq!(texts, vec!["x", "ref", "ref"]);
    }

    #[test]
    fn undefined_reference_produces_no_link() {
        let index = BlockIndex::new("[nope] and [x][missing]\n");
        let parse = parse_inline_tree(&index, 0);
        assert!(parse.links.is_empty());
        assert!(parse.nodes.is_empty());
    }

    #[test]
    fn image_reference_keeps_its_target() {
        let index = BlockIndex::new("[img]: /pic.png\n\n![alt][img]\n");
        let block = index
            .blocks()
            .iter()
            .position(|block| block.leaf == BlockKind::Paragraph)
            .expect("paragraph");
        let epoch = index.definitions().epoch("img");
        let parse = parse_inline_tree(&index, block);
        assert_eq!(parse.links.len(), 1);
        assert_eq!(
            parse.links[0].target,
            LinkTarget::Reference {
                label: "img".to_string(),
                destination: "/pic.png".to_string(),
                title: None,
                def_epoch: epoch,
            }
        );
        assert_eq!(parse.links[0].text, "alt");
        assert!(parse
            .nodes
            .iter()
            .any(|node| node.kind == InlineKind::Image));
    }

    #[test]
    fn escape_is_a_node_with_the_escaped_char_as_content() {
        let parse = tree(r"\*");
        assert_tree_valid(&parse);
        assert_eq!(parse.nodes.len(), 1);
        assert_eq!(parse.nodes[0].kind, InlineKind::Escape);
        assert_eq!(parse.nodes[0].range, 0..2);
        assert_eq!(parse.nodes[0].content, range_list(1..2));
    }

    /// F-TR-001 / F-AR-001: an escaped character inside a hidden marker
    /// (destination, title, reference label) is syntax, not text. Keeping its
    /// content leaked it into the display and into link/alt text.
    #[test]
    fn escape_content_is_kept_only_in_visible_text() {
        let escape = |parse: &InlineParse| {
            parse
                .nodes
                .iter()
                .find(|node| node.kind == InlineKind::Escape)
                .expect("escape node")
                .clone()
        };
        // Visible: top level, emphasis content, link label, image alt.
        for source in [r"\*", "*a\\*b*", "[a\\*b](u)", "![a\\*b](i)"] {
            assert!(
                !escape(&tree(source)).content.is_empty(),
                "{source:?} should keep the escaped character"
            );
        }
        // Hidden: link/image destination, title, reference label.
        for source in ["[x](a\\*b)", "[x](u \"a\\*b\")", "![alt](a\\*b)"] {
            assert!(
                escape(&tree(source)).content.is_empty(),
                "{source:?} should hide the escaped character"
            );
        }
        let definitions = DefinitionMap::from_text("[a\\*b]: /url\n");
        let parse = parse_inline_tree_in_block_with("[x][a\\*b]", 0, &definitions);
        assert!(escape(&parse).content.is_empty());
    }

    /// The span-only fast path and the tree path share one event fold, so
    /// their span views must agree byte for byte.
    #[test]
    fn span_path_matches_tree_path() {
        let sources = [
            "",
            "plain text",
            "***x*** and **a *b* c**",
            "[x](a\\*b) and ![alt](u) and <https://x>",
            r"a \*not em\* `code` ~~gone~~",
            "> quoted *em* and `code`\n",
            "| a | b |\n|---|---|\n| `x|y` | *z* |\n",
            "[ref]: /url\n\nuse [ref] and [x][ref]\n",
            "é中🙂 *é*",
        ];
        for source in sources {
            for start_byte in [0usize, 7] {
                assert_eq!(
                    parse_inlines_in_block(source, start_byte),
                    parse_inline_tree_in_block(source, start_byte).spans,
                    "{source:?} at {start_byte}"
                );
            }
            let definitions = DefinitionMap::from_text("[ref]: /url\n");
            assert_eq!(
                parse_inlines_in_block_with(source, 3, &definitions),
                parse_inline_tree_in_block_with(source, 3, &definitions).spans,
                "{source:?}"
            );
        }

        let index = BlockIndex::new("# é\n\npara *em* [ref] `code`\n\n[ref]: /url\n");
        for block in 0..index.blocks().len() {
            assert_eq!(
                parse_inlines(&index, block),
                parse_inline_tree(&index, block).spans,
                "block {block}"
            );
            assert_eq!(
                parse_inlines_with(&index, block, index.definitions()),
                parse_inline_tree_with(&index, block, index.definitions()).spans,
                "block {block} with definitions"
            );
        }
    }

    #[test]
    fn single_slot_storage_supports_iteration_and_membership() {
        let parse = tree("a *b* c");
        assert_eq!(parse.nodes.len(), 1);
        let node = &parse.nodes[0];
        assert!(node.children.is_empty());
        assert_eq!(node.children.len(), 0);
        assert!(!node.children.contains(&0));
        assert_eq!(node.children.iter().count(), 0);
        assert_eq!(node.content.len(), 1);
        assert!(!node.content.is_empty());
        assert_eq!(node.content.iter().cloned().collect::<Vec<_>>(), vec![3..4]);
        assert_eq!(
            (&node.content).into_iter().cloned().collect::<Vec<_>>(),
            vec![3..4]
        );

        let parse = tree("**a *b* c**");
        let strong = parse
            .nodes
            .iter()
            .position(|node| node.kind == InlineKind::Strong)
            .expect("strong");
        let emphasis = parse
            .nodes
            .iter()
            .position(|node| node.kind == InlineKind::Emphasis)
            .expect("emphasis");
        let node = &parse.nodes[strong];
        assert_eq!(node.children.len(), 1);
        assert!(node.children.contains(&emphasis));
        assert_eq!(
            node.children.iter().copied().collect::<Vec<_>>(),
            vec![emphasis]
        );
        assert_eq!(
            (&node.children).into_iter().copied().collect::<Vec<_>>(),
            vec![emphasis]
        );
        assert_eq!(node.content.len(), 2);
        assert_eq!(node.content.iter().count(), 2);
        assert!(parse.nodes[emphasis].children.is_empty());
    }

    #[test]
    fn shift_and_merge_merges_sorted_and_unsorted_ranges() {
        let mut sorted = InlineRanges::new();
        sorted.push(1..2);
        sorted.push(3..4);
        sorted.push(4..6);
        sorted.push(8..9);
        sorted.shift_and_merge(10);
        assert_eq!(sorted.len(), 3);
        assert_eq!(
            sorted.iter().cloned().collect::<Vec<_>>(),
            vec![11..12, 13..16, 18..19]
        );

        // Unsorted input exercises the rare sort fallback, and adjacent
        // ranges still coalesce after reordering.
        let mut unsorted = InlineRanges::new();
        unsorted.push(5..6);
        unsorted.push(1..2);
        unsorted.push(4..5);
        unsorted.shift_and_merge(10);
        assert_eq!(unsorted.len(), 2);
        assert_eq!(
            unsorted.iter().cloned().collect::<Vec<_>>(),
            vec![11..12, 14..16]
        );

        let mut single = InlineRanges::one(2..5);
        single.shift_and_merge(7);
        assert_eq!(single.iter().cloned().collect::<Vec<_>>(), vec![9..12]);
        assert_eq!(single.len(), 1);

        let mut empty = InlineRanges::new();
        empty.shift_and_merge(7);
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert_eq!(empty.iter().count(), 0);
    }

    #[test]
    fn scratch_frame_buffer_reuse_matches_fresh_parses() {
        let definitions = DefinitionMap::from_text("[ref]: /url \"t\"\n");
        let sources = [
            "plain text",
            "**a *b* c** and [x](u)",
            "[x][ref] ![alt](i)",
            "`code` ~~gone~~ <https://x>",
            "***deep*** a \\* escape",
            "",
        ];
        let expected: Vec<InlineParse> = sources
            .iter()
            .map(|source| parse_inline_tree_in_block_with(source, 5, &definitions))
            .collect();
        let mut frames = Vec::new();
        for (source, want) in sources.iter().zip(&expected) {
            let got = parse_inline_tree_in_block_with_scratch(source, 5, &definitions, &mut frames);
            assert_eq!(&got, want, "{source:?}");
            assert!(frames.is_empty(), "scratch must be left empty");
        }
        // A previously allocated buffer is reused for the next parse.
        assert!(frames.capacity() > 0);
        let capacity = frames.capacity();
        let big = "**a *b* c** `code` [x](u) ~~s~~";
        let got = parse_inline_tree_in_block_with_scratch(big, 0, &definitions, &mut frames);
        assert_eq!(got, parse_inline_tree_in_block_with(big, 0, &definitions));
        assert!(frames.is_empty());
        assert!(frames.capacity() >= capacity);
    }
}
