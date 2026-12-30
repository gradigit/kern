//! Markdown export operates on an immutable document snapshot. It shares
//! block ownership, task recognition and reference resolution with the
//! renderer. Source outside the selected marker ranges is copied verbatim.
use crate::{
    block_index::{fence_close, fence_open, parse_list_marker, Prefix},
    decoration::DocumentDecorator,
    Block, BlockIndex, BlockKind, BlockMarkerRole as Role, CalloutKind, ContainerKind,
    DecorationPiece, DocumentOptions, PieceKind, TextBuffer,
};
use std::ops::Range;

/// Extension handling for the exported copy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExportStyle {
    /// Keep Kern list markers, spacing, task styles and callouts.
    Kern,
    /// GFM with Kern task and callout extensions.
    #[default]
    Gfm,
    /// Use Unicode checkboxes for heading and numbered tasks.
    Portable,
    /// Convert heading and numbered tasks to bullet tasks.
    Lint,
}

/// Export never changes the open document, its path or the saved revision.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExportOptions {
    /// Markdown dialect and extension preferences.
    pub style: ExportStyle,
    /// Leave the numbers on ordinary ordered items as typed.
    pub preserve_numbers: bool,
    /// Interpret the same task extensions as the editor.
    pub document: DocumentOptions,
}

/// Produce an export of the given buffer. The caller can send a cheap
/// rope snapshot to a worker even when the current view is raw Markdown.
pub fn export_markdown(buffer: &TextBuffer, options: ExportOptions) -> String {
    // Use whole logical blocks. A very long fence may span many layout
    // pages, but has only one pair of delimiters.
    let index =
        BlockIndex::from_buffer(buffer.clone(), false, 0, false).with_options(options.document);
    render(&index, options)
}

/// Reuse an editor's block index for synchronous full-document copies.
/// A source view or paged construct needs the logical Markdown scan used
/// for file export, including a single pair of delimiters per fence.
pub fn export_index(index: &BlockIndex, options: ExportOptions) -> String {
    if index.is_source()
        || index.options() != options.document
        || index
            .blocks()
            .iter()
            .any(|b| b.leaf.is_page() || !b.starts_block() || !b.ends_block())
    {
        export_markdown(index.text_buffer(), options)
    } else {
        render(index, options)
    }
}

fn render(index: &BlockIndex, options: ExportOptions) -> String {
    let buffer = index.text_buffer();
    let mut output = String::with_capacity(buffer.len_bytes());
    let mut writer = Writer {
        options,
        numbering: Numbering::default(),
        offsets: Vec::new(),
        edits: Vec::new(),
        pieces: Vec::new(),
        decorator: DocumentDecorator::default(),
    };
    let last = index
        .visit_block_sources(0..index.blocks().len(), |pos, start, gap, raw| {
            if !gap.is_empty() {
                writer.numbering.next.clear();
                output.push_str(gap);
            }
            writer.block(index, pos, start, raw, &mut output);
            true
        })
        .expect("complete export pass");
    if last < buffer.len_bytes() {
        for chunk in buffer.snapshot().byte_slice(last..).chunks() {
            output.push_str(chunk);
        }
    }
    output
}

#[derive(Default)]
struct Numbering {
    next: Vec<u64>,
    quotes: usize,
}

impl Numbering {
    fn number(&mut self, depth: usize, typed: u64, task: bool) -> u64 {
        if task {
            // Ordered tasks use their own explicit number. An ordinary
            // ordered list following a task starts a fresh sequence.
            self.next.clear();
            return typed;
        }
        self.next.truncate(depth + 1);
        if self.next.len() <= depth {
            self.next.resize(depth, 1);
            self.next.push(typed);
        }
        let value = self.next[depth];
        self.next[depth] += 1;
        value
    }
}

/// Only these byte sequences can introduce task boxes or callouts.
/// Look through the entire block, including continuation lines. The
/// decorator remains responsible for position, nesting and link precedence.
fn possible_extension(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    memchr::memchr_iter(b'[', bytes).any(|i| {
        matches!(
            &bytes[i + 1..],
            [b']' | b'!', ..] | [b' ' | b'x' | b'X', b']', ..]
        )
    })
}

// List prefixes consist only of ASCII marker punctuation and indentation.
fn advance(column: usize, prefix: &str) -> usize {
    prefix.bytes().fold(column, |at, byte| {
        if byte == b'\t' {
            at + 4 - at % 4
        } else {
            at + 1
        }
    })
}

/// A shorter bullet must not pull the first block outside the item into
/// it. Test the leading columns of subsequent blocks only for a shrinking
/// marker. Stop at the first sibling or parent. The wide body of a code
/// block never needs to be read for this check.
fn would_extend(index: &BlockIndex, pos: usize, level: usize, reduction: usize) -> bool {
    let path = index.blocks()[pos].container_path();
    let width = usize::from(path[level].width);
    let rope = index.text_buffer().snapshot();
    // Up to 17 ASCII columns per parent, plus the current item.
    let limit = (level + 1) * 17;
    let mut scratch = String::new();
    for block in &index.blocks()[pos + 1..] {
        let start = block.range.start;
        let prefix = rope.slice(start..block.range.end.min(start + limit));
        let line = prefix.as_str().unwrap_or_else(|| {
            scratch.clear();
            scratch.extend(prefix.chunks());
            &scratch
        });
        let bytes = line.as_bytes();
        let mut at = Prefix::default();
        for c in &path[..level] {
            let next = match c.kind {
                ContainerKind::List { .. } => at.continuation(bytes, *c),
                ContainerKind::BlockQuote => at.quote(bytes).map(|(_, next)| next),
            };
            let Some(next) = next else { return false };
            at = next;
        }
        let indent = at.indent(bytes, width).column - at.column;
        if indent < width {
            return indent >= width.saturating_sub(reduction);
        }
    }
    false
}

struct Writer {
    options: ExportOptions,
    numbering: Numbering,
    // Difference between old and new widths at every container level.
    // Continuation paragraphs and nested lists follow their actual parent.
    offsets: Vec<isize>,
    edits: Vec<(Range<usize>, String)>,
    pieces: Vec<DecorationPiece>,
    decorator: DocumentDecorator,
}

impl Writer {
    fn block(&mut self, index: &BlockIndex, pos: usize, start: usize, raw: &str, out: &mut String) {
        let block = &index.blocks()[pos];
        let path = block.container_path();
        self.offsets.resize(path.len(), 0);
        let quotes = path
            .iter()
            .filter(|c| c.kind == ContainerKind::BlockQuote)
            .count();
        if quotes != self.numbering.quotes || path.len() == quotes {
            self.numbering.next.clear();
            self.numbering.quotes = quotes;
        }
        let first = raw.lines().next().unwrap_or_default();
        let gfm = self.options.style != ExportStyle::Kern;

        // Only a checkbox or callout candidate needs inline parsing. The
        // decoration pass excludes link references, code and escaped syntax.
        self.pieces.clear();
        let base = if matches!(block.leaf, BlockKind::AtxHeading(_) | BlockKind::Paragraph)
            && possible_extension(raw)
        {
            self.decorator.block(
                index,
                pos,
                start,
                raw,
                index.definitions(),
                &mut self.pieces,
            );
            start
        } else {
            0
        };

        let mut list_task = None;
        if path.len() > quotes {
            list_task = self.list(index, pos, first, base);
            if self.offsets.iter().any(|&d| d != 0) {
                let mut at = 0;
                for line in raw.split_inclusive('\n') {
                    self.reindent(block, line.trim_end_matches(['\r', '\n']), at);
                    at += line.len();
                }
            }
        }
        self.extensions(block, raw, base, list_task);
        if gfm {
            match block.leaf {
                BlockKind::FencedCode => self.fence(block, raw, first),
                BlockKind::ThematicBreak => {
                    let start = Prefix::content(first, path).byte;
                    if let Some(marker) = first.get(start..) {
                        if !matches!(marker, "---" | "***" | "___") {
                            self.edits.push((start..first.len(), "---".into()));
                        }
                    }
                }
                _ => {}
            }
        }
        self.edits.sort_unstable_by_key(|(r, _)| (r.start, r.end));
        let mut from = 0;
        for (range, value) in self.edits.drain(..) {
            debug_assert!(
                from <= range.start,
                "overlapping export edits in {:?}: {from} {range:?}",
                block.leaf
            );
            if range.start < from {
                continue;
            }
            out.push_str(&raw[from..range.start]);
            out.push_str(&value);
            from = range.end;
        }
        out.push_str(&raw[from..]);
    }

    /// Canonicalize list markers and track the type of the checkbox (if any)
    /// immediately following the innermost explicit item.
    fn list(
        &mut self,
        index: &BlockIndex,
        pos: usize,
        first: &str,
        base: usize,
    ) -> Option<(usize, Option<u64>)> {
        let path = index.blocks()[pos].container_path();
        let mut result = None;
        let mut quotes = 0;
        let gfm = self.options.style != ExportStyle::Kern;
        Prefix::walk(first, path, |level, at, content, item| {
            let Some(item) = item else {
                quotes += 1;
                self.offsets[level] = 0;
                return;
            };
            // The new item's children cannot inherit its sibling's offsets.
            self.offsets[level..].fill(0);
            let span = at.byte..content.byte;
            let task = item.task
                && self.pieces.iter().any(|p| {
                    p.range.start == base + span.end
                        && matches!(
                            p.kind,
                            PieceKind::HiddenBlock {
                                role: Role::TaskBox { .. }
                            }
                        )
                });
            let old = &first[span.clone()];
            let body = old.trim_end_matches([' ', '\t']);
            let padding = if gfm && body.len() < old.len() {
                " "
            } else {
                &old[body.len()..]
            };
            let mut replacement = if item.ordered {
                let n = if self.options.preserve_numbers {
                    item.start
                } else {
                    self.numbering.number(level - quotes, item.start, task)
                };
                if task {
                    result = Some((span.end, Some(n)));
                }
                if task && self.options.style == ExportStyle::Lint {
                    "- ".into()
                } else if self.options.preserve_numbers
                    || (n == item.start
                        && body.ends_with('.')
                        && (body.len() == 2 || !body.starts_with('0')))
                {
                    if padding == &old[body.len()..] {
                        return;
                    }
                    format!("{body}{padding}")
                } else {
                    format!("{n}.{padding}")
                }
            } else {
                self.numbering.next.clear();
                if task {
                    result = Some((span.end, None));
                }
                if !gfm || matches!(old, "-" | "- ") {
                    return;
                }
                format!("-{padding}")
            };
            // Only the first column of a split tab belongs to the
            // marker. Put the rest back in front of the code.
            if gfm {
                replacement.push_str(&"   "[..content.extra]);
            }
            let width = if content.byte == first.len() {
                // Empty items always use one virtual padding column.
                replacement.trim_end_matches([' ', '\t']).len() + 1
            } else {
                advance(at.column, &replacement) - at.column
            };
            let old_width = content.column + content.extra - at.column;
            if width < old_width && would_extend(index, pos, level, old_width - width) {
                // Padding is limited to four columns. Retain the authored
                // number if it cannot be shortened without capturing text.
                if old_width - width > 3 || content.byte == first.len() {
                    return;
                }
                replacement.push_str(&"   "[..old_width - width]);
            } else {
                self.offsets[level] = width as isize - old_width as isize;
            }
            if replacement != old {
                self.edits.push((span, replacement));
            }
        });
        result
    }

    // A continuation can use different bytes to reach the column
    // established by the opening list item. Consume adjacent list levels
    // together since one physical tab can pay for more than one level.
    fn reindent(&mut self, block: &Block, line: &str, start: usize) {
        let bytes = line.as_bytes();
        let mut from = Prefix::default();
        let mut pos = from;
        let mut shift = 0;
        for (level, c) in block.container_path().iter().enumerate() {
            if matches!(c.kind, ContainerKind::List { .. }) {
                if let Some(next) = pos.continuation(bytes, *c) {
                    pos = next;
                    shift += self.offsets[level];
                    continue;
                }
            }
            if shift != 0 {
                self.align(start, from, pos.marker(bytes).unwrap_or(pos), shift);
                shift = 0;
            }
            let next = match c.kind {
                ContainerKind::BlockQuote => pos.quote(bytes).map(|(_, p)| p),
                ContainerKind::List { .. } => pos
                    .marker(bytes)
                    .and_then(|p| parse_list_marker(line, p))
                    .map(|m| m.content),
            };
            let Some(content) = next else { return };
            pos = content;
            from = pos;
        }
        if shift != 0 {
            // Keep any literal tabs beyond the four code columns.
            match block.semantic_leaf() {
                BlockKind::IndentedCode => pos = pos.indent(bytes, 4),
                BlockKind::FencedCode | BlockKind::HtmlBlock | BlockKind::ThematicBreak => {}
                _ => pos = pos.marker(bytes).unwrap_or(pos),
            }
            self.align(start, from, pos, shift);
        }
    }

    fn align(&mut self, start: usize, from: Prefix, to: Prefix, shift: isize) {
        let width = to.column + to.extra - (from.column + from.extra);
        self.edits.push((
            start + from.byte..start + to.byte,
            " ".repeat(width.saturating_add_signed(shift)),
        ));
    }

    fn extensions(
        &mut self,
        block: &Block,
        raw: &str,
        base: usize,
        list_task: Option<(usize, Option<u64>)>,
    ) {
        let style = self.options.style;
        let heading = matches!(block.leaf, BlockKind::AtxHeading(_));
        let mut heading_task = false;
        let mut hashes = Vec::new();
        for piece in &self.pieces {
            let PieceKind::HiddenBlock { role } = piece.kind else {
                continue;
            };
            let span = piece.range.start - base..piece.range.end - base;
            let replacement = match role {
                Role::HeadingHash if heading && style == ExportStyle::Lint => {
                    hashes.push(span);
                    continue;
                }
                Role::TaskBox { checked } => {
                    let linked = list_task.filter(|(at, _)| *at == span.start);
                    let ordered = linked.and_then(|(_, n)| n);
                    let glyph = if checked { "☑" } else { "☐" };
                    let box_ = if checked { "[x]" } else { "[ ]" };
                    let gap = if raw
                        .get(span.end..)
                        .is_some_and(|s| !s.is_empty() && !s.starts_with(['\r', '\n']))
                    {
                        " "
                    } else {
                        ""
                    };
                    heading_task |= heading;
                    match style {
                        ExportStyle::Portable if heading || ordered.is_some() => {
                            format!("{glyph}{gap}")
                        }
                        ExportStyle::Lint if heading => format!("- {box_}{gap}"),
                        ExportStyle::Lint if ordered.is_some() => {
                            format!("{box_} {}.{gap}", ordered.unwrap())
                        }
                        _ if linked.is_none() && !heading && style != ExportStyle::Kern => {
                            format!("- {box_}{gap}")
                        }
                        _ => format!("{box_}{gap}"),
                    }
                }
                Role::Callout(kind) => {
                    if matches!(style, ExportStyle::Portable | ExportStyle::Lint) {
                        String::new()
                    } else {
                        let name = match kind {
                            CalloutKind::Note => "NOTE",
                            CalloutKind::Tip => "TIP",
                            CalloutKind::Success => "SUCCESS",
                            CalloutKind::Warning => "WARNING",
                            CalloutKind::Caution => "CAUTION",
                            CalloutKind::Important => "IMPORTANT",
                        };
                        let suffix = raw[span.clone()]
                            .trim_end()
                            .chars()
                            .last()
                            .filter(|c| matches!(c, '+' | '-'))
                            .map_or("", |ch| if ch == '+' { "+" } else { "-" });
                        let gap = if raw[span.clone()].ends_with([' ', '\t']) {
                            " "
                        } else {
                            ""
                        };
                        format!("[!{name}]{suffix}{gap}")
                    }
                }
                _ => continue,
            };
            if replacement != raw[span.clone()] {
                self.edits.push((span, replacement));
            }
        }
        if heading_task {
            self.edits
                .extend(hashes.into_iter().map(|r| (r, String::new())));
        }
    }

    fn fence(&mut self, block: &Block, raw: &str, first: &str) {
        let Some(open) = first.find(['~', '`']) else {
            return;
        };
        let Some((ch, len)) = fence_open(&first[open..]) else {
            return;
        };
        if first[open + len..].contains('`') {
            return;
        }
        let trimmed = raw.trim_end_matches(['\n', '\r']);
        let Some((before, last)) = trimmed.rsplit_once('\n') else {
            return;
        };
        let prefix = Prefix::content(last, block.container_path());
        let Some(marker) = prefix.marker(last.as_bytes()) else {
            return;
        };
        let end = marker.byte;
        if !fence_close(&last[end..], ch, len) {
            return;
        }
        let close = before.len() + 1 + end;
        let close_len = last[end..].trim_end_matches([' ', '\t']).len();
        let mut longest = 0;
        let mut run = 0;
        for byte in before.as_bytes()[first.len()..].iter().copied() {
            run = if byte == b'`' { run + 1 } else { 0 };
            longest = longest.max(run);
        }
        let width = len.max(longest + 1);
        if ch != b'`' || width != len || close_len != len {
            self.edits.push((open..open + len, "`".repeat(width)));
            self.edits
                .push((close..close + close_len, "`".repeat(width)));
        }
    }
}
