//! A checkbox is actionable exactly where the document paints a task
//! marker. Labels come from the existing display entries on its logical
//! line. Wrapping never creates a second box or truncates its name.
use super::{App, Button, Target, TextMetrics};
use kern_core::{BlockMarkerRole, DisplayKind, WidgetKind};
use kern_layout::{BlockMap, LineBox};

pub(super) fn capture<M: TextMetrics + Clone>(
    app: &App<M>,
    row: &LineBox,
    map: &BlockMap<'_>,
    y: f32,
) -> Option<Button> {
    let base = map.block().start;
    let entries = map.entries();
    let start = entries.partition_point(|entry| base + entry.source.end <= row.source.start);
    // A list prefix can contain multiple nested markers. As in block_markers,
    // only the innermost list or checkbox occupies the slot beside the text.
    let mut task = None;
    for (i, entry) in entries[start..].iter().enumerate() {
        if base + entry.source.start >= row.source.end {
            break;
        }
        match entry.kind.block_marker() {
            Some(BlockMarkerRole::TaskBox { checked }) => task = Some((start + i, checked)),
            Some(BlockMarkerRole::ListMarker) => task = None,
            _ => {}
        }
    }
    let (marker, checked) = task?;
    let range = entries[marker].source.clone();
    let start = base + range.start;
    let offset = start + 1;
    let text = map.source_text();
    let end = start + text[range].trim_end().len();
    let line = &map.lines()[map.line_of_source(offset)?];
    let mut label = String::new();
    for entry in &entries[marker + 1..] {
        if entry.source.start >= line.content_source.end {
            break;
        }
        match &entry.kind {
            DisplayKind::Text { .. } => label.push_str(&text[entry.source.clone()]),
            DisplayKind::Math { text, .. } => label.push_str(text),
            DisplayKind::Widget { widget, .. } => {
                if let WidgetKind::Image { alt, .. } = widget.as_ref() {
                    label.push_str(alt);
                }
            }
            DisplayKind::Hidden(_) => {}
            DisplayKind::LineBreak | DisplayKind::MarkdownBreak { .. } => break,
        }
    }
    let name = match label.trim() {
        "" => "Task".to_string(),
        name if name.len() == label.len() => label,
        name => name.to_owned(),
    };
    Some(Button {
        target: Target::Task {
            generation: app.generation(),
            revision: app.state().index().revision(),
            offset,
        },
        rect: app.task_rect(row, y),
        name,
        bytes: start..end,
        context: base + line.content_source.start..base + line.content_source.end,
        active: checked,
    })
}

/// The display label alone cannot distinguish two tasks whose hidden
/// Markdown (such as a link destination) differs. Compare the parts of
/// their source lines outside the brackets. This runs only across edits.
pub(super) fn same_source(
    old: &Button,
    before: &kern_core::TextBuffer,
    new: &Button,
    after: &kern_core::TextBuffer,
) -> bool {
    let prefix = old.context.start..old.bytes.start;
    if prefix != (new.context.start..new.bytes.start)
        || (!prefix.is_empty() && !before.eq_span(after, prefix))
    {
        return false;
    }
    let a = old.bytes.end..old.context.end;
    let b = new.bytes.end..new.context.end;
    if a.len() != b.len() {
        return false;
    }
    if a == b {
        return before.eq_span(after, a);
    }
    // [] expanding to [x] or Undo shifts all later byte positions by one.
    // Compare the two short spans without materializing either rope slice.
    match (before.chunks_in(a), after.chunks_in(b)) {
        (Some(x), Some(y)) => x.flat_map(str::bytes).eq(y.flat_map(str::bytes)),
        _ => false,
    }
}
