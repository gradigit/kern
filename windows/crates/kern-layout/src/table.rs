//! Align simple tables by extending the advance of each real cell separator.
//! Widths, caret stops and hit testing all read the same aligned atoms. A
//! table that needs wrapping keeps the ordinary editable Markdown layout.
use kern_core::{DisplayKind, DisplayMap, StyleSet};

use crate::layout::{display_line_atoms, Atom, AtomKind};
use crate::{ShapeStyle, TextMetrics};

/// A hidden separator still needs a hit target so a click can reveal
/// the Markdown. Revealing it restores the full text row.
pub(crate) fn divider_geometry(metrics: &impl TextMetrics) -> (f32, f32) {
    let height = metrics.line_height() * 0.35;
    (height, height * 0.8)
}

pub(crate) fn aligned_rows<M: TextMetrics>(
    map: &DisplayMap,
    metrics: &M,
    width: f32,
    visual_lines: usize,
) -> Option<Vec<Vec<Atom>>> {
    // Bound the extra shaping and retained atoms. Very large or wrapped
    // tables still get the normal line layout and syntax reveal.
    if !metrics.document_layout()
        || map.lines().len() != visual_lines
        || map.source().len() > 64 * 1024
        || map.lines().len() > 512
    {
        return None;
    }
    let mut rows = Vec::with_capacity(visual_lines);
    let mut widths: Vec<f32> = Vec::new();
    let mut separators = Vec::with_capacity(visual_lines);
    let mut max_tail = 0.0_f32;
    let start = map.block().start;
    for line in map.lines() {
        let atoms = display_line_atoms(map, map.source(), line, metrics, ShapeStyle::REGULAR);
        let mut pipes = Vec::new();
        let mut cell = 0.0;
        for (idx, atom) in atoms.iter().enumerate() {
            if matches!(atom.kind, AtomKind::Tab | AtomKind::Widget) {
                return None;
            }
            cell += atom.advance;
            if atom.kind != AtomKind::Text
                || &map.source()[atom.source.start - start..atom.source.end - start] != "|"
            {
                continue;
            }
            // Decoration distinguishes actual separators from escaped
            // pipes, code spans and literal text.
            let entry = &map.entries()[map.entry_at_source(atom.source.start)?];
            if !matches!(entry.kind, DisplayKind::Text { styles } if styles.contains(StyleSet::MARKER))
            {
                continue;
            }
            let column = pipes.len();
            if column == widths.len() {
                if !rows.is_empty() || column >= 64 {
                    return None;
                }
                widths.push(0.0);
            }
            widths[column] = widths[column].max(cell);
            pipes.push((idx, cell));
            cell = 0.0;
        }
        if pipes.len() != widths.len() && !line.content_display.is_empty() {
            return None;
        }
        max_tail = max_tail.max(cell);
        separators.push(pipes);
        rows.push(atoms);
    }
    let natural = widths.iter().sum::<f32>() + max_tail;
    if widths.is_empty() || natural > width {
        return None;
    }
    // Use only spare space. Even a table without spaces around its pipes
    // needs a little separation between adjacent values when room permits.
    let padding = (metrics.line_height() * 0.5).min((width - natural) / widths.len() as f32);
    for (atoms, pipes) in rows.iter_mut().zip(separators) {
        for ((idx, actual), &target) in pipes.into_iter().zip(&widths) {
            atoms[idx].advance += target - actual + padding;
        }
    }
    Some(rows)
}
