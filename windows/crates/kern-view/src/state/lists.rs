//! Structural edits in rendered list paragraphs. Use the parser's actual
//! container widths, while preserving every byte outside the changed prefixes.
use super::*;
use kern_core::{
    decoration::visit_container_markers, Block, BlockMarkerRole as Role, Container, ContainerKind,
};

struct Item {
    marker: Range<usize>,
    body: usize,
    step: usize,
    inline_parent: bool,
    depth: usize,
    leading: usize,
}

fn list_at(block: &Block) -> Option<&Container> {
    block.container_path().last().filter(|c| {
        block.starts_block()
            && matches!(c.kind, ContainerKind::List { .. })
            && !matches!(
                block.semantic_leaf(),
                BlockKind::IndentedCode | BlockKind::FencedCode | BlockKind::ThematicBreak
            )
    })
}

impl Item {
    fn read(block: &Block, raw: &str, tasks: bool, compact: bool) -> Option<Self> {
        let current = list_at(block)?;
        let path = block.container_path();
        let line = raw.lines().next()?;
        let mut marker = None;
        let mut body = 0;
        let mut inline_parent = false;
        visit_container_markers(line, path, |span, role| match role {
            Role::ListMarker if span.start == current.marker_indent => {
                body = span.end;
                marker = Some(span);
            }
            Role::ListMarker => inline_parent = true,
            Role::QuoteMarker => inline_parent = false,
            Role::TaskBox { .. } if tasks && span.start == body => body = span.end,
            _ => {}
        });
        // A continuation has the same indexed path, but no explicit marker.
        let marker = marker?;
        if tasks && compact && marker.end == body && line[body..].starts_with("[]") {
            if let Some((span, _)) = kern_core::decoration::document_task_prefix(line, block) {
                if span.start == body {
                    body = span.end;
                }
            }
        }
        let ordered = matches!(current.kind, ContainerKind::List { ordered: true, .. });
        let step = if ordered && marker.end == body { 3 } else { 2 };
        Some(Self {
            marker,
            body,
            step,
            inline_parent,
            depth: path.len() - 1,
            leading: usize::from(current.leading),
        })
    }

    /// Standalone checkboxes are document decorations. Multiple tasks can
    /// be continuation lines of one paragraph. A resolved shortcut link
    /// or code span with the same spelling is not a checkbox.
    fn standalone(block: &Block, line: &str, is_task: impl FnOnce(usize) -> bool) -> Option<Self> {
        if block.semantic_leaf() != BlockKind::Paragraph || !line.contains('[') {
            return None;
        }
        let (span, _) = kern_core::decoration::document_task_prefix(
            line.trim_end_matches(['\n', '\r']),
            block,
        )?;
        if !is_task(span.start) {
            return None;
        }
        let mut leading = line[..span.start].bytes().fold(0, advance);
        let mut depth = 0;
        for parent in block.container_path() {
            let Some(rest) = leading.checked_sub(usize::from(parent.width)) else {
                break;
            };
            leading = rest;
            depth += 1;
        }
        Some(Self {
            marker: span.start..span.start,
            body: span.end,
            step: 2,
            inline_parent: false,
            depth,
            leading,
        })
    }

    /// Remove only the suffix past the target column. If the cut falls
    /// inside a tab, fill the part of that tab we keep with spaces.
    fn shift(&self, line: &str, column: usize, destination: usize) -> Change {
        let mut keep = self.marker.start;
        let mut retained = column;
        if destination < column {
            retained = 0;
            keep = 0;
            for b in line[..self.marker.start].bytes() {
                let next = advance(retained, b);
                if next > destination {
                    break;
                }
                retained = next;
                keep += 1;
            }
        }
        Change {
            cut: keep..self.marker.start,
            spaces: destination - retained,
            restart: false,
        }
    }

    /// Moving a bullet can also change the width of its tab padding. A
    /// fifth column of padding would turn its body into indented code.
    fn content_column(
        &self,
        line: &str,
        destination: usize,
        digits_replaced: usize,
    ) -> Option<usize> {
        // A restart leaves one digit. The remaining suffix has the same
        // width and tab stops as the final "1." or "1)" marker.
        let marker = &line[self.marker.start + digits_replaced.saturating_sub(1)..self.marker.end];
        if self.inline_parent {
            let outer = line[..self.marker.start].trim_end_matches([' ', '\t']);
            if destination > outer.bytes().fold(0, advance) + 4 {
                return None;
            }
        }
        let syntax = marker.trim_end_matches([' ', '\t']).len();
        if line[self.marker.end..].is_empty() || line[self.marker.end..].starts_with(['\r', '\n']) {
            return Some(destination + syntax + 1);
        }
        let end = marker.bytes().fold(destination, advance);
        if end > destination + syntax + 4 {
            return None;
        }
        Some(end)
    }
}

fn advance(column: usize, byte: u8) -> usize {
    if byte == b'\t' {
        (column | 3) + 1
    } else {
        column + 1
    }
}

struct Change {
    cut: Range<usize>,
    spaces: usize,
    restart: bool,
}

#[derive(Clone, Copy)]
struct Moved {
    // When several siblings nest under a preceding unselected item,
    // move all of them to its content column.
    nest: Option<usize>,
    content: usize,
}

#[derive(Default)]
struct Indent {
    moved: Vec<Option<Moved>>,
}

impl Indent {
    fn change(
        &mut self,
        item: &Item,
        line: &str,
        path: &[Container],
        previous: &[Container],
        remove: bool,
    ) -> Option<Change> {
        let depth = item.depth;
        let parents = &path[..depth];
        let base = parents.iter().map(|c| usize::from(c.width)).sum::<usize>();
        let leading = item.leading;
        let column = base + leading;
        let shared = parents
            .iter()
            .zip(previous)
            .take_while(|(a, b)| a == b)
            .count();
        self.moved
            .truncate(if shared == depth { depth + 1 } else { shared });
        let sibling = self.moved.get(depth).copied().flatten();
        let parent = depth
            .checked_sub(1)
            .and_then(|i| self.moved.get(i))
            .copied()
            .flatten()
            .filter(|_| !item.inline_parent);
        let nest = if remove || item.inline_parent || parent.is_some() {
            None
        } else if let Some(sibling) = sibling {
            sibling.nest
        } else {
            previous
                .get(depth)
                .filter(|p| shared == depth && matches!(p.kind, ContainerKind::List { .. }))
                .map(|p| base + usize::from(p.width))
        };

        let destination = if let Some(parent) = parent {
            parent.content + leading
        } else if remove {
            if leading > 0 {
                base + leading.saturating_sub(item.step)
            } else if let Some(p) = parents
                .last()
                .filter(|p| !item.inline_parent && matches!(p.kind, ContainerKind::List { .. }))
            {
                base - usize::from(p.width - p.leading)
            } else {
                // Unlist this paragraph, preserving enclosing quotes, parent
                // markers, and any hidden inline markup around the body.
                self.remember(
                    depth,
                    Moved {
                        nest: None,
                        content: column,
                    },
                );
                return Some(Change {
                    cut: item.marker.start..item.body,
                    spaces: 0,
                    restart: false,
                });
            }
        } else if let Some(nest) = nest {
            nest
        } else {
            // No parent. Match the native editor's two/three-space step
            // only while the marker remains a list in Markdown.
            if leading + item.step >= 4 {
                return None;
            }
            column + item.step
        };
        // A numbered sublist interrupting the parent paragraph must
        // start at one. Preserve existing children and all later numbers.
        let starts_list = nest.is_some()
            && sibling.is_none()
            && !matches!(
                previous.get(depth + 1).map(|c| c.kind),
                Some(ContainerKind::List { ordered: true, .. })
            );
        let digits = if starts_list {
            line[item.marker.clone()]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count()
        } else {
            0
        };
        let content = item.content_column(line, destination, digits)?;
        self.remember(depth, Moved { nest, content });
        let mut change = item.shift(line, column, destination);
        if digits > 0 {
            change.cut.end += digits;
            change.restart = true;
        }
        Some(change)
    }

    fn remember(&mut self, depth: usize, position: Moved) {
        self.moved.resize(depth + 1, None);
        self.moved[depth] = Some(position);
    }
}

/// Accumulate just the text between the first and last changes and map
/// both selection ends through the replacements in document order.
struct Batch {
    range: Option<Range<usize>>,
    replacement: String,
    used: usize,
    after: Selection,
}

impl Batch {
    fn append(&mut self, start: usize, gap: &str, raw: &str, change: Option<Change>, last: bool) {
        if self.range.is_some() {
            self.replacement.push_str(gap);
        }
        let mut tail = 0;
        if let Some(Change {
            cut,
            spaces,
            restart,
        }) = change
        {
            if self.range.is_some() {
                self.replacement.push_str(&raw[..cut.start]);
            }
            let range = self.range.get_or_insert(start + cut.start..start + cut.end);
            range.end = start + cut.end;
            let at = range.start + self.replacement.len();
            for caret in [&mut self.after.anchor, &mut self.after.head] {
                if caret.offset >= at {
                    caret.offset = at
                        + spaces
                        + usize::from(restart && caret.offset > at)
                        + (caret.offset - at).saturating_sub(cut.len());
                }
            }
            self.replacement.extend(std::iter::repeat(' ').take(spaces));
            if restart {
                self.replacement.push('1');
            }
            self.used = self.replacement.len();
            tail = cut.end;
        }
        if self.range.is_some() && !last {
            self.replacement.push_str(&raw[tail..]);
        }
    }
}

impl<M: TextMetrics + Clone> EditorState<M> {
    pub(super) fn backspace_list(
        &mut self,
        unit: &Range<usize>,
        outcome: &mut EditOutcome,
    ) -> bool {
        let Some(i) = self.block_containing(unit.start) else {
            return false;
        };
        let layout = self.layout();
        let Some(map) = layout.block_display_map(i) else {
            return false;
        };
        let role = map
            .entry_at_source(unit.start)
            .and_then(|j| map.entries()[j].kind.block_marker());
        matches!(role, Some(Role::ListMarker | Role::TaskBox { .. }))
            && self.indent_lists(true, outcome)
    }

    pub(super) fn indent_lists(&mut self, remove: bool, outcome: &mut EditOutcome) -> bool {
        let blocks = self.index.blocks();
        let buffer = self.index.text_buffer();
        let selection = self.selection.range();
        let row = buffer.char_to_line(buffer.byte_to_char(selection.start));
        let Some(start) = buffer.line_to_char(row) else {
            return false;
        };
        let stop = if selection.is_empty() {
            start + 1
        } else {
            buffer.byte_to_char(selection.end)
        };
        let first = blocks.partition_point(|b| b.range.end <= start);
        let end = blocks.partition_point(|b| b.range.start < stop);
        if first >= end {
            return false;
        }
        let start_byte = buffer.char_to_byte(start);
        let stop_byte = if selection.is_empty() {
            start_byte + 1
        } else {
            selection.end
        };
        let document = self.metrics().document_layout();
        let mut indent = Indent::default();
        let mut batch = Batch {
            range: None,
            replacement: String::new(),
            used: 0,
            after: self.selection,
        };
        let layout = self.layout();
        let single = first + 1 == end && buffer.char_to_line(stop - 1) == row;
        let mut visit = |i: usize, at: usize, gap: &str, raw: &str| {
            let block = &blocks[i];
            let tasks = self.index.options().tasks_enabled(block);
            let mut previous = i
                .checked_sub(1)
                .map_or(&[][..], |j| blocks[j].container_path());
            let mut opening = single || block.starts_line();
            let mut line_at = at;
            let mut gap = gap;
            let mut fallback = None;
            for line in raw.split_inclusive('\n') {
                if line_at >= stop_byte {
                    break;
                }
                if line_at >= start_byte && opening {
                    let listed = if line_at == at && (!single || block.range.start == start) {
                        Item::read(block, line, tasks, document)
                    } else {
                        None
                    };
                    let item = listed.or_else(|| {
                        if !document || !tasks {
                            return None;
                        }
                        Item::standalone(block, line, |pos| {
                            let source = line_at + pos;
                            let role = if let Some(map) = layout.block_display_map(i) {
                                map.entry_at_source(source)
                                    .and_then(|j| map.entries()[j].kind.block_marker())
                            } else {
                                let map = fallback.get_or_insert_with(|| {
                                    self.block_map(i, Reveal::NONE).unwrap()
                                });
                                map.entry_at_source(source)
                                    .and_then(|j| map.entries()[j].kind.block_marker())
                            };
                            matches!(role, Some(Role::TaskBox { .. }))
                        })
                    });
                    let change = if let Some(item) = item {
                        let Some(edit) =
                            indent.change(&item, line, block.container_path(), previous, remove)
                        else {
                            outcome.list_indent_unavailable = true;
                            return false;
                        };
                        Some(edit)
                    } else {
                        if block.container_path().is_empty() {
                            indent.moved.clear();
                        }
                        None
                    };
                    batch.append(
                        line_at,
                        gap,
                        line,
                        change,
                        single || line_at + line.len() >= stop_byte,
                    );
                } else if !opening && batch.range.is_some() {
                    batch.append(line_at, gap, line, None, false);
                }
                line_at += line.len();
                previous = block.container_path();
                opening = true;
                gap = "";
            }
            true
        };
        if single {
            // Read only enough prefix for the last marker and a checkbox,
            // even on an item with a multi-megabyte body.
            let block = &blocks[first];
            let path = block.container_path();
            let width = path.iter().map(|c| usize::from(c.width)).sum::<usize>();
            let limit = width.max(path.last().map_or(0, |p| p.content_indent)) + 8;
            let prefix = buffer.slice(start..(start + limit).min(block.range.end));
            visit(first, start_byte, "", &prefix);
        } else {
            self.index.visit_block_sources(first..end, &mut visit);
        }
        if outcome.list_indent_unavailable {
            return true;
        }
        let Some(range) = batch.range else {
            return false;
        };
        batch.replacement.truncate(batch.used);
        self.replace_source_parked(
            range,
            &batch.replacement,
            GroupKind::None,
            Some(batch.after),
            outcome,
        );
        true
    }
}

/// A bullet or up to nine ordered digits, optional task, and spaces.
const MAX_SHORTCUT: usize = 15;

fn list_shortcut(text: &str) -> bool {
    let rest = if matches!(text.as_bytes().first(), Some(b'-' | b'+' | b'*')) {
        &text[1..]
    } else {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=9).contains(&digits) || text.as_bytes().get(digits) != Some(&b'.') {
            return false;
        }
        &text[digits + 1..]
    };
    matches!(rest, " " | " [ ] " | " [x] " | " [X] ")
}

impl<M: TextMetrics + Clone> EditorState<M> {
    /// Match the Mac marker shortcut for both a single committed string
    /// and separate keystrokes. Only the first visible text of an item can
    /// finish a shortcut. A paste, Source edit or selection stays literal.
    pub(super) fn list_input(&self, text: &str) -> Option<Command> {
        if !text.ends_with(' ')
            || text.len() > MAX_SHORTCUT
            || !self.rendered()
            || !self.selection.is_collapsed()
        {
            return None;
        }
        let i = self.block_containing(self.caret.offset)?;
        let block = &self.index.blocks()[i];
        let layout = self.layout();
        let map = layout.block_display_map(i)?;
        let base = map.block().start;
        let at = self.after_prefix(self.caret.offset);
        if text == " " && at > base {
            if let Some(entry) = map
                .entry_at_source(at - 1)
                .and_then(|j| map.entries().get(j))
            {
                // At the end of a freshly typed "[x]", the very first space
                // belongs to the marker. Toggle only an existing box.
                if matches!(entry.kind.block_marker(), Some(Role::TaskBox { .. }))
                    && (self.caret.offset < at || self.char_at(at - 1) != Some(']'))
                {
                    return Some(Command::ToggleTask(base + entry.source.start + 1));
                }
            }
        }
        if list_at(block).is_none() && block.semantic_leaf() != BlockKind::Paragraph {
            return None;
        }
        // Walk back only from the typed characters, never from the start
        // of a long paragraph. A standalone task can occur on a later line.
        let entries = map.entries();
        let last = map.entry_at_source(at.checked_sub(1)?)?;
        let mut visible = at;
        let mut marker = None;
        for (i, entry) in entries[..=last].iter().enumerate().rev() {
            let start = base + entry.source.start;
            let end = base + entry.source.end;
            match entry.kind {
                DisplayKind::Hidden(Some(Role::ListMarker)) => {
                    if end == at && !matches!(self.char_at(end - 1), Some(' ' | '\t')) {
                        // "1. -" already parses as two markers before the
                        // space arrives. Complete the shortcut on the first.
                        visible = start;
                    } else {
                        marker = Some(start..end);
                        break;
                    }
                }
                DisplayKind::Hidden(Some(Role::TaskBox { .. })) => {
                    let first =
                        if i > 0 && entries[i - 1].kind.block_marker() == Some(Role::ListMarker) {
                            base + entries[i - 1].source.start
                        } else {
                            start
                        };
                    marker = Some(first..end);
                    break;
                }
                DisplayKind::Hidden(None) => {}
                DisplayKind::Text { .. } => {
                    if at.checked_sub(start)? + text.len() > MAX_SHORTCUT {
                        return None;
                    }
                    visible = start;
                }
                _ => return None,
            }
        }
        let marker = marker?;
        if at.checked_sub(visible)? + text.len() > MAX_SHORTCUT {
            return None;
        }
        let buffer = self.index.text_buffer();
        let mut typed = buffer.slice_bytes(visible..at)?;
        typed.push_str(text);
        if !list_shortcut(&typed) {
            return None;
        }
        // Keep inline openers between the old marker and the caret.
        if marker.end < visible {
            typed.push_str(&buffer.slice_bytes(marker.end..visible)?);
        }
        Some(Command::ReplaceRange {
            range: marker.start..at,
            text: typed,
        })
    }
}
