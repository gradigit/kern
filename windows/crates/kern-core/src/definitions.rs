//! Document-scoped Markdown link reference definitions.
//!
//! A link reference definition (`[label]: destination "title"`) is
//! document-global: `[foo]` in one block resolves against `[foo]: /url` in any
//! other block, before or after the use. [`DefinitionMap`] is that document-wide
//! table: every definition is collected once, keyed by the
//! [normalized](normalize_label) label, and the first definition of a label
//! wins (CommonMark's matching rule).
//!
//! The table is built by `pulldown-cmark` in document context, so
//! multi-line definitions (`[foo]:\n  /url`) and definitions inside
//! blockquotes or list items are recognized exactly as the parser that resolves
//! them recognizes them. Each entry is attributed to the [`Block`] containing
//! the definition's first byte (a multi-line definition can therefore be
//! attributed to the paragraph block holding its first line), and carries an
//! [`epoch`] that changes whenever the effective definition for its label
//! changes - the key an inline-span cache uses to invalidate blocks that
//! depend on a definition.
//!
//! [`epoch`]: Definition::epoch

use std::collections::BTreeMap;
use std::ops::Range;

use pulldown_cmark::Parser;
use unicase::UniCase;

use crate::block_index::{fnv1a64, Block, BlockIndex};
use crate::parser::GFM_OPTIONS;

mod context;

/// Normalize a link label for matching, per CommonMark: trim and collapse
/// ASCII whitespace runs to one space.
///
/// The whitespace class is exactly what `pulldown-cmark` collapses - ASCII
/// space, tab, line endings and form feed - so a non-breaking space is label
/// content, not a separator. Case-insensitive comparison is done by
/// [`UniCase`], the same crate and comparison `pulldown-cmark` uses, so this
/// function preserves case.
pub fn normalize_label(label: &str) -> String {
    let mut normalized = String::with_capacity(label.len());
    let mut pending_space = false;
    for ch in label.chars() {
        if is_label_whitespace(ch) {
            pending_space = !normalized.is_empty();
        } else {
            if pending_space {
                normalized.push(' ');
                pending_space = false;
            }
            normalized.push(ch);
        }
    }
    normalized
}

/// ASCII whitespace as CommonMark (and pulldown-cmark) treats it in labels.
fn is_label_whitespace(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// One link reference definition, resolved document-wide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    /// Link destination, exactly as written (angle brackets and escapes
    /// already processed by the parser).
    pub destination: String,
    /// Optional title, exactly as written (delimiters stripped).
    pub title: Option<String>,
    /// Full byte range of the definition source in the document, exactly as
    /// `pulldown-cmark` recognizes it (label, destination, optional title and
    /// any continuation lines of a multi-line definition).
    ///
    /// This is the range a WYSIWYG decoration hides; it is document-scoped
    /// because a definition can live inside a paragraph or a container, not
    /// only in a [`ReferenceDefinition`](crate::BlockKind::ReferenceDefinition)
    /// block.
    pub span: Range<usize>,
    /// Index into [`BlockIndex::blocks`] of the block containing the
    /// definition's first byte, when the map was built from an index.
    ///
    /// This is the block whose `content_hash` feeds [`epoch`](Self::epoch); it
    /// is not necessarily a [`ReferenceDefinition`](crate::BlockKind::ReferenceDefinition)
    /// block (a definition whose label line is not classified as one still
    /// belongs to its paragraph block).
    pub block_index: Option<usize>,
    /// [`Block::id`] of that block, when known.
    pub block_id: Option<u64>,
    /// Content-derived version of this definition.
    ///
    /// It hashes the normalized label, destination, title and the owning
    /// block's id and content hash, so it changes whenever anything observable
    /// about the effective definition changes - an edit to the definition, to
    /// its owning block, the removal of an earlier duplicate that makes
    /// another definition effective (even an identical one, whose block id
    /// differs), and `title: None` vs `title: Some("")` - and stays the same
    /// when unrelated text changes. It is a version tag, not a counter:
    /// compare epochs for equality, do not order them. Epochs are comparable
    /// between maps built the same way (both
    /// [`from_index`](DefinitionMap::from_index)); [`fingerprint`](DefinitionMap::fingerprint)
    /// is the construction-independent identity of the definitions.
    pub epoch: u64,
}

/// Every link reference definition of a document, by normalized label.
///
/// Built once per document with [`DefinitionMap::from_index`] (or
/// [`DefinitionMap::from_text`]) and shared by every inline parse that needs
/// cross-block reference resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionMap {
    definitions: BTreeMap<UniCase<String>, Definition>,
    /// Every definition's source span, sorted by start offset (parallel to
    /// nothing: spans are positional, labels are lookup).
    spans: Vec<Range<usize>>,
    fingerprint: u64,
    /// Hash of `(label, epoch)` pairs; unlike `fingerprint` this covers
    /// attribution (see [`DefinitionMap::identity`]).
    identity: u64,
}

impl Default for DefinitionMap {
    fn default() -> Self {
        Self::new()
    }
}

impl DefinitionMap {
    /// An empty map (no references resolve).
    pub fn new() -> Self {
        Self {
            definitions: BTreeMap::new(),
            spans: Vec::new(),
            fingerprint: fnv1a64(&[]),
            identity: fnv1a64(&[]),
        }
    }

    /// Collect definitions from `text` without block attribution.
    pub fn from_text(text: &str) -> Self {
        Self::build(text, None, 0)
    }

    /// Collect definitions from `index`, attributing each to its block.
    ///
    /// Every definition contains the `]:` marker of its label line, inside one
    /// block, so a document where no block carries it has no definitions and
    /// skips the whole-document parse. The marker must also sit in a block
    /// whose leaf can hold paragraph content, including paragraphs the block
    /// scanner tentatively promoted to a setext heading or table before the
    /// complete label was resolved. A code fence that merely mentions `]:`
    /// (a Python type annotation, a slice expression) therefore does not
    /// trigger a whole-document parse.
    pub fn from_index(index: &BlockIndex) -> Self {
        if !index.has_definition_candidates() {
            return Self::new();
        }
        Self::from_index_text(index, &index.text_buffer().to_string())
    }

    /// The caller has already checked the block flags and owns the exact
    /// UTF-8 text that the index was built from.
    pub(crate) fn from_index_text(index: &BlockIndex, text: &str) -> Self {
        let region = context::region(text);
        Self::build(&text[region.clone()], Some(index), region.start)
    }

    fn build(text: &str, index: Option<&BlockIndex>, base: usize) -> Self {
        let parser = Parser::new_ext(text, GFM_OPTIONS);
        // `RefDefs` is a HashMap with randomized iteration order. Collect first
        // and process in document order so that when two pulldown labels fold
        // to the same key, the first definition in the document wins
        // deterministically (CommonMark's rule).
        let mut collected: Vec<(usize, String, Definition)> = parser
            .reference_definitions()
            .iter()
            .map(|(label, definition)| {
                let label = normalize_label(label);
                let start = base + definition.span.start;
                let owner = index.and_then(|index| block_at(index, start));
                let (block_index, block_id, block_hash) = match owner {
                    Some((block_index, block)) => {
                        (Some(block_index), Some(block.id), block.content_hash)
                    }
                    None => (None, None, 0),
                };
                let epoch = definition_epoch(
                    &label,
                    definition.dest.as_ref(),
                    definition.title.as_deref(),
                    block_id.unwrap_or(0),
                    block_hash,
                );
                (
                    start,
                    label,
                    Definition {
                        destination: definition.dest.to_string(),
                        title: definition.title.as_ref().map(|title| title.to_string()),
                        span: start..base + definition.span.end,
                        block_index,
                        block_id,
                        epoch,
                    },
                )
            })
            .collect();
        collected.sort_by_key(|(span_start, _, _)| *span_start);

        let mut definitions: BTreeMap<UniCase<String>, Definition> = BTreeMap::new();
        for (_, label, definition) in collected {
            // CommonMark: the first definition of a label wins. Insertion is in
            // document order, so precedence is deterministic.
            definitions.entry(UniCase::new(label)).or_insert(definition);
        }
        let fingerprint = map_fingerprint(&definitions);
        let identity = map_identity(&definitions);
        let mut spans: Vec<Range<usize>> = definitions
            .values()
            .map(|definition| definition.span.clone())
            .collect();
        spans.sort_by_key(|span| (span.start, span.end));
        Self {
            definitions,
            spans,
            fingerprint,
            identity,
        }
    }

    /// The definition for `label`, normalized before lookup.
    pub fn get(&self, label: &str) -> Option<&Definition> {
        self.definitions.get(&UniCase::new(normalize_label(label)))
    }

    /// Epoch of `label`'s definition, if any (see [`Definition::epoch`]).
    pub fn epoch(&self, label: &str) -> Option<u64> {
        self.get(label).map(|definition| definition.epoch)
    }

    /// Number of distinct labels defined.
    pub fn len(&self) -> usize {
        self.definitions.len()
    }

    /// Whether no label is defined.
    pub fn is_empty(&self) -> bool {
        self.definitions.is_empty()
    }

    /// Diagnostic heap accounting, in bytes: the span list, the label map's
    /// per-entry storage and the definitions' owned strings.
    ///
    /// The `BTreeMap` node overhead is approximated by one entry's worth of
    /// pointers per definition; this is a measurement aid, not an exact
    /// allocator report.
    pub fn heap_bytes(&self) -> usize {
        let mut bytes = self.spans.capacity() * std::mem::size_of::<Range<usize>>();
        bytes += self.definitions.len()
            * (std::mem::size_of::<Definition>()
                + std::mem::size_of::<UniCase<String>>()
                + 2 * std::mem::size_of::<usize>());
        for (label, definition) in &self.definitions {
            // `UniCase<String>` exposes only the string view; its length is a
            // lower bound on the string's capacity.
            bytes += label.as_ref().len();
            bytes += definition.destination.capacity();
            bytes += definition
                .title
                .as_ref()
                .map_or(0, |title| title.capacity());
        }
        bytes
    }

    /// Entries in normalized-label order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Definition)> {
        self.definitions
            .iter()
            .map(|(label, definition)| (label.as_ref(), definition))
    }

    /// Every effective definition's source span, sorted by start offset.
    ///
    /// Positional view of the same definitions as [`iter`](Self::iter): a
    /// consumer that maps decorations onto document ranges can binary-search
    /// or early-stop instead of scanning the label-ordered map. Like `iter`,
    /// this is first-definition-wins: a shadowed duplicate label has no span
    /// here (decoration of a duplicate inside a paragraph is a known gap; a
    /// [`ReferenceDefinition`](crate::BlockKind::ReferenceDefinition) block is
    /// still hidden by its own block kind).
    pub fn spans(&self) -> &[Range<usize>] {
        &self.spans
    }

    /// A hash of every effective definition (label, destination, title).
    ///
    /// The fingerprint is the *resolution identity* of the map: two maps with
    /// the same fingerprint resolve every label to the same destination and
    /// title (modulo a 64-bit FNV collision), so a span cache keyed on
    /// `(block content hash, fingerprint)` invalidates every dependent block
    /// when any definition is added, removed or changed. Block attribution and
    /// the identity of shadowed duplicates are deliberately not part of it -
    /// they do not change what resolves - so it is independent of how the map
    /// was built ([`from_text`](Self::from_text) or
    /// [`from_index`](Self::from_index)). [`Definition::epoch`] additionally
    /// distinguishes attribution.
    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    /// A hash of every effective definition's `(label, epoch)` pair.
    ///
    /// This is the *attribution-aware* identity of the map. Unlike
    /// [`fingerprint`](Self::fingerprint), which hashes only label,
    /// destination and title, epochs also cover the owning block's id and
    /// content hash (see [`Definition::epoch`]). An attribution-only edit -
    /// unshadowing an identical duplicate, moving a definition between
    /// blocks, changing trailing whitespace of its owning block - leaves the
    /// resolved destination and title untouched but changes this value.
    ///
    /// Any cache that stores a parse embedding [`Definition::epoch`] must key
    /// on this, not the fingerprint: a fingerprint-only key would serve a
    /// stale epoch after such an edit.
    pub fn identity(&self) -> u64 {
        self.identity
    }

    /// Keep the previous revision's map when the incremental parser proves
    /// that the edit did not change definition syntax. Unlike `rebase_edit`,
    /// this can certify newlines and punctuation outside a reference block.
    pub fn rebase_index(&mut self, index: &BlockIndex) -> bool {
        if !index.has_definition_candidates() {
            if !self.is_empty() {
                *self = Self::new();
            }
            return true;
        }
        !index.last_definition_context_changed()
            && index
                .last_edit()
                .is_some_and(|edit| self.rebase(edit.byte_range.clone(), edit.delta()))
    }

    /// Move reference spans through one plain-text edit. A false result
    /// requires resolving the current index again. The caller must also
    /// reject a change to the index's definition context.
    pub fn rebase_edit(&mut self, edit: &crate::Edit) -> bool {
        // A syntactically meaningful edit can add, remove or change a
        // definition without touching an existing span; rebase cannot see
        // that.
        let marks_definition_syntax = |text: &str| text.contains(['[', ']', ':']);
        if marks_definition_syntax(&edit.removed)
            || marks_definition_syntax(&edit.inserted)
            || edit.changes_line_structure()
        {
            return false;
        }
        let delta = edit.delta();
        self.rebase(edit.byte_range.clone(), delta)
    }

    /// Shift every stored span past an edit, so a retained map stays usable
    /// without a full rebuild.
    ///
    /// `range` is the edited byte range in this map's (pre-edit) coordinates -
    /// [`BlockIndex::last_edit`](crate::BlockIndex::last_edit)'s `byte_range` -
    /// and `delta` the net byte change
    /// ([`Edit::delta`](crate::block_index::Edit::delta)). Every span starting
    /// at or after `range.end` shifts by `delta`; spans ending at or before
    /// `range.start` are untouched.
    ///
    /// Returns `false` when the edit may have changed a definition itself: a
    /// stored span touches `range` (the interval is compared closed on both
    /// ends, because text inserted exactly at a span boundary can extend or
    /// destroy the definition), or a shifted offset would overflow. The
    /// caller must then rebuild the map from the edited index
    /// ([`from_index`](Self::from_index)).
    ///
    /// On `true` every *existing* definition is preserved: labels,
    /// destinations and titles are exact and [`spans`](Self::spans) are
    /// shifted to the current coordinates, with these documented limits:
    ///
    /// - [`epoch`](Definition::epoch) and [`identity`](Self::identity) keep
    ///   their **build-time** values; they are not recomputed. An edit inside
    ///   the owning block but outside the span leaves them stale relative to a
    ///   fresh build (the epoch hashes the owning block's id and content
    ///   hash). They stay safe as cache keys because resolution is unchanged,
    ///   and the layout engine rebuilds whenever that block's content
    ///   changes.
    /// - An edit outside every span can still add or remove a definition (a
    ///   new `[label]: /url` typed into ordinary text, a paragraph split that
    ///   turns a line into one, a fence that swallows one). Rebase does not
    ///   re-parse, so it cannot see that; a caller that needs a complete map
    ///   must invalidate on edits that may restructure the document (the
    ///   index supplies this check for [`rebase_index`](Self::rebase_index)).
    /// - [`Definition::block_index`]/[`Definition::block_id`] are build-time
    ///   attribution and keep the values they had when the map was built
    ///   (they are diagnostic; resolution uses the label only).
    pub fn rebase(&mut self, range: Range<usize>, delta: isize) -> bool {
        // A span touching the edit may have been added, removed or changed:
        // only a rebuild can know the new definition.
        if self
            .spans
            .iter()
            .any(|span| span.start <= range.end && range.start <= span.end)
        {
            return false;
        }
        if delta == 0 {
            return true;
        }
        let shift = |offset: usize| -> Option<usize> {
            if offset < range.end {
                Some(offset)
            } else {
                offset.checked_add_signed(delta)
            }
        };
        // Validate everything before mutating anything: a partial shift would
        // leave the map inconsistent.
        if self
            .spans
            .iter()
            .any(|span| shift(span.start).is_none() || shift(span.end).is_none())
            || self.definitions.values().any(|definition| {
                shift(definition.span.start).is_none() || shift(definition.span.end).is_none()
            })
        {
            return false;
        }
        for span in &mut self.spans {
            span.start = shift(span.start).expect("validated above");
            span.end = shift(span.end).expect("validated above");
        }
        for definition in self.definitions.values_mut() {
            definition.span.start = shift(definition.span.start).expect("validated above");
            definition.span.end = shift(definition.span.end).expect("validated above");
        }
        true
    }
}

/// The block whose char range contains `byte_start`, and its index.
fn block_at(index: &BlockIndex, byte_start: usize) -> Option<(usize, &Block)> {
    let char_start = index.text_buffer().byte_to_char(byte_start);
    let blocks = index.blocks();
    let block_index = blocks
        .partition_point(|block| block.range.start <= char_start)
        .checked_sub(1)?;
    let block = &blocks[block_index];
    (char_start < block.range.end).then_some((block_index, block))
}

/// Content-derived epoch of one definition (see [`Definition::epoch`]).
///
/// The encoding separates every field: `None` and `Some("")` titles differ by
/// an explicit marker byte, and the block id distinguishes two identical
/// definitions at different positions (so unshadowing a duplicate changes the
/// epoch even when its text is identical).
fn definition_epoch(
    label: &str,
    destination: &str,
    title: Option<&str>,
    block_id: u64,
    block_hash: u64,
) -> u64 {
    let mut bytes = Vec::with_capacity(
        label.len() + destination.len() + title.map_or(0, str::len) + 2 * size_of::<u64>() + 4,
    );
    bytes.extend_from_slice(label.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(destination.as_bytes());
    bytes.push(0);
    push_title(&mut bytes, title);
    bytes.extend_from_slice(&block_id.to_le_bytes());
    bytes.extend_from_slice(&block_hash.to_le_bytes());
    fnv1a64(&bytes)
}

/// Hash of every effective definition, in normalized-label order.
fn map_fingerprint(definitions: &BTreeMap<UniCase<String>, Definition>) -> u64 {
    let mut bytes = Vec::new();
    for (label, definition) in definitions {
        bytes.extend_from_slice(label.as_ref().as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(definition.destination.as_bytes());
        bytes.push(0);
        push_title(&mut bytes, definition.title.as_deref());
    }
    fnv1a64(&bytes)
}

/// Attribution-aware hash of every effective definition: `(label, epoch)`.
///
/// Epochs already cover label, destination, title, owning block id and content
/// hash, so this is a superset of [`map_fingerprint`] for maps built from an
/// index. Kept separate because the fingerprint stays construction-independent
/// (`from_text` == `from_index`) while this deliberately does not.
fn map_identity(definitions: &BTreeMap<UniCase<String>, Definition>) -> u64 {
    let mut bytes = Vec::new();
    for (label, definition) in definitions {
        bytes.extend_from_slice(label.as_ref().as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&definition.epoch.to_le_bytes());
    }
    fnv1a64(&bytes)
}

/// Encode a title so that absent and empty titles hash differently.
fn push_title(bytes: &mut Vec<u8>, title: Option<&str>) {
    match title {
        Some(title) => {
            bytes.push(1);
            bytes.extend_from_slice(title.as_bytes());
        }
        None => bytes.push(0),
    }
    bytes.push(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(text: &str) -> DefinitionMap {
        DefinitionMap::from_text(text)
    }

    #[test]
    fn normalize_label_trims_and_collapses_ascii_whitespace() {
        // Case is preserved; matching is case-insensitive at lookup time.
        assert_eq!(normalize_label("  Foo\t Bar  "), "Foo Bar");
        assert_eq!(normalize_label("A\n B"), "A B");
        assert_eq!(normalize_label("A\r\nB"), "A B");
        assert_eq!(normalize_label(""), "");
        assert_eq!(normalize_label("single"), "single");
        // Only ASCII whitespace collapses: NBSP and em-space are content.
        assert_eq!(normalize_label("a\u{a0}b"), "a\u{a0}b");
        assert_eq!(normalize_label("a\u{2003}b"), "a\u{2003}b");
    }

    #[test]
    fn label_matching_matches_pulldown() {
        // ASCII case is ignored.
        assert_eq!(map("[Foo]: /url\n").get("fOO").unwrap().destination, "/url");
        // Unicode case folding matches pulldown: sigma variants and sharp s.
        assert!(map("[Σ]: /url\n").get("σ").is_some());
        assert!(map("[Σ]: /url\n").get("ς").is_some());
        assert!(map("[ß]: /url\n").get("SS").is_some());
        assert!(map("[ẞ]: /url\n").get("ß").is_some());
        // Non-breaking space is content, not a separator.
        assert!(map("[a b]: /url\n").get("a\u{a0}b").is_none());
        assert!(map("[a\u{a0}b]: /url\n").get("a b").is_none());
    }

    #[test]
    fn collects_definitions_and_first_wins() {
        let definitions = map("[a]: /first \"t\"\n\n[A]: /second\n\n[b]: /b\n");
        assert_eq!(definitions.len(), 2);
        assert_eq!(definitions.get("a").unwrap().destination, "/first");
        assert_eq!(definitions.get("A").unwrap().title.as_deref(), Some("t"));
        assert_eq!(definitions.get("b").unwrap().title, None);
        assert!(!definitions.is_empty());
    }

    #[test]
    fn multiline_definitions_are_collected() {
        let definitions = map("[a]: /url\n  \"title\"\n\n[b]:\n  /other\n");
        assert_eq!(definitions.get("a").unwrap().destination, "/url");
        assert_eq!(
            definitions.get("a").unwrap().title.as_deref(),
            Some("title")
        );
        assert_eq!(definitions.get("b").unwrap().destination, "/other");
    }

    #[test]
    fn index_attributes_definitions_to_their_block() {
        let index = BlockIndex::new("[a]: /url\n\npara [a]\n");
        let definitions = DefinitionMap::from_index(&index);
        let definition = definitions.get("a").unwrap();
        assert_eq!(definition.block_index, Some(0));
        assert_eq!(definition.block_id, Some(index.blocks()[0].id));
    }

    #[test]
    fn index_prefilter_matches_whole_document_parse_for_definition_candidates() {
        // Every way pulldown recognizes a definition must survive the
        // scanner-flag prefilter: top-level, in a container, multi-line,
        // followed by setext/table/heading constructs, and alongside markers
        // that only look like definitions.
        let cases = [
            "[a]: /plain\n",
            "> [a]: /quote\n",
            "- [a]: /item\n",
            "[a]:\n  /next-line\n",
            "[a]: /title\n  \"title\"\n\nuse [a]\n",
            "[a]: /before-setext\n---\n",
            "```py\nx: List[int] = y[a:b]\n```\n\n[a]: /real\n",
            "| h |\n| --- |\n| [a]: /cell |\n\n[a]: /real\n",
            "# [a]: /heading\n\n[a]: /real\n",
            "```\n[a]: /fenced\n```\n",
            "[a]: /url\n\n[a]: /second\n",
        ];
        let resolved = |map: DefinitionMap| {
            map.iter()
                .map(|(label, def)| {
                    (
                        label.to_string(),
                        def.destination.clone(),
                        def.title.clone(),
                        def.span.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        for text in cases {
            assert_eq!(
                resolved(DefinitionMap::from_index(&BlockIndex::new(text))),
                resolved(DefinitionMap::from_text(text)),
                "index and whole-document maps disagree for {text:?}"
            );
        }
        // The prefilter must not drop the real definitions in the cells,
        // fences and headings above.
        assert_eq!(
            DefinitionMap::from_index(&BlockIndex::new("[a]: /one\n"))
                .get("a")
                .map(|d| d.destination.as_str()),
            Some("/one")
        );
        assert!(
            DefinitionMap::from_index(&BlockIndex::new("```py\nx: List[int] = y[a:b]\n```\n"))
                .is_empty()
        );
        assert!(DefinitionMap::from_index(&BlockIndex::new("# [a]: /heading\n")).is_empty());
        assert!(
            DefinitionMap::from_index(&BlockIndex::new("| h |\n| --- |\n| [a]: /cell |\n"))
                .is_empty()
        );
    }

    #[test]
    fn container_definitions_are_document_scoped() {
        let index = BlockIndex::new("> [q]: /quote\n\n[q]\n");
        let definitions = DefinitionMap::from_index(&index);
        let definition = definitions.get("q").unwrap();
        assert_eq!(definition.destination, "/quote");
        assert_eq!(definition.block_index, Some(0));
    }

    #[test]
    fn fingerprint_and_epochs_track_definition_content() {
        let base = map("[a]: /url\n\n[a]\n");
        // Uses and unrelated text do not affect the definitions.
        assert_eq!(base.fingerprint(), map("[a]: /url\n\ntext\n").fingerprint());
        assert_eq!(base.epoch("a"), map("[a]: /url\n").epoch("a"));
        // Destination changes do.
        let changed = map("[a]: /other\n");
        assert_ne!(base.fingerprint(), changed.fingerprint());
        assert_ne!(base.epoch("a"), changed.epoch("a"));
        // An earlier duplicate becoming effective changes the epoch.
        let shadowed = map("[a]: /url\n[a]: /second\n");
        assert_eq!(base.epoch("a"), shadowed.epoch("a"));
        let unshadowed = map("[a]: /second\n");
        assert_ne!(shadowed.epoch("a"), unshadowed.epoch("a"));
    }

    #[test]
    fn identity_covers_attribution_that_fingerprint_ignores() {
        let mut index = BlockIndex::new("[a]: /x\n\n[a]: /x \n\nuse [a]\n");
        let before = DefinitionMap::from_index(&index);
        // Same-length edit: the first definition becomes a heading, so the
        // identical second definition takes over. Resolution does not change.
        let mut range = index.blocks()[0].range.clone();
        while range.end > range.start
            && matches!(
                index.text_buffer().char_at(range.end - 1),
                Some('\n' | '\r')
            )
        {
            range.end -= 1;
        }
        index.apply_edit(range, "# a: /x");
        let after = DefinitionMap::from_index(&index);
        assert_eq!(
            before.get("a").map(|d| (&d.destination, &d.title)),
            after.get("a").map(|d| (&d.destination, &d.title)),
            "the same target resolves"
        );
        assert_eq!(
            before.fingerprint(),
            after.fingerprint(),
            "resolution identity is unchanged"
        );
        assert_ne!(
            before.identity(),
            after.identity(),
            "attribution moved to the other definition"
        );
    }

    #[test]
    fn missing_labels_have_no_entry() {
        let definitions = map("[a]: /url\n");
        assert!(definitions.get("b").is_none());
        assert_eq!(definitions.epoch("b"), None);
        assert_eq!(DefinitionMap::new().fingerprint(), map("").fingerprint());
        assert!(DefinitionMap::new().is_empty());
    }

    #[test]
    fn iter_is_in_normalized_label_order() {
        let definitions = map("[B]: /b\n\n[a]: /a\n");
        let labels: Vec<&str> = definitions.iter().map(|(label, _)| label).collect();
        assert_eq!(labels, vec!["a", "B"]);
    }

    #[test]
    fn spans_are_sorted_and_match_the_definitions() {
        let definitions = map("[b]: /b\n\n[a]: /a \"t\"\n\n> [c]:\n> /c\n");
        let spans = definitions.spans().to_vec();
        assert_eq!(spans.len(), definitions.len());
        let mut sorted = spans.clone();
        sorted.sort_by_key(|span| (span.start, span.end));
        assert_eq!(spans, sorted);
        for span in spans {
            assert!(definitions
                .iter()
                .any(|(_, definition)| definition.span == span));
        }
    }

    /// Assert `map` equals a fresh build of `index` on what rebase preserves:
    /// spans, labels, destinations, titles and the fingerprint.
    ///
    /// Epochs and identity are deliberately not compared: rebase keeps their
    /// build-time values, so an edit inside the owning block but outside the
    /// span can leave them stale even though resolution is unchanged (see
    /// [`DefinitionMap::rebase`]).
    fn assert_matches_fresh(map: &DefinitionMap, index: &BlockIndex, context: &str) {
        let fresh = DefinitionMap::from_index(index);
        assert_eq!(map.spans(), fresh.spans(), "{context}: spans");
        assert_eq!(map.len(), fresh.len(), "{context}: len");
        assert_eq!(
            map.fingerprint(),
            fresh.fingerprint(),
            "{context}: fingerprint"
        );
        for (label, expected) in fresh.iter() {
            let kept = map
                .get(label)
                .unwrap_or_else(|| panic!("{context}: label {label:?} disappeared"));
            assert_eq!(kept.destination, expected.destination, "{context}: {label}");
            assert_eq!(kept.title, expected.title, "{context}: {label}");
            assert_eq!(kept.span, expected.span, "{context}: {label}");
        }
    }

    /// Apply `range` (char offsets) as `replacement`, rebase, and return whether
    /// the rebase was accepted.
    fn edit_and_rebase(
        index: &mut BlockIndex,
        map: &mut DefinitionMap,
        range: Range<usize>,
        replacement: &str,
    ) -> bool {
        index.apply_edit(range, replacement);
        let edit = index.last_edit().expect("an edit was applied").clone();
        let delta = edit.delta();
        map.rebase(edit.byte_range, delta)
    }

    #[test]
    fn rebase_across_inserts_and_deletes_before_and_after_definitions() {
        // Insert before the only definition.
        let mut index = BlockIndex::new("intro\n\n[a]: /url\n\nuse [a]\n");
        let mut map = DefinitionMap::from_index(&index);
        assert!(edit_and_rebase(
            &mut index,
            &mut map,
            0..0,
            "new first line\n\n"
        ));
        assert_matches_fresh(&map, &index, "insert before");

        // Delete before it.
        let mut index = BlockIndex::new("intro\n\n[a]: /url\n\nuse [a]\n");
        let mut map = DefinitionMap::from_index(&index);
        assert!(edit_and_rebase(&mut index, &mut map, 0..5, ""));
        assert_matches_fresh(&map, &index, "delete before");

        // Insert after it.
        let mut index = BlockIndex::new("[a]: /url\n\nuse [a]\n");
        let mut map = DefinitionMap::from_index(&index);
        let end = index.text_buffer().len_chars();
        assert!(edit_and_rebase(&mut index, &mut map, end..end, "\ntail\n"));
        assert_matches_fresh(&map, &index, "insert after");

        // Delete after it.
        let mut index = BlockIndex::new("[a]: /url\n\nuse [a]\n\ntail\n");
        let mut map = DefinitionMap::from_index(&index);
        let start = index.blocks().last().unwrap().range.start;
        let end = index.text_buffer().len_chars();
        assert!(edit_and_rebase(&mut index, &mut map, start..end, ""));
        assert_matches_fresh(&map, &index, "delete after");
    }

    #[test]
    fn rebase_refuses_edits_inside_a_definition() {
        // Insert inside the destination.
        let mut index = BlockIndex::new("[a]: /url\n\nuse [a]\n");
        let mut map = DefinitionMap::from_index(&index);
        assert!(!edit_and_rebase(&mut index, &mut map, 7..7, "x"));
        // The refused map must be rebuilt by the caller.
        assert_matches_fresh(&DefinitionMap::from_index(&index), &index, "rebuilt");

        // Delete inside the label.
        let mut index = BlockIndex::new("[a]: /url\n\nuse [a]\n");
        let mut map = DefinitionMap::from_index(&index);
        assert!(!edit_and_rebase(&mut index, &mut map, 1..2, ""));

        // Replace the whole definition.
        let mut index = BlockIndex::new("[a]: /url\n\nuse [a]\n");
        let mut map = DefinitionMap::from_index(&index);
        assert!(!edit_and_rebase(&mut index, &mut map, 0..10, "[b]: /b"));
    }

    #[test]
    fn rebase_handles_multiline_definitions() {
        let text = "intro\n\n[a]: /url\n  \"title\"\n\nuse [a]\n\n[b]:\n  /other\n";
        // An edit before every definition shifts the multi-line spans whole.
        let mut index = BlockIndex::new(text);
        let mut map = DefinitionMap::from_index(&index);
        assert!(edit_and_rebase(
            &mut index,
            &mut map,
            0..0,
            "prefix Σ line\n\n"
        ));
        assert_matches_fresh(&map, &index, "multiline shift");

        // An edit inside the title continuation is refused: the definition is
        // multi-line, so the span covers a range the edit start is inside.
        let mut index = BlockIndex::new(text);
        let mut map = DefinitionMap::from_index(&index);
        let title = text.find("title").unwrap();
        let at = index.text_buffer().byte_to_char(title);
        assert!(!edit_and_rebase(&mut index, &mut map, at..at + 1, "T"));
    }

    #[test]
    fn rebase_refuses_edits_exactly_at_span_boundaries() {
        // Text inserted exactly at a span boundary can extend or destroy the
        // definition ("[a]: /url" + "x" at the end makes the destination
        // "/urlx"; inserted at the start it can stop being a definition), so
        // the boundary is conservatively part of the edit envelope.
        let text = "[a]: /url\n\nuse [a]\n";
        let span = DefinitionMap::from_index(&BlockIndex::new(text))
            .spans()
            .to_vec();
        for at in [span[0].start, span[0].end] {
            let mut index = BlockIndex::new(text);
            let mut map = DefinitionMap::from_index(&index);
            let at = index.text_buffer().byte_to_char(at);
            assert!(
                !edit_and_rebase(&mut index, &mut map, at..at, "x"),
                "an insert at byte {at} must be refused"
            );
        }
    }

    #[test]
    fn rebase_keeps_resolution_valid_under_random_edits() {
        use crate::rng::SplitMix64;
        let skeleton = "first paragraph\n\n[a]: /url\n\nmiddle [a] text\n\n\
                        > [b]:\n>   /quoted \"t\"\n\nlast [b] paragraph\n";
        let mut rng = SplitMix64::new(0xDEF_B00C);
        let mut accepted = 0u64;
        for seed in 0..20u64 {
            let mut index = BlockIndex::new(skeleton);
            let mut map = DefinitionMap::from_index(&index);
            for step in 0..30 {
                let len = index.text_buffer().len_chars();
                let start = rng.below(len + 1);
                let end = start + rng.below((len - start).min(8) + 1);
                let inserted: String = (0..rng.below(6))
                    .map(|_| ['a', 'x', ' ', '\n', 'Σ', '[', ']', ':'][rng.below(8)])
                    .collect();
                let rebased = edit_and_rebase(&mut index, &mut map, start..end, &inserted);
                if rebased {
                    accepted += 1;
                    // The shifted spans stay ordered, in bounds and disjoint.
                    let bytes = index.text_buffer().len_bytes();
                    let mut previous_end = 0;
                    for span in map.spans() {
                        assert!(span.start < span.end, "empty span {span:?}");
                        assert!(span.end <= bytes, "{span:?} out of bounds of {bytes}");
                        assert!(previous_end <= span.start, "{span:?} overlaps");
                        previous_end = span.end;
                    }
                    // For every definition both maps still know, resolution is
                    // unchanged: a shift never edits the definition text, and
                    // an edit that could have is refused.
                    let fresh = DefinitionMap::from_index(&index);
                    for (label, kept) in map.iter() {
                        if let Some(expected) = fresh.get(label) {
                            assert_eq!(
                                kept.destination, expected.destination,
                                "seed {seed} step {step}: {label} destination"
                            );
                            assert_eq!(
                                kept.title, expected.title,
                                "seed {seed} step {step}: {label} title"
                            );
                            assert_eq!(
                                kept.span, expected.span,
                                "seed {seed} step {step}: {label} span"
                            );
                        }
                    }
                } else {
                    map = DefinitionMap::from_index(&index);
                }
            }
        }
        assert!(
            accepted > 100,
            "barely exercised the accepted path: {accepted}"
        );
    }
}
