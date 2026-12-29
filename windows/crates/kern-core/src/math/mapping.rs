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
    render_tokens(trimmed, 0, |raw, token| {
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

/// Recover edit ranges inside the braced arguments of one rendered
/// command. Generated separators (division signs, radicals, operand
/// parentheses) have no literal counterpart. In that case the caller
/// must rewrite the changed token using its displayed characters.
pub fn command_edits(
    source: &str,
    display: &str,
    hits: &[Range<usize>],
) -> Option<Vec<Range<usize>>> {
    use super::{push_operand, render, render_text, skip_spaces, take_group};
    let rest = source.strip_prefix('\\')?;
    let end = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
    let name = &rest[..end];
    let mut arg = skip_spaces(source, end + 1);
    let mut text = false;
    let mut shown = String::new();
    let mut operands = 1;
    let mut wrap = false;
    match name {
        "frac" | "dfrac" | "tfrac" | "cfrac" => {
            operands = 2;
            wrap = true;
        }
        "sqrt" => {
            shown.push('√');
            wrap = true;
        }
        "text" | "textrm" | "textnormal" | "mbox" | "operatorname" => text = true,
        "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "boldsymbol" | "bm" => {}
        "textcolor" => arg = take_group(source, arg)?.2,
        _ => return None,
    }
    let mut out = Vec::with_capacity(hits.len());
    for operand in 0..operands {
        if operand != 0 {
            shown.push('/');
        }
        let (inner, close, next) = take_group(source, arg)?;
        let raw_start = close - inner.len();
        arg = next;
        let body = if text {
            render_text(inner)
        } else {
            render(inner, 1)
        };
        let before = shown.len();
        if wrap {
            push_operand(&mut shown, &body);
        } else {
            shown.push_str(&body);
        }
        let beginning = before + usize::from(shown.len() > before + body.len());
        if hits.get(out.len()).is_some_and(|h| h.start < beginning) {
            return None;
        }
        let through = beginning + body.len();
        let mut emit = |raw: Range<usize>, local: Range<usize>| {
            let start = beginning + local.start;
            let end = beginning + local.end;
            while let Some(hit) = hits
                .get(out.len())
                .filter(|h| h.start >= start && h.end <= end)
            {
                let first = raw_start + raw.start;
                if hit.start == start && hit.end == end {
                    out.push(first..raw_start + raw.end);
                } else if inner[raw.clone()] == body[local.clone()] {
                    out.push(first + (hit.start - start)..first + (hit.end - start));
                } else {
                    break;
                }
            }
        };
        if body == inner {
            emit(0..inner.len(), 0..inner.len());
        } else if !text && super::normalize_latex(inner) == body {
            visit_latex(inner, &body, emit);
        }
        if hits.get(out.len()).is_some_and(|h| h.start < through) {
            return None;
        }
    }
    (out.len() == hits.len() && arg == source.len() && shown == display).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize_latex;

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
