//! Inline span extraction over a block's source range.
//!
//! [`parse_inlines`] runs `pulldown-cmark` (the same explicit GFM option set
//! as [`crate::parser`]) over one block's source slice with
//! [`pulldown_cmark::Parser::into_offset_iter`], so every event carries the
//! byte range of the source it came from. The events are folded into
//! [`InlineSpan`]s: one span per maximal region owned by an inline construct.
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
//! # Reference links
//!
//! Link reference definitions are document-global, so a block parsed in
//! isolation cannot resolve `[foo]` against `[foo]: /url` in another block.
//! [`parse_inlines`] therefore resolves against the document's
//! [`DefinitionMap`](crate::DefinitionMap) (cached on the [`BlockIndex`]) and
//! hands the labels the block could not resolve to pulldown-cmark's
//! broken-link callback: full (`[foo][bar]`), collapsed (`[foo][]`), shortcut
//! (`[foo]`) and image (`![alt][ref]`) references become ordinary
//! [`InlineKind::Link`] / [`InlineKind::Image`] spans over the whole reference
//! construct, and a label with no definition produces no span. Callers that
//! already hold a map can share it with [`parse_inlines_with`].

use std::ops::Range;

use pulldown_cmark::{BrokenLink, BrokenLinkCallback, CowStr, Event, Parser, Tag, TagEnd};

use crate::block_index::BlockIndex;
use crate::definitions::DefinitionMap;
use crate::parser::GFM_OPTIONS;

/// Kind of inline construct a span belongs to.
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

/// Parse the inline spans of block `block_index` in `index`.
///
/// Returns an empty vector when the index has no such block. `block_index`
/// addresses [`BlockIndex::blocks`] (the block's position in document order);
/// spans are returned in document byte offsets.
///
/// The document's reference definitions come from
/// [`BlockIndex::definitions`], which builds them once per document revision:
/// walking every block costs one map build, not one per block.
pub fn parse_inlines(index: &BlockIndex, block_index: usize) -> Vec<InlineSpan> {
    parse_inlines_with(index, block_index, index.definitions())
}

/// [`parse_inlines`] with a prebuilt definition map.
///
/// `definitions` must have been built from the same document as `index`
/// (see [`DefinitionMap::from_index`]); a stale map resolves against old
/// labels, which is exactly what [`Definition::epoch`](crate::Definition::epoch)
/// lets a cache detect.
pub fn parse_inlines_with(
    index: &BlockIndex,
    block_index: usize,
    definitions: &DefinitionMap,
) -> Vec<InlineSpan> {
    let Some(block) = index.blocks().get(block_index) else {
        return Vec::new();
    };
    let buffer = index.text_buffer();
    let source = buffer.slice(block.range.clone());
    let start_byte = buffer.char_to_byte(block.range.start);
    parse_inlines_in_block_with(&source, start_byte, definitions)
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
/// coordinates. This is the block-independent half of [`parse_inlines`],
/// exposed for callers that hold a slice of the document rather than a
/// [`BlockIndex`]. Reference definitions are unknown here, so reference links
/// stay unresolved; use [`parse_inlines_in_block_with`] to supply them.
pub fn parse_inlines_in_block(source: &str, start_byte: usize) -> Vec<InlineSpan> {
    fold_events(source, Parser::new_ext(source, GFM_OPTIONS), start_byte)
}

/// [`parse_inlines_in_block`] resolving reference links against `definitions`.
pub fn parse_inlines_in_block_with(
    source: &str,
    start_byte: usize,
    definitions: &DefinitionMap,
) -> Vec<InlineSpan> {
    let callback = |link: BrokenLink<'_>| -> Option<(CowStr<'_>, CowStr<'_>)> {
        definitions.get(link.reference.as_ref()).map(|definition| {
            (
                CowStr::from(definition.destination.clone()),
                CowStr::from(definition.title.clone().unwrap_or_default()),
            )
        })
    };
    fold_events(
        source,
        Parser::new_with_broken_link_callback(source, GFM_OPTIONS, Some(callback)),
        start_byte,
    )
}

/// Fold the events of `parser` into [`InlineSpan`]s (see the module docs).
fn fold_events<'a, F: BrokenLinkCallback<'a>>(
    source: &str,
    parser: Parser<'a, F>,
    start_byte: usize,
) -> Vec<InlineSpan> {
    let mut frames: Vec<Frame> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    // Regions where CommonMark does not process backslash escapes.
    let mut raw: Vec<Range<usize>> = Vec::new();
    // Start offsets of the open code/HTML blocks, closed by their `End`.
    let mut raw_blocks: Vec<usize> = Vec::new();

    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(tag) => match tag {
                Tag::CodeBlock(_) | Tag::HtmlBlock => raw_blocks.push(range.start),
                _ => {
                    if let Some(kind) = start_kind(&tag) {
                        if kind == InlineKind::Autolink {
                            // `<...>` is raw: escapes inside it are not escapes.
                            raw.push(range.clone());
                        }
                        push_frame(&mut frames, &mut roots, &mut stack, kind, range);
                    }
                }
            },
            Event::End(tag) => {
                if matches!(tag, TagEnd::CodeBlock | TagEnd::HtmlBlock) {
                    if let Some(start) = raw_blocks.pop() {
                        raw.push(start..range.end);
                    }
                } else if let Some(kind) = end_kind(&tag) {
                    pop_frame(&frames, &mut stack, kind);
                }
            }
            Event::Code(_) => {
                raw.push(range.clone());
                push_leaf(&mut frames, &mut stack, InlineKind::Code, range);
            }
            Event::InlineHtml(_) => raw.push(range),
            _ => {}
        }
    }

    // Escapes are not events: pulldown-cmark resolves them and the backslash
    // is outside every returned range. Scan the raw source instead, skipping
    // code/HTML regions where a backslash is literal. Each escape splits the
    // innermost enclosing construct and is emitted as a leaf span itself.
    let mut escape_spans = Vec::new();
    for escape in escape_ranges(source, raw) {
        if let Some(frame) = innermost_frame(&frames, &roots, &escape) {
            frames[frame].children.push(Child::Escape(escape.clone()));
        }
        escape_spans.push(InlineSpan {
            kind: InlineKind::Escape,
            range: (escape.start + start_byte)..(escape.end + start_byte),
        });
    }

    let mut spans = Vec::new();
    for frame in &frames {
        let children: Vec<Range<usize>> = frame
            .children
            .iter()
            .map(|child| child.range(&frames).clone())
            .collect();
        for range in own_regions(&frame.full, &children) {
            spans.push(InlineSpan {
                kind: frame.kind,
                range: (range.start + start_byte)..(range.end + start_byte),
            });
        }
    }
    spans.extend(escape_spans);
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    spans
}

/// One inline construct: its full source range and the constructs nested in
/// it (or escapes inside it).
struct Frame {
    kind: InlineKind,
    full: Range<usize>,
    children: Vec<Child>,
}

/// A child that splits its parent's range.
enum Child {
    Frame(usize),
    Escape(Range<usize>),
}

impl Child {
    fn range<'a>(&'a self, frames: &'a [Frame]) -> &'a Range<usize> {
        match self {
            Child::Frame(idx) => &frames[*idx].full,
            Child::Escape(range) => range,
        }
    }
}

fn start_kind(tag: &Tag<'_>) -> Option<InlineKind> {
    match tag {
        Tag::Emphasis => Some(InlineKind::Emphasis),
        Tag::Strong => Some(InlineKind::Strong),
        Tag::Strikethrough => Some(InlineKind::Strikethrough),
        Tag::Link { link_type, .. } => Some(match link_type {
            pulldown_cmark::LinkType::Autolink | pulldown_cmark::LinkType::Email => {
                InlineKind::Autolink
            }
            _ => InlineKind::Link,
        }),
        Tag::Image { .. } => Some(InlineKind::Image),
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

/// Push a frame with a matching `End` event.
fn push_frame(
    frames: &mut Vec<Frame>,
    roots: &mut Vec<usize>,
    stack: &mut Vec<usize>,
    kind: InlineKind,
    full: Range<usize>,
) {
    if full.start >= full.end {
        return;
    }
    let idx = frames.len();
    frames.push(Frame {
        kind,
        full: full.clone(),
        children: Vec::new(),
    });
    match stack.last() {
        Some(&parent) => frames[parent].children.push(Child::Frame(idx)),
        None => roots.push(idx),
    }
    stack.push(idx);
}

/// Push an atomic frame (a code span) that has no `End` event.
fn push_leaf(frames: &mut Vec<Frame>, stack: &mut [usize], kind: InlineKind, full: Range<usize>) {
    if full.start >= full.end {
        return;
    }
    let idx = frames.len();
    frames.push(Frame {
        kind,
        full: full.clone(),
        children: Vec::new(),
    });
    if let Some(&parent) = stack.last() {
        frames[parent].children.push(Child::Frame(idx));
    }
}

/// Close the frame opened by the `Start` that this `End` matches.
///
/// `pulldown-cmark` emits properly nested inline events, so the frame at the
/// top of the stack is always the construct being closed - including an
/// autolink, whose frame kind is [`InlineKind::Autolink`] even though its end
/// event is `TagEnd::Link`. Popping by position (not by searching for a kind)
/// is what keeps autolinks from leaving stale frames behind.
fn pop_frame(frames: &[Frame], stack: &mut Vec<usize>, end: InlineKind) {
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

/// The innermost frame whose full range contains `range`.
fn innermost_frame(frames: &[Frame], roots: &[usize], range: &Range<usize>) -> Option<usize> {
    let mut best = None;
    let mut to_visit: Vec<usize> = roots.to_vec();
    while let Some(idx) = to_visit.pop() {
        let frame = &frames[idx];
        if frame.full.start <= range.start && range.end <= frame.full.end {
            best = Some(idx);
            for child in &frame.children {
                if let Child::Frame(child_idx) = child {
                    to_visit.push(*child_idx);
                }
            }
        }
    }
    best
}

/// The parts of `full` not covered by any child range.
fn own_regions(full: &Range<usize>, children: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut children: Vec<Range<usize>> = children
        .iter()
        .filter(|child| {
            child.start < child.end && full.start <= child.start && child.end <= full.end
        })
        .cloned()
        .collect();
    children.sort_by_key(|child| (child.start, child.end));

    let mut regions = Vec::new();
    let mut cursor = full.start;
    for child in children {
        if child.start > cursor {
            regions.push(cursor..child.start);
        }
        cursor = cursor.max(child.end);
    }
    if cursor < full.end {
        regions.push(cursor..full.end);
    }
    regions
}

/// Backslash-escape ranges in `source`, skipping the `raw` regions.
fn escape_ranges(source: &str, mut raw: Vec<Range<usize>>) -> Vec<Range<usize>> {
    raw.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in raw {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }

    let bytes = source.as_bytes();
    let mut escapes = Vec::new();
    let mut raw_idx = 0;
    let mut i = 0;
    while i + 1 < bytes.len() {
        while raw_idx < merged.len() && merged[raw_idx].end <= i {
            raw_idx += 1;
        }
        if raw_idx < merged.len() && merged[raw_idx].start <= i && i < merged[raw_idx].end {
            i = merged[raw_idx].end;
            continue;
        }
        if bytes[i] == b'\\' && is_escapable(bytes[i + 1]) {
            escapes.push(i..i + 2);
            i += 2;
        } else {
            i += 1;
        }
    }
    escapes
}

/// CommonMark ASCII punctuation that a backslash can escape.
fn is_escapable(byte: u8) -> bool {
    matches!(
        byte,
        b'!'..=b'/' | b':'..=b'@' | b'['..=b'`' | b'{'..=b'~'
    )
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
    fn escapes_are_not_reported_inside_code() {
        assert_eq!(kinds("`a \\* b`"), vec![InlineKind::Code]);
        assert!(spans("```\n\\* not an escape\n```\n").is_empty());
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
    }
}
