//! Task boxes and callouts are native presentation options. Strict parsing and decoration
//! stay independent of the editor and its source-preserving extensions.
use super::{
    atx_heading, task_box_range, BlockKind, BlockMarkerRole, DecorationPiece, PieceKind, Reveal,
    StyleSet,
};
use crate::Block;
use std::ops::Range;

/// The checkbox at the start of an editor paragraph or ATX heading. Includes
/// one separating space, as for GFM tasks. Callers must also check that a
/// parsed reference, code span or other inline construct does not own it.
pub fn document_task_prefix(content: &str, block: &Block) -> Option<(Range<usize>, bool)> {
    if !matches!(
        block.semantic_leaf(),
        BlockKind::Paragraph | BlockKind::AtxHeading(_)
    ) {
        return None;
    }
    let pos = super::Prefix::content(content, block.container_path());
    let bytes = content.as_bytes();
    let mut pos = pos.marker(bytes)?.byte;
    if matches!(block.semantic_leaf(), BlockKind::AtxHeading(_)) {
        pos += atx_heading(content.get(pos..)?)? as usize;
        while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
            pos += 1;
        }
    }
    if content.get(pos..)?.starts_with("[]") {
        let end = match bytes.get(pos + 2) {
            None => pos + 2,
            Some(b' ' | b'\t') => pos + 3,
            _ => return None,
        };
        return Some((pos..end, false));
    }
    task_box_range(content, pos)
}

/// Kern callout types. The aliases and optional fold suffix match
/// KernCalloutKind and parseCalloutMarker in the macOS editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalloutKind {
    /// Note or info.
    Note,
    /// Tip or hint.
    Tip,
    /// Success, done or check.
    Success,
    /// Warning, warn or attention.
    Warning,
    /// Caution, danger or error.
    Caution,
    /// Important.
    Important,
}

fn callout(line: &str, block: &Block) -> Option<(Range<usize>, CalloutKind)> {
    if block.semantic_leaf() != BlockKind::Paragraph || block.container_path().is_empty() {
        return None;
    }
    let mut pos = super::Prefix::default();
    for level in block.container_path() {
        if level.kind != crate::ContainerKind::BlockQuote {
            return None;
        }
        pos = pos.quote(line.as_bytes())?.1;
    }
    let body = line[pos.byte..].trim_start_matches([' ', '\t']);
    let label = body.strip_prefix("[!")?;
    let end = label.find(']')?;
    let name = label[..end].trim();
    if name.len() > 9 {
        return None;
    }
    let kind = match name.to_ascii_lowercase().as_str() {
        "note" | "info" => CalloutKind::Note,
        "tip" | "hint" => CalloutKind::Tip,
        "success" | "done" | "check" => CalloutKind::Success,
        "warning" | "warn" | "attention" => CalloutKind::Warning,
        "caution" | "danger" | "error" => CalloutKind::Caution,
        "important" => CalloutKind::Important,
        _ => return None,
    };
    let rest = &label[end + 1..];
    let title = rest
        .strip_prefix(['+', '-'])
        .unwrap_or(rest)
        .trim_start_matches([' ', '\t']);
    let start = line.len() - body.len();
    Some((start..line.len() - title.len(), kind))
}

struct Prefix {
    marker: Range<usize>,
    end: usize,
    role: BlockMarkerRole,
}

/// A display formula is an attachment only when both delimiters are on
/// lines of their own. Inline `$$x$$` and partially revealed or split
/// expressions retain the normal inline treatment.
fn equation_panel(source: &str, range: Range<usize>) -> bool {
    let body = &source[range.clone()];
    let Some((before, remaining)) = body.split_once('\n') else {
        return false;
    };
    if !before.trim().is_empty()
        || !remaining
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .trim()
            .is_empty()
    {
        return false;
    }
    source[..range.start]
        .rsplit('\n')
        .next()
        .is_some_and(|s| s.trim() == "$$")
        && source[range.end..]
            .split('\n')
            .next()
            .is_some_and(|s| s.trim() == "$$")
}

/// Project math attachments, tasks, callouts and Markdown line breaks.
pub fn apply_document_extensions(
    index: &crate::BlockIndex,
    position: usize,
    source: &str,
    start: usize,
    definitions: &crate::DefinitionMap,
    reveal: Reveal,
    pieces: &mut Vec<DecorationPiece>,
) {
    // Hard breaks can include both the last bytes of a checked task
    // and its newline. Keep the separator intact across the style change.
    super::breaks::apply(index, position, source, start, reveal, pieces);
    apply_paragraph_styles(index, position, source, start, definitions, reveal, pieces);
}

/// A checked task can span many layout pages on a single physical line.
/// Find the real prefix once per fragment, including the inline ownership
/// check (e.g. `[x]` as a link).
fn apply_paragraph_styles(
    index: &crate::BlockIndex,
    position: usize,
    source: &str,
    start: usize,
    definitions: &crate::DefinitionMap,
    mut reveal: Reveal,
    pieces: &mut Vec<DecorationPiece>,
) {
    let block = &index.blocks()[position];
    if !matches!(
        block.semantic_leaf(),
        BlockKind::AtxHeading(_) | BlockKind::Paragraph
    ) {
        return;
    }
    if pieces.len() >= 3 && source.contains("$$") {
        for piece in &mut *pieces {
            if let PieceKind::Text { styles } = &mut piece.kind {
                if styles.contains(StyleSet::MATH_BLOCK)
                    && equation_panel(source, piece.range.start - start..piece.range.end - start)
                {
                    *styles = styles.union(StyleSet::MATH_PANEL);
                }
            }
        }
    }
    if !index.options().tasks_enabled(block) {
        // CommonMark decoration may already have hidden an ordered task.
        // Expose its precise source range without reinterpreting the rest
        // of the paragraph or disturbing any inline links.
        for piece in pieces {
            if matches!(
                piece.kind,
                PieceKind::HiddenBlock {
                    role: BlockMarkerRole::TaskBox { .. }
                }
            ) {
                piece.kind = PieceKind::Text {
                    styles: StyleSet::default(),
                };
            }
        }
        return;
    }
    let mut prefixes = Vec::new();
    if block.shared_syntax() {
        let buffer = index.text_buffer();
        let line_at = |at| buffer.char_to_line(buffer.byte_to_char(at));
        let caret_line = reveal.caret.map(line_at);
        let end = start + source.len();
        if !block.starts_line() {
            let number = line_at(start);
            if caret_line != Some(number) {
                let first = buffer
                    .line_to_char(number)
                    .expect("line containing page start");
                let owner = index
                    .blocks()
                    .partition_point(|b| b.range.start <= first)
                    .saturating_sub(1);
                let head = &index.blocks()[owner];
                let text = buffer.slice(head.range.clone());
                if text.contains('[') {
                    let mut cache = crate::InlineCache::with_capacity(1);
                    let earlier = super::decorate_block_with_definitions(
                        &mut cache,
                        index,
                        owner,
                        Reveal::NONE,
                        definitions,
                        definitions.spans(),
                    );
                    find_prefixes(
                        &mut prefixes,
                        head,
                        &text,
                        buffer.char_to_byte(head.range.start),
                        Reveal::NONE,
                        &earlier,
                    );
                    let limit = buffer.char_to_byte(head.range.end);
                    prefixes.retain(|prefix| prefix.end == limit);
                    if let Some(prefix) = prefixes.first_mut() {
                        prefix.end = start + source.find(['\r', '\n']).unwrap_or(source.len());
                    }
                }
            }
        }
        if reveal.caret.is_some_and(|at| at > end) && caret_line == Some(line_at(end)) {
            reveal = Reveal::caret(end);
        }
    }
    find_prefixes(&mut prefixes, block, source, start, reveal, pieces);
    if prefixes.is_empty() {
        return;
    }

    // Sweep once, keeping widgets and inline syntax intact. Splicing in each
    // marker separately would become quadratic on a long standalone list.
    let mut out = Vec::with_capacity(pieces.len() + prefixes.len() * 2);
    let mut remaining = prefixes.as_slice();
    for mut piece in pieces.drain(..) {
        while piece.range.start < piece.range.end {
            let Some(prefix) = remaining.first() else {
                break;
            };
            let pos = piece.range.start;
            if pos >= prefix.end {
                remaining = &remaining[1..];
            } else if piece.range.end <= prefix.marker.start {
                break;
            } else if pos < prefix.marker.start {
                out.push(DecorationPiece {
                    range: pos..prefix.marker.start,
                    kind: piece.kind.clone(),
                });
                piece.range.start = prefix.marker.start;
            } else if pos == prefix.marker.start {
                out.push(DecorationPiece {
                    range: prefix.marker.clone(),
                    kind: PieceKind::HiddenBlock { role: prefix.role },
                });
                piece.range.start = prefix.marker.end;
            } else if let PieceKind::Text { styles } = piece.kind {
                let stop = prefix.end.min(piece.range.end);
                let styles = match prefix.role {
                    BlockMarkerRole::TaskBox { checked: true } => styles | StyleSet::STRIKETHROUGH,
                    BlockMarkerRole::Callout(_) => styles | StyleSet::STRONG,
                    _ => styles,
                };
                out.push(DecorationPiece {
                    range: pos..stop,
                    kind: PieceKind::Text { styles },
                });
                piece.range.start = stop;
            } else {
                break;
            }
        }
        if !piece.range.is_empty() {
            out.push(piece);
        }
    }
    *pieces = out;
}

fn find_prefixes(
    prefixes: &mut Vec<Prefix>,
    block: &Block,
    source: &str,
    start: usize,
    reveal: Reveal,
    pieces: &[DecorationPiece],
) {
    if !matches!(
        block.semantic_leaf(),
        BlockKind::Paragraph | BlockKind::AtxHeading(_)
    ) || !source.contains('[')
    {
        return;
    }

    let mut next = start;
    let mut entry = 0;
    for raw in source.split_inclusive('\n') {
        let base = next;
        next += raw.len();
        let line = raw.trim_end_matches(['\r', '\n']);
        let end = base + line.len();
        if (base == start && !block.starts_line())
            || reveal.caret.is_some_and(|at| (base..=end).contains(&at))
            || !line.contains('[')
        {
            continue;
        }
        let (span, role) = if let Some((span, checked)) = document_task_prefix(line, block) {
            (span, BlockMarkerRole::TaskBox { checked })
        } else if let Some((span, kind)) = (base == start && block.starts_block())
            .then(|| callout(line, block))
            .flatten()
        {
            (span, BlockMarkerRole::Callout(kind))
        } else {
            continue;
        };
        let marker = base + span.start..base + span.end;
        while entry < pieces.len() && pieces[entry].range.end <= marker.start {
            entry += 1;
        }
        let Some(owner) = pieces.get(entry) else {
            break;
        };
        let eligible = match owner.kind {
            PieceKind::Text { styles } => styles.is_empty(),
            PieceKind::HiddenBlock {
                role: BlockMarkerRole::TaskBox { .. },
            } => true,
            _ => false,
        };
        if eligible && owner.range.end >= marker.end {
            prefixes.push(Prefix { marker, end, role });
        }
    }
}
