//! Spreadsheet-like movement in a fitted Markdown table. Separator roles
//! come from the decorated source, including its decisions about escapes
//! and code spans. An ordinary paragraph, literal view or irregular table
//! retains normal indentation and line splitting.
use super::*;
use kern_core::StyleSet;
use kern_layout::BlockMap;

struct Row {
    cells: Vec<Range<usize>>,
    leading: bool,
    trailing: bool,
}

fn row_at(map: &BlockMap<'_>, row: usize, columns: usize) -> Option<Row> {
    let range = map.lines().get(row)?.content_source.clone();
    let text = map.source_text();
    let mut cells = Vec::with_capacity(columns + 2);
    let mut start = range.start;
    let entries = map.entries();
    let first = entries.partition_point(|e| e.source.end <= start);
    for entry in &entries[first..] {
        if entry.source.start >= range.end {
            break;
        }
        if !matches!(entry.kind, DisplayKind::Text{styles} if styles.contains(StyleSet::MARKER)) {
            continue;
        }
        for (pos, _) in text[entry.source.clone()].match_indices('|') {
            let at = entry.source.start + pos;
            if at >= start && at < range.end {
                cells.push(start..at);
                start = at + 1;
            }
        }
    }
    cells.push(start..range.end);
    let leading = text[cells.first()?.clone()].trim().is_empty();
    let trailing = text[cells.last()?.clone()].trim().is_empty();
    // A row without outside pipes can begin or end with a blank cell.
    // Count the removable edges from the header's column count.
    let extra = cells.len().checked_sub(columns)?;
    let leading = extra > 0 && leading;
    let trailing = extra > usize::from(leading) && trailing;
    if leading {
        cells.remove(0);
    }
    if trailing {
        cells.pop();
    }
    if cells.len() != columns {
        return None;
    }
    Some(Row {
        cells,
        leading,
        trailing,
    })
}

enum Action {
    Select(Range<usize>),
    Insert {
        at: usize,
        text: String,
        caret: usize,
    },
}

impl<M: TextMetrics + Clone> EditorState<M> {
    fn table_action(&self, backward: bool, enter: bool) -> Option<Action> {
        if !self.rendered() || !self.metrics().document_layout() {
            return None;
        }
        let layout = self.layout();
        let block = layout.block_at_source(self.caret.offset)?;
        if self.index.blocks()[block].leaf != BlockKind::Table
            || !self.index.blocks()[block].container_path().is_empty()
        {
            return None;
        }
        let columns = layout.table_dividers(block)?.len() + 1;
        let map = layout.block_display_map(block)?;
        let text = map.source_text();
        let base = map.block().start;
        let row = map.line_of_source(self.caret.offset)?;
        let range = self.selection.range();
        let line = &map.lines().get(row)?.content_source;
        if range.start < base + line.start || range.end > base + line.end {
            return None;
        }
        let current = row_at(&map, if row == 1 { 0 } else { row }, columns)?;
        let pos = self.caret.offset - base;
        let col = current
            .cells
            .partition_point(|c| c.end < pos)
            .min(columns - 1);
        if !range.is_empty()
            && (range.start < base + current.cells[col].start
                || range.end > base + current.cells[col].end)
        {
            return None;
        }
        let (next, num) = if enter {
            (row.max(1) + 1, 0)
        } else if backward {
            if row == 1 {
                (0, columns - 1)
            } else if col > 0 {
                (row, col - 1)
            } else if row == 0 {
                (0, 0)
            } else {
                (if row == 2 { 0 } else { row - 1 }, columns - 1)
            }
        } else if row == 1 {
            (2, 0)
        } else if col + 1 < columns {
            (row, col + 1)
        } else {
            (row.max(1) + 1, 0)
        };
        if !enter && next < map.lines().len() {
            if let Some(target) = row_at(&map, next, columns) {
                let cell = &target.cells[num];
                let raw = &text[cell.clone()];
                let value = raw.trim_matches([' ', '\t']);
                let offset = if value.is_empty() {
                    raw.len() / 2
                } else {
                    raw.len() - raw.trim_start_matches([' ', '\t']).len()
                };
                let start = base + cell.start + offset;
                return Some(Action::Select(start..start + value.len()));
            }
            if !map.lines()[next].content_source.is_empty() {
                return None;
            }
        }
        let anchor = map.lines().get(row.max(1))?.content_source.end;
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let mut insert = String::with_capacity(3 * columns + 4);
        insert.push_str(newline);
        if current.leading {
            insert.push('|');
        }
        let caret = base + anchor + insert.len() + 1;
        for column in 0..columns {
            if column != 0 {
                insert.push('|');
            }
            insert.push_str("  ");
        }
        if current.trailing {
            insert.push('|');
        }
        Some(Action::Insert {
            at: base + anchor,
            text: insert,
            caret,
        })
    }

    pub(super) fn table_key(
        &mut self,
        backward: bool,
        enter: bool,
        outcome: &mut EditOutcome,
    ) -> bool {
        match self.table_action(backward, enter) {
            None => return false,
            Some(Action::Select(span)) => {
                self.set_selection_ends(Caret::before(span.start), Caret::before(span.end));
                outcome.selection_changed = true;
            }
            Some(Action::Insert { at, text, caret }) => {
                self.replace_source_parked(
                    at..at,
                    &text,
                    GroupKind::None,
                    Some(Selection::caret(Caret::before(caret))),
                    outcome,
                );
            }
        }
        true
    }

    /// Crossing a hidden column rule with Backspace or Delete should not
    /// merge two cells. Explicit source operations can still edit the pipe.
    pub(super) fn skip_grid_rule(
        &mut self,
        range: &Range<usize>,
        forward: bool,
        outcome: &mut EditOutcome,
    ) -> bool {
        if !self.rendered() || range.len() != 1 || self.char_at(range.start) != Some('|') {
            return false;
        }
        let layout = self.layout();
        let Some(map) = layout
            .block_at_source(range.start)
            .filter(|&i| layout.table_width(i).is_some())
            .and_then(|i| layout.block_display_map(i))
        else {
            return false;
        };
        let Some(entry) = map
            .entry_at_source(range.start)
            .and_then(|i| map.entries().get(i))
        else {
            return false;
        };
        if !matches!(entry.kind, DisplayKind::Text{styles} if styles.contains(StyleSet::MARKER)) {
            return false;
        }
        let offset = if forward { range.end } else { range.start };
        self.set_selection(Selection::caret(Caret::before(offset)));
        outcome.selection_changed = true;
        true
    }
}
