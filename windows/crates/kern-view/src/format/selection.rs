//! Selection formatting edits visible runs while keeping structural
//! Markdown intact. A single replacement preserves one undo boundary.
use super::{oriented, BlockIndex, FormatEdit, InlineFormat, InlineKind, Range, Selection};
use kern_core::{
    decoration::DocumentDecorator, BlockKind, BlockMarkerRole, DecorationPiece, DefinitionMap,
    DocumentOptions, InlineParse, LinkTarget, PieceKind, StyleSet,
};
use std::borrow::Cow;

mod spelling;

struct Run {
    range: Range<usize>,
    styles: StyleSet,
}

#[derive(Clone)]
struct Change {
    range: Range<usize>,
    text: Cow<'static, str>,
}

struct Plan {
    format: InlineFormat,
    literal: bool,
    table: bool,
    literal_backticks: bool,
    options: DocumentOptions,
    markers: Vec<(BlockMarkerRole, Range<usize>)>,
    selected: Range<usize>,
    remove: Option<bool>,
    changes: Vec<Change>,
    groups: Vec<(Range<usize>, bool)>,
}

pub(super) fn edit(
    format: InlineFormat,
    index: &BlockIndex,
    first: usize,
    selection: Selection,
    selected: Range<usize>,
    definitions: &DefinitionMap,
    literal: bool,
) -> Option<FormatEdit> {
    let end = index.text_buffer().byte_to_char(selected.end);
    let limit = index.blocks().partition_point(|b| b.range.start < end);
    if first >= limit {
        return None;
    }
    // A layout page is not a paragraph. Delimiters can start on the
    // first page and close much later in the same logical block.
    let first = index.logical_blocks(first).start;
    let limit = index.logical_blocks(limit - 1).end;
    let mut output = Output {
        original: selection.range(),
        mapped: selection.range(),
        range: None,
        replacement: String::new(),
        written: 0,
    };
    let mut plan = Plan {
        format,
        literal,
        table: false,
        literal_backticks: false,
        options: index.options(),
        markers: Vec::new(),
        selected,
        remove: None,
        changes: Vec::new(),
        groups: Vec::new(),
    };
    let mut decorator = DocumentDecorator::default();
    let mut pieces = Vec::new();
    let mut runs = Vec::new();
    let mut pages = String::new();
    index.visit_block_sources(first..limit, |i, at, gap, source| {
        output.keep(gap);
        let block = &index.blocks()[i];
        if matches!(
            block.semantic_leaf(),
            BlockKind::FencedCode
                | BlockKind::IndentedCode
                | BlockKind::ReferenceDefinition
                | BlockKind::ThematicBreak
        ) {
            output.keep(source);
            return true;
        }
        plan.table = block.semantic_leaf() == BlockKind::Table;
        let tree = decorator.block(index, i, at, source, definitions, &mut pieces);
        // The block scanner can classify a stand-alone autolink as HTML.
        if block.semantic_leaf() == BlockKind::HtmlBlock
            && !tree.nodes.iter().any(|n| n.kind == InlineKind::Autolink)
        {
            output.keep(source);
            return true;
        }
        plan.markers.extend(pieces.iter().filter_map(marker));
        text_runs(&pieces, &tree, &mut runs);
        let valid = if block.leaf.is_page() {
            pages.push_str(source);
            if !block.ends_block() {
                return true;
            }
            let full = index.shared_inline_tree(i, definitions).unwrap_or(&tree);
            let valid = plan.block(
                at + source.len() - pages.len(),
                &pages,
                full,
                &runs,
                definitions,
                &mut output,
            );
            pages.clear();
            valid
        } else {
            plan.block(at, source, &tree, &runs, definitions, &mut output)
        };
        runs.clear();
        plan.markers.clear();
        valid
    })?;
    output.finish(index, selection.anchor.offset > selection.head.offset)
}

fn marker(piece: &DecorationPiece) -> Option<(BlockMarkerRole, Range<usize>)> {
    match piece.kind {
        PieceKind::HiddenBlock { role } => Some((role, piece.range.clone())),
        _ => None,
    }
}

// Preserve backslash escapes with their characters. A table separator
// has MARKER style even when displayed as a thin rule or hidden entirely.
fn text_runs(pieces: &[DecorationPiece], tree: &InlineParse, out: &mut Vec<Run>) {
    let mut escape = None;
    for piece in pieces {
        let styles = match piece.kind {
            PieceKind::Text { styles }
                if !styles.contains(StyleSet::MARKER) && !styles.contains(StyleSet::MATH) =>
            {
                styles
            }
            PieceKind::Hidden { marker_of } if tree.nodes[marker_of].kind == InlineKind::Escape => {
                escape = Some(piece.range.clone());
                continue;
            }
            _ => continue,
        };
        let mut range = piece.range.clone();
        if let Some(slash) = escape.take().filter(|s| s.end == range.start) {
            range.start = slash.start;
        }
        if let Some(last) = out
            .last_mut()
            .filter(|r| r.range.end == range.start && r.styles == styles)
        {
            last.range.end = range.end;
        } else {
            out.push(Run { range, styles });
        }
    }
}

fn intersect(a: &Range<usize>, b: &Range<usize>) -> Range<usize> {
    a.start.max(b.start)..a.end.min(b.end)
}

impl Plan {
    fn block(
        &mut self,
        base: usize,
        source: &str,
        tree: &InlineParse,
        runs: &[Run],
        definitions: &DefinitionMap,
        output: &mut Output,
    ) -> bool {
        self.changes.clear();
        self.literal_backticks = false;
        if !self.plan_runs(base, source, tree, runs) {
            return false;
        }
        if self.changes.is_empty() {
            output.keep(source);
            return true;
        }
        let mut changes = std::mem::take(&mut self.changes);
        order(&mut changes);
        let ok = spelling::choose(self, &mut changes, source, base, tree, runs, definitions)
            && output.record(base, source, &changes);
        self.changes = changes;
        ok
    }

    fn plan_runs(&mut self, base: usize, source: &str, tree: &InlineParse, runs: &[Run]) -> bool {
        let (_, kind) = self.format.marker();
        let styled = StyleSet::of_kind(kind);
        // Task and callout presentation can add strike or bold without
        // explicit syntax. Track actual wrappers in document order.
        let mut wrappers = tree.nodes.iter().filter(|n| n.kind == kind).peekable();
        let mut styled_until = 0;
        for run in runs {
            let selected = intersect(&run.range, &self.selected);
            if selected.is_empty()
                || (run.styles.contains(StyleSet::CODE) && kind != InlineKind::Code)
            {
                continue;
            }
            let body = &source[selected.start - base..selected.end - base];
            if body.trim().is_empty() {
                continue;
            }
            while let Some(node) = wrappers.next_if(|n| n.range.start <= selected.start) {
                styled_until = styled_until.max(node.range.end);
            }
            let active = selected.start < styled_until && run.styles.contains(styled);
            // Mirror the native text view: the first selected text sets
            // a single direction for this invocation, including mixed runs.
            if *self.remove.get_or_insert(active) {
                self.strip(base, source, tree, runs);
                return true;
            }
            if active {
                continue;
            }
            // A single code operation on literal text containing balanced
            // backticks uses one longer pair, preserving the source verbatim.
            if kind == InlineKind::Code
                && self.literal
                && !tree.nodes.is_empty()
                && tree.nodes.iter().all(|n| n.kind == InlineKind::Code)
                && runs.first().is_some_and(|r| r.range.start == base)
                && self.selected.start <= base
                && (self.selected.end >= base + source.trim_end().len()
                    || tree.nodes.last().is_some_and(|n| {
                        n.range.end == base + source.trim_end().len()
                            && n.body_range(&tree.nodes)
                                .is_some_and(|r| self.selected.end >= r.end)
                    }))
                && !source.trim_end().contains(['\r', '\n'])
            {
                self.literal_backticks = true;
                self.wrap(base, source, base..base + source.len());
                return true;
            }

            let mut span = selected;
            if run.styles.contains(StyleSet::LINK) || run.styles.contains(StyleSet::AUTOLINK) {
                let i = tree
                    .links
                    .partition_point(|link| link.range.start <= span.start);
                if let Some(link) = i.checked_sub(1).and_then(|n| tree.links.get(n)) {
                    let suffix = &source[link.label.end - base..link.range.end - base];
                    // Changing the label of [label][] or [label] changes
                    // its destination. Place the style outside the link.
                    if run.styles.contains(StyleSet::AUTOLINK)
                        || (matches!(link.target, LinkTarget::Reference { .. })
                            && matches!(suffix, "]" | "][]"))
                    {
                        if kind == InlineKind::Code
                            || self.selected.start > link.label.start
                            || self.selected.end < link.label.end
                        {
                            return false;
                        }
                        span = link.range.clone();
                    }
                }
            }
            if tree.nodes.is_empty() {
                self.wrap(base, source, span);
            } else {
                self.groups.push((span, true));
            }
        }
        if !self.groups.is_empty() {
            self.join_runs(base, source, tree, runs);
        }
        true
    }

    /// Keep fully selected nested styles inside one outer pair. Separate
    /// pairs around the runs of "a *word*." can turn the closing stars
    /// and punctuation into literal text. An immediately adjacent span of
    /// the requested style can share the new delimiters too.
    fn join_runs(&mut self, base: usize, source: &str, tree: &InlineParse, runs: &[Run]) {
        let (_, kind) = self.format.marker();
        let mut breaks = source.match_indices(['\r', '\n']).peekable();
        for node in &tree.nodes {
            let compatible = if kind == InlineKind::Code {
                node.kind == InlineKind::Code
            } else {
                matches!(
                    node.kind,
                    InlineKind::Strong
                        | InlineKind::Emphasis
                        | InlineKind::Strikethrough
                        | InlineKind::Escape
                )
            };
            if !compatible {
                continue;
            }
            // A nested node's source body includes its children's hidden
            // delimiters. Use the visible endpoints for selection tests.
            let first = runs.partition_point(|run| run.range.end <= node.range.start);
            let limit = runs.partition_point(|run| run.range.start < node.range.end);
            if first >= limit {
                continue;
            }
            let body = runs[first].range.start.max(node.range.start)
                ..runs[limit - 1].range.end.min(node.range.end);
            // Both ends of a hidden delimiter are the same visible stop.
            let adjacent = node.kind == kind
                && ((body.end..=node.range.end).contains(&self.selected.start)
                    || (node.range.start..=body.start).contains(&self.selected.end));
            let complete = self.selected.start <= body.start
                && body.end <= self.selected.end
                && (body != self.selected || node.kind == InlineKind::Escape);
            if !adjacent && !complete {
                continue;
            }
            // Nodes arrive in source order, including nested nodes. Scan
            // each line break once even in deeply nested emphasis.
            while breaks
                .next_if(|(at, _)| *at + base < node.range.start)
                .is_some()
            {}
            if breaks
                .peek()
                .map_or(true, |(at, _)| *at + base >= node.range.end)
            {
                self.groups.push((node.range.clone(), false));
            }
        }
        let mut groups = std::mem::take(&mut self.groups);
        groups.sort_unstable_by_key(|(r, _)| r.start);
        let mut nodes = tree.nodes.iter().peekable();
        {
            let mut iter = groups.drain(..).peekable();
            while let Some((mut range, mut needed)) = iter.next() {
                while let Some((next, change)) = iter.next_if(|(r, _)| r.start <= range.end) {
                    range.end = range.end.max(next.end);
                    needed |= change;
                }
                if !needed {
                    continue;
                }
                let start = self.changes.len();
                while let Some(node) = nodes.next_if(|n| n.range.start < range.end) {
                    if node.kind == kind
                        && node.range.start >= range.start
                        && node.range.end <= range.end
                    {
                        if let Some(inner) = node.body_range(&tree.nodes) {
                            self.erase(node.range.start..inner.start);
                            self.erase(inner.end..node.range.end);
                        }
                    }
                }
                // Size a merged code fence for the text that will remain.
                let raw = &source[range.start - base..range.end - base];
                if kind == InlineKind::Code && self.changes.len() > start && !raw.contains('\n') {
                    let mut body = String::with_capacity(raw.len());
                    let mut pos = range.start;
                    for change in &self.changes[start..] {
                        body.push_str(&source[pos - base..change.range.start - base]);
                        pos = change.range.end;
                    }
                    body.push_str(&source[pos - base..range.end - base]);
                    self.wrap_lines(base, source, range, Some(body.trim()));
                } else {
                    self.wrap(base, source, range);
                }
            }
        }
        self.groups = groups;
    }

    fn strip(&mut self, base: usize, source: &str, tree: &InlineParse, runs: &[Run]) {
        let (_, kind) = self.format.marker();
        for node in &tree.nodes {
            if node.kind != kind || intersect(&node.range, &self.selected).is_empty() {
                continue;
            }
            let Some(inner) = node.body_range(&tree.nodes) else {
                continue;
            };
            let selected = intersect(&inner, &self.selected);
            if selected.is_empty() {
                continue;
            }
            self.literal_backticks = self.literal
                && kind == InlineKind::Code
                && tree.nodes.len() == 1
                && selected == inner
                && source[inner.start - base..inner.end - base].contains('`');
            self.erase(node.range.start..inner.start);
            self.erase(inner.end..node.range.end);
            // A partial removal still leaves emphasis on either side.
            // Restrict those new pairs to the surviving visible fragments.
            for side in [inner.start..selected.start, selected.end..inner.end] {
                if side.is_empty() {
                    continue;
                }
                let first = runs.partition_point(|r| r.range.end <= side.start);
                for run in runs[first..]
                    .iter()
                    .take_while(|r| r.range.start < side.end)
                {
                    let remaining = intersect(&run.range, &side);
                    self.wrap(base, source, remaining);
                }
            }
        }
    }

    fn erase(&mut self, range: Range<usize>) {
        self.changes.push(Change {
            range,
            text: Cow::Borrowed(""),
        });
    }
    fn wrap(&mut self, base: usize, source: &str, span: Range<usize>) {
        self.wrap_lines(base, source, span, None);
    }

    fn wrap_lines(
        &mut self,
        base: usize,
        source: &str,
        span: Range<usize>,
        merged_code: Option<&str>,
    ) {
        if span.is_empty() {
            return;
        }
        let mut pos = span.start;
        for line in source[span.start - base..span.end - base].split_inclusive('\n') {
            let raw = line.trim_end_matches(['\r', '\n']);
            // Keep a hard break outside the closing delimiter.
            let raw = if (raw.len() - raw.trim_end_matches('\\').len()) % 2 == 1 {
                &raw[..raw.len() - 1]
            } else {
                raw
            };
            let start = pos + raw.len() - raw.trim_start().len();
            pos += line.len();
            let body = raw.trim();
            if body.is_empty() {
                continue;
            }
            let end = start + body.len();
            let body = merged_code.unwrap_or(body);
            let marker = Cow::Borrowed(self.format.marker().0);
            let (open, close) = if self.format == InlineFormat::Code && body.contains('`') {
                let longest = body.split(|c| c != '`').map(str::len).max().unwrap_or(0);
                let fence = "`".repeat(longest + 1);
                if body.starts_with('`') || body.ends_with('`') {
                    (
                        Cow::Owned(format!("{fence} ")),
                        Cow::Owned(format!(" {fence}")),
                    )
                } else {
                    (Cow::Owned(fence.clone()), Cow::Owned(fence))
                }
            } else {
                (marker.clone(), marker)
            };
            self.changes.push(Change {
                range: start..start,
                text: open,
            });
            self.changes.push(Change {
                range: end..end,
                text: close,
            });
        }
    }
}

fn order(changes: &mut Vec<Change>) {
    changes.sort_unstable_by_key(|c| (c.range.start, c.range.end));
    changes.dedup_by(|a, b| a.range == b.range && a.text == b.text);
}

/// Stream the replacement while each block is in hand. Only one block's
/// edit list is live at a time, even when formatting an entire book.
struct Output {
    original: Range<usize>,
    mapped: Range<usize>,
    range: Option<Range<usize>>,
    replacement: String,
    written: usize,
}

impl Output {
    fn keep(&mut self, text: &str) {
        if self.range.is_some() {
            self.replacement.push_str(text);
        }
    }

    fn record(&mut self, base: usize, source: &str, changes: &[Change]) -> bool {
        let mut pos = base;
        for change in changes {
            let r = &change.range;
            if r.start < pos {
                return false;
            }
            self.keep(&source[pos - base..r.start - base]);
            self.replacement.push_str(&change.text);
            self.written = self.replacement.len();
            self.range.get_or_insert_with(|| r.clone()).end = r.end;
            pos = r.end;
            if r.len() == change.text.len() {
                continue;
            }
            // Leave newly inserted delimiters outside the two endpoints.
            if r.start <= self.original.start {
                self.mapped.start += change.text.len();
                self.mapped.start -= r.end.min(self.original.start) - r.start;
            }
            if r.start < self.original.end {
                self.mapped.end += change.text.len();
                self.mapped.end -= r.end.min(self.original.end) - r.start;
            }
        }
        self.keep(&source[pos - base..]);
        true
    }

    fn finish(mut self, index: &BlockIndex, backwards: bool) -> Option<FormatEdit> {
        let range = self.range?;
        if self.original.is_empty() {
            self.mapped.end = self.mapped.start;
        }
        self.replacement.truncate(self.written);
        if self.replacement.len() == range.len()
            && self.replacement == index.text_buffer().slice_bytes(range.clone())?
        {
            return None;
        }
        Some(FormatEdit {
            range,
            replacement: self.replacement,
            selection: oriented(self.mapped, backwards),
        })
    }
}
