//! Kern's task syntax is a presentation option. Strict parsing and decoration
//! stay independent of the editor and its source-preserving extensions.
use super::{
    atx_heading, container_prefix_claims, skip_spaces, task_box_range, BlockKind, BlockMarkerRole,
    DecorationPiece, PieceKind, Reveal, StyleSet,
};
use crate::Block;
use std::ops::Range;

/// The checkbox at the start of an editor paragraph or ATX heading. Includes
/// one separating space, as for GFM tasks. Callers must also check that a
/// parsed reference, code span or other inline construct does not own it.
pub fn document_task_prefix(content: &str, block: &Block) -> Option<(Range<usize>, bool)> {
    if !matches!(block.leaf, BlockKind::Paragraph | BlockKind::AtxHeading(_)) {
        return None;
    }
    let mut claims = Vec::new();
    let pos = container_prefix_claims(content, 0, block.container_path(), 0, &mut claims);
    let bytes = content.as_bytes();
    let mut pos = skip_spaces(bytes, pos, 3);
    if matches!(block.leaf, BlockKind::AtxHeading(_)) {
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

struct Task {
    marker: Range<usize>,
    end: usize,
    checked: bool,
}

/// Project task syntax over a block's already tiled, absolute decoration.
/// The active line keeps its editable source. Checked tasks style only the
/// rest of that source line, including all its soft-wrapped fragments.
pub fn apply_document_tasks(
    block: &Block,
    source: &str,
    start: usize,
    reveal: Reveal,
    pieces: &mut Vec<DecorationPiece>,
) {
    if !matches!(block.leaf, BlockKind::Paragraph | BlockKind::AtxHeading(_))
        || !source.contains('[')
    {
        return;
    }
    let mut tasks = Vec::new();
    let mut next = start;
    let mut entry = 0;
    for raw in source.split_inclusive('\n') {
        let base = next;
        next += raw.len();
        let line = raw.trim_end_matches(['\r', '\n']);
        let end = base + line.len();
        if reveal.caret.is_some_and(|at| (base..=end).contains(&at)) || !line.contains('[') {
            continue;
        }
        let Some((span, checked)) = document_task_prefix(line, block) else {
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
            tasks.push(Task {
                marker,
                end,
                checked,
            });
        }
    }
    if tasks.is_empty() {
        return;
    }

    // Sweep once, keeping widgets and inline syntax intact. Splicing in each
    // marker separately would become quadratic on a long standalone list.
    let mut out = Vec::with_capacity(pieces.len() + tasks.len() * 2);
    let mut remaining = tasks.as_slice();
    for mut piece in pieces.drain(..) {
        while piece.range.start < piece.range.end {
            let Some(task) = remaining.first() else { break };
            let pos = piece.range.start;
            if pos >= task.end {
                remaining = &remaining[1..];
            } else if piece.range.end <= task.marker.start {
                break;
            } else if pos < task.marker.start {
                out.push(DecorationPiece {
                    range: pos..task.marker.start,
                    kind: piece.kind.clone(),
                });
                piece.range.start = task.marker.start;
            } else if pos == task.marker.start {
                out.push(DecorationPiece {
                    range: task.marker.clone(),
                    kind: PieceKind::HiddenBlock {
                        role: BlockMarkerRole::TaskBox {
                            checked: task.checked,
                        },
                    },
                });
                piece.range.start = task.marker.end;
            } else if let PieceKind::Text { styles } = piece.kind {
                let stop = task.end.min(piece.range.end);
                let styles = if task.checked {
                    styles | StyleSet::STRIKETHROUGH
                } else {
                    styles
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
