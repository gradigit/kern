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
//! - **Bounded.** Sources longer than [`MAX_MATH_SOURCE`] bytes are not
//!   normalized: a char-boundary prefix is returned with a trailing `…`.
//! - **Idempotent on normal text.** For formulas within the limit,
//!   `normalize(normalize(x)) == normalize(x)` holds for balanced input whose
//!   literal text does not itself spell script markers (see the tests for the
//!   documented exceptions around `^`/`_` inside `\text{...}`).
//! - **Deterministic.** No environment, locale or randomness is consulted.
//!
//! # Mapping table
//!
//! | LaTeX | Unicode | Notes |
//! |---|---|---|
//! | `\frac{a}{b}`, `\dfrac`, `\tfrac` | `a/b` | operands are parenthesized when compound: `(a+b)/c` |
//! | `\sqrt{x}` | `√x` | `√(x+1)` when compound; `\sqrt[3]{x}` is `³√x` |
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
//! | `\\` | one space | line separator (the normalizer stays single-line) |
//! | `\left` `\right` | nothing | the delimiter that follows stays |
//! | `\unknown` | `\unknown` | unknown commands are kept verbatim |
//!
//! Braces that are not an argument of a known command are kept literally
//! (`{x}` renders `{x}`), which is also what makes the normalizer idempotent.

/// Longest source, in bytes, that [`normalize_latex`] normalizes.
///
/// Longer input is not normalized: a char-boundary prefix of at most this
/// length is returned with a trailing `…`. The cap keeps a pathological
/// document from spending unbounded time or memory in a render path.
pub const MAX_MATH_SOURCE: usize = 4096;

/// Maximum recursion depth of the normalizer.
///
/// Deeper input (a `\frac` chain nested this far) renders nothing more: the
/// output is still bounded and the stack safe.
const MAX_DEPTH: usize = 64;

/// Characters one normalization may produce before it stops.
///
/// Rendering can expand: `\frac{X}{X}` duplicates `X`, so deeply nested
/// fractions are exponential in the source. The budget is shared by the whole
/// recursion and makes the worst case linear-ish instead of unbounded: the
/// result of a pathological formula is its normalized prefix, never a hang.
const MAX_OUTPUT_CHARS: usize = 4 * MAX_MATH_SOURCE;

/// Shared work budget of one normalization (see [`MAX_OUTPUT_CHARS`]).
struct Budget {
    remaining: usize,
}

impl Budget {
    fn new() -> Self {
        Self {
            remaining: MAX_OUTPUT_CHARS,
        }
    }

    fn exhausted(&self) -> bool {
        self.remaining == 0
    }

    /// Charge `chars` produced characters to the budget.
    fn spend(&mut self, chars: usize) {
        self.remaining = self.remaining.saturating_sub(chars);
    }
}

/// Normalize one LaTeX math expression to readable Unicode text.
///
/// See the module docs for the contract and the mapping table.
pub fn normalize_latex(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() > MAX_MATH_SOURCE {
        let mut cut = MAX_MATH_SOURCE - '…'.len_utf8();
        while cut > 0 && !trimmed.is_char_boundary(cut) {
            cut -= 1;
        }
        return format!("{}…", &trimmed[..cut]);
    }
    if !balanced_braces(trimmed) {
        return trimmed.to_string();
    }
    let mut budget = Budget::new();
    let rendered = render(trimmed, 0, &mut budget);
    collapse_whitespace(rendered)
}

/// Whether every unescaped `{` has a matching `}` (and none closes early).
fn balanced_braces(source: &str) -> bool {
    let mut depth = 0usize;
    let mut chars = source.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                // The escaped char (whatever it is) is literal.
                chars.next();
            }
            '{' => depth += 1,
            '}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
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
    if char_at(source, open) != Some('{') {
        return None;
    }
    let mut depth = 0usize;
    let mut pos = open;
    while let Some(ch) = char_at(source, pos) {
        match ch {
            '\\' => {
                // Skip the escaped char so `\{` / `\}` never count.
                pos += 1;
                if let Some(escaped) = char_at(source, pos) {
                    pos += escaped.len_utf8();
                }
                continue;
            }
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(pos);
                }
            }
            _ => {}
        }
        pos += ch.len_utf8();
    }
    None
}

/// Render `source` into display text, charging the shared budget.
fn render(source: &str, depth: usize, budget: &mut Budget) -> String {
    if depth > MAX_DEPTH || budget.exhausted() {
        return String::new();
    }
    let mut out = String::with_capacity(source.len().min(256));
    let mut pos = 0usize;
    while let Some(ch) = char_at(source, pos) {
        if budget.exhausted() {
            break;
        }
        match ch {
            '\\' => pos = command(source, pos, depth, &mut out, budget),
            '{' => pos = literal_group(source, pos, depth, &mut out, budget),
            '}' => {
                // A stray close brace: keep it literally (balanced input
                // never reaches here with depth 0).
                out.push('}');
                pos += 1;
            }
            '^' => pos = script(source, pos, depth, &mut out, Script::Superscript, budget),
            '_' => pos = script(source, pos, depth, &mut out, Script::Subscript, budget),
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
                out.push(' ');
                pos += 1;
            }
            _ => {
                out.push(ch);
                pos += ch.len_utf8();
            }
        }
    }
    budget.spend(out.chars().count());
    out
}

/// A `{...}` group that no command consumed: kept with its braces.
fn literal_group(
    source: &str,
    pos: usize,
    depth: usize,
    out: &mut String,
    budget: &mut Budget,
) -> usize {
    match matching_brace(source, pos) {
        Some(close) => {
            out.push('{');
            out.push_str(&render(&source[pos + 1..close], depth + 1, budget));
            out.push('}');
            close + 1
        }
        None => {
            out.push('{');
            pos + 1
        }
    }
}

/// Render a backslash command at `pos`; returns the position after it.
fn command(source: &str, pos: usize, depth: usize, out: &mut String, budget: &mut Budget) -> usize {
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
        "frac" | "dfrac" | "tfrac" | "cfrac" => fraction(source, arg, depth, out, end, budget),
        "sqrt" => square_root(source, arg, depth, out, end, budget),
        "text" | "textrm" | "textnormal" | "mbox" => text_argument(source, arg, out, end),
        "operatorname" => text_argument(source, arg, out, end),
        "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "boldsymbol" | "bm" => {
            styled_argument(source, arg, depth, out, end, budget)
        }
        "mathbb" => transformed_argument(source, arg, depth, out, end, blackboard, budget),
        "mathcal" | "mathscr" => {
            transformed_argument(source, arg, depth, out, end, script_letter, budget)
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
                    styled_argument(source, skip_spaces(source, next), depth, out, next, budget)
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
        | "nolimits" | "mathstrut" | "strut" | "relax" | "nonumber" | "notag" | "hfill" | "big"
        | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl" | "biggr"
        | "Biggl" | "Biggr" => end,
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
        // Line separator: a single separator, never a newline (a math text
        // entry is one display line).
        '\\' => out.push(' '),
        // Escaped literals: the character itself.
        '{' | '}' | '$' | '%' | '&' | '_' | '#' | '|' | '-' | '/' | '<' | '>' => out.push(next),
        // `\(` `\)` `\[` `\]` are math delimiters; keep the delimiter.
        '(' | ')' | '[' | ']' => out.push(next),
        // Anything else: drop the backslash, keep the character.
        _ => out.push(next),
    }
    consumed
}

/// `\frac`: both operands rendered and joined with `/`.
fn fraction(
    source: &str,
    arg: usize,
    depth: usize,
    out: &mut String,
    end: usize,
    budget: &mut Budget,
) -> usize {
    let Some((numerator, next)) = take_arg(source, arg, depth, budget) else {
        out.push_str("\\frac");
        return end;
    };
    let Some((denominator, next)) = take_arg(source, next, depth, budget) else {
        out.push_str("\\frac");
        return end;
    };
    out.push_str(&parenthesize(&numerator));
    out.push('/');
    out.push_str(&parenthesize(&denominator));
    next
}

/// Wrap a fraction or root operand in parentheses when it is compound.
fn parenthesize(operand: &str) -> String {
    let compound = operand.chars().any(|ch| {
        matches!(
            ch,
            ' ' | '+' | '-' | '=' | '<' | '>' | '±' | '∓' | '×' | '÷' | ',' | ';'
        )
    }) || operand.contains('/');
    if compound && !operand.is_empty() {
        format!("({operand})")
    } else {
        operand.to_string()
    }
}

/// `\sqrt`: optional `[index]` then the radicand.
fn square_root(
    source: &str,
    arg: usize,
    depth: usize,
    out: &mut String,
    end: usize,
    budget: &mut Budget,
) -> usize {
    let mut pos = arg;
    let mut index: Option<String> = None;
    if char_at(source, pos) == Some('[') {
        if let Some(close) = source[pos..].find(']').map(|offset| pos + offset) {
            index = Some(render(&source[pos + 1..close], depth + 1, budget));
            pos = skip_spaces(source, close + 1);
        }
    }
    let Some((radicand, next)) = take_arg(source, pos, depth, budget) else {
        out.push_str("\\sqrt");
        return end;
    };
    if let Some(index) = index {
        out.push_str(&script_text(&index, Script::Superscript));
    }
    out.push('√');
    let compound = radicand.chars().any(|ch| {
        matches!(
            ch,
            ' ' | '+' | '-' | '=' | '<' | '>' | '±' | '∓' | '×' | '÷' | ',' | ';'
        )
    }) || radicand.contains('/');
    if compound && !radicand.is_empty() {
        out.push('(');
        out.push_str(&radicand);
        out.push(')');
    } else {
        out.push_str(&radicand);
    }
    next
}

/// `\text{...}`: the content as written (spaces kept, escapes resolved).
fn text_argument(source: &str, arg: usize, out: &mut String, end: usize) -> usize {
    match take_group(source, arg) {
        Some((inner, _, next)) => {
            out.push_str(&render_text(inner));
            next
        }
        None => end,
    }
}

/// Text-mode rendering: Markdown-ish escapes resolve, everything else stays.
fn render_text(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut pos = 0usize;
    while let Some(ch) = char_at(source, pos) {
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
    }
    out
}

/// `\mathrm{...}` and friends: the content, with no font styling.
fn styled_argument(
    source: &str,
    arg: usize,
    depth: usize,
    out: &mut String,
    end: usize,
    budget: &mut Budget,
) -> usize {
    match take_group(source, arg) {
        Some((inner, _, next)) => {
            out.push_str(&render(inner, depth + 1, budget));
            next
        }
        None => end,
    }
}

/// `\mathbb` / `\mathcal`: the content with letters transformed.
fn transformed_argument(
    source: &str,
    arg: usize,
    depth: usize,
    out: &mut String,
    end: usize,
    transform: fn(char) -> Option<char>,
    budget: &mut Budget,
) -> usize {
    match take_group(source, arg) {
        Some((inner, _, next)) => {
            for ch in render(inner, depth + 1, budget).chars() {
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
fn take_arg(
    source: &str,
    pos: usize,
    depth: usize,
    budget: &mut Budget,
) -> Option<(String, usize)> {
    if budget.exhausted() {
        return None;
    }
    let pos = skip_spaces(source, pos);
    match char_at(source, pos)? {
        '{' => {
            let close = matching_brace(source, pos)?;
            Some((
                render(&source[pos + 1..close], depth + 1, budget),
                close + 1,
            ))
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
            Some((render(&source[pos..end], depth + 1, budget), end))
        }
        _ => {
            let ch = char_at(source, pos)?;
            let end = pos + ch.len_utf8();
            Some((render(&source[pos..end], depth + 1, budget), end))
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
fn script(
    source: &str,
    pos: usize,
    depth: usize,
    out: &mut String,
    kind: Script,
    budget: &mut Budget,
) -> usize {
    let arg = skip_spaces(source, pos + 1);
    let Some(ch) = char_at(source, arg) else {
        out.push(kind.marker());
        return pos + 1;
    };
    let (text, next) = if ch == '{' {
        match matching_brace(source, arg) {
            Some(close) => (
                render(&source[arg + 1..close], depth + 1, budget),
                close + 1,
            ),
            None => {
                out.push(kind.marker());
                return pos + 1;
            }
        }
    } else if ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '=') {
        let end = arg + ch.len_utf8();
        (render(&source[arg..end], depth + 1, budget), end)
    } else {
        out.push(kind.marker());
        return pos + 1;
    };
    out.push_str(&script_text(&text, kind));
    next
}

/// Convert a rendered group to Unicode script, or the documented fallback.
///
/// The fallback keeps the marker and the group in parentheses: `^(n+1)`.
/// It is stable under a second pass because the script parser only accepts
/// `^{...}` and a single alphanumeric/`+`/`-`/`=` token after the marker, not
/// `(`.
fn script_text(text: &str, kind: Script) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut converted = String::with_capacity(text.len());
    for ch in text.chars() {
        match kind.map(ch) {
            Some(mapped) => converted.push_str(mapped),
            None => {
                return format!("{}({})", kind.marker(), text);
            }
        }
    }
    converted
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
    fn fractions_join_with_a_slash() {
        assert_eq!(normalize_latex(r"\frac{a}{b}"), "a/b");
        assert_eq!(normalize_latex(r"\dfrac{1}{2}"), "1/2");
        // Compound operands are parenthesized.
        assert_eq!(normalize_latex(r"\frac{a+b}{c}"), "(a+b)/c");
        assert_eq!(
            normalize_latex(r"\frac{a}{b-c}"),
            "a/(b−c)".replace('−', "-")
        );
        // Nested fractions keep the inner result readable.
        assert_eq!(normalize_latex(r"\frac{\frac{a}{b}}{c}"), "(a/b)/c");
        // Unbraced single-token arguments are accepted.
        assert_eq!(normalize_latex(r"\frac12"), "1/2");
        // A missing operand keeps the command and the argument it did have,
        // instead of panicking or dropping source.
        assert_eq!(normalize_latex(r"\frac{a}"), r"\frac{a}");
        assert_eq!(normalize_latex(r"\frac"), r"\frac");
    }

    #[test]
    fn square_roots_prefix_the_radicand() {
        assert_eq!(normalize_latex(r"\sqrt{x}"), "√x");
        assert_eq!(normalize_latex(r"\sqrt{x+1}"), "√(x+1)");
        assert_eq!(normalize_latex(r"\sqrt[3]{x}"), "³√x");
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
    fn over_long_source_is_truncated() {
        let source = "x".repeat(MAX_MATH_SOURCE + 100);
        let output = normalize_latex(&source);
        assert!(output.len() <= MAX_MATH_SOURCE + '…'.len_utf8());
        assert!(output.ends_with('…'));
        assert!(output.starts_with('x'));
        // A multi-byte char at the cutoff is never split.
        let source = format!("{}é{}", "a".repeat(MAX_MATH_SOURCE - 1), "b".repeat(10));
        let output = normalize_latex(&source);
        assert!(output.ends_with('…'));
        assert!(output.chars().all(|ch| ch == 'a' || ch == 'é' || ch == '…'));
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
            assert_eq!(once, twice, "{formula:?}");
            assert!(once.len() <= MAX_MATH_SOURCE + '…'.len_utf8());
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
            assert!(output.len() <= MAX_MATH_SOURCE + '…'.len_utf8());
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
