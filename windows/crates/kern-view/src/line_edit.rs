//! Markdown source-line edits. Derive container markers from the parser,
//! independently of wrapping and whether the caret currently reveals them.
use std::ops::Range;

use kern_core::{decoration::container_markers, Block, BlockKind, BlockMarkerRole, TextBuffer};

use crate::{Caret, Selection};

/// Absolute source offset of the last live checkbox preceding a caret.
/// Resolving from the map excludes lookalikes inside code or link labels.
pub(super) fn previous_task(document: &kern_layout::BlockMap<'_>, caret: usize) -> Option<usize> {
    let base = document.block().start;
    let entries = document.entries();
    let end = entries.partition_point(|e| base + e.source.end <= caret);
    let task = entries[..end]
        .iter()
        .rev()
        .find(|e| matches!(e.kind.block_marker(), Some(BlockMarkerRole::TaskBox { .. })))?;
    Some(base + task.source.start)
}

/// A newline inside an explicit quote or list, or removal of an empty marker.
pub(crate) fn continuation(
    index: &kern_core::BlockIndex,
    block: &Block,
    caret: usize,
    document: Option<kern_layout::BlockMap<'_>>,
) -> Option<(Range<usize>, String)> {
    use BlockMarkerRole::{ListMarker, QuoteMarker, TaskBox};
    if (block.container_path().is_empty()
        && (document.is_none() || block.leaf != BlockKind::Paragraph))
        || matches!(
            block.leaf,
            BlockKind::FencedCode | BlockKind::IndentedCode | BlockKind::ThematicBreak
        )
    {
        return None;
    }
    let buffer = index.text_buffer();
    let current = buffer.char_to_line(buffer.byte_to_char(caret));
    let mut line_no = current;
    // Shift+Enter keeps the paragraph inside its original list item.
    // A continuation only carries the container padding. Derive the
    // next bullet, number and box from the explicit item on its first line.
    if let Some(map) = document
        .as_ref()
        .filter(|_| block.semantic_leaf() == BlockKind::Paragraph)
    {
        let first_line = buffer.char_to_line(block.range.start);
        if current > first_line {
            if block
                .container_path()
                .iter()
                .any(|c| matches!(c.kind, kern_core::ContainerKind::List { .. }))
            {
                line_no = first_line;
            } else if let Some(task) = previous_task(map, caret) {
                line_no = buffer.char_to_line(buffer.byte_to_char(task));
            }
        }
    }
    let first = buffer.line_to_char(line_no)?;
    if block.container_path().is_empty()
        && !(first..first + 4).any(|i| buffer.char_at(i) == Some('['))
    {
        return None;
    }
    let start = buffer.char_to_byte(first);
    let line = buffer.line(line_no)?;
    let mut markers = container_markers(&line, block.container_path());
    if !index.options().tasks_enabled(block) {
        markers.retain(|(_, role)| !matches!(role, TaskBox { .. }));
    } else if let Some(map) = document {
        if block.leaf == BlockKind::Paragraph
            && !matches!(markers.last(), Some((_, TaskBox { .. })))
        {
            if let Some((span, checked)) = kern_core::decoration::document_task_prefix(&line, block)
            {
                // A resolved shortcut link such as [x] or a continuation of
                // inline code can look like a checkbox in the source.
                let at = start + span.start;
                if map.entry_at_source(at).is_some_and(|i| {
                    matches!(map.entries()[i].kind, kern_core::DisplayKind::Text { styles } if styles.is_empty())
                        || matches!(map.entries()[i].kind, kern_core::DisplayKind::Hidden(Some(TaskBox { .. })))
                }) {
                    markers.push((span, TaskBox { checked }));
                }
            }
        }
    }
    let end = markers.last()?.0.end;
    if caret < start + end {
        return None;
    }
    let (primary, role) = markers
        .iter()
        .rev()
        .find(|(_, role)| matches!(role, ListMarker | QuoteMarker))
        .or_else(|| markers.last())?;
    if line_no == current && line[end..].trim().is_empty() {
        // Enter on an empty item exits one container. Keep the quote or
        // outer list prefix so another Enter can exit that level too.
        let keep = line[..primary.start].trim_end_matches([' ', '\t']).len();
        let keep = if keep == 0 { 0 } else { primary.start };
        return Some((start + keep..start + line.len(), String::new()));
    }
    let mut prefix = line[..end].to_owned();
    // Work backwards, so a longer ordered number cannot shift a later span.
    for (span, kind) in markers.iter().rev() {
        match kind {
            ListMarker if span == primary => {
                let number = line[span.clone()]
                    .bytes()
                    .take_while(u8::is_ascii_digit)
                    .count();
                if number > 0 {
                    let digits = span.start..span.start + number;
                    let next = line[digits.clone()].parse::<u32>().ok()? + 1;
                    // An ordered Markdown marker is at most nine digits.
                    if next < 1_000_000_000 {
                        prefix.replace_range(digits, &format!("{next:0number$}"));
                    }
                }
            }
            TaskBox { .. }
                if span == primary
                    || (matches!(role, ListMarker | QuoteMarker) && span.start >= primary.end) =>
            {
                if line.as_bytes()[span.start + 1] != b']' {
                    prefix.replace_range(span.start + 1..span.start + 2, " ");
                }
            }
            // '- - item' continues its inner list as '  - ', without
            // introducing a second top-level item.
            ListMarker | TaskBox { .. } => {
                // A tab can be several columns of the outer marker.
                // Keep its padding at the same physical column.
                let marker = line[span.clone()].trim_end_matches([' ', '\t']);
                prefix.replace_range(
                    span.start..span.start + marker.len(),
                    &" ".repeat(marker.len()),
                )
            }
            _ => {}
        }
    }
    if !prefix.ends_with([' ', '\t']) {
        prefix.push(' ');
    }
    Some((caret..caret, format!("\n{prefix}")))
}

/// Replace just the span of selected line prefixes and the text between
/// them. The final line's body never needs to be copied, even on long lines.
pub(crate) fn indentation(
    buffer: &TextBuffer,
    selection: Selection,
    columns: usize,
    remove: bool,
) -> Option<(Range<usize>, String, Selection)> {
    let columns = columns.clamp(1, 64);
    let range = selection.range();
    let first = buffer.char_to_line(buffer.byte_to_char(range.start));
    let end_char = buffer.byte_to_char(range.end);
    let mut last = buffer.char_to_line(end_char);
    if last > first && buffer.line_to_char(last) == Some(end_char) {
        last -= 1;
    }
    let start = buffer.char_to_byte(buffer.line_to_char(first)?);
    let last_char = buffer.line_to_char(last)?;
    let last_start = buffer.char_to_byte(last_char);
    let outdent_len = |s: &str| {
        if !remove {
            0
        } else if s.starts_with('\t') {
            1
        } else {
            s.bytes().take(columns).take_while(|&b| b == b' ').count()
        }
    };
    let tail = if remove {
        outdent_len(&buffer.slice(last_char..(last_char + columns).min(buffer.len_chars())))
    } else {
        0
    };
    let end = last_start + tail;
    let source = buffer.slice_bytes(start..end)?;
    let indent = if remove {
        String::new()
    } else {
        " ".repeat(columns)
    };
    let mut updated = String::with_capacity(source.len());
    let mut after = selection;
    let mut changed = false;
    // split (not split_inclusive) also visits the last, possibly empty,
    // prefix. Adjust each endpoint in the already edited document.
    for (i, line) in source.split('\n').enumerate() {
        if i > 0 {
            updated.push('\n');
        }
        let at = start + updated.len();
        let cut = outdent_len(line);
        changed |= cut != 0 || !indent.is_empty();
        for caret in [&mut after.anchor, &mut after.head] {
            if caret.offset >= at {
                *caret = Caret::new(
                    at + indent.len() + (caret.offset - at).saturating_sub(cut),
                    caret.affinity,
                );
            }
        }
        updated.push_str(&indent);
        updated.push_str(&line[cut..]);
    }
    changed.then_some((start..end, updated, after))
}
