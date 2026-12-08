//! Decoration model: turn an [`InlineParse`] into the flat, exactly-tiling
//! piece list a renderer draws.
//!
//! For one block, [`decorate`] walks the inline node tree and partitions the
//! block's byte range into [`DecorationPiece`]s:
//!
//! - [`PieceKind::Text`] - source that renders as text (content with the
//!   styles of every enclosing construct, or Markdown markers when revealed);
//! - [`PieceKind::Hidden`] - Markdown markers that the WYSIWYG view hides;
//! - [`PieceKind::Widget`] - an image atom that renders as a widget.
//!
//! The pieces are ordered, non-empty, and exactly tile the block range: no
//! gap, no overlap. Everything outside an inline construct (plain text,
//! container markers like `> `, the trailing line break, block-level syntax)
//! is a plain [`PieceKind::Text`] with [`StyleSet::EMPTY`].
//!
//! # Text is raw source (v1)
//!
//! A [`PieceKind::Text`] piece is a range of the **original Markdown source**,
//! not the rendered string: entities stay encoded (`&amp;`), code spans keep
//! their raw interior (no CommonMark one-space stripping), and soft/hard
//! breaks are their source bytes. The renderer applies Markdown text
//! normalization when it draws a piece. This is deliberate for v1 - the
//! decoration is a source partition a WYSIWYG editor can map back to the
//! document, and the normalized payload is a renderer concern.
//!
//! # Caret reveal
//!
//! A construct's markers are hidden unless the caret is inside its range,
//! with the closed interval rule `start <= caret <= end` (so the delimiters
//! stay editable at both edges). Revealing is per node: a caret inside a
//! nested construct also reveals every ancestor, because ancestor ranges
//! contain the child's. A revealed marker is [`PieceKind::Text`] with
//! [`StyleSet::MARKER`] (dimmed), not the construct's own style.
//!
//! # Piece merging
//!
//! Adjacent text pieces merge when their styles are equal, except revealed
//! markers ([`StyleSet::MARKER`]), which are never merged. Content merging is
//! caret-independent, and keeping each marker its own piece means the piece
//! ranges are stable while the caret moves: a marker byte is `Hidden` iff its
//! node does not contain the caret, and only the piece *kind* flips. The one
//! exception is an image: outside the caret it is a single [`PieceKind::Widget`],
//! inside it is re-partitioned into revealed source. Hidden pieces merge only
//! with the same `marker_of`.
//!
//! The byte-level guarantee is therefore: every marker byte is hidden exactly
//! when no enclosing node contains the caret; content is always text.
//!
//! # Styles
//!
//! [`StyleSet`] is a small bitset. Text inside a construct carries the union
//! of its own kind's style and every ancestor's, so `***x***` gives `x` both
//! [`StyleSet::EMPHASIS`] and [`StyleSet::STRONG`] - the ancestry the flat
//! span view loses.
//!
//! # Deferred
//!
//! Reference-definition blocks have no inline nodes and decorate as fully
//! visible plain text; hiding them (like heading hashes, quote markers, list
//! bullets, task boxes and table alignment) is block-level decoration v2.
//! No decoration cache exists in v1: decoration is a linear walk over an
//! already-cached parse and changes with the caret.

use std::ops::{BitOr, Range};

use crate::inline::{InlineKind, InlineNode, InlineParse, LinkTarget};

/// Bit set of inline styles that apply to one text piece.
///
/// One bit per style-producing construct; [`StyleSet::MARKER`] marks revealed
/// Markdown syntax. Compose with [`StyleSet::union`] or `|`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StyleSet(u16);

impl StyleSet {
    /// No style.
    pub const EMPTY: StyleSet = StyleSet(0);
    /// `*em*`.
    pub const EMPHASIS: StyleSet = StyleSet(1 << 0);
    /// `**strong**`.
    pub const STRONG: StyleSet = StyleSet(1 << 1);
    /// `~~strike~~`.
    pub const STRIKETHROUGH: StyleSet = StyleSet(1 << 2);
    /// Code span.
    pub const CODE: StyleSet = StyleSet(1 << 3);
    /// Link label.
    pub const LINK: StyleSet = StyleSet(1 << 4);
    /// Autolink URL.
    pub const AUTOLINK: StyleSet = StyleSet(1 << 5);
    /// Revealed Markdown marker (delimiter, destination, escape backslash).
    pub const MARKER: StyleSet = StyleSet(1 << 6);

    /// The style a construct of `kind` contributes to its content.
    pub fn of_kind(kind: InlineKind) -> StyleSet {
        match kind {
            InlineKind::Emphasis => Self::EMPHASIS,
            InlineKind::Strong => Self::STRONG,
            InlineKind::Strikethrough => Self::STRIKETHROUGH,
            InlineKind::Code => Self::CODE,
            InlineKind::Link => Self::LINK,
            InlineKind::Autolink => Self::AUTOLINK,
            // Images render as widgets, escapes as literal text; neither
            // styles its content.
            InlineKind::Image | InlineKind::Escape => Self::EMPTY,
        }
    }

    /// Both sets' styles.
    pub fn union(self, other: StyleSet) -> StyleSet {
        StyleSet(self.0 | other.0)
    }

    /// Whether every style in `other` is in this set.
    pub fn contains(self, other: StyleSet) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether no style is set.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Raw bits, for renderers that map styles to their own enum.
    pub fn bits(self) -> u16 {
        self.0
    }
}

impl BitOr for StyleSet {
    type Output = StyleSet;

    fn bitor(self, other: StyleSet) -> StyleSet {
        self.union(other)
    }
}

/// What a widget stands in for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WidgetKind {
    /// `![alt](src "title")` (inline or reference): the image is drawn as a
    /// widget; `alt` is the flattened alt text and the destination is the
    /// resolved one.
    Image {
        destination: String,
        title: Option<String>,
        alt: String,
    },
}

/// What one decoration piece is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PieceKind {
    /// Source that renders as text, with every applicable style.
    Text { styles: StyleSet },
    /// Markdown syntax hidden by the WYSIWYG view; `marker_of` is the node
    /// whose marker this is.
    Hidden { marker_of: usize },
    /// An atom rendered as a widget instead of its source; `node` indexes
    /// [`InlineParse::nodes`].
    Widget { node: usize, widget: WidgetKind },
}

/// One contiguous piece of a block's decoration.
///
/// `range` is an absolute document byte range; consecutive pieces tile the
/// block range exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecorationPiece {
    pub range: Range<usize>,
    pub kind: PieceKind,
}

/// Decorate `block_range` of the block `parse` was built from.
///
/// `block_range` is the block's absolute byte range (the same coordinate
/// system as [`InlineParse`] ranges). `caret` is an absolute byte offset; with
/// `None` every marker is hidden. The result exactly tiles `block_range`
/// (empty when the range is empty), in order.
pub fn decorate(
    parse: &InlineParse,
    block_range: Range<usize>,
    caret: Option<usize>,
) -> Vec<DecorationPiece> {
    let mut decorator = Decorator {
        parse,
        pieces: Vec::new(),
    };
    decorator.emit_roots(block_range, caret);
    decorator.pieces
}

/// One segment of a node: its Markdown marker, its own text content, or a
/// nested child construct.
enum Segment {
    Marker(Range<usize>),
    Content(Range<usize>),
    Child(usize),
}

struct Decorator<'a> {
    parse: &'a InlineParse,
    pieces: Vec<DecorationPiece>,
}

impl Decorator<'_> {
    /// Emit every root node, filling the gaps with plain text.
    fn emit_roots(&mut self, block_range: Range<usize>, caret: Option<usize>) {
        if block_range.start >= block_range.end {
            return;
        }
        let parse = self.parse;
        let mut cursor = block_range.start;
        for root in 0..parse.nodes.len() {
            if parse.nodes[root].parent.is_some() {
                continue;
            }
            let range = intersect(&parse.nodes[root].range, &block_range);
            let range = range.start.max(cursor)..range.end;
            if range.start >= range.end {
                continue;
            }
            if range.start > cursor {
                self.push_text(cursor..range.start, StyleSet::EMPTY);
            }
            self.emit_node(root, range.clone(), caret, StyleSet::EMPTY);
            cursor = range.end;
        }
        if cursor < block_range.end {
            self.push_text(cursor..block_range.end, StyleSet::EMPTY);
        }
    }

    /// Emit one node clipped to `clip`.
    fn emit_node(
        &mut self,
        idx: usize,
        clip: Range<usize>,
        caret: Option<usize>,
        styles: StyleSet,
    ) {
        let parse = self.parse;
        let node = &parse.nodes[idx];
        let styles = styles.union(StyleSet::of_kind(node.kind));
        // Closed interval: the delimiters stay revealed at both edges.
        let revealed =
            caret.is_some_and(|caret| node.range.start <= caret && caret <= node.range.end);

        if node.kind == InlineKind::Image && !revealed {
            if let Some(widget) = image_widget(parse, idx) {
                self.push_widget(clip, idx, widget);
                return;
            }
        }

        for segment in segments(node, &parse.nodes, &clip) {
            match segment {
                Segment::Marker(range) => {
                    if revealed {
                        self.push_text(range, StyleSet::MARKER);
                    } else {
                        self.push_hidden(range, idx);
                    }
                }
                Segment::Content(range) => self.push_text(range, styles),
                Segment::Child(child) => {
                    let range = intersect(&parse.nodes[child].range, &clip);
                    if range.start < range.end {
                        self.emit_node(child, range, caret, styles);
                    }
                }
            }
        }
    }

    fn push_text(&mut self, range: Range<usize>, styles: StyleSet) {
        if range.start >= range.end {
            return;
        }
        // Revealed markers never merge: one piece per marker region keeps the
        // piece ranges identical whether the marker is hidden or revealed, so
        // a caret move only flips kinds (see the module docs).
        if !styles.contains(StyleSet::MARKER) {
            if let Some(last) = self.pieces.last_mut() {
                if last.range.end == range.start {
                    if let PieceKind::Text {
                        styles: last_styles,
                    } = &mut last.kind
                    {
                        if *last_styles == styles {
                            last.range.end = range.end;
                            return;
                        }
                    }
                }
            }
        }
        self.pieces.push(DecorationPiece {
            range,
            kind: PieceKind::Text { styles },
        });
    }

    fn push_hidden(&mut self, range: Range<usize>, marker_of: usize) {
        if range.start >= range.end {
            return;
        }
        if let Some(last) = self.pieces.last_mut() {
            if last.range.end == range.start {
                if let PieceKind::Hidden {
                    marker_of: last_marker,
                } = &mut last.kind
                {
                    if *last_marker == marker_of {
                        last.range.end = range.end;
                        return;
                    }
                }
            }
        }
        self.pieces.push(DecorationPiece {
            range,
            kind: PieceKind::Hidden { marker_of },
        });
    }

    fn push_widget(&mut self, range: Range<usize>, node: usize, widget: WidgetKind) {
        if range.start >= range.end {
            return;
        }
        self.pieces.push(DecorationPiece {
            range,
            kind: PieceKind::Widget { node, widget },
        });
    }
}

/// Widget payload for image node `idx`, from its [`LinkInfo`].
fn image_widget(parse: &InlineParse, idx: usize) -> Option<WidgetKind> {
    let info = parse
        .links
        .iter()
        .find(|info| info.range == parse.nodes[idx].range)?;
    let (destination, title) = match &info.target {
        LinkTarget::Inline { destination, title }
        | LinkTarget::Reference {
            destination, title, ..
        } => (destination, title),
    };
    Some(WidgetKind::Image {
        destination: destination.clone(),
        title: title.clone(),
        alt: info.text.clone(),
    })
}

/// Split `node`, clipped to `clip`, into ordered markers, content and
/// children.
///
/// Children take precedence over content: an escaped character is text of
/// both its escape node and the enclosing construct, and the escape is the
/// node that owns it.
fn segments(node: &InlineNode, nodes: &[InlineNode], clip: &Range<usize>) -> Vec<Segment> {
    let start = node.range.start.max(clip.start);
    let end = node.range.end.min(clip.end);
    if start >= end {
        return Vec::new();
    }
    let effective = start..end;

    let mut children: Vec<(Range<usize>, usize)> = node
        .children
        .iter()
        .filter_map(|&child| {
            let child_node = &nodes[child];
            // An escape with no content of its own is pure syntax of the
            // enclosing marker (F-TR-001): let the parent own its bytes so it
            // hides and reveals with the marker around it, never half-hidden.
            if child_node.kind == InlineKind::Escape && child_node.content.is_empty() {
                return None;
            }
            let range = intersect(&child_node.range, &effective);
            (range.start < range.end).then_some((range, child))
        })
        .collect();
    children.sort_by_key(|(range, _)| (range.start, range.end));
    let child_union: Vec<Range<usize>> =
        merge_ranges(children.iter().map(|(range, _)| range.clone()));

    let mut content: Vec<Range<usize>> = Vec::new();
    for range in &node.content {
        let range = intersect(range, &effective);
        if range.start < range.end {
            content.extend(subtract(&range, &child_union));
        }
    }
    let content = merge_ranges(content.into_iter());

    let mut segments = Vec::new();
    let mut cursor = start;
    let mut child_idx = 0;
    let mut content_idx = 0;
    while child_idx < children.len() || content_idx < content.len() {
        let next_child = children.get(child_idx).map(|(range, _)| range.start);
        let next_content = content.get(content_idx).map(|range| range.start);
        if next_child.is_some() && (next_content.is_none() || next_child <= next_content) {
            let (range, child) = &children[child_idx];
            if range.start > cursor {
                segments.push(Segment::Marker(cursor..range.start));
            }
            segments.push(Segment::Child(*child));
            cursor = range.end;
            child_idx += 1;
        } else {
            let range = &content[content_idx];
            if range.start > cursor {
                segments.push(Segment::Marker(cursor..range.start));
            }
            segments.push(Segment::Content(range.clone()));
            cursor = range.end;
            content_idx += 1;
        }
    }
    if cursor < end {
        segments.push(Segment::Marker(cursor..end));
    }
    segments
}

/// Intersection of two ranges (may be empty or inverted; callers check).
fn intersect(range: &Range<usize>, other: &Range<usize>) -> Range<usize> {
    range.start.max(other.start)..range.end.min(other.end)
}

/// `range` minus every `blocker`, in order.
fn subtract(range: &Range<usize>, blockers: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut cursor = range.start;
    for blocker in blockers {
        if blocker.end <= cursor {
            continue;
        }
        if blocker.start >= range.end {
            break;
        }
        if blocker.start > cursor {
            parts.push(cursor..blocker.start.min(range.end));
        }
        cursor = cursor.max(blocker.end);
        if cursor >= range.end {
            break;
        }
    }
    if cursor < range.end {
        parts.push(cursor..range.end);
    }
    parts
}

/// Sort and merge overlapping or adjacent ranges.
fn merge_ranges(ranges: impl Iterator<Item = Range<usize>>) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = ranges.filter(|range| range.start < range.end).collect();
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definitions::DefinitionMap;
    use crate::inline::{
        parse_inline_tree, parse_inline_tree_in_block, parse_inline_tree_in_block_with,
    };

    fn pieces(source: &str, caret: Option<usize>) -> Vec<DecorationPiece> {
        let parse = parse_inline_tree_in_block(source, 0);
        decorate(&parse, 0..source.len(), caret)
    }

    fn text_ranges(pieces: &[DecorationPiece]) -> Vec<(Range<usize>, StyleSet)> {
        pieces
            .iter()
            .filter_map(|piece| match &piece.kind {
                PieceKind::Text { styles } => Some((piece.range.clone(), *styles)),
                _ => None,
            })
            .collect()
    }

    fn hidden_ranges(pieces: &[DecorationPiece]) -> Vec<(Range<usize>, usize)> {
        pieces
            .iter()
            .filter_map(|piece| match &piece.kind {
                PieceKind::Hidden { marker_of } => Some((piece.range.clone(), *marker_of)),
                _ => None,
            })
            .collect()
    }

    /// Pieces are ordered, non-empty, on char boundaries and exactly tile
    /// `block_range`.
    fn assert_tiling(source: &str, block_range: Range<usize>, pieces: &[DecorationPiece]) {
        let mut cursor = block_range.start;
        for piece in pieces {
            assert_eq!(
                piece.range.start, cursor,
                "gap/overlap at {:?} in {source:?}: {pieces:?}",
                piece.range
            );
            assert!(
                piece.range.start < piece.range.end,
                "empty piece in {source:?}"
            );
            assert!(
                piece.range.end <= block_range.end,
                "piece {:?} outside block {block_range:?} of {source:?}",
                piece.range
            );
            assert!(
                source.is_char_boundary(piece.range.start)
                    && source.is_char_boundary(piece.range.end),
                "piece {:?} splits a char in {source:?}",
                piece.range
            );
            cursor = piece.range.end;
        }
        assert_eq!(
            cursor, block_range.end,
            "tiling stops at {cursor} in {source:?}: {pieces:?}"
        );
    }

    #[test]
    fn plain_text_is_one_piece() {
        let pieces = pieces("hello", None);
        assert_eq!(
            pieces,
            vec![DecorationPiece {
                range: 0..5,
                kind: PieceKind::Text {
                    styles: StyleSet::EMPTY
                },
            }]
        );
    }

    #[test]
    fn empty_block_has_no_pieces() {
        let parse = parse_inline_tree_in_block("", 0);
        assert!(decorate(&parse, 0..0, None).is_empty());
        let parse = parse_inline_tree_in_block("plain", 0);
        assert_eq!(decorate(&parse, 0..0, Some(0)).len(), 0);
    }

    #[test]
    fn emphasis_hides_its_markers_without_a_caret() {
        let pieces = pieces("*em*", None);
        assert_eq!(hidden_ranges(&pieces), vec![(0..1, 0), (3..4, 0)]);
        assert_eq!(text_ranges(&pieces), vec![(1..3, StyleSet::EMPHASIS)]);
        assert_tiling("*em*", 0..4, &pieces);
    }

    #[test]
    fn caret_reveals_markers_as_marker_text() {
        let pieces = pieces("*em*", Some(2));
        assert!(hidden_ranges(&pieces).is_empty());
        assert_eq!(
            text_ranges(&pieces),
            vec![
                (0..1, StyleSet::MARKER),
                (1..3, StyleSet::EMPHASIS),
                (3..4, StyleSet::MARKER),
            ]
        );
        assert_tiling("*em*", 0..4, &pieces);
    }

    #[test]
    fn caret_boundaries_are_closed() {
        // The emphasis is 0..4; the caret reveals it at both edges.
        for caret in [0, 4] {
            let pieces = pieces("*em* x", Some(caret));
            assert!(hidden_ranges(&pieces).is_empty(), "caret {caret}");
        }
        for caret in [5, 6] {
            let pieces = pieces("*em* x", Some(caret));
            assert_eq!(
                hidden_ranges(&pieces),
                vec![(0..1, 0), (3..4, 0)],
                "caret {caret}"
            );
        }
    }

    #[test]
    fn moving_the_caret_flips_exactly_the_marker_pieces() {
        let outside = pieces("**a *b* c**", None);
        let inside = pieces("**a *b* c**", Some(5));
        assert_eq!(outside.len(), inside.len());
        let mut flipped = Vec::new();
        for (before, after) in outside.iter().zip(&inside) {
            assert_eq!(before.range, after.range, "piece ranges must not move");
            match (&before.kind, &after.kind) {
                (
                    PieceKind::Hidden { marker_of },
                    PieceKind::Text {
                        styles: StyleSet::MARKER,
                    },
                ) => flipped.push(*marker_of),
                (PieceKind::Text { .. }, PieceKind::Text { .. }) => {}
                (before, after) => panic!("unexpected flip {before:?} -> {after:?}"),
            }
        }
        // Strong markers (0..2, 10..11) and emphasis markers (4..5, 6..7).
        assert_eq!(flipped.len(), 4, "{flipped:?}");
        assert_eq!(flipped.iter().filter(|&&marker| marker == 0).count(), 2);
        assert_eq!(flipped.iter().filter(|&&marker| marker == 1).count(), 2);
    }

    #[test]
    fn styles_compose_from_the_whole_ancestry() {
        // `***x***`: x is both emphasized and strong.
        let pieces = pieces("***x***", None);
        let x = pieces
            .iter()
            .find(|piece| piece.range == (3..4))
            .expect("x piece");
        assert_eq!(
            x.kind,
            PieceKind::Text {
                styles: StyleSet::EMPHASIS | StyleSet::STRONG,
            }
        );
        assert_tiling("***x***", 0..7, &pieces);
    }

    #[test]
    fn nested_styles_apply_only_where_the_construct_is() {
        let pieces = pieces("**a *b* c**", None);
        let style_at = |range: Range<usize>| {
            pieces
                .iter()
                .find(|piece| piece.range == range)
                .map(|piece| match piece.kind {
                    PieceKind::Text { styles } => styles,
                    _ => panic!("not text"),
                })
                .unwrap_or_else(|| panic!("no piece at {range:?}: {pieces:?}"))
        };
        assert_eq!(style_at(2..4), StyleSet::STRONG);
        assert_eq!(style_at(5..6), StyleSet::STRONG | StyleSet::EMPHASIS);
        assert_eq!(style_at(7..9), StyleSet::STRONG);
    }

    #[test]
    fn link_style_composes_with_nested_strong() {
        let pieces = pieces("[**a**](u)", None);
        let a = pieces
            .iter()
            .find(|piece| piece.range == (3..4))
            .expect("a piece");
        assert_eq!(
            a.kind,
            PieceKind::Text {
                styles: StyleSet::LINK | StyleSet::STRONG,
            }
        );
        // The destination is hidden with the link's markers.
        let hidden: Vec<Range<usize>> = hidden_ranges(&pieces)
            .into_iter()
            .map(|(range, _)| range)
            .collect();
        assert!(hidden.contains(&(6..10)), "{hidden:?}");
    }

    #[test]
    fn image_is_a_widget_without_the_caret() {
        let source = "![alt *em*](src \"t\")";
        let pieces = pieces(source, None);
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        assert_eq!(pieces[0].range, 0..source.len());
        assert_eq!(
            pieces[0].kind,
            PieceKind::Widget {
                node: 0,
                widget: WidgetKind::Image {
                    destination: "src".to_string(),
                    title: Some("t".to_string()),
                    alt: "alt em".to_string(),
                },
            }
        );
        assert_tiling(source, 0..source.len(), &pieces);
    }

    #[test]
    fn image_with_caret_reveals_its_source() {
        let source = "![alt](src)";
        let pieces = pieces(source, Some(4));
        assert!(
            pieces
                .iter()
                .all(|piece| !matches!(piece.kind, PieceKind::Widget { .. })),
            "{pieces:?}"
        );
        assert_tiling(source, 0..source.len(), &pieces);
        assert!(hidden_ranges(&pieces).is_empty());
        let text: String = text_ranges(&pieces)
            .iter()
            .map(|(range, _)| &source[range.clone()])
            .collect();
        assert_eq!(text, source);
    }

    #[test]
    fn escape_hides_only_the_backslash() {
        let hidden = pieces(r"\*", None);
        assert_eq!(hidden_ranges(&hidden), vec![(0..1, 0)]);
        assert_eq!(text_ranges(&hidden), vec![(1..2, StyleSet::EMPTY)]);
        assert_tiling(r"\*", 0..2, &hidden);

        let revealed = pieces(r"\*", Some(1));
        assert_eq!(
            text_ranges(&revealed),
            vec![(0..1, StyleSet::MARKER), (1..2, StyleSet::EMPTY)]
        );
    }

    #[test]
    fn code_hides_the_backtick_runs() {
        let pieces = pieces("a `co` b", None);
        assert_eq!(hidden_ranges(&pieces), vec![(2..3, 0), (5..6, 0)]);
        assert_eq!(text_ranges(&pieces)[1], (3..5, StyleSet::CODE));
        assert_tiling("a `co` b", 0..8, &pieces);
    }

    #[test]
    fn autolink_hides_angle_brackets_and_styles_the_url() {
        let pieces = pieces("<https://x>", None);
        assert_eq!(hidden_ranges(&pieces), vec![(0..1, 0), (10..11, 0)]);
        assert_eq!(text_ranges(&pieces), vec![(1..10, StyleSet::AUTOLINK)]);
        assert_tiling("<https://x>", 0..11, &pieces);
    }

    #[test]
    fn reference_link_target_text_is_hidden() {
        let source = "[x][ref]";
        let definitions = DefinitionMap::from_text("[ref]: /url\n");
        let parse = parse_inline_tree_in_block_with(source, 0, &definitions);
        let pieces = decorate(&parse, 0..source.len(), None);
        assert_eq!(hidden_ranges(&pieces), vec![(0..1, 0), (2..8, 0)]);
        assert_eq!(text_ranges(&pieces), vec![(1..2, StyleSet::LINK)]);
        assert_tiling(source, 0..source.len(), &pieces);
    }

    #[test]
    fn multibyte_content_stays_on_char_boundaries() {
        let source = "*é中🙂*";
        let pieces = pieces(source, Some(2));
        assert_tiling(source, 0..source.len(), &pieces);
        let content = text_ranges(&pieces)
            .into_iter()
            .filter(|(_, styles)| styles.contains(StyleSet::EMPHASIS))
            .map(|(range, _)| &source[range])
            .collect::<String>();
        assert_eq!(content, "é中🙂");
    }

    #[test]
    fn tab_and_newline_content_is_visible() {
        let source = "*a\tb\nc*";
        let pieces = pieces(source, None);
        assert_tiling(source, 0..source.len(), &pieces);
        let content = text_ranges(&pieces)
            .into_iter()
            .filter(|(_, styles)| styles.contains(StyleSet::EMPHASIS))
            .map(|(range, _)| &source[range])
            .collect::<String>();
        assert_eq!(content, "a\tb\nc");
    }

    #[test]
    fn style_set_operations() {
        assert!(StyleSet::EMPTY.is_empty());
        assert!(!StyleSet::MARKER.is_empty());
        let both = StyleSet::EMPHASIS | StyleSet::STRONG;
        assert!(both.contains(StyleSet::EMPHASIS));
        assert!(both.contains(StyleSet::STRONG));
        assert!(!both.contains(StyleSet::CODE));
        assert_eq!(both.union(StyleSet::CODE).bits(), 0b1011);
        assert_eq!(StyleSet::of_kind(InlineKind::Image), StyleSet::EMPTY);
        assert_eq!(StyleSet::of_kind(InlineKind::Autolink), StyleSet::AUTOLINK);
    }

    /// F-TR-001 / F-AR-001: the Wikipedia repro. The escaped parens belong to
    /// the hidden destination, so they must not render and must not join the
    /// link text.
    #[test]
    fn escape_in_hidden_destination_does_not_leak() {
        let source = "[wiki](https://en.wikipedia.org/wiki/Foo_\\(bar\\))";
        let parse = parse_inline_tree_in_block(source, 0);
        assert_eq!(parse.links.len(), 1);
        assert_eq!(parse.links[0].text, "wiki");
        let pieces = decorate(&parse, 0..source.len(), None);
        assert_tiling(source, 0..source.len(), &pieces);
        let visible: String = pieces
            .iter()
            .filter_map(|piece| match piece.kind {
                PieceKind::Text { .. } => Some(&source[piece.range.clone()]),
                _ => None,
            })
            .collect();
        assert_eq!(visible, "wiki");
    }

    /// F-TR-001: an escape in an image destination is not alt text.
    #[test]
    fn image_alt_ignores_escapes_in_the_destination() {
        let source = "![alt](a\\*b)";
        let parse = parse_inline_tree_in_block(source, 0);
        assert_eq!(parse.links[0].text, "alt");
        let pieces = decorate(&parse, 0..source.len(), None);
        assert_eq!(
            pieces,
            vec![DecorationPiece {
                range: 0..source.len(),
                kind: PieceKind::Widget {
                    node: 0,
                    widget: WidgetKind::Image {
                        destination: "a*b".to_string(),
                        title: None,
                        alt: "alt".to_string(),
                    },
                },
            }]
        );

        // An escape in the alt itself is still text.
        let source = "![a\\*b](src)";
        let parse = parse_inline_tree_in_block(source, 0);
        assert_eq!(parse.links[0].text, "a*b");
    }

    #[test]
    fn escape_in_title_and_reference_label_stays_hidden() {
        for source in ["[x](u \"a\\*b\")", "[x][a\\*b]"] {
            let definitions = DefinitionMap::from_text("[a\\*b]: /url\n");
            let parse = parse_inline_tree_in_block_with(source, 0, &definitions);
            assert_eq!(parse.links.len(), 1, "{source:?}");
            assert_eq!(parse.links[0].text, "x", "{source:?}");
            let pieces = decorate(&parse, 0..source.len(), None);
            assert!(
                !pieces
                    .iter()
                    .any(|piece| matches!(piece.kind, PieceKind::Text { .. })
                        && &source[piece.range.clone()] == "*"),
                "{source:?}: escaped marker leaked: {pieces:?}"
            );
            // With the caret inside the link, the whole marker (escape
            // included) is revealed as MARKER text - never half-hidden.
            let link = parse
                .nodes
                .iter()
                .position(|node| node.kind == InlineKind::Link)
                .expect("link node");
            let link_range = parse.nodes[link].range.clone();
            let pieces = decorate(&parse, 0..source.len(), Some(link_range.start));
            for piece in &pieces {
                if link_range.start <= piece.range.start && piece.range.end <= link_range.end {
                    assert!(
                        !matches!(piece.kind, PieceKind::Hidden { .. }),
                        "{source:?}: marker stayed hidden inside a revealed link: {pieces:?}"
                    );
                }
            }
            assert!(
                pieces
                    .iter()
                    .any(|piece| matches!(piece.kind, PieceKind::Text { styles }
                    if styles.contains(StyleSet::MARKER))),
                "{source:?}: no revealed marker text: {pieces:?}"
            );
        }
    }

    /// F-AR-002: marker text is never merged, so a caret move only flips the
    /// kind of a piece, never its range (images are the documented exception).
    #[test]
    fn piece_ranges_are_stable_across_caret_moves() {
        for source in ["[*a*](u)", "**_x_**", "~~*a*~~", "**a *b* c**"] {
            let outside = pieces(source, None);
            for caret in 0..=source.len() {
                let inside = pieces(source, Some(caret));
                assert_eq!(outside.len(), inside.len(), "{source:?} caret {caret}");
                for (before, after) in outside.iter().zip(&inside) {
                    assert_eq!(
                        before.range, after.range,
                        "{source:?} caret {caret}: {outside:?} vs {inside:?}"
                    );
                }
            }
        }
    }

    /// F-AR-004: reference-definition blocks are plain visible text in v1;
    /// hiding them is block-level decoration v2. Pinned so the deferral is a
    /// decision, not an accident.
    #[test]
    fn reference_definition_blocks_stay_visible_text_for_now() {
        let index = crate::BlockIndex::new("[a]: /u \"t\"\n\npara\n");
        let block = &index.blocks()[0];
        let start = index.text_buffer().char_to_byte(block.range.start);
        let end = start + index.text_buffer().slice(block.range.clone()).len();
        let parse = parse_inline_tree(&index, 0);
        assert!(parse.nodes.is_empty());
        let pieces = decorate(&parse, start..end, None);
        assert_eq!(pieces.len(), 1);
        assert!(matches!(pieces[0].kind, PieceKind::Text { styles } if styles.is_empty()));
    }
}
