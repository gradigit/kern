//! Markdown hard breaks and the editor's bare HTML line separator.
//! Only visible text owns these spellings. Literal code, escapes, math,
//! destinations, and the revealed source line retain their bytes.
use super::{BlockKind, DecorationPiece, PieceKind, Reveal, StyleSet};
use memchr::{memchr, memchr2_iter, memrchr};

fn escaped(bytes: &[u8], at: usize) -> bool {
    at > 0
        && bytes[at - 1] == b'\\'
        && bytes[..at]
            .iter()
            .rev()
            .take_while(|&&b| b == b'\\')
            .count()
            % 2
            == 1
}

/// Same bare, case-insensitive tags as NativeMarkdownCodec. Attributes
/// are not part of the syntax. Never consume a physical line separator.
fn html_end(source: &str, at: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if !bytes.get(at + 1..at + 3)?.eq_ignore_ascii_case(b"br") || escaped(bytes, at) {
        return None;
    }
    let skip = |c: char| c.is_whitespace() && c != '\r' && c != '\n';
    let mut suffix = source[at + 3..].trim_start_matches(skip);
    if let Some(rest) = suffix.strip_prefix('/') {
        suffix = rest.trim_start_matches(skip);
    }
    suffix
        .starts_with('>')
        .then_some(source.len() - suffix.len() + 1)
}

pub(crate) fn standalone_break(line: &str) -> bool {
    line.starts_with('<') && html_end(line, 0).is_some_and(|end| line[end..].trim().is_empty())
}

// NativeMarkdownCodec leaves trailing markers literal while typing an
// unmatched backtick. Scan only a line with an actual marker candidate.
fn open_code(index: &crate::BlockIndex, starts_line: bool, base: usize, head: &[u8]) -> bool {
    let ticks = |line: &[u8]| memchr::memchr_iter(b'`', line).count();
    if let Some(lf) = memrchr(b'\n', head) {
        return ticks(&head[lf + 1..]) % 2 == 1;
    }
    let mut count = ticks(head);
    if !starts_line {
        let buffer = index.text_buffer();
        let line = buffer.line_start_at(buffer.byte_to_char(base));
        if let Some(chunks) = buffer.chunks_in(buffer.char_to_byte(line)..base) {
            count += chunks.map(|s| ticks(s.as_bytes())).sum::<usize>();
        }
    }
    count % 2 == 1
}

fn marker_start(bytes: &[u8], lf: usize) -> Option<usize> {
    let end = if lf > 0 && bytes[lf - 1] == b'\r' {
        lf - 1
    } else {
        lf
    };
    if end == 0 {
        return None;
    }
    let start = match bytes[end - 1] {
        b'\\' if escaped(bytes, end) => end - 1,
        b'\t' => end - 1,
        b' ' if end >= 2 && bytes[end - 2] == b' ' => {
            end - bytes[..end]
                .iter()
                .rev()
                .take_while(|&&b| b == b' ')
                .count()
        }
        _ => return None,
    };
    Some(start)
}

pub(super) fn apply(
    index: &crate::BlockIndex,
    position: usize,
    source: &str,
    base: usize,
    reveal: Reveal,
    pieces: &mut Vec<DecorationPiece>,
) {
    let block = &index.blocks()[position];
    let leaf = block.semantic_leaf();
    if !matches!(
        leaf,
        BlockKind::Paragraph
            | BlockKind::AtxHeading(_)
            | BlockKind::SetextHeading(_)
            | BlockKind::Table
    ) {
        return;
    }
    let cell = leaf == BlockKind::Table;
    let bytes = source.as_bytes();
    let revealed = reveal
        .caret
        .and_then(|at| {
            // Long logical lines may occupy many layout pages. Reveal
            // the full physical line even if the caret is on another page.
            let near = at.clamp(base, base + bytes.len());
            if at != near {
                if !matches!(block.kind, BlockKind::TextPage) {
                    return None;
                }
                let buffer = index.text_buffer();
                let line = |pos| buffer.char_to_line(buffer.byte_to_char(pos));
                if line(at) != line(near) {
                    return None;
                }
            }
            Some(near)
        })
        .map(|at| {
            let n = at - base;
            let from = memrchr(b'\n', &bytes[..n]).map_or(0, |p| p + 1);
            let to = memchr(b'\n', &bytes[n..]).map_or(bytes.len(), |p| n + p + 1);
            from..to
        });
    let mut spans = Vec::new();
    let mut owner = 0;
    for i in memchr2_iter(b'<', b'\n', bytes) {
        let span = if bytes[i] == b'<' {
            let Some(end) = html_end(source, i) else {
                continue;
            };
            i..end
        } else {
            if cell {
                continue;
            }
            let Some(start) = marker_start(bytes, i) else {
                continue;
            };
            if open_code(index, block.starts_line(), base, &bytes[..start]) {
                continue;
            }
            start..i + 1
        };
        if revealed.as_ref().is_some_and(|r| r.contains(&i)) {
            continue;
        }
        let span = base + span.start..base + span.end;
        while owner < pieces.len() && pieces[owner].range.end <= span.start {
            owner += 1;
        }
        let Some(piece) = pieces.get(owner) else {
            break;
        };
        if piece.range.end >= span.end
            && matches!(piece.kind, PieceKind::Text{styles}
            if !styles.contains(StyleSet::CODE) && !styles.contains(StyleSet::MATH)
                && !styles.contains(StyleSet::AUTOLINK) && !styles.contains(StyleSet::MARKER))
        {
            spans.push(span);
        }
    }
    if spans.is_empty() {
        return;
    }
    let mut out = Vec::with_capacity(pieces.len() + spans.len() * 2);
    let mut remaining = spans.into_iter().peekable();
    for mut piece in pieces.drain(..) {
        while let Some(span) = remaining.next_if(|r| r.start < piece.range.end) {
            if span.start > piece.range.start {
                out.push(DecorationPiece {
                    range: piece.range.start..span.start,
                    kind: piece.kind.clone(),
                });
            }
            piece.range.start = span.end;
            out.push(DecorationPiece {
                range: span,
                kind: PieceKind::MarkdownBreak { cell },
            });
        }
        if !piece.range.is_empty() {
            out.push(piece);
        }
    }
    *pieces = out;
}
