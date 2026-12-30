//! Portable LaTeX-to-Unicode math normalizer.
//!
//! The editor's WYSIWYG math is an approximation, not a TeX engine: the
//! Markdown source stays canonical and [`normalize_latex`] turns one formula's
//! LaTeX into readable Unicode text that a plain text renderer can draw with a
//! math style. The macOS Kern does the same with `MathTextRenderer`; this is
//! the portable Rust implementation.
//!
//! # Contract
//!
//! - **Never panics.** Any `&str` is valid input: malformed commands, stray
//!   braces, control characters and multi-megabyte junk all return a string.
//! - **Unbalanced braces fall back.** When braces do not balance (escaped
//!   `\{` / `\}` do not count), the trimmed source is returned unchanged
//!   instead of a half-substituted formula.
//! - **Bounded nesting.** Render disjoint command arguments once. At the
//!   nesting limit, preserve the remaining argument literally.
//! - **Idempotent on normal text.** For balanced input,
//!   `normalize(normalize(x)) == normalize(x)` holds for balanced input whose
//!   literal text does not itself spell script markers (see the tests for the
//!   documented exceptions around `^`/`_` inside `\text{...}`).
//! - **Deterministic.** No environment, locale or randomness is consulted.
//!
//! # Mapping table
//!
//! | LaTeX | Unicode | Notes |
//! |---|---|---|
//! | `\frac{a}{b}`, `\dfrac`, `\tfrac` | `(a)⁄(b)` | braced operands stay grouped, `\frac12` stays `1/2` |
//! | `\sqrt{x}` | `√(x)` | `\sqrt[3]{x}` is `³√(x)` |
//! | `\alpha`..`\omega`, uppercase Greek | `α`..`ω`, `Γ`..`Ω` | full table below |
//! | `\times \cdot \div \pm \mp` | `× ⋅ ÷ ± ∓` | operators |
//! | `\le \ge \ne \approx \equiv` | `≤ ≥ ≠ ≈ ≡` | relations |
//! | `\to \rightarrow \leftarrow \Rightarrow` | `→ → ← ⇒` | arrows |
//! | `\infty \sum \prod \int \oint` | `∞ ∑ ∏ ∫ ∮` | big operators keep scripts after them |
//! | `\in \notin \subset \cup \cap` | `∈ ∉ ⊂ ∪ ∩` | sets |
//! | `\forall \exists \nabla \partial` | `∀ ∃ ∇ ∂` | misc |
//! | `x^2`, `x^{10}` | `x²`, `x¹⁰` | Unicode superscripts |
//! | `a_i`, `a_{ij}` | `aᵢ`, `aᵢⱼ` | Unicode subscripts |
//! | `x^{n+1}` (unmappable) | `x^(n+1)` | documented fallback: `^(...)` / `_(...)` |
//! | `\text{...}`, `\operatorname{...}` | text as written | spaces kept |
//! | `\mathrm \mathbf \mathit \mathsf \mathtt` | group content | no font styling |
//! | `\mathbb{R}` / `\mathcal{L}` | `ℝ` / `ℒ` | letters without a Unicode form stay as-is |
//! | `\begin{aligned}` / `\end{aligned}` | nothing | known environments are transparent |
//! | `\{ \} \$ \% \& \_ \#` | `{ } $ % & _ #` | escapes |
//! | `\,` `\;` `\:` `\quad` `\qquad` | one space | spacing |
//! | `\!` | nothing | negative space |
//! | `\\` | line break | new row in an aligned formula |
//! | `\left` `\right` | nothing | the delimiter that follows stays |
//! | `\unknown` | `\unknown` | unknown commands are kept verbatim |
//!
//! Braces that are not an argument of a known command are kept literally
//! (`{x}` renders `{x}`), which is also what makes the normalizer idempotent.

use std::ops::Range;

/// Bound stack usage while retaining the literal text of deeper groups.
const MAX_DEPTH: usize = 64;

/// Normalize one LaTeX math expression to readable Unicode text.
///
/// See the module docs for the contract and the mapping table.
pub fn normalize_latex(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Long literal ASCII expressions need neither token conversion nor
    // spacing cleanup. Keep the exact bytes in a single allocation.
    if trimmed.len() >= 32
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_graphic() && !has_syntax(b))
    {
        return trimmed.to_owned();
    }
    if !balanced_braces(trimmed) {
        return trimmed.to_string();
    }
    let rendered = render(trimmed, 0);
    if !rendered.contains('\n') {
        return collapse_whitespace(rendered);
    }
    // Keep explicit row separators in aligned equations. A blank row
    // between expressions is distinct from ordinary horizontal spacing.
    let mut out = String::with_capacity(rendered.len());
    let mut pending = 0;
    for row in rendered.split('\n') {
        let mut words = row.split_whitespace();
        if let Some(word) = words.next() {
            if !out.is_empty() {
                out.push('\n');
                if pending > 0 {
                    out.push('\n');
                }
            }
            out.push_str(word);
            for word in words {
                out.push(' ');
                out.push_str(word);
            }
            pending = 0;
        } else {
            pending += 1;
        }
    }
    out
}

/// All delimiters are ASCII. UTF-8 continuation bytes also cannot be
/// delimiters, so skipping one byte after a backslash is sufficient.
fn brace_end(bytes: &[u8], mut depth: usize) -> Option<usize> {
    let group = depth != 0;
    let mut iter = bytes.iter().enumerate();
    while let Some((i, b)) = iter.next() {
        match b {
            b'\\' => {
                iter.next();
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if group && depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    (depth == 0).then_some(bytes.len())
}

fn balanced_braces(source: &str) -> bool {
    brace_end(source.as_bytes(), 0).is_some()
}

fn has_syntax(b: u8) -> bool {
    matches!(
        b,
        b'\\' | b'{' | b'}' | b'^' | b'_' | b'&' | b'~' | b'\'' | b'\t' | b'\n' | b'\r'
    )
}

/// Collapse whitespace runs to one space and trim.
///
/// Takes ownership of the rendered text: render output is usually already
/// collapsed (single spaces between tokens, no leading/trailing whitespace),
/// so the fast path returns the same allocation untouched; only input that
/// actually needs collapsing allocates the single output buffer.
fn collapse_whitespace(text: String) -> String {
    if is_collapsed_whitespace(&text) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for (i, word) in text.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Whether `text` has no leading/trailing whitespace and no run of
/// whitespace longer than one ASCII space.
fn is_collapsed_whitespace(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.first().is_some_and(|&b| b.is_ascii_whitespace())
        || bytes.last().is_some_and(|&b| b.is_ascii_whitespace())
    {
        return false;
    }
    let mut prev_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if ch != ' ' || prev_space {
                return false;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
    }
    true
}

/// The char at byte `pos`, if any.
fn char_at(source: &str, pos: usize) -> Option<char> {
    source.get(pos..)?.chars().next()
}

/// The first position at or after `pos` that is not whitespace.
fn skip_spaces(source: &str, mut pos: usize) -> usize {
    while matches!(char_at(source, pos), Some(' ' | '\t' | '\n' | '\r')) {
        pos += 1;
    }
    pos
}

/// Byte index of the `}` matching the `{` at `open`, honoring escapes.
fn matching_brace(source: &str, open: usize) -> Option<usize> {
    if source.as_bytes().get(open) != Some(&b'{') {
        return None;
    }
    let start = open + 1;
    Some(start + brace_end(&source.as_bytes()[start..], 1)?)
}

/// The source ranges passed to children at each depth are disjoint,
/// including for incomplete commands. Keep one closing bracket lookahead
/// per level so a row of unclosed indexed roots takes one scan.
fn render(source: &str, depth: usize) -> String {
    render_tokens(source, depth, |_, _| {})
}

struct Token {
    depth: usize,
    raw: Range<usize>,
    shown: Range<usize>,
}

/// Append nested operands directly into the same string. Visiting their
/// spans is only needed for replacement, so layout uses a no-op callback.
struct Renderer<F> {
    out: String,
    base: usize,
    emit: F,
}

fn render_tokens(source: &str, depth: usize, emit: impl FnMut(Token, &str)) -> String {
    let mut renderer = Renderer {
        out: String::with_capacity(source.len()),
        base: 0,
        emit,
    };
    renderer.sequence(source, depth);
    renderer.out
}

impl<F: FnMut(Token, &str)> Renderer<F> {
    fn span(&mut self, depth: usize, raw: Range<usize>, output: usize) {
        (self.emit)(
            Token {
                depth,
                raw: self.base + raw.start..self.base + raw.end,
                shown: output..self.out.len(),
            },
            &self.out,
        );
    }

    fn nested(&mut self, inner: &str, offset: usize, depth: usize) {
        self.base += offset;
        self.sequence(inner, depth + 1);
        self.base -= offset;
    }

    fn sequence(&mut self, source: &str, depth: usize) {
        if depth > MAX_DEPTH {
            let start = self.out.len();
            self.out.push_str(source);
            self.span(depth, 0..source.len(), start);
            return;
        }
        let mut pos = 0usize;
        let mut bracket = 0;
        while let Some(ch) = char_at(source, pos) {
            let start = pos;
            let output = self.out.len();
            let out = &mut self.out;
            match ch {
                '\\' => pos = self.command(source, pos, depth, &mut bracket),
                '{' => pos = self.literal_group(source, pos, depth),
                '}' => {
                    // A stray close brace: keep it literally (balanced input
                    // never reaches here with depth 0).
                    out.push('}');
                    pos += 1;
                }
                '^' => pos = script(source, pos, depth, out, Script::Superscript),
                '_' => pos = script(source, pos, depth, out, Script::Subscript),
                '&' => {
                    // Alignment separator of an environment.
                    out.push(' ');
                    pos += 1;
                }
                '~' => {
                    out.push(' ');
                    pos += 1;
                }
                '\'' => {
                    let run = source[pos..].bytes().take_while(|&b| b == b'\'').count();
                    match run {
                        1 => out.push('′'),
                        2 => out.push('″'),
                        3 => out.push('‴'),
                        _ => out.push_str(&"′".repeat(run)),
                    }
                    pos += run;
                }
                '\n' | '\r' | '\t' | ' ' => {
                    out.push(if ch == '\n' { '\n' } else { ' ' });
                    pos += 1;
                }
                _ => {
                    out.push(ch);
                    pos += ch.len_utf8();
                }
            }
            self.span(depth, start..pos, output);
        }
    }

    /// A `{...}` group that no command consumed: kept with its braces.
    fn literal_group(&mut self, source: &str, pos: usize, depth: usize) -> usize {
        match matching_brace(source, pos) {
            Some(close) => {
                self.out.push('{');
                self.nested(&source[pos + 1..close], pos + 1, depth);
                self.out.push('}');
                close + 1
            }
            None => {
                self.out.push('{');
                pos + 1
            }
        }
    }

    /// Render a backslash command at `pos`; returns the position after it.
    fn command(&mut self, source: &str, pos: usize, depth: usize, bracket: &mut usize) -> usize {
        let out = &mut self.out;
        let after = pos + 1;
        let Some(next) = char_at(source, after) else {
            out.push('\\');
            return after;
        };
        if !next.is_ascii_alphabetic() && next != '@' {
            return symbol_command(source, pos, out);
        }
        let mut end = after;
        while matches!(char_at(source, end), Some(c) if c.is_ascii_alphabetic() || c == '@') {
            end += 1;
        }
        let name = &source[after..end];
        let arg = skip_spaces(source, end);

        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => self.fraction(source, pos, end, arg, depth),
            "sqrt" => self.square_root(source, arg, depth, end, bracket),
            "text" | "textrm" | "textnormal" | "mbox" => {
                self.text_argument(source, arg, depth, end)
            }
            "operatorname" => self.text_argument(source, arg, depth, end),
            "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "boldsymbol" | "bm" => {
                self.styled_argument(source, arg, depth, end)
            }
            "mathbb" => transformed_argument(source, arg, depth, out, end, blackboard),
            "mathcal" | "mathscr" => {
                transformed_argument(source, arg, depth, out, end, script_letter)
            }
            "left" | "right" | "middle" => {
                // Drop the command; an invisible `.` delimiter goes too.
                let next = skip_spaces(source, end);
                if char_at(source, next) == Some('.') {
                    next + 1
                } else {
                    end
                }
            }
            "begin" | "end" => environment(source, name, arg, out, end),
            "color" => {
                // Drop the color name; the content that follows keeps rendering.
                match take_group(source, arg) {
                    Some((_, _, next)) => next,
                    None => end,
                }
            }
            "textcolor" => {
                // Drop the color, keep the content.
                match take_group(source, arg) {
                    Some((_, _, next)) => {
                        self.styled_argument(source, skip_spaces(source, next), depth, next)
                    }
                    None => end,
                }
            }
            "phantom" | "hphantom" | "vphantom" => match take_group(source, arg) {
                Some((_, _, next)) => next,
                None => end,
            },
            "quad" | "qquad" => {
                out.push(' ');
                end
            }
            "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" | "limits"
            | "nolimits" | "mathstrut" | "strut" | "relax" | "nonumber" | "notag" | "hfill"
            | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl"
            | "biggr" | "Biggl" | "Biggr" => end,
            _ => match symbol(name) {
                Some(text) => {
                    out.push_str(text);
                    end
                }
                None => {
                    // Unknown command: kept verbatim, including its name.
                    out.push('\\');
                    out.push_str(name);
                    end
                }
            },
        }
    }

    fn fraction(
        &mut self,
        source: &str,
        pos: usize,
        end: usize,
        arg: usize,
        depth: usize,
    ) -> usize {
        // Validate both operands before rendering either. A missing
        // denominator must leave the original command spelling intact.
        let Some((a, after_a)) = take_arg(source, arg) else {
            self.out.push_str(&source[pos..end]);
            return end;
        };
        let b_pos = skip_spaces(source, after_a);
        let Some((b, next)) = take_arg(source, b_pos) else {
            self.out.push_str(&source[pos..end]);
            return end;
        };
        let a_braced = char_at(source, arg) == Some('{');
        let b_braced = char_at(source, b_pos) == Some('{');
        let grouped = a_braced || b_braced;
        self.operand(a, a_braced.then_some(arg + 1), depth, grouped);
        self.out.push(if grouped { '⁄' } else { '/' });
        self.operand(b, b_braced.then_some(b_pos + 1), depth, grouped);
        next
    }

    fn operand(&mut self, inner: &str, offset: Option<usize>, depth: usize, grouped: bool) {
        if grouped {
            self.out.push('(');
        }
        if let Some(offset) = offset {
            let leading = inner.len() - inner.trim_start().len();
            self.nested(inner.trim(), offset + leading, depth);
        } else {
            // A bare operand has to remain a single token. An arbitrary
            // replacement here could absorb or displace the next argument.
            self.out.push_str(&render(inner, depth + 1));
        }
        if grouped {
            self.out.push(')');
        }
    }

    fn square_root(
        &mut self,
        source: &str,
        arg: usize,
        depth: usize,
        end: usize,
        bracket: &mut usize,
    ) -> usize {
        let mut pos = arg;
        let mut index = None;
        if char_at(source, pos) == Some('[') {
            if *bracket < pos {
                *bracket = source[pos..].find(']').map_or(source.len(), |i| pos + i);
            }
            if *bracket < source.len() {
                index = Some(&source[pos + 1..*bracket]);
                pos = skip_spaces(source, *bracket + 1);
            }
        }
        let Some((radicand, next)) = take_arg(source, pos) else {
            self.out.push_str("\\sqrt");
            return end;
        };
        if let Some(index) = index {
            push_script(&mut self.out, index, Script::Superscript, depth + 1);
        }
        self.out.push('√');
        let braced = char_at(source, pos) == Some('{');
        self.operand(radicand, braced.then_some(pos + 1), depth, braced);
        next
    }

    /// `\text{...}`: the content as written (spaces kept, escapes resolved).
    fn text_argument(&mut self, source: &str, arg: usize, depth: usize, end: usize) -> usize {
        match take_group(source, arg) {
            Some((inner, close, next)) => {
                self.text_content(inner, close - inner.len(), depth + 1);
                next
            }
            None => end,
        }
    }

    /// Text-mode rendering: Markdown-ish escapes resolve, everything else stays.
    fn text_content(&mut self, source: &str, offset: usize, depth: usize) {
        let mut pos = 0usize;
        while let Some(ch) = char_at(source, pos) {
            let start = pos;
            let output = self.out.len();
            let out = &mut self.out;
            match ch {
                '\\' => match char_at(source, pos + 1) {
                    Some(next @ ('{' | '}' | '$' | '%' | '&' | '_' | '#' | '|')) => {
                        out.push(next);
                        pos += 1 + next.len_utf8();
                    }
                    Some('\\') => {
                        out.push(' ');
                        pos += 2;
                    }
                    Some(next) => {
                        // Unknown text-mode command: keep it verbatim.
                        out.push('\\');
                        out.push(next);
                        pos += 1 + next.len_utf8();
                    }
                    None => {
                        out.push('\\');
                        pos += 1;
                    }
                },
                '\n' | '\r' | '\t' => {
                    out.push(' ');
                    pos += 1;
                }
                _ => {
                    out.push(ch);
                    pos += ch.len_utf8();
                }
            }
            self.span(depth, offset + start..offset + pos, output);
        }
    }

    /// `\mathrm{...}` and friends: the content, with no font styling.
    fn styled_argument(&mut self, source: &str, arg: usize, depth: usize, end: usize) -> usize {
        match take_group(source, arg) {
            Some((inner, close, next)) => {
                self.nested(inner, close - inner.len(), depth);
                next
            }
            None => end,
        }
    }
}

mod mapping;
pub use mapping::{command_edits, visit_latex};

/// A backslash followed by a non-letter: an escape or a spacing command.
fn symbol_command(source: &str, pos: usize, out: &mut String) -> usize {
    let after = pos + 1;
    let Some(next) = char_at(source, after) else {
        out.push('\\');
        return after;
    };
    let consumed = after + next.len_utf8();
    match next {
        // Spacing commands: one space.
        ',' | ';' | ':' | ' ' | '\n' | '\t' => out.push(' '),
        // Negative thin space.
        '!' => {}
        '\\' => out.push('\n'),
        // Escaped literals: the character itself.
        '{' | '}' | '$' | '%' | '&' | '_' | '#' | '|' | '-' | '/' | '<' | '>' => out.push(next),
        // `\(` `\)` `\[` `\]` are math delimiters; keep the delimiter.
        '(' | ')' | '[' | ']' => out.push(next),
        // Anything else: drop the backslash, keep the character.
        _ => out.push(next),
    }
    consumed
}

/// `\mathbb` / `\mathcal`: the content with letters transformed.
fn transformed_argument(
    source: &str,
    arg: usize,
    depth: usize,
    out: &mut String,
    end: usize,
    transform: fn(char) -> Option<char>,
) -> usize {
    match take_group(source, arg) {
        Some((inner, _, next)) => {
            for ch in render(inner, depth + 1).chars() {
                out.push(transform(ch).unwrap_or(ch));
            }
            next
        }
        None => end,
    }
}

/// `\begin{env}` / `\end{env}`: known environments are transparent.
fn environment(source: &str, name: &str, arg: usize, out: &mut String, end: usize) -> usize {
    let Some((inner, _, next)) = take_group(source, arg) else {
        out.push('\\');
        out.push_str(name);
        return end;
    };
    let env = inner.trim();
    if !is_known_environment(env) {
        out.push('\\');
        out.push_str(name);
        out.push('{');
        out.push_str(env);
        out.push('}');
    }
    next
}

/// Environments whose `\begin`/`\end` markers are dropped.
fn is_known_environment(name: &str) -> bool {
    matches!(
        name,
        "aligned"
            | "align"
            | "align*"
            | "alignedat"
            | "gathered"
            | "gather"
            | "split"
            | "equation"
            | "equation*"
            | "displaymath"
            | "math"
            | "matrix"
            | "pmatrix"
            | "bmatrix"
            | "Bmatrix"
            | "vmatrix"
            | "Vmatrix"
            | "smallmatrix"
            | "array"
            | "cases"
            | "rcases"
    )
}

/// A `{...}` group: its inner slice, the close brace and the position after it.
fn take_group(source: &str, pos: usize) -> Option<(&str, usize, usize)> {
    let pos = skip_spaces(source, pos);
    if char_at(source, pos) != Some('{') {
        return None;
    }
    let close = matching_brace(source, pos)?;
    Some((&source[pos + 1..close], close, close + 1))
}

/// One command argument: a braced group or a single token.
fn take_arg(source: &str, pos: usize) -> Option<(&str, usize)> {
    let pos = skip_spaces(source, pos);
    match char_at(source, pos)? {
        '{' => {
            let close = matching_brace(source, pos)?;
            Some((&source[pos + 1..close], close + 1))
        }
        '\\' => {
            let mut end = pos + 1;
            if matches!(char_at(source, end), Some(c) if c.is_ascii_alphabetic()) {
                while matches!(char_at(source, end), Some(c) if c.is_ascii_alphabetic()) {
                    end += 1;
                }
            } else if char_at(source, end).is_some() {
                end += char_at(source, end).map_or(0, char::len_utf8);
            }
            Some((&source[pos..end], end))
        }
        _ => {
            let ch = char_at(source, pos)?;
            let end = pos + ch.len_utf8();
            Some((&source[pos..end], end))
        }
    }
}

/// Which script a `^`/`_` marker opens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Superscript,
    Subscript,
}

impl Script {
    fn marker(self) -> char {
        match self {
            Script::Superscript => '^',
            Script::Subscript => '_',
        }
    }

    fn map(self, ch: char) -> Option<&'static str> {
        match self {
            Script::Superscript => superscript(ch),
            Script::Subscript => subscript(ch),
        }
    }
}

/// `^...` / `_...`: the group (or one token) converted to a script.
fn script(source: &str, pos: usize, depth: usize, out: &mut String, kind: Script) -> usize {
    let arg = skip_spaces(source, pos + 1);
    let Some(ch) = char_at(source, arg) else {
        out.push(kind.marker());
        return pos + 1;
    };
    let (text, next) = if ch == '{' {
        match matching_brace(source, arg) {
            Some(close) => (&source[arg + 1..close], close + 1),
            None => {
                out.push(kind.marker());
                return pos + 1;
            }
        }
    } else if ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '=') {
        let end = arg + ch.len_utf8();
        if let Some(mapped) = kind.map(ch) {
            out.push_str(mapped);
            return end;
        }
        (&source[arg..end], end)
    } else {
        out.push(kind.marker());
        return pos + 1;
    };
    push_script(out, text, kind, depth + 1);
    next
}

/// Convert a script in place. Most arguments are literal indices and
/// powers, so only allocate a temporary when there is syntax to resolve.
fn push_script(out: &mut String, source: &str, kind: Script, depth: usize) {
    let nested;
    let text = if depth <= MAX_DEPTH && source.bytes().any(has_syntax) {
        nested = render(source, depth);
        nested.as_str()
    } else {
        source
    };
    let start = out.len();
    for ch in text.chars() {
        if let Some(mapped) = kind.map(ch) {
            out.push_str(mapped);
        } else {
            // The fallback is stable: the script parser never consumes '('.
            out.truncate(start);
            out.push(kind.marker());
            out.push('(');
            out.push_str(text);
            out.push(')');
            return;
        }
    }
}

/// Look up a letter-shaped command name.
///
/// The full mapping table is in the module docs; this is the data behind it.
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        // Greek, lowercase.
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" | "eps" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" | "varkappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "omicron" => "ο",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        // Greek, uppercase.
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        // Binary operators.
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" => "⋅",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "•",
        "oplus" => "⊕",
        "ominus" => "⊖",
        "otimes" => "⊗",
        "odot" => "⊙",
        "cup" => "∪",
        "cap" => "∩",
        "setminus" => "∖",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "neg" | "lnot" => "¬",
        // Relations.
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "equiv" => "≡",
        "approx" => "≈",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "perp" => "⊥",
        "parallel" => "∥",
        "mid" => "∣",
        "nmid" => "∤",
        // Arrows.
        "to" | "rightarrow" | "longrightarrow" => "→",
        "leftarrow" | "longleftarrow" => "←",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "leftrightarrow" => "↔",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "uparrow" => "↑",
        "downarrow" => "↓",
        // Big operators.
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "bigcup" => "⋃",
        "bigcap" => "⋂",
        "bigvee" => "⋁",
        "bigwedge" => "⋀",
        "bigoplus" => "⨁",
        "bigotimes" => "⨂",
        // Misc.
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "emptyset" | "varnothing" => "∅",
        "ldots" | "dots" | "dotsc" => "…",
        "cdots" | "dotsb" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "prime" => "′",
        "degree" => "°",
        "angle" => "∠",
        "triangle" => "△",
        "square" => "□",
        "checkmark" => "✓",
        "dagger" => "†",
        "ddagger" => "‡",
        "S" => "§",
        "P" => "¶",
        "copyright" => "©",
        "pounds" => "£",
        "euro" => "€",
        "ell" => "ℓ",
        "hbar" => "ℏ",
        "imath" => "ı",
        "jmath" => "ȷ",
        "wp" => "℘",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "therefore" => "∴",
        "because" => "∵",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lvert" => "|",
        "rvert" => "|",
        "lVert" => "‖",
        "rVert" => "‖",
        "backslash" => "\\",
        _ => return None,
    })
}

/// Unicode superscript of `ch`, when one exists.
fn superscript(ch: char) -> Option<&'static str> {
    Some(match ch {
        '0' => "⁰",
        '1' => "¹",
        '2' => "²",
        '3' => "³",
        '4' => "⁴",
        '5' => "⁵",
        '6' => "⁶",
        '7' => "⁷",
        '8' => "⁸",
        '9' => "⁹",
        '+' => "⁺",
        '-' => "⁻",
        '=' => "⁼",
        '(' => "⁽",
        ')' => "⁾",
        'n' => "ⁿ",
        'i' => "ⁱ",
        'a' => "ᵃ",
        'b' => "ᵇ",
        'c' => "ᶜ",
        'd' => "ᵈ",
        'e' => "ᵉ",
        'f' => "ᶠ",
        'g' => "ᵍ",
        'h' => "ʰ",
        'j' => "ʲ",
        'k' => "ᵏ",
        'l' => "ˡ",
        'm' => "ᵐ",
        'o' => "ᵒ",
        'p' => "ᵖ",
        'r' => "ʳ",
        's' => "ˢ",
        't' => "ᵗ",
        'u' => "ᵘ",
        'v' => "ᵛ",
        'w' => "ʷ",
        'x' => "ˣ",
        'y' => "ʸ",
        'z' => "ᶻ",
        _ => return None,
    })
}

/// Unicode subscript of `ch`, when one exists.
fn subscript(ch: char) -> Option<&'static str> {
    Some(match ch {
        '0' => "₀",
        '1' => "₁",
        '2' => "₂",
        '3' => "₃",
        '4' => "₄",
        '5' => "₅",
        '6' => "₆",
        '7' => "₇",
        '8' => "₈",
        '9' => "₉",
        '+' => "₊",
        '-' => "₋",
        '=' => "₌",
        '(' => "₍",
        ')' => "₎",
        'a' => "ₐ",
        'e' => "ₑ",
        'h' => "ₕ",
        'i' => "ᵢ",
        'j' => "ⱼ",
        'k' => "ₖ",
        'l' => "ₗ",
        'm' => "ₘ",
        'n' => "ₙ",
        'o' => "ₒ",
        'p' => "ₚ",
        'r' => "ᵣ",
        's' => "ₛ",
        't' => "ₜ",
        'u' => "ᵤ",
        'v' => "ᵥ",
        'x' => "ₓ",
        _ => return None,
    })
}

/// Double-struck form of an ASCII letter (`\mathbb`), when Unicode has one.
fn blackboard(ch: char) -> Option<char> {
    Some(match ch {
        'C' => 'ℂ',
        'H' => 'ℍ',
        'N' => 'ℕ',
        'P' => 'ℙ',
        'Q' => 'ℚ',
        'R' => 'ℝ',
        'Z' => 'ℤ',
        _ => return None,
    })
}

/// Script (calligraphic) form of an ASCII capital (`\mathcal`).
fn script_letter(ch: char) -> Option<char> {
    Some(match ch {
        'A' => '𝒜',
        'B' => 'ℬ',
        'C' => '𝒞',
        'D' => '𝒟',
        'E' => 'ℰ',
        'F' => 'ℱ',
        'G' => '𝒢',
        'H' => 'ℋ',
        'I' => 'ℐ',
        'J' => '𝒥',
        'K' => '𝒦',
        'L' => 'ℒ',
        'M' => 'ℳ',
        'N' => '𝒩',
        'O' => '𝒪',
        'P' => '𝒫',
        'Q' => '𝒬',
        'R' => 'ℛ',
        'S' => '𝒮',
        'T' => '𝒯',
        'U' => '𝒰',
        'V' => '𝒱',
        'W' => '𝒲',
        'X' => '𝒳',
        'Y' => '𝒴',
        'Z' => '𝒵',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SplitMix64;

    #[test]
    fn fast_literal_and_script_paths_match_rendered_tokens() {
        for b in 1..=127u8 {
            let input = format!("{}{}END", "xy+c".repeat(16), b as char);
            let mut visited = String::new();
            let display = normalize_latex(&input);
            visit_latex(&input, &display, |_, part| visited.push_str(&display[part]));
            assert_eq!(visited, display, "{input:?}");
            if b.is_ascii_graphic() && !has_syntax(b) {
                assert_eq!(render(&input, 0), input, "{b}");
            }
        }
        for (source, expected) in [
            (r"a^{10q}", "a^(10q)"),
            (r"b_{\alpha+2}", "b_(α+2)"),
            (r"\sqrt[\mathbf{3}]{x}", "³√(x)"),
            (r"\sqrt[3+n]{x}", "³⁺ⁿ√(x)"),
            (r"\sqrt{한\{글\}}", "√(한{글})"),
        ] {
            assert_eq!(normalize_latex(source), expected, "{source}");
        }
    }

    #[test]
    fn braced_fractions_show_both_operands_in_full() {
        for (source, display) in [
            (r"\frac{a}{b}", "(a)⁄(b)"),
            (r"\dfrac{1}{2}", "(1)⁄(2)"),
            (r"\frac {a+b} { c }", "(a+b)⁄(c)"),
            (r"\frac{a}{b-c}", "(a)⁄(b-c)"),
            (r"\frac{a}{bc}", "(a)⁄(bc)"),
            (r"\frac{\frac{a}{b}}{c}", "((a)⁄(b))⁄(c)"),
            (r"\frac{\sqrt{x}}{\sqrt[3]{\alpha}}", "(√(x))⁄(³√(α))"),
            (r"\frac12", "1/2"),
            (r"\frac{a}2", "(a)⁄(2)"),
            (r"\frac", r"\frac"),
            (r"\frac{a}", r"\frac{a}"),
            (r"\tfrac{a}", r"\tfrac{a}"),
        ] {
            assert_eq!(normalize_latex(source), display, "{source}");
        }
    }

    #[test]
    fn square_roots_prefix_the_radicand() {
        assert_eq!(normalize_latex(r"\sqrt{x}"), "√(x)");
        assert_eq!(normalize_latex(r"\sqrt{ xy }z"), "√(xy)z");
        assert_eq!(normalize_latex(r"\sqrt2"), "√2");
        assert_eq!(normalize_latex(r"\sqrt{x+1}"), "√(x+1)");
        assert_eq!(normalize_latex(r"\sqrt[3]{x}"), "³√(x)");
        assert_eq!(normalize_latex(r"\sqrt[3]{x+1}"), "³√(x+1)");
        assert_eq!(normalize_latex(r"\sqrt"), r"\sqrt");
    }

    #[test]
    fn greek_letters_map_to_unicode() {
        assert_eq!(normalize_latex(r"\alpha"), "α");
        assert_eq!(normalize_latex(r"\Omega"), "Ω");
        assert_eq!(normalize_latex(r"\varepsilon"), "ε");
        assert_eq!(normalize_latex(r"\vartheta"), "ϑ");
        // A command keeps rendering when followed by a group (the group is
        // literal, see the module docs).
        assert_eq!(normalize_latex(r"\alpha{x}"), "α{x}");
    }

    #[test]
    fn every_greek_name_resolves() {
        for name in [
            "alpha",
            "beta",
            "gamma",
            "delta",
            "epsilon",
            "varepsilon",
            "zeta",
            "eta",
            "theta",
            "vartheta",
            "iota",
            "kappa",
            "lambda",
            "mu",
            "nu",
            "xi",
            "omicron",
            "pi",
            "rho",
            "sigma",
            "varsigma",
            "tau",
            "upsilon",
            "phi",
            "varphi",
            "chi",
            "psi",
            "omega",
            "Gamma",
            "Delta",
            "Theta",
            "Lambda",
            "Xi",
            "Pi",
            "Sigma",
            "Upsilon",
            "Phi",
            "Psi",
            "Omega",
        ] {
            let source = format!("\\{name}");
            let output = normalize_latex(&source);
            assert_ne!(output, source, "{name} did not resolve");
            assert!(
                !output.contains('\\'),
                "{name} kept its backslash: {output}"
            );
            assert_eq!(output.chars().count(), 1, "{name}: {output}");
        }
    }

    #[test]
    fn operators_and_relations_map() {
        let cases = [
            (r"\times", "×"),
            (r"\cdot", "⋅"),
            (r"\le", "≤"),
            (r"\ge", "≥"),
            (r"\ne", "≠"),
            (r"\to", "→"),
            (r"\infty", "∞"),
            (r"\sum", "∑"),
            (r"\int", "∫"),
            (r"\pm", "±"),
            (r"\in", "∈"),
            (r"\forall", "∀"),
        ];
        for (source, expected) in cases {
            assert_eq!(normalize_latex(source), expected, "{source}");
        }
    }

    #[test]
    fn superscripts_and_subscripts_use_unicode_scripts() {
        assert_eq!(normalize_latex("x^2"), "x²");
        assert_eq!(normalize_latex("x^{10}"), "x¹⁰");
        assert_eq!(normalize_latex("a_i"), "aᵢ");
        assert_eq!(normalize_latex("a_{ij}"), "aᵢⱼ");
        assert_eq!(normalize_latex(r"\sum_{i=1}^{n}"), "∑ᵢ₌₁ⁿ");
        assert_eq!(normalize_latex("e^{-x}"), "e⁻ˣ");
    }

    #[test]
    fn unmappable_scripts_fall_back_to_parentheses() {
        // `q` has no Unicode superscript: the documented fallback keeps the
        // marker and the group.
        assert_eq!(normalize_latex("x^{q+1}"), "x^(q+1)");
        assert_eq!(normalize_latex("a_{ab}"), "a_(ab)");
        // The fallback is stable under a second pass.
        assert_eq!(normalize_latex("x^(q+1)"), "x^(q+1)");
        // A bare marker with nothing usable stays a marker.
        assert_eq!(normalize_latex("x^"), "x^");
        assert_eq!(normalize_latex("x^("), "x^(");
        assert_eq!(normalize_latex("x^{}"), "x");
    }

    #[test]
    fn text_arguments_keep_their_content() {
        assert_eq!(normalize_latex(r"\text{hello world}"), "hello world");
        assert_eq!(normalize_latex(r"\text{a \{b\}}"), "a {b}");
        assert_eq!(normalize_latex(r"\operatorname{sin} x"), "sin x");
        assert_eq!(normalize_latex(r"\mathrm{d}x"), "dx");
        assert_eq!(normalize_latex(r"\mathbb{R}"), "ℝ");
        assert_eq!(normalize_latex(r"\mathcal{L}"), "ℒ");
        assert_eq!(normalize_latex(r"\mathbb{Q}"), "ℚ");
    }

    #[test]
    fn escapes_render_the_escaped_character() {
        assert_eq!(normalize_latex(r"\{x\}"), "{x}");
        assert_eq!(normalize_latex(r"\$5"), "$5");
        assert_eq!(normalize_latex(r"100\%"), "100%");
        assert_eq!(normalize_latex(r"a\&b"), "a&b");
        assert_eq!(normalize_latex(r"a\_b"), "a_b");
    }

    #[test]
    fn unknown_commands_stay_verbatim() {
        assert_eq!(normalize_latex(r"\unknown"), r"\unknown");
        assert_eq!(normalize_latex(r"\unknown{x}"), r"\unknown{x}");
        assert_eq!(normalize_latex(r"a \foo b"), r"a \foo b");
    }

    #[test]
    fn unbalanced_braces_fall_back_to_the_source() {
        for source in [r"\frac{a}{b", "{x", "x}", r"\sqrt{x", "{{a}", "a}b{c"] {
            assert_eq!(normalize_latex(source), source, "{source:?}");
        }
        // Escaped braces are literal and never unbalance.
        assert_eq!(normalize_latex(r"\{x"), "{x");
        assert_eq!(normalize_latex(r"x\}"), "x}");
    }

    #[test]
    fn long_formulas_preserve_exact_unicode_and_render_the_tail() {
        let source = format!("{}é + \\sqrt{{x}}", "α".repeat(8191));
        assert_eq!(
            normalize_latex(&source),
            format!("{}é + √(x)", "α".repeat(8191))
        );
        let text = format!("{}A{}", r"\frac{".repeat(100), "}".repeat(100));
        assert_eq!(normalize_latex(&text), text);
        let indexed = format!("{}]", r"\sqrt[".repeat(20000));
        assert!(normalize_latex(&indexed).ends_with(']'));
        let nested = format!("{}한글{}", "{".repeat(5000), "}".repeat(5000));
        assert_eq!(normalize_latex(&nested), nested);
    }

    #[test]
    fn latex_rows_and_escaped_alignment_are_distinct() {
        assert_eq!(
            normalize_latex(r"\begin{aligned} a &= b \\ c &= d \end{aligned}"),
            "a = b\nc = d"
        );
        assert_eq!(normalize_latex(r"\alpha \\ \beta \\ a\&b"), "α\nβ\na&b");
    }

    #[test]
    fn empty_and_whitespace_normalize_to_nothing() {
        assert_eq!(normalize_latex(""), "");
        assert_eq!(normalize_latex("   \n\t "), "");
    }

    #[test]
    fn already_normal_text_is_a_fixed_point() {
        for source in [
            "a/b + √x",
            "x² + y₁₀",
            "α ≤ β ⇒ γ",
            "∑ᵢ₌₁ⁿ xᵢ",
            "hello world",
            "x^(q+1)",
            "{x}",
            r"\unknown{x}",
        ] {
            assert_eq!(normalize_latex(source), source, "{source:?}");
        }
    }

    #[test]
    fn normalization_is_idempotent_on_formulas() {
        let formulas = [
            r"\frac{a+b}{c}",
            r"\sqrt[3]{\frac{x}{y}}",
            r"\sum_{i=1}^{n} i^2",
            r"\int_0^\infty e^{-x} dx",
            r"\text{if } x \ne 0",
            r"\mathbb{R}^n \to \mathbb{R}",
            r"\left( \frac{a}{b} \right)",
            r"\begin{aligned} a &= b \\ c &= d \end{aligned}",
            r"x^{q+1} + y_{ab}",
            r"\{a\} \$b\$",
            r"\unknown{a} + \alpha",
        ];
        for formula in formulas {
            let once = normalize_latex(formula);
            let twice = normalize_latex(&once);
            visit_latex(formula, &once, |_, _| {});
            assert_eq!(once, twice, "{formula:?}");
        }
    }

    #[test]
    fn never_panics_on_hostile_input() {
        let generated = [
            format!("\\frac{{}}{}", "{".repeat(300)),
            "{".repeat(1000),
            format!("\\text{{{}}}", "a".repeat(500)),
        ];
        let inputs = [
            "",
            "\\",
            "\\\\",
            "\\{",
            "\\}",
            "\\text{",
            "\\text}",
            "^{",
            "_{",
            "^",
            "_",
            "{{{{{{",
            "}}}}}}",
            "$",
            "$$",
            "%",
            "&",
            "~",
            "'''''''",
            "\u{0}\u{1}\u{7f}",
            "é中🙂",
            "\\frac{\\frac{\\frac{1}{2}}{3}}{4}",
            "\\sqrt[]{}",
            "\\begin{}",
            "\\begin{aligned",
            "\\end{matrix}",
            "\\left",
            "\\right.",
            "\\mathbb",
            "\\mathbb{}",
            "x^\u{2028}y",
        ];
        for input in inputs {
            let _ = normalize_latex(input);
        }
        for input in &generated {
            let _ = normalize_latex(input);
        }
        // Deep nesting stops at the depth cap instead of overflowing the
        // stack.
        let deep = format!("{}{}", "\\frac{".repeat(1000), "1".repeat(1000));
        let _ = normalize_latex(&deep);
    }

    /// Deterministic random formula generator: well-formed LaTeX from a
    /// fixed vocabulary, so idempotence is asserted, not just no-panic.
    fn random_formula(rng: &mut SplitMix64) -> String {
        fn term(rng: &mut SplitMix64, depth: usize) -> String {
            // Every command here is complete on its own: a bare `\frac` would
            // legitimately consume the tokens that follow it on a second pass,
            // which is a malformed-input behavior, not an idempotence bug.
            let symbols = [
                r"\alpha",
                r"\beta",
                r"\times",
                r"\le",
                r"\infty",
                r"\sum",
                r"\int",
                r"\to",
                r"\cdot",
                r"\text{t}",
                r"\unknown",
                r"\{",
                r"x",
                r"y",
                r"2",
                r"+",
            ];
            // Bounded recursion: past this depth only leaves are generated.
            if depth >= 4 {
                return symbols[rng.below(symbols.len())].to_string();
            }
            match rng.below(if depth == 0 { 6 } else { 10 }) {
                0 => symbols[rng.below(symbols.len())].to_string(),
                1 => format!("{}^{{{}}}", term(rng, depth + 1), term(rng, depth + 1)),
                2 => format!("{}_{{{}}}", term(rng, depth + 1), term(rng, depth + 1)),
                3 => format!(
                    r"\frac{{{}}}{{{}}}",
                    term(rng, depth + 1),
                    term(rng, depth + 1)
                ),
                4 => format!(r"\sqrt{{{}}}", term(rng, depth + 1)),
                5 => format!(r"\text{{t{} }}", rng.below(10)),
                6 => format!("{{{}}}", term(rng, depth + 1)),
                7 => format!(r"\mathbb{{{}}}", ["R", "N", "Z", "x"][rng.below(4)]),
                8 => format!(r"\left({}\right)", term(rng, depth + 1)),
                _ => format!(
                    r"\sum_{{{}}}^{{{}}}",
                    term(rng, depth + 1),
                    term(rng, depth + 1)
                ),
            }
        }
        let mut out = String::new();
        for _ in 0..1 + rng.below(5) {
            out.push_str(&term(rng, 0));
            if rng.below(2) == 0 {
                out.push(' ');
            }
        }
        out
    }

    #[test]
    fn seeded_random_formulas_are_idempotent_and_panic_free() {
        let mut rng = SplitMix64::new(0x0450_0045);
        for _ in 0..500 {
            let formula = random_formula(&mut rng);
            let once = normalize_latex(&formula);
            let twice = normalize_latex(&once);
            visit_latex(&formula, &once, |_, _| {});
            assert_eq!(once, twice, "{formula:?}");
            assert!(once.len() <= formula.len() * 4);
        }
    }

    #[test]
    fn seeded_random_junk_never_panics_and_stays_bounded() {
        let alphabet: Vec<char> = "\\{}^_$&%~' \n\tα∑🙂0123456789abcxyz[]()+-="
            .chars()
            .collect();
        let mut rng = SplitMix64::new(0xDEAD_BEEF);
        for _ in 0..1000 {
            let len = rng.below(120);
            let source: String = (0..len)
                .map(|_| alphabet[rng.below(alphabet.len())])
                .collect();
            let output = normalize_latex(&source);
            assert!(output.len() <= source.len() * 4);
            visit_latex(&source, &output, |_, _| {});
            // Deterministic: the same input gives the same output.
            assert_eq!(output, normalize_latex(&source));
        }
    }

    #[test]
    fn collapse_whitespace_fast_path_and_fallback_agree() {
        let cases = [
            ("", ""),
            (" ", ""),
            ("  a  ", "a"),
            ("a b", "a b"),
            ("a  b", "a b"),
            ("a\tb", "a b"),
            ("a\nb", "a b"),
            ("a\r\n\t b", "a b"),
            ("a\u{a0}b", "a b"),
            ("\u{3000}a\u{3000}b\u{3000}", "a b"),
            ("a b c", "a b c"),
        ];
        for (input, expected) in cases {
            assert_eq!(
                is_collapsed_whitespace(input),
                input == expected,
                "{input:?}"
            );
            let output = collapse_whitespace(input.to_string());
            assert_eq!(output, expected, "{input:?}");
            let again = collapse_whitespace(output.clone());
            assert_eq!(again, output, "{input:?}");
        }
        // Already-collapsed text keeps its original allocation on the fast
        // path instead of reallocating.
        let text = String::from("alpha beta");
        let pointer = text.as_ptr();
        let collapsed = collapse_whitespace(text);
        assert_eq!(collapsed, "alpha beta");
        assert_eq!(collapsed.as_ptr(), pointer);

        // Unicode whitespace reaching the normalizer is collapsed too.
        assert_eq!(normalize_latex("a\u{a0}b"), "a b");
        assert_eq!(normalize_latex("a\t\u{3000}b"), "a b");
        assert_eq!(normalize_latex(r"\text{a  b}"), "a b");
    }
}
