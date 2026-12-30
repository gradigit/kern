//! External conformance over the pinned CommonMark/GFM spec corpora.
//!
//! Every example of both corpora in `test-fixtures/spec/` is parsed into a
//! [`BlockIndex`] and decorated block by block, and the decoration is checked
//! against properties that do not depend on how it is computed:
//!
//! - **No panic**: a panic in the block index or the decoration fails the
//!   example instead of aborting the run, so the aggregate report is complete.
//! - **Document coverage**: blocks are ordered and non-overlapping, and every
//!   byte they leave uncovered is blank-line whitespace or an empty block-quote
//!   prefix - no content is lost.
//! - **Exact tiling**: ordered, non-empty, char-boundary pieces exactly cover
//!   every block's byte range, for the no-caret view and for carets at both
//!   block edges, an interior boundary and the start of every inline
//!   construct.
//! - **Hidden is syntax**: a hidden byte is never a byte `pulldown-cmark`
//!   emits as visible text (the independent oracle of `tests/decoration.rs`),
//!   and every inline `Hidden` piece lies inside the node whose marker it
//!   claims to be.
//! - **Markers are hidden** (the inverse): every delimiter byte the inline
//!   node tree implies (inside a node but outside its content and children)
//!   and every container/leaf marker the block grammar implies is covered by
//!   a `Hidden`/`HiddenBlock` piece when the caret is outside.
//! - **Definitions stay invisible**: no non-hidden piece covers a
//!   reference-definition span, for any caret.
//! - **Reveal is honest**: with a caret inside a construct, none of its
//!   markers stay hidden, and no block marker on the caret's line stays
//!   hidden (definitions never reveal).
//!
//! The curated golden subset in `tests/golden/spec_golden.jsonl` pins the
//! exact span/decoration output of selected examples across every spec
//! section. Regenerate it after a deliberate output change with:
//!
//! ```text
//! cd windows && KERN_REGENERATE_GOLDEN=1 \
//!     cargo test -p kern-core --test spec_conformance -- --ignored regenerate_spec_golden
//! ```

use std::collections::BTreeSet;
use std::fmt;
use std::ops::Range;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use kern_core::decoration::{
    decorate_block, BlockMarkerRole, DecorationPiece, PieceKind, Reveal, WidgetKind,
};
use kern_core::display::{Affinity, DisplayKind, DisplayMap, LineBreak};
use kern_core::{parse_inline_tree, BlockIndex, BlockKind, ContainerKind, InlineParse};
use pulldown_cmark::{Event, Options, Parser};
use serde_json::{json, Value};

/// Same explicit GFM option set the core uses, math included: it is a Kern
/// extension, and the oracle must read `$...$` exactly as the editor does.
const GFM: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_MATH);

/// Cap per example so one broken example cannot flood the report.
const MAX_FAILURES_PER_EXAMPLE: usize = 8;

/// A pinned corpus: its name (used in the golden file) and JSON source.
struct Corpus {
    name: &'static str,
    json: &'static str,
}

/// Embedded so the lane is independent of the working directory and of
/// whether the checkout around the crate is complete.
const CORPORA: [Corpus; 2] = [
    Corpus {
        name: "commonmark-0.31.2",
        json: include_str!("../../../../test-fixtures/spec/commonmark-0.31.2.json"),
    },
    Corpus {
        name: "gfm-0.29.0.gfm.13",
        json: include_str!("../../../../test-fixtures/spec/gfm-0.29.0.gfm.13.json"),
    },
];

/// One spec example, flattened out of its corpus JSON.
#[derive(Clone)]
struct SpecExample {
    corpus: &'static str,
    number: usize,
    section: String,
    markdown: String,
}

/// Aggregate counts for the display-map half of the report.
#[derive(Debug, Default, Clone, Copy)]
struct DisplayStats {
    maps: usize,
    entries: usize,
    text_entries: usize,
    hidden_entries: usize,
    widget_entries: usize,
    break_entries: usize,
    hidden_breaks: usize,
    lines: usize,
    units: usize,
    max_units: usize,
    astral_text_entries: usize,
}

impl DisplayStats {
    fn add(&mut self, other: DisplayStats) {
        self.maps += other.maps;
        self.entries += other.entries;
        self.text_entries += other.text_entries;
        self.hidden_entries += other.hidden_entries;
        self.widget_entries += other.widget_entries;
        self.break_entries += other.break_entries;
        self.hidden_breaks += other.hidden_breaks;
        self.lines += other.lines;
        self.units += other.units;
        self.max_units = self.max_units.max(other.max_units);
        self.astral_text_entries += other.astral_text_entries;
    }
}

impl fmt::Display for DisplayStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "maps={} entries={} text_entries={} hidden_entries={} widget_entries={} \
             break_entries={} hidden_breaks={} lines={} units={} max_units={} \
             astral_text_entries={}",
            self.maps,
            self.entries,
            self.text_entries,
            self.hidden_entries,
            self.widget_entries,
            self.break_entries,
            self.hidden_breaks,
            self.lines,
            self.units,
            self.max_units,
            self.astral_text_entries,
        )
    }
}

/// Aggregate counts for the report. Only the no-caret decoration is counted
/// in the piece counters; `caret_runs` counts every decoration checked.
#[derive(Debug, Default, Clone, Copy)]
struct Stats {
    examples: usize,
    blocks: usize,
    inline_nodes: usize,
    caret_runs: usize,
    pieces: usize,
    text_pieces: usize,
    hidden_pieces: usize,
    hidden_block_pieces: usize,
    hidden_inline_bytes: usize,
    hidden_block_bytes: usize,
    widgets: usize,
    definition_spans: usize,
    display: DisplayStats,
}

impl Stats {
    fn add(&mut self, other: Stats) {
        self.examples += other.examples;
        self.blocks += other.blocks;
        self.inline_nodes += other.inline_nodes;
        self.caret_runs += other.caret_runs;
        self.pieces += other.pieces;
        self.text_pieces += other.text_pieces;
        self.hidden_pieces += other.hidden_pieces;
        self.hidden_block_pieces += other.hidden_block_pieces;
        self.hidden_inline_bytes += other.hidden_inline_bytes;
        self.hidden_block_bytes += other.hidden_block_bytes;
        self.widgets += other.widgets;
        self.definition_spans += other.definition_spans;
        self.display.add(other.display);
    }
}

impl fmt::Display for Stats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "examples={} blocks={} inline_nodes={} caret_runs={} pieces={} \
             text_pieces={} hidden_pieces={} hidden_block_pieces={} \
             hidden_inline_bytes={} hidden_block_bytes={} widgets={} \
             definition_spans={}",
            self.examples,
            self.blocks,
            self.inline_nodes,
            self.caret_runs,
            self.pieces,
            self.text_pieces,
            self.hidden_pieces,
            self.hidden_block_pieces,
            self.hidden_inline_bytes,
            self.hidden_block_bytes,
            self.widgets,
            self.definition_spans,
        )
    }
}

/// Load both embedded corpora in file order.
fn load_examples() -> Vec<SpecExample> {
    let mut examples = Vec::new();
    for corpus in CORPORA {
        let json: Value = serde_json::from_str(corpus.json)
            .unwrap_or_else(|err| panic!("parse {}: {err}", corpus.name));
        let entries = json["examples"]
            .as_array()
            .unwrap_or_else(|| panic!("{} has no examples array", corpus.name));
        for entry in entries {
            examples.push(SpecExample {
                corpus: corpus.name,
                number: entry["example"].as_u64().expect("example number") as usize,
                section: entry["section"].as_str().expect("section").to_string(),
                markdown: entry["markdown"].as_str().expect("markdown").to_string(),
            });
        }
    }
    examples
}

/// Ranges `pulldown-cmark` itself says are visible text: text, breaks, inline
/// HTML, and code-span interiors (its `Code` range includes the backticks,
/// which are syntax).
fn pulldown_visible_ranges(source: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    for (event, range) in Parser::new_ext(source, GFM).into_offset_iter() {
        match event {
            Event::Text(_) | Event::SoftBreak | Event::HardBreak | Event::InlineHtml(_) => {
                ranges.push(range);
            }
            Event::Code(payload) => {
                let text = &source[range.clone()];
                let open = text.bytes().take_while(|&byte| byte == b'`').count();
                let close = text.bytes().rev().take_while(|&byte| byte == b'`').count();
                if open > 0 && close >= open && open + close <= text.len() {
                    let inner = range.start + open..range.end - close;
                    // Pulldown's offsets include padding, its payload does not.
                    // Check the parser result directly for single-line spans.
                    if source[inner.clone()]
                        .strip_prefix(' ')
                        .and_then(|s| s.strip_suffix(' '))
                        == Some(payload.as_ref())
                    {
                        ranges.push(inner.start + 1..inner.end - 1);
                    } else {
                        ranges.push(inner);
                    }
                } else {
                    ranges.push(range);
                }
            }
            _ => {}
        }
    }
    ranges
}

/// Per-byte "pulldown renders text here" mask for the whole source.
fn document_text_mask(source: &str) -> Vec<bool> {
    let mut mask = vec![false; source.len()];
    for range in pulldown_visible_ranges(source) {
        for byte in range {
            mask[byte] = true;
        }
    }
    mask
}

/// Block ranges are ordered and non-overlapping, and every byte outside them
/// is blank-line whitespace or an empty block-quote prefix (`>` runs).
///
/// The index deliberately records only blocks with content (a bare `>` line
/// opens a quote in pulldown but is not a block here), so the check is that no
/// document *content* is lost, not that the ranges are `0..len`.
fn block_coverage_error(index: &BlockIndex, source: &str) -> Option<String> {
    let mut end = 0usize;
    for block_index in 0..index.blocks().len() {
        let Some(range) = index.block_byte_range(block_index) else {
            return Some(format!("block {block_index} has no byte range"));
        };
        if range.start < end {
            return Some(format!(
                "block {block_index} {range:?} overlaps the previous block ending at {end}"
            ));
        }
        if range.start > end {
            let gap = &source[end..range.start];
            if !gap
                .chars()
                .all(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n' | '>'))
            {
                return Some(format!(
                    "non-blank gap {end}..{} before block {block_index}: {gap:?}",
                    range.start
                ));
            }
        }
        end = range.end;
    }
    let gap = &source[end..];
    if !gap
        .chars()
        .all(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n' | '>'))
    {
        return Some(format!(
            "non-blank trailing gap {end}..{}: {gap:?}",
            source.len()
        ));
    }
    None
}

/// Carets worth sampling for one block: none, both edges, an interior char
/// boundary, and the start of every inline construct, so each node is
/// guaranteed a caret inside it (the reveal interval is closed).
fn carets(source: &str, block_range: &Range<usize>, parse: &InlineParse) -> Vec<Option<usize>> {
    let mut carets = vec![None, Some(block_range.start), Some(block_range.end)];
    let slice = &source[block_range.clone()];
    let chars = slice.chars().count();
    if chars > 1 {
        if let Some((offset, _)) = slice.char_indices().nth(chars / 2) {
            carets.push(Some(block_range.start + offset));
        }
    }
    for node in &parse.nodes {
        let caret = node.range.start.clamp(block_range.start, block_range.end);
        if !carets.contains(&Some(caret)) {
            carets.push(Some(caret));
        }
    }
    carets
}

/// Pieces are ordered, non-empty, on char boundaries and exactly tile
/// `block_range`.
fn tiling_error(
    source: &str,
    block_range: &Range<usize>,
    pieces: &[DecorationPiece],
) -> Option<String> {
    let mut cursor = block_range.start;
    for piece in pieces {
        if piece.range.start != cursor {
            return Some(format!(
                "gap/overlap at {:?} (piece {:?}) in block {block_range:?}",
                piece.range, piece.kind
            ));
        }
        if piece.range.start >= piece.range.end {
            return Some(format!("empty piece {piece:?}"));
        }
        if piece.range.end > block_range.end {
            return Some(format!("piece {piece:?} outside block {block_range:?}"));
        }
        if !source.is_char_boundary(piece.range.start) || !source.is_char_boundary(piece.range.end)
        {
            return Some(format!("piece {piece:?} splits a char"));
        }
        cursor = piece.range.end;
    }
    if cursor != block_range.end {
        return Some(format!(
            "tiling stops at {cursor}, expected {block_range:?}"
        ));
    }
    None
}

fn is_hidden(piece: &DecorationPiece) -> bool {
    matches!(
        piece.kind,
        PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. }
    )
}

/// Number of UTF-16 code units in `text`.
fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The display offset of the pair start when `offset` falls inside a surrogate
/// pair (two UTF-16 units of one source char).
fn mid_surrogate(source: &str, map: &DisplayMap, offset: usize) -> Option<usize> {
    for entry in map.entries() {
        if !(entry.display.start < offset && offset < entry.display.end) {
            continue;
        }
        if !matches!(
            entry.kind,
            DisplayKind::Text { .. } | DisplayKind::LineBreak
        ) {
            continue;
        }
        let target = offset - entry.display.start;
        let mut accumulated = 0usize;
        for (_, ch) in source[entry.source.clone()].char_indices() {
            if accumulated + ch.len_utf16() > target {
                return Some(entry.display.start + accumulated);
            }
            accumulated += ch.len_utf16();
            if accumulated == target {
                return None;
            }
        }
    }
    None
}

/// Check the display map of one decorated block and return its counts.
///
/// - entries tile the block source and display ranges in order with the
///   documented widths (`Text` = UTF-16 length, `Hidden` = 0, `Widget` = 1,
///   `LineBreak` = 0 or the UTF-16 length of its source);
/// - lines tile the block around every newline outside a widget, the content
///   is nested and the break kind matches the source;
/// - the forward map is monotone, the inverse is ordered, and source
///   positions outside hidden/widget interiors round trip; every display
///   offset round trips except the second half of a surrogate pair, which
///   clamps to the pair start.
fn check_display_map(
    source: &str,
    block_range: &Range<usize>,
    pieces: &[DecorationPiece],
) -> Result<DisplayStats, String> {
    let map = DisplayMap::from_pieces(&source[block_range.clone()], block_range.clone(), pieces, 0);
    let mut stats = DisplayStats {
        maps: 1,
        entries: map.entries().len(),
        lines: map.lines().len(),
        units: map.display_len(),
        max_units: map.display_len(),
        ..DisplayStats::default()
    };

    let mut src = block_range.start;
    let mut disp = map.display().start;
    for entry in map.entries() {
        if entry.source.start != src {
            return Err(format!(
                "entry {:?} does not continue from {src}",
                entry.source
            ));
        }
        if entry.source.start >= entry.source.end {
            return Err(format!("empty source entry {:?}", entry.source));
        }
        if entry.source.end > block_range.end {
            return Err(format!("entry {:?} outside {block_range:?}", entry.source));
        }
        if !source.is_char_boundary(entry.source.start)
            || !source.is_char_boundary(entry.source.end)
        {
            return Err(format!("entry {:?} splits a char", entry.source));
        }
        if entry.display.start != disp {
            return Err(format!(
                "entry {:?} display {:?} does not continue from {disp}",
                entry.source, entry.display
            ));
        }
        if entry.display.end < entry.display.start {
            return Err(format!("inverted display range {:?}", entry.display));
        }
        let width = entry.display.end - entry.display.start;
        let slice = &source[entry.source.clone()];
        match &entry.kind {
            DisplayKind::MarkdownBreak { .. } => {
                return Err("document break in strict display map".into())
            }
            DisplayKind::Text { .. } => {
                stats.text_entries += 1;
                if slice.chars().any(|ch| ch.len_utf16() == 2) {
                    stats.astral_text_entries += 1;
                }
                if width != utf16_len(slice) {
                    return Err(format!(
                        "text entry {:?} has width {width}, not its UTF-16 length {}",
                        entry.source,
                        utf16_len(slice)
                    ));
                }
            }
            DisplayKind::Hidden(_) => {
                stats.hidden_entries += 1;
                if width != 0 {
                    return Err(format!("hidden entry {:?} has width {width}", entry.source));
                }
            }
            DisplayKind::Widget { .. } => {
                stats.widget_entries += 1;
                if width != 1 {
                    return Err(format!("widget {:?} has width {width}", entry.source));
                }
            }
            DisplayKind::Math { text, .. } => {
                // The display text is the normalized formula, not the source.
                if width != utf16_len(text) {
                    return Err(format!(
                        "math entry {:?} has width {width}, not its normalized UTF-16 length {}",
                        entry.source,
                        utf16_len(text)
                    ));
                }
            }
            DisplayKind::LineBreak => {
                stats.break_entries += 1;
                if width == 0 {
                    stats.hidden_breaks += 1;
                }
                if !slice.ends_with('\n') {
                    return Err(format!("break entry {:?} has no newline", entry.source));
                }
                if width != 0 && width != utf16_len(slice) {
                    return Err(format!(
                        "break entry {:?} has width {width}, not 0 or {}",
                        entry.source,
                        utf16_len(slice)
                    ));
                }
            }
        }
        src = entry.source.end;
        disp = entry.display.end;
    }
    if src != block_range.end {
        return Err(format!("entries stop at {src}, expected {block_range:?}"));
    }
    if disp != map.display().end {
        return Err(format!(
            "display stops at {disp}, expected {}",
            map.display().end
        ));
    }
    // Entries refine the input pieces: each piece is exactly covered by whole
    // consecutive entries, and a widget is exactly one entry.
    let mut entry_index = 0usize;
    for piece in pieces {
        let mut cursor = piece.range.start;
        while cursor < piece.range.end {
            let Some(entry) = map.entries().get(entry_index) else {
                return Err(format!("entries end inside piece {piece:?}"));
            };
            if entry.source.start != cursor {
                return Err(format!(
                    "entry {:?} does not continue piece {piece:?}",
                    entry.source
                ));
            }
            if entry.source.end > piece.range.end {
                return Err(format!(
                    "entry {:?} straddles the end of piece {piece:?}",
                    entry.source
                ));
            }
            match (&piece.kind, &entry.kind) {
                (PieceKind::Widget { .. }, DisplayKind::Widget { .. }) => {
                    if entry.source != piece.range {
                        return Err(format!("widget piece {piece:?} is not one entry"));
                    }
                }
                (PieceKind::Widget { .. }, other) => {
                    return Err(format!("widget piece became {other:?}"));
                }
                (_, DisplayKind::Widget { .. }) => {
                    return Err(format!(
                        "non-widget piece {:?} became a widget",
                        piece.range
                    ));
                }
                (
                    PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. },
                    DisplayKind::Text { .. },
                ) => {
                    return Err(format!("hidden piece {:?} produced text", piece.range));
                }
                _ => {}
            }
            entry_index += 1;
            cursor = entry.source.end;
        }
    }
    if entry_index != map.entries().len() {
        return Err(format!(
            "{} entries outlive the pieces",
            map.entries().len() - entry_index
        ));
    }

    let mut line_src = block_range.start;
    let mut line_disp = map.display().start;
    let mut breaks = 0usize;
    for (i, line) in map.lines().iter().enumerate() {
        if line.source.start != line_src {
            return Err(format!(
                "line {i} starts at {:?}, not {line_src}",
                line.source
            ));
        }
        if line.display.start != line_disp {
            return Err(format!(
                "line {i} display starts at {:?}, not {line_disp}",
                line.display
            ));
        }
        if line.source.start >= line.source.end {
            return Err(format!("line {i} is empty"));
        }
        if line.content_source.start != line.source.start
            || line.content_source.end > line.source.end
        {
            return Err(format!(
                "line {i} content {:?} not nested",
                line.content_source
            ));
        }
        if line.content_display.start != line.display.start
            || line.content_display.end > line.display.end
        {
            return Err(format!(
                "line {i} content display {:?} not nested",
                line.content_display
            ));
        }
        let break_source = &source[line.content_source.end..line.source.end];
        match line.break_kind {
            LineBreak::Markdown => return Err("document break in strict display line".into()),
            LineBreak::None => {
                if i + 1 != map.lines().len() {
                    return Err(format!("line {i} has no break but is not last"));
                }
                if !break_source.is_empty() {
                    return Err(format!("last line {i} has break source {break_source:?}"));
                }
            }
            LineBreak::Lf => {
                if break_source != "\n" {
                    return Err(format!("line {i} LF break is {break_source:?}"));
                }
                breaks += 1;
            }
            LineBreak::CrLf => {
                if break_source != "\r\n" {
                    return Err(format!("line {i} CRLF break is {break_source:?}"));
                }
                breaks += 1;
            }
        }
        line_src = line.source.end;
        line_disp = line.display.end;
    }
    if line_src != block_range.end {
        return Err(format!(
            "lines stop at {line_src}, expected {block_range:?}"
        ));
    }
    if line_disp != map.display().end {
        return Err(format!("line display stops at {line_disp}"));
    }
    let tail = usize::from(
        map.entries()
            .last()
            .is_some_and(|entry| !matches!(entry.kind, DisplayKind::LineBreak)),
    );
    if map.lines().len() != breaks + tail {
        return Err(format!(
            "{} lines for {breaks} breaks and tail {tail}",
            map.lines().len()
        ));
    }
    for entry in map.entries() {
        if !matches!(entry.kind, DisplayKind::Widget { .. }) {
            continue;
        }
        for line in map.lines() {
            if entry.source.start < line.source.start && line.source.start < entry.source.end {
                return Err(format!(
                    "line boundary {:?} inside widget {:?}",
                    line.source, entry.source
                ));
            }
        }
    }

    let block = map.block();
    let mut offsets: Vec<usize> = source[block.clone()]
        .char_indices()
        .map(|(offset, _)| block.start + offset)
        .collect();
    offsets.push(block.end);
    for offset in offsets {
        let before = map.source_to_display(offset, Affinity::Before);
        let after = map.source_to_display(offset, Affinity::After);
        if before > after {
            return Err(format!("affinity inverts the forward map at {offset}"));
        }
        let entry = map.entry_at_source(offset).map(|i| &map.entries()[i]);
        let atomic_inside = entry.is_some_and(|entry| {
            matches!(
                entry.kind,
                DisplayKind::Widget { .. } | DisplayKind::Math { .. }
            ) && entry.source.start < offset
                && offset < entry.source.end
        });
        if atomic_inside {
            let entry = entry.expect("checked above");
            if matches!(entry.kind, DisplayKind::Widget { .. }) {
                if after != before + 1 {
                    return Err(format!("widget interior {offset} does not jump by one"));
                }
            } else if before != entry.display.start || after != entry.display.end {
                return Err(format!(
                    "math interior {offset} maps to [{before}, {after}], not the entry ends"
                ));
            }
            continue;
        }
        if before != after {
            return Err(format!("affinity changed a non-widget offset {offset}"));
        }
        let inv_before = map.display_to_source_with(before, Affinity::Before);
        let inv_after = map.display_to_source_with(before, Affinity::After);
        if !(inv_before <= offset && offset <= inv_after) {
            return Err(format!(
                "source {offset} outside its preimage [{inv_before}, {inv_after}]"
            ));
        }
        let visible = entry.is_some_and(|entry| !entry.display.is_empty());
        if visible && inv_before != offset && inv_after != offset {
            return Err(format!(
                "visible source {offset} does not round trip ([{inv_before}, {inv_after}])"
            ));
        }
    }

    for offset in map.display() {
        let inv_before = map.display_to_source_with(offset, Affinity::Before);
        let inv_after = map.display_to_source_with(offset, Affinity::After);
        if inv_before > inv_after {
            return Err(format!("preimages are inverted at display {offset}"));
        }
        let forward_before = map.source_to_display(inv_before, Affinity::Before);
        let forward_after = map.source_to_display(inv_after, Affinity::After);
        // Math is atomic and several units wide: an interior display offset
        // resolves to the entry's source ends, which map back to its display
        // ends.
        let math_interior = map.entries().iter().find(|entry| {
            entry.display.start < offset
                && offset < entry.display.end
                && matches!(entry.kind, DisplayKind::Math { .. })
        });
        if let Some(entry) = math_interior {
            if (inv_before, inv_after) != (entry.source.start, entry.source.end)
                || forward_before != entry.display.start
                || forward_after != entry.display.end
            {
                return Err(format!(
                    "math interior {offset} does not clamp to the entry ends: [{inv_before}, {inv_after}] -> [{forward_before}, {forward_after}]"
                ));
            }
            continue;
        }
        match mid_surrogate(source, &map, offset) {
            Some(pair_start) => {
                if forward_before != pair_start || forward_after != pair_start {
                    return Err(format!(
                        "surrogate clamp at {offset}: {forward_before}, {forward_after}"
                    ));
                }
            }
            None => {
                if forward_before != offset || forward_after != offset {
                    return Err(format!(
                        "display {offset} does not round trip: {forward_before}, {forward_after}"
                    ));
                }
            }
        }
    }

    Ok(stats)
}

/// Every hidden byte must be syntax according to the independent pulldown
/// text oracle.
fn hidden_mask_error(source: &str, mask: &[bool], pieces: &[DecorationPiece]) -> Option<String> {
    for piece in pieces {
        if !is_hidden(piece) {
            continue;
        }
        for byte in piece.range.clone() {
            if mask.get(byte).copied().unwrap_or(false) {
                let ch = source.get(byte..).and_then(|rest| rest.chars().next());
                return Some(format!(
                    "hidden piece {:?} covers byte {byte} ({ch:?}), which pulldown-cmark emits as visible text",
                    piece.range
                ));
            }
        }
    }
    None
}

/// The inverse of [`hidden_mask_error`], derived from the inline tree only:
/// a byte inside a node but outside its content and children is a delimiter,
/// so the no-caret decoration must hide it (an image atom is a widget).
fn inline_marker_error(parse: &InlineParse, pieces: &[DecorationPiece]) -> Option<String> {
    let covered = |byte: usize| {
        pieces.iter().any(|piece| {
            piece.range.contains(&byte)
                && matches!(
                    piece.kind,
                    PieceKind::Hidden { .. }
                        | PieceKind::HiddenBlock { .. }
                        | PieceKind::Widget { .. }
                )
        })
    };
    for node in &parse.nodes {
        let mut marker = vec![true; node.range.end - node.range.start];
        let mut clear = |range: &Range<usize>| {
            let start = range.start.max(node.range.start);
            let end = range.end.min(node.range.end);
            for byte in start..end {
                marker[byte - node.range.start] = false;
            }
        };
        for content in &node.content {
            clear(content);
        }
        for &child in &node.children {
            clear(&parse.nodes[child].range);
        }
        for (offset, is_marker) in marker.iter().enumerate() {
            if *is_marker && !covered(node.range.start + offset) {
                return Some(format!(
                    "delimiter byte {} of node {:?} is not hidden",
                    node.range.start + offset,
                    node.range
                ));
            }
        }
    }
    None
}

/// An inline `Hidden` piece must be a subrange of the node whose marker it is.
fn hidden_marker_error(parse: &InlineParse, pieces: &[DecorationPiece]) -> Option<String> {
    for piece in pieces {
        let PieceKind::Hidden { marker_of } = &piece.kind else {
            continue;
        };
        let Some(node) = parse.nodes.get(*marker_of) else {
            return Some(format!(
                "hidden piece {:?} names missing marker node {marker_of}",
                piece.range
            ));
        };
        if piece.range.start < node.range.start || piece.range.end > node.range.end {
            return Some(format!(
                "hidden piece {:?} outside its marker node {marker_of} {:?}",
                piece.range, node.range
            ));
        }
    }
    None
}

/// Lines of a block with their absolute start offsets, including line breaks.
fn block_lines<'a>(source: &'a str, block_range: &Range<usize>) -> Vec<(usize, &'a str)> {
    let mut lines = Vec::new();
    let slice = &source[block_range.clone()];
    let mut local = 0;
    while local < slice.len() {
        let rest = &slice[local..];
        let len = rest.find('\n').map_or(rest.len(), |pos| pos + 1);
        lines.push((block_range.start + local, &rest[..len]));
        local += len;
    }
    lines
}

/// Independent oracle. Expand tab stops before parsing a prefix, tracking
/// which source byte ends each column. A tag can use part of a tab.
fn expanded_line(line: &str) -> (String, Vec<usize>) {
    let mut bytes = Vec::new();
    let mut source_offset = vec![0];
    for (i, b) in line.trim_end_matches(['\r', '\n']).bytes().enumerate() {
        if b == b'\t' {
            let end = bytes.len() + 4 - bytes.len() % 4;
            bytes.resize(end, b' ');
            source_offset.resize(end + 1, i + 1);
        } else {
            bytes.push(b);
            source_offset.push(i + 1);
        }
    }
    (String::from_utf8(bytes).unwrap(), source_offset)
}

/// Skip at most three expanded spaces before a possible block marker.
fn skip_upto_three_spaces(bytes: &[u8], mut pos: usize) -> usize {
    let mut count = 0;
    while count < 3 && bytes.get(pos) == Some(&b' ') {
        pos += 1;
        count += 1;
    }
    pos
}

/// Length in source bytes of a whitespace run.
fn count_indent(bytes: &[u8], mut pos: usize) -> usize {
    let start = pos;
    while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
        pos += 1;
    }
    pos - start
}

/// If a list marker starts at `pos`, the offset just past its trailing
/// spaces; a simple independent grammar (bullet, or 1-9 digits + `.`/`)`).
fn match_list_marker(text: &str, pos: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = pos;
    match bytes.get(i)? {
        b'-' | b'+' | b'*' => i += 1,
        b'0'..=b'9' => {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() && i - start < 9 {
                i += 1;
            }
            if i == start || i - start > 9 {
                return None;
            }
            match bytes.get(i)? {
                b'.' | b')' => i += 1,
                _ => return None,
            }
        }
        _ => return None,
    }
    // The marker must be followed by whitespace or the end of the line, and
    // 5+ spaces of padding leave all but one as content indentation.
    match bytes.get(i) {
        None | Some(b' ' | b'\t') => {}
        _ => return None,
    }
    let marker_end = i;
    let mut content_start = i;
    let mut spaces = 0usize;
    while spaces < 5 && matches!(bytes.get(content_start), Some(b' ' | b'\t')) {
        content_start += 1;
        spaces += 1;
    }
    if spaces == 0 || spaces > 4 {
        content_start = marker_end + 1;
    }
    Some(content_start.min(text.len()))
}

/// The block half of the inverse property: container prefixes and leaf markers
/// implied by the block model must be hidden in the no-caret decoration.
///
/// This re-derives the prefix grammar from CommonMark rather than reading the
/// decoration's claims. Compare the independently expanded markers to
/// their original UTF-8 byte ranges.
fn block_marker_error(
    source: &str,
    index: &BlockIndex,
    block_index: usize,
    pieces: &[DecorationPiece],
) -> Option<String> {
    let block = &index.blocks()[block_index];
    let block_range = index.block_byte_range(block_index)?;
    let containers = block.container_path();
    let lines = block_lines(source, &block_range);
    let mut hidden_mask = vec![false; block_range.end - block_range.start];
    for piece in pieces {
        if is_hidden(piece) {
            for byte in
                piece.range.start.max(block_range.start)..piece.range.end.min(block_range.end)
            {
                hidden_mask[byte - block_range.start] = true;
            }
        }
    }
    let is_hidden = |range: &Range<usize>| {
        range.start >= block_range.start
            && range.end <= block_range.end
            && range
                .clone()
                .all(|byte| hidden_mask[byte - block_range.start])
    };

    let mut content_starts = Vec::with_capacity(lines.len());
    let mut closing_marker = 0;
    for (line_start, line) in &lines {
        let (expanded, at) = expanded_line(line);
        let bytes = expanded.as_bytes();
        let mut pos = 0usize;
        for container in containers {
            match container.kind {
                ContainerKind::BlockQuote => {
                    let p = skip_upto_three_spaces(bytes, pos);
                    if bytes.get(p) != Some(&b'>') {
                        break;
                    }
                    let mut end = p + 1;
                    if matches!(bytes.get(end), Some(b' ' | b'\t')) {
                        end += 1;
                    }
                    let marker = (*line_start + at[p])..(*line_start + at[end]);
                    if !is_hidden(&marker) {
                        return Some(format!(
                            "quote marker {marker:?} {:?} is visible",
                            &source[marker.clone()]
                        ));
                    }
                    pos = end;
                }
                ContainerKind::List { .. } => {
                    let indent = count_indent(bytes, pos);
                    let width = usize::from(container.width);
                    if indent >= width {
                        pos += width;
                    } else if *line_start == block_range.start && indent <= 3 {
                        let Some(content_start) = match_list_marker(&expanded, pos + indent) else {
                            break;
                        };
                        let marker =
                            (*line_start + at[pos + indent])..(*line_start + at[content_start]);
                        if !is_hidden(&marker) {
                            return Some(format!(
                                "list marker {marker:?} {:?} is visible",
                                &source[marker.clone()]
                            ));
                        }
                        pos = content_start;
                    } else {
                        break;
                    }
                }
            }
        }
        closing_marker = at[skip_upto_three_spaces(bytes, pos)];
        content_starts.push(at[pos]);
    }

    let line_at = |i: usize| -> Option<(usize, &str, usize)> {
        lines
            .get(i)
            .zip(content_starts.get(i))
            .map(|((start, line), pos)| (*start, *line, *pos))
    };

    match block.leaf {
        BlockKind::AtxHeading(_) => {
            let Some((line_start, line, pos)) = line_at(0) else {
                return Some("ATX heading with no line".into());
            };
            let bytes = line.as_bytes();
            let body_start = pos + count_indent(bytes, pos);
            let mut run_end = body_start;
            while run_end < line.len() && bytes[run_end] == b'#' && run_end - body_start < 6 {
                run_end += 1;
            }
            if run_end == body_start {
                return Some(format!("ATX heading without a hash run: {line:?}"));
            }
            let mut end = run_end;
            while matches!(bytes.get(end), Some(b' ' | b'\t')) {
                end += 1;
            }
            let marker = (line_start + body_start)..(line_start + end);
            if !is_hidden(&marker) {
                return Some(format!(
                    "heading hash {marker:?} {:?} is visible",
                    &source[marker.clone()]
                ));
            }
        }
        BlockKind::SetextHeading(_) => {
            let Some((line_start, line, pos)) = line_at(lines.len().saturating_sub(1)) else {
                return Some("setext heading with no line".into());
            };
            let body_start = pos + count_indent(line.as_bytes(), pos);
            let marker = (line_start + body_start)..(line_start + line.len());
            if !is_hidden(&marker) {
                return Some(format!(
                    "setext underline {marker:?} {:?} is visible",
                    &source[marker.clone()]
                ));
            }
        }
        BlockKind::FencedCode => {
            let Some((line_start, line, pos)) = line_at(0) else {
                return Some("fenced code with no line".into());
            };
            let body_start = pos + count_indent(line.as_bytes(), pos);
            let Some(ch) = line[body_start..]
                .bytes()
                .next()
                .filter(|byte| matches!(byte, b'`' | b'~'))
            else {
                return Some(format!("fenced code without a fence: {line:?}"));
            };
            let open_run = line[body_start..].bytes().take_while(|&b| b == ch).count();
            if open_run < 3 {
                return Some(format!("short fence run in {line:?}"));
            }
            let marker = (line_start + body_start)..(line_start + line.len());
            if !is_hidden(&marker) {
                return Some(format!(
                    "fence opening {marker:?} {:?} is visible",
                    &source[marker.clone()]
                ));
            }
            if lines.len() > 1 {
                let Some((line_start, line, _)) = line_at(lines.len() - 1) else {
                    return Some("fenced code with no last line".into());
                };
                let p = closing_marker;
                let run = line[p..].bytes().take_while(|&b| b == ch).count();
                let rest = &line[p + run..];
                if run >= open_run && rest.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) {
                    let marker = (line_start + p)..(line_start + line.len());
                    if !is_hidden(&marker) {
                        return Some(format!(
                            "fence closing {marker:?} {:?} is visible",
                            &source[marker.clone()]
                        ));
                    }
                }
            }
        }
        BlockKind::ThematicBreak => {
            let Some((line_start, line, pos)) = line_at(0) else {
                return Some("thematic break with no line".into());
            };
            let body_start = pos + count_indent(line.as_bytes(), pos);
            let marker = (line_start + body_start)..(line_start + line.len());
            if !is_hidden(&marker) {
                return Some(format!(
                    "thematic break {marker:?} {:?} is visible",
                    &source[marker.clone()]
                ));
            }
        }
        BlockKind::Table => {
            let Some((line_start, line, pos)) = line_at(1) else {
                return Some("table with no delimiter row".into());
            };
            let body_start = pos + count_indent(line.as_bytes(), pos);
            let marker = (line_start + body_start)..(line_start + line.len());
            if !is_hidden(&marker) {
                return Some(format!(
                    "table delimiter row {marker:?} {:?} is visible",
                    &source[marker.clone()]
                ));
            }
        }
        _ => {}
    }
    None
}

/// With a caret inside a construct none of its markers stay hidden, and no
/// block marker on the caret's line stays hidden. Definitions never reveal.
fn reveal_error(
    index: &BlockIndex,
    parse: &InlineParse,
    pieces: &[DecorationPiece],
    caret: usize,
) -> Option<String> {
    let buffer = index.text_buffer();
    let caret_line = buffer.char_to_line(buffer.byte_to_char(caret));
    for piece in pieces {
        match &piece.kind {
            PieceKind::Hidden { marker_of } => {
                let Some(node) = parse.nodes.get(*marker_of) else {
                    return Some(format!(
                        "hidden piece {:?} names missing marker node {marker_of}",
                        piece.range
                    ));
                };
                if node.range.start <= caret && caret <= node.range.end {
                    return Some(format!(
                        "marker node {marker_of} {:?} stayed hidden with the caret at {caret}",
                        node.range
                    ));
                }
            }
            PieceKind::HiddenBlock { role } if *role != BlockMarkerRole::Definition => {
                let line = buffer.char_to_line(buffer.byte_to_char(piece.range.start));
                if line == caret_line {
                    return Some(format!(
                        "block marker {role:?} {:?} stayed hidden on the caret line {caret_line}",
                        piece.range
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

/// No non-hidden piece may cover a reference-definition span.
fn definition_error(
    index: &BlockIndex,
    block_range: &Range<usize>,
    pieces: &[DecorationPiece],
) -> Option<String> {
    for span in index.definitions().spans() {
        if span.end <= block_range.start || span.start >= block_range.end {
            continue;
        }
        let overlap = span.start.max(block_range.start)..span.end.min(block_range.end);
        for piece in pieces {
            if is_hidden(piece) {
                continue;
            }
            if piece.range.start < overlap.end && overlap.start < piece.range.end {
                return Some(format!(
                    "non-hidden piece {:?} {:?} covers definition span {span:?}",
                    piece.range, piece.kind
                ));
            }
        }
    }
    None
}

/// Check one example. Returns its stats, or the collected violations.
fn check_example(ex: &SpecExample) -> Result<Stats, Vec<String>> {
    let source = ex.markdown.as_str();
    let index = BlockIndex::new(source);
    let mask = document_text_mask(source);
    let mut stats = Stats {
        examples: 1,
        definition_spans: index.definitions().spans().len(),
        ..Stats::default()
    };
    let mut failures: Vec<String> = Vec::new();
    macro_rules! fail {
        ($($arg:tt)*) => {{
            if failures.len() < MAX_FAILURES_PER_EXAMPLE {
                failures.push(format!(
                    "{} example {} ({}): {}",
                    ex.corpus,
                    ex.number,
                    ex.section,
                    format_args!($($arg)*)
                ));
            }
        }};
    }

    if let Some(err) = block_coverage_error(&index, source) {
        fail!("document: {err}");
    }

    for block_index in 0..index.blocks().len() {
        let Some(block_range) = index.block_byte_range(block_index) else {
            fail!("block {block_index} has no byte range");
            continue;
        };
        let parse = parse_inline_tree(&index, block_index);
        stats.blocks += 1;
        stats.inline_nodes += parse.nodes.len();
        for caret in carets(source, &block_range, &parse) {
            let reveal = caret.map_or(Reveal::NONE, Reveal::caret);
            let pieces = decorate_block(&index, block_index, reveal);
            stats.caret_runs += 1;
            if let Some(err) = tiling_error(source, &block_range, &pieces) {
                fail!("block {block_index} caret {caret:?}: {err}");
                continue;
            }
            match check_display_map(source, &block_range, &pieces) {
                Ok(display) => stats.display.add(display),
                Err(err) => {
                    fail!("block {block_index} caret {caret:?}: display: {err}");
                    continue;
                }
            }
            match caret {
                None => {
                    stats.pieces += pieces.len();
                    for piece in &pieces {
                        match piece.kind {
                            PieceKind::Text { .. } => stats.text_pieces += 1,
                            PieceKind::MarkdownBreak { .. } => {
                                fail!("document break in strict decoration")
                            }
                            PieceKind::Hidden { .. } => {
                                stats.hidden_pieces += 1;
                                stats.hidden_inline_bytes += piece.range.len();
                            }
                            PieceKind::HiddenBlock { .. } => {
                                stats.hidden_block_pieces += 1;
                                stats.hidden_block_bytes += piece.range.len();
                            }
                            PieceKind::Widget { .. } => stats.widgets += 1,
                        }
                    }
                    if let Some(err) = hidden_mask_error(source, &mask, &pieces) {
                        fail!("block {block_index}: {err}");
                    }
                    if let Some(err) = inline_marker_error(&parse, &pieces) {
                        fail!("block {block_index}: {err}");
                    }
                    if let Some(err) = hidden_marker_error(&parse, &pieces) {
                        fail!("block {block_index}: {err}");
                    }
                    if let Some(err) = block_marker_error(source, &index, block_index, &pieces) {
                        fail!("block {block_index}: {err}");
                    }
                }
                Some(caret) => {
                    if let Some(err) = reveal_error(&index, &parse, &pieces, caret) {
                        fail!("block {block_index} caret {caret}: {err}");
                    }
                }
            }
            if let Some(err) = definition_error(&index, &block_range, &pieces) {
                fail!("block {block_index} caret {caret:?}: {err}");
            }
        }
    }

    if failures.is_empty() {
        Ok(stats)
    } else {
        Err(failures)
    }
}

#[test]
fn every_spec_example_decorates_without_panicking_or_losing_an_invariant() {
    let examples = load_examples();
    assert_eq!(
        examples.len(),
        652 + 670,
        "pinned corpora changed; update the conformance expectations deliberately"
    );

    let mut per_corpus: std::collections::BTreeMap<&str, Stats> = std::collections::BTreeMap::new();
    let mut failures: Vec<String> = Vec::new();
    for ex in &examples {
        match catch_unwind(AssertUnwindSafe(|| check_example(ex))) {
            Ok(Ok(stats)) => per_corpus.entry(ex.corpus).or_default().add(stats),
            Ok(Err(messages)) => failures.extend(messages),
            Err(_) => failures.push(format!(
                "{} example {} ({}): panicked",
                ex.corpus, ex.number, ex.section
            )),
        }
    }

    let mut total = Stats::default();
    for (corpus, stats) in &per_corpus {
        total.add(*stats);
        eprintln!("SPEC-CONFORMANCE {corpus} {stats}");
        eprintln!("SPEC-CONFORMANCE-DISPLAY {corpus} {}", stats.display);
    }
    eprintln!("SPEC-CONFORMANCE total {total}");
    eprintln!("SPEC-CONFORMANCE-DISPLAY total {}", total.display);

    assert!(
        failures.is_empty(),
        "{} spec invariant violations:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(total.blocks > 0, "no blocks parsed from the corpora");
    assert!(total.hidden_inline_bytes > 0, "no inline markers found");
    assert!(total.hidden_block_bytes > 0, "no block markers found");
    assert!(total.definition_spans > 0, "no reference definitions found");
    assert!(total.widgets > 0, "no image widgets found");
    assert!(total.display.maps > 0, "no display maps built");
    assert!(
        total.display.widget_entries > 0,
        "no widget entries in the display maps"
    );
    assert!(
        total.display.hidden_breaks > 0,
        "no hidden line breaks in the display maps"
    );
}

// ---------------------------------------------------------------------------
// Curated golden subset
// ---------------------------------------------------------------------------

/// The golden file, relative to the crate root.
const GOLDEN: &str = "tests/golden/spec_golden.jsonl";

/// Curated examples across block and inline features of both corpora, plus
/// the just-fixed shapes.
///
/// Block features: tabs, thematic breaks, ATX/setext headings, indented and
/// fenced code, HTML blocks, definitions, quotes, list items, nested lists,
/// tables. Inline features: escapes, entities, code spans, emphasis, links,
/// images, autolinks, raw HTML, hard/soft breaks, strikethrough. Every spec
/// section of both corpora appears at least once.
const GOLDEN_SELECTION: &[(&str, usize)] = &[
    // CommonMark: block structure.
    ("commonmark-0.31.2", 1),   // tabs
    ("commonmark-0.31.2", 42),  // precedence
    ("commonmark-0.31.2", 43),  // thematic breaks
    ("commonmark-0.31.2", 62),  // ATX headings
    ("commonmark-0.31.2", 71),  // ATX closing hashes
    ("commonmark-0.31.2", 80),  // setext headings
    ("commonmark-0.31.2", 91),  // setext vs code span / raw HTML
    ("commonmark-0.31.2", 93),  // setext underline as lazy continuation (fixed)
    ("commonmark-0.31.2", 107), // indented code
    ("commonmark-0.31.2", 128), // fenced code in a quote
    ("commonmark-0.31.2", 148), // HTML block
    ("commonmark-0.31.2", 192), // link reference definition
    ("commonmark-0.31.2", 193), // multiline definition
    ("commonmark-0.31.2", 214), // definition in a heading/quote document
    ("commonmark-0.31.2", 219), // paragraphs
    ("commonmark-0.31.2", 227), // blank lines
    ("commonmark-0.31.2", 228), // block quote
    ("commonmark-0.31.2", 253), // list item with code and quote
    ("commonmark-0.31.2", 264), // list item nested blocks
    ("commonmark-0.31.2", 294), // nested lists
    ("commonmark-0.31.2", 312), // deep marker as text (fixed)
    ("commonmark-0.31.2", 313), // deep marker after blank as code (fixed)
    ("commonmark-0.31.2", 317), // definition inside a list
    // CommonMark: inline structure.
    ("commonmark-0.31.2", 14),  // backslash escapes
    ("commonmark-0.31.2", 25),  // entities
    ("commonmark-0.31.2", 327), // inlines
    ("commonmark-0.31.2", 329), // code spans
    ("commonmark-0.31.2", 350), // emphasis
    ("commonmark-0.31.2", 394), // emphasis around a link
    ("commonmark-0.31.2", 482), // links
    ("commonmark-0.31.2", 517), // image inside a link
    ("commonmark-0.31.2", 572), // images
    ("commonmark-0.31.2", 594), // autolinks
    ("commonmark-0.31.2", 604), // email autolink
    ("commonmark-0.31.2", 613), // raw HTML inline
    ("commonmark-0.31.2", 638), // hard break inside emphasis
    ("commonmark-0.31.2", 648), // soft break
    ("commonmark-0.31.2", 650), // textual content
    // GFM: block extensions and representative blocks.
    ("gfm-0.29.0.gfm.13", 1),   // tabs
    ("gfm-0.29.0.gfm.13", 12),  // precedence
    ("gfm-0.29.0.gfm.13", 13),  // thematic breaks
    ("gfm-0.29.0.gfm.13", 32),  // ATX headings
    ("gfm-0.29.0.gfm.13", 50),  // setext headings
    ("gfm-0.29.0.gfm.13", 63),  // setext underline as lazy continuation (fixed)
    ("gfm-0.29.0.gfm.13", 77),  // indented code
    ("gfm-0.29.0.gfm.13", 89),  // fenced code
    ("gfm-0.29.0.gfm.13", 118), // HTML blocks
    ("gfm-0.29.0.gfm.13", 161), // link reference definitions
    ("gfm-0.29.0.gfm.13", 189), // paragraphs
    ("gfm-0.29.0.gfm.13", 197), // blank lines
    ("gfm-0.29.0.gfm.13", 198), // table
    ("gfm-0.29.0.gfm.13", 200), // table with escaped pipes and code
    ("gfm-0.29.0.gfm.13", 205), // table with no body
    ("gfm-0.29.0.gfm.13", 206), // block quote
    ("gfm-0.29.0.gfm.13", 231), // list items
    ("gfm-0.29.0.gfm.13", 292), // deep marker as text (fixed)
    ("gfm-0.29.0.gfm.13", 293), // deep marker after blank as code (fixed)
    ("gfm-0.29.0.gfm.13", 307), // inlines
    // GFM: inline extensions and representative inlines.
    ("gfm-0.29.0.gfm.13", 308), // backslash escapes
    ("gfm-0.29.0.gfm.13", 321), // entities
    ("gfm-0.29.0.gfm.13", 338), // code spans
    ("gfm-0.29.0.gfm.13", 360), // emphasis
    ("gfm-0.29.0.gfm.13", 491), // strikethrough
    ("gfm-0.29.0.gfm.13", 492), // strikethrough across paragraphs
    ("gfm-0.29.0.gfm.13", 493), // links
    ("gfm-0.29.0.gfm.13", 580), // images
    ("gfm-0.29.0.gfm.13", 602), // autolinks
    ("gfm-0.29.0.gfm.13", 621), // www autolink extension
    ("gfm-0.29.0.gfm.13", 624), // autolink with parentheses
    ("gfm-0.29.0.gfm.13", 629), // email autolink extension
    ("gfm-0.29.0.gfm.13", 632), // raw HTML
    ("gfm-0.29.0.gfm.13", 652), // disallowed raw HTML
    ("gfm-0.29.0.gfm.13", 653), // hard line breaks
    ("gfm-0.29.0.gfm.13", 668), // soft line breaks
    ("gfm-0.29.0.gfm.13", 670), // textual content
];

/// Documents outside the corpora, pinning roles the corpora never exercise:
/// the GFM spec JSON contains no task-list examples.
const SYNTHETIC_GOLDEN: &[(&str, &str)] = &[
    ("task-list", "- [ ] todo\n- [x] done\n- [X] also done\n"),
    (
        "task-list-in-quote",
        "> - [ ] quoted task\n>   continuation\n",
    ),
];

fn golden_cases() -> Vec<(&'static str, usize)> {
    let mut cases: Vec<(&'static str, usize)> = GOLDEN_SELECTION.to_vec();
    cases.extend((0..SYNTHETIC_GOLDEN.len()).map(|i| ("synthetic", i)));
    cases
}

fn golden_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(GOLDEN)
}

fn find_example<'a>(examples: &'a [SpecExample], corpus: &str, number: usize) -> &'a SpecExample {
    examples
        .iter()
        .find(|ex| ex.corpus == corpus && ex.number == number)
        .unwrap_or_else(|| panic!("no {corpus} example {number}"))
}

/// Section name and markdown of one golden case.
fn golden_case(examples: &[SpecExample], corpus: &str, number: usize) -> (String, String) {
    if corpus == "synthetic" {
        let (name, markdown) = SYNTHETIC_GOLDEN[number];
        (name.to_string(), markdown.to_string())
    } else {
        let ex = find_example(examples, corpus, number);
        (ex.section.clone(), ex.markdown.clone())
    }
}

/// Stable name of a block-marker role in the golden file.
fn role_name(role: BlockMarkerRole) -> &'static str {
    match role {
        BlockMarkerRole::HeadingHash => "heading_hash",
        BlockMarkerRole::SetextUnderline => "setext_underline",
        BlockMarkerRole::QuoteMarker => "quote_marker",
        BlockMarkerRole::ListMarker => "list_marker",
        BlockMarkerRole::TaskBox { checked: true } => "task_box_checked",
        BlockMarkerRole::TaskBox { checked: false } => "task_box_unchecked",
        BlockMarkerRole::TableDelimiter => "table_delimiter",
        BlockMarkerRole::CodeFence => "code_fence",
        BlockMarkerRole::Definition => "definition",
        BlockMarkerRole::Callout(_) => panic!("strict decoration projected a callout"),
        BlockMarkerRole::ThematicBreak => "thematic_break",
    }
}

/// One decoration piece as JSON:
///
/// - `{"kind":"text","range":[s,e],"styles":bits}` - `bits` is the
///   [`kern_core::StyleSet`] mask (1 emphasis, 2 strong, 4 strikethrough,
///   8 code, 16 link, 32 autolink, 64 marker);
/// - `{"kind":"hidden","range":[s,e],"marker_of":node}`;
/// - `{"kind":"hidden_block","range":[s,e],"role":name}`;
/// - `{"kind":"widget","range":[s,e],"node":n,"destination":..,"title":..,"alt":..}`.
fn encode_piece(piece: &DecorationPiece) -> Value {
    let range = json!([piece.range.start, piece.range.end]);
    match &piece.kind {
        PieceKind::MarkdownBreak { .. } => panic!("document break in strict corpus"),
        PieceKind::Text { styles } => {
            json!({"kind": "text", "range": range, "styles": styles.bits()})
        }
        PieceKind::Hidden { marker_of } => {
            json!({"kind": "hidden", "range": range, "marker_of": marker_of})
        }
        PieceKind::HiddenBlock { role } => {
            json!({"kind": "hidden_block", "range": range, "role": role_name(*role)})
        }
        PieceKind::Widget { node, widget } => match widget.as_ref() {
            WidgetKind::Image {
                destination,
                title,
                alt,
            } => json!({
                "kind": "widget",
                "range": range,
                "node": node,
                "destination": destination,
                "title": title,
                "alt": alt,
            }),
            WidgetKind::Mermaid { diagram } => json!({
                "kind": "widget",
                "range": range,
                "node": node,
                "mermaid": {
                    "direction": format!("{:?}", diagram.direction),
                    "nodes": diagram.nodes.iter().map(|n| json!({
                        "id": n.id, "label": n.label, "shape": format!("{:?}", n.shape),
                    })).collect::<Vec<_>>(),
                    "edges": diagram.edges.iter().map(|e| json!({
                        "from": e.from, "to": e.to, "label": e.label,
                        "style": format!("{:?}", e.style), "arrow": e.arrow,
                    })).collect::<Vec<_>>(),
                },
            }),
        },
    }
}

/// The no-caret decoration of every block as a JSON array.
fn encode_document(markdown: &str) -> Value {
    let index = BlockIndex::new(markdown);
    let blocks: Vec<Value> = (0..index.blocks().len())
        .map(|block_index| {
            let range = index.block_byte_range(block_index).expect("block in range");
            let pieces = decorate_block(&index, block_index, Reveal::NONE);
            json!({
                "range": [range.start, range.end],
                "pieces": pieces.iter().map(encode_piece).collect::<Vec<_>>(),
            })
        })
        .collect();
    Value::Array(blocks)
}

/// Regenerate the golden file from the current decoration output.
///
/// Ignored so an ordinary `cargo test` never rewrites checked-in fixtures,
/// and gated on an explicit environment variable because a stale golden is
/// only useful if it is updated on purpose.
#[test]
#[ignore = "regenerates tests/golden/spec_golden.jsonl; run on purpose"]
fn regenerate_spec_golden() {
    assert_eq!(
        std::env::var("KERN_REGENERATE_GOLDEN").as_deref(),
        Ok("1"),
        "refusing to rewrite {GOLDEN}: set KERN_REGENERATE_GOLDEN=1"
    );
    let examples = load_examples();
    let mut out = String::new();
    out.push_str("# Golden decoration subset for the pinned CommonMark/GFM spec corpora.\n");
    out.push_str(
        "# Regenerate: cd windows && KERN_REGENERATE_GOLDEN=1 cargo test -p kern-core --test spec_conformance -- --ignored regenerate_spec_golden\n",
    );
    out.push_str(
        "# `range` is [start,end) UTF-8 bytes into `markdown`; see tests/spec_conformance.rs for the piece schema.\n",
    );
    for (corpus, number) in golden_cases() {
        let (section, markdown) = golden_case(&examples, corpus, number);
        let entry = json!({
            "corpus": corpus,
            "example": number,
            "section": section,
            "markdown": markdown,
            "blocks": encode_document(&markdown),
        });
        out.push_str(&serde_json::to_string(&entry).expect("serialize golden entry"));
        out.push('\n');
    }
    let path = golden_path();
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, out).expect("write temporary golden file");
    std::fs::rename(&tmp, &path).expect("replace golden file");
}

/// Compare one encoded block, reporting the first differing piece.
fn compare_block(
    corpus: &str,
    example: usize,
    block: usize,
    expected: &Value,
    actual: &Value,
) -> Result<(), String> {
    if expected["range"] != actual["range"] {
        return Err(format!(
            "{corpus} example {example} block {block}: block range {} != {}",
            expected["range"], actual["range"]
        ));
    }
    let expected_pieces = expected["pieces"].as_array().expect("pieces array");
    let actual_pieces = actual["pieces"].as_array().expect("pieces array");
    if expected_pieces.len() != actual_pieces.len() {
        return Err(format!(
            "{corpus} example {example} block {block}: {} pieces != {}",
            expected_pieces.len(),
            actual_pieces.len()
        ));
    }
    for (i, (expected, actual)) in expected_pieces.iter().zip(actual_pieces).enumerate() {
        if expected != actual {
            return Err(format!(
                "{corpus} example {example} block {block} piece {i}: expected {expected}, got {actual}"
            ));
        }
    }
    Ok(())
}

#[test]
fn curated_golden_subset_matches_exact_decoration() {
    let examples = load_examples();
    let path = golden_path();
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "read {}: {err} (regenerate with `KERN_REGENERATE_GOLDEN=1 cargo test -p kern-core --test spec_conformance -- --ignored regenerate_spec_golden`)",
            path.display()
        )
    });
    let mut seen: BTreeSet<(String, usize)> = BTreeSet::new();
    for (line_number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let entry: Value = serde_json::from_str(line).unwrap_or_else(|err| {
            panic!(
                "{}:{}: invalid JSON: {err}",
                path.display(),
                line_number + 1
            )
        });
        let corpus = entry["corpus"].as_str().expect("corpus");
        let number = entry["example"].as_u64().expect("example") as usize;
        assert!(
            seen.insert((corpus.to_string(), number)),
            "duplicate golden entry {corpus} example {number}"
        );
        let (section, markdown) = golden_case(&examples, corpus, number);
        assert_eq!(entry["section"].as_str().expect("section"), section);
        assert_eq!(
            entry["markdown"].as_str().expect("markdown"),
            markdown,
            "golden markdown is stale for {corpus} example {number}; regenerate"
        );
        let expected = entry["blocks"].as_array().expect("blocks array");
        let actual = encode_document(&markdown);
        let actual = actual.as_array().expect("blocks array");
        assert_eq!(
            expected.len(),
            actual.len(),
            "{corpus} example {number}: block count changed; regenerate"
        );
        for (block, (expected, actual)) in expected.iter().zip(actual).enumerate() {
            if let Err(err) = compare_block(corpus, number, block, expected, actual) {
                panic!("{err}; regenerate the golden file");
            }
        }
    }

    let expected: BTreeSet<(String, usize)> = golden_cases()
        .into_iter()
        .map(|(corpus, number)| (corpus.to_string(), number))
        .collect();
    assert_eq!(
        seen, expected,
        "golden file entries differ from GOLDEN_SELECTION + SYNTHETIC_GOLDEN; regenerate"
    );
    assert!(seen.len() >= 40, "golden subset shrank to {}", seen.len());
}
