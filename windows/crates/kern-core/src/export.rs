//! Markdown export operates on an immutable document snapshot. It shares
//! block ownership, task recognition and reference resolution with the
//! renderer. Source outside the selected marker ranges is copied verbatim.
use crate::{
    block_index::{fence_close, fence_open, parse_list_marker},
    decoration::{container_markers, DocumentDecorator},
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
            list_task = self.list(block, first, base);
            if self.offsets.iter().any(|&d| d != 0) {
                let mut at = 0;
                for line in raw.split_inclusive('\n') {
                    for (level, c) in path.iter().enumerate() {
                        let delta = self.offsets[level];
                        if delta == 0
                            || (at == 0
                                && first
                                    .as_bytes()
                                    .get(c.marker_indent)
                                    .is_some_and(|b| !b.is_ascii_whitespace()))
                        {
                            continue;
                        }
                        let Some(space) = line.get(c.marker_indent..c.content_indent) else {
                            continue;
                        };
                        if !space.bytes().all(|b| matches!(b, b' ' | b'\t')) {
                            continue;
                        }
                        let end = at + c.content_indent;
                        if delta > 0 {
                            self.edits.push((end..end, " ".repeat(delta as usize)));
                        } else {
                            self.edits.push((
                                end - delta.unsigned_abs().min(space.len())..end,
                                String::new(),
                            ));
                        }
                    }
                    at += line.len();
                }
            }
        }
        self.extensions(block, raw, base, list_task);
        if gfm {
            match block.leaf {
                BlockKind::FencedCode => self.fence(block, raw, first),
                BlockKind::ThematicBreak => {
                    let start = path.last().map_or(0, |c| c.content_indent).min(first.len());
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
    fn list(&mut self, block: &Block, first: &str, base: usize) -> Option<(usize, Option<u64>)> {
        let path = block.container_path();
        let mut result = None;
        let mut depth = 0;
        let mut markers = container_markers(first, path)
            .into_iter()
            .filter(|(_, role)| *role == Role::ListMarker)
            .peekable();
        for (level, c) in path.iter().enumerate() {
            let ContainerKind::List { .. } = c.kind else {
                self.offsets[level] = 0;
                continue;
            };
            let here = depth;
            depth += 1;
            let Some((span, _)) = markers.next_if(|(range, _)| range.start == c.marker_indent)
            else {
                continue;
            };
            self.offsets.truncate(level + 1);
            self.offsets.resize(path.len(), 0);
            self.offsets[level] = 0;
            let Some(marker) = parse_list_marker(first, span.start) else {
                continue;
            };
            let task = self.pieces.iter().any(|p| {
                p.range.start == base + span.end
                    && matches!(
                        p.kind,
                        PieceKind::HiddenBlock {
                            role: Role::TaskBox { .. }
                        }
                    )
            });
            let gfm = self.options.style != ExportStyle::Kern;
            let old = &first[span.clone()];
            let body = old.trim_end_matches([' ', '\t']);
            let padding = if gfm && body.len() < old.len() {
                " "
            } else {
                &old[body.len()..]
            };
            let replacement = if marker.ordered {
                let n = if self.options.preserve_numbers {
                    marker.start
                } else {
                    self.numbering.number(here, marker.start, task)
                };
                if task {
                    result = Some((span.end, Some(n)));
                }
                if task && self.options.style == ExportStyle::Lint {
                    "- ".into()
                } else if self.options.preserve_numbers {
                    format!("{body}{padding}")
                } else {
                    format!("{n}.{padding}")
                }
            } else {
                self.numbering.next.clear();
                if task {
                    result = Some((span.end, None));
                }
                if !gfm {
                    continue;
                }
                format!("-{padding}")
            };
            self.offsets[level] = replacement.len() as isize - span.len() as isize;
            if replacement != old {
                self.edits.push((span, replacement));
            }
        }
        result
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
        let pos = crate::decoration::content_start(last, block.container_path());
        let end = crate::block_index::skip_spaces(last.as_bytes(), pos, 3);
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
