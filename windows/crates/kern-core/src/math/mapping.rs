//! Byte boundaries for rendered text searches. Layout only calls the fast
//! renderer. A search can revisit just the expressions whose text changed.

use super::render_tokens;
use std::ops::Range;

/// Visit corresponding source and display ranges in order. `display` is
/// the result of [`super::normalize_latex`] for this exact slice. Single commands,
/// scripts and their arguments remain atomic. Unchanged text coalesces.
pub fn visit_latex(source: &str, display: &str, mut emit: impl FnMut(Range<usize>, Range<usize>)) {
    let trimmed = source.trim();
    let start = source.len() - source.trim_start().len();
    if trimmed == display {
        if !trimmed.is_empty() {
            emit(start..start + trimmed.len(), 0..display.len());
        }
        return;
    }
    let mut cursor = 0;
    // Only the spacing pass comes after token rendering. Adjacent
    // whitespace collapses into the same output, including LaTeX spacing
    // commands. Keep its whole source range in the editable segment.
    let mut pending: Option<(Range<usize>, Range<usize>)> = None;
    let mut exact = false;
    render_tokens(trimmed, 0, |span, text| {
        if span.depth != 0 {
            return;
        }
        let raw = span.raw;
        let token = &text[span.shown];
        if token.is_empty() {
            return;
        }
        let begin = cursor;
        for c in token.chars() {
            let next = display[cursor..].chars().next();
            if c.is_whitespace() {
                if let Some(space) = next.filter(|c| c.is_whitespace()) {
                    cursor += space.len_utf8();
                }
            } else {
                debug_assert_eq!(next, Some(c));
                if let Some(c) = next {
                    cursor += c.len_utf8();
                }
            }
        }
        let raw = start + raw.start..start + raw.end;
        if let Some((old, shown)) = &mut pending {
            if begin == cursor && token.chars().all(char::is_whitespace) {
                if display[shown.clone()].ends_with(char::is_whitespace) {
                    old.end = raw.end;
                    exact = false;
                }
                return;
            }
            if old.end == raw.start && exact && source[raw.clone()] == display[begin..cursor] {
                old.end = raw.end;
                shown.end = cursor;
                return;
            }
            emit(old.clone(), shown.clone());
        }
        exact = source[raw.clone()] == display[begin..cursor];
        pending = (begin != cursor).then_some((raw, begin..cursor));
    });
    if let Some((raw, shown)) = pending {
        emit(raw, shown);
    }
    debug_assert_eq!(cursor, display.len());
}

/// Resolve ordered, non-overlapping matches to the narrowest editable
/// source inside a rendered command. Generated parentheses, fraction
/// slashes and radicals have no corresponding literal text.
pub fn command_edits(
    source: &str,
    display: &str,
    hits: &[Range<usize>],
) -> Option<Vec<Range<usize>>> {
    if !source.starts_with('\\')
        || hits
            .iter()
            .any(|h| h.is_empty() || display.get(h.clone()).is_none())
        || hits.windows(2).any(|pair| pair[0].end > pair[1].start)
    {
        return None;
    }
    let mut out = Vec::with_capacity(hits.len());
    let rendered = map_tokens(source, hits, &mut out)?;
    if rendered != display {
        // Only whitespace normalization follows token rendering. If that
        // pass moved any boundaries, translate all hits together and
        // replay the same traversal once, regardless of nesting depth.
        let expanded = expand_spaces(&rendered, display, hits)?;
        out.clear();
        map_tokens(source, &expanded, &mut out)?;
    }
    (out.len() == hits.len()).then_some(out)
}

fn map_tokens(source: &str, hits: &[Range<usize>], out: &mut Vec<Range<usize>>) -> Option<String> {
    let mut single = false;
    // A hit can start in one literal, cover a whole command, and end
    // in another literal of the same operand. Keep one pending start per
    // level. Both source and display must be contiguous: crossing braces
    // or a generated separator can never produce a literal source edit.
    #[derive(Clone, Copy)]
    struct Pending {
        index: usize,
        start: usize,
        raw_end: usize,
        shown_end: usize,
    }
    let mut pending = [None::<Pending>; super::MAX_DEPTH + 2];
    let rendered = render_tokens(source, 0, |token, text| {
        let raw = token.raw;
        let shown = token.shown;
        if token.depth == 0 {
            single = raw == (0..source.len());
            return;
        }
        if out.len() == hits.len() || shown.is_empty() {
            return;
        }
        // Descendants arrive before the enclosing command. Prefer an
        // exact match on the operand so its wrapper survives the change.
        let exact = source[raw.clone()] == text[shown.clone()];
        let partial = &mut pending[token.depth];
        while let Some(hit) = hits.get(out.len()) {
            if hit.start >= shown.end || hit.end <= shown.start {
                break;
            }
            let first = if hit.start < shown.start {
                let Some(before) = *partial else {
                    break;
                };
                if before.index != out.len()
                    || before.raw_end != raw.start
                    || before.shown_end != shown.start
                {
                    break;
                }
                before.start
            } else if hit.start == shown.start || exact {
                raw.start + (hit.start - shown.start)
            } else {
                break;
            };
            if hit.end > shown.end {
                *partial = Some(Pending {
                    index: out.len(),
                    start: first,
                    raw_end: raw.end,
                    shown_end: shown.end,
                });
                break;
            }
            let end = if hit.end == shown.end {
                raw.end
            } else if exact {
                raw.start + (hit.end - shown.start)
            } else {
                break;
            };
            out.push(first..end);
        }
    });
    single.then_some(rendered)
}

/// Recover the outer byte boundaries of each hit when extra spaces
/// collapsed between command tokens. Non-space text must still agree.
fn expand_spaces(
    rendered: &str,
    display: &str,
    hits: &[Range<usize>],
) -> Option<Vec<Range<usize>>> {
    let mut cursor = 0;
    let mut spans: Vec<Range<usize>> = Vec::with_capacity(hits.len());
    let mut start = 0;
    for (i, ch) in rendered.char_indices() {
        let next = display[cursor..].chars().next();
        if ch.is_whitespace() && !next.is_some_and(char::is_whitespace) {
            // The displayed trailing space of a match owns the entire
            // collapsed run, including spaces produced by commands.
            if let Some(last) = spans.last_mut() {
                if last.end == i && display[..cursor].ends_with(char::is_whitespace) {
                    last.end += ch.len_utf8();
                }
            }
            continue;
        }
        let next = next?;
        if ch != next && !(ch.is_whitespace() && next.is_whitespace()) {
            return None;
        }
        let hit = hits.get(spans.len());
        if hit.is_some_and(|h| cursor == h.start) {
            start = i;
        }
        cursor += next.len_utf8();
        if hit.is_some_and(|h| cursor == h.end) {
            spans.push(start..i + ch.len_utf8());
        }
    }
    (cursor == display.len() && spans.len() == hits.len()).then_some(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize_latex;

    #[test]
    fn editing_mixed_operands_preserves_outer_commands_and_spacing() {
        for (source, visible, query, expected) in [
            (r"\sqrt{a b    c}", "√(a b c)", "b ", "b    "),
            (r"\sqrt{a b  \quad c}", "√(a b c)", "b ", r"b  \quad "),
            (
                r"\frac{ α }{β + \alpha + λ}",
                "(α)⁄(β + α + λ)",
                "β + α",
                r"β + \alpha",
            ),
            (r"\sqrt[5]{\text{x \& y}}", "⁵√(x & y)", "y", "y"),
            (
                r"\sqrt{\text{red \& blue}}",
                "√(red & blue)",
                " & ",
                r" \& ",
            ),
            (
                r"\frac { 1 } { ab  + x }",
                "(1)⁄(ab + x)",
                "ab + x",
                "ab  + x",
            ),
            (
                r"\frac{\frac{a}{b}}{z}",
                "((a)⁄(b))⁄(z)",
                "(a)⁄(b)",
                r"\frac{a}{b}",
            ),
            (r"\sqrt{a+\alpha+b}", "√(a+α+b)", "+α+", r"+\alpha+"),
            (
                r"\sqrt{ab+\mathbf{abc}+def}",
                "√(ab+abc+def)",
                "b+abc+de",
                r"b+\mathbf{abc}+de",
            ),
        ] {
            assert_eq!(normalize_latex(source), visible, "{source}");
            let i = visible.find(query).unwrap();
            let hit = i..i + query.len();
            let edits = command_edits(source, visible, std::slice::from_ref(&hit))
                .unwrap_or_else(|| panic!("could not map {query} in {source}"));
            assert_eq!(&source[edits[0].clone()], expected, "{source}");
        }
    }

    #[test]
    fn synthetic_characters_and_compact_operands_are_not_literal_ranges() {
        for (source, query) in [
            (r"\frac{x}{x}", "⁄"),
            (r"\frac{a}{b}", "a)⁄(b"),
            (r"\sqrt{\frac{a}{b}}", "√"),
            (r"\sqrt[3]{5}", "³"),
            (r"\frac12", "1"),
            (r"\sqrt2", "2"),
            (r"\frac{a}2", "2"),
        ] {
            let visible = normalize_latex(source);
            let i = visible.find(query).unwrap();
            let hit = i..i + query.len();
            assert_eq!(
                command_edits(source, &visible, std::slice::from_ref(&hit)),
                None,
                "{source}"
            );
        }
    }

    #[test]
    fn many_nested_matches_keep_correct_utf8_byte_offsets() {
        let source = format!(
            r"\sqrt{{{}}}",
            r"\frac{\mathbf{한글}}{\sqrt[3]{한글}}".repeat(8192)
        );
        let display = normalize_latex(&source);
        let ranges = |text: &str| {
            text.match_indices("한글")
                .map(|(i, word)| i..i + word.len())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            command_edits(&source, &display, &ranges(&display)).unwrap(),
            ranges(&source)
        );
    }

    #[test]
    fn token_ranges_follow_the_normalized_bytes() {
        for s in [
            r" x^2 + y^2 ",
            r"\frac{x}{a} + x^2",
            r"x\quad \, z",
            r"\sqrt{\alpha + y}",
            r" \{ }",
            r"\left.\mathbf{x} \right.",
            " x   \n y \n\n\n z\n",
            r"\text{a   b} + λ",
            r"\phantom{foo}",
        ] {
            let text = normalize_latex(s);
            let mut original = 0;
            let mut covered = 0;
            visit_latex(s, &text, |raw, shown| {
                assert!(raw.start >= original && !raw.is_empty());
                assert!(!s[raw.clone()].is_empty());
                assert_eq!(shown.start, covered);
                assert!(!text[shown.clone()].is_empty());
                original = raw.end;
                covered = shown.end;
            });
            assert_eq!(covered, text.len());
        }
    }
}
