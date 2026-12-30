//! Linear scanner over UTF-8. All delimiters and token boundaries are
//! ASCII. The skipped-page path reads delimiters without building tokens.
use super::{Language, Role};
use std::ops::Range;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Plain,
    Line,
    Comment,
    String {
        quote: u8,
        triple: bool,
        escaped: bool,
    },
}

impl Mode {
    pub(super) fn advance(self, lang: Language, text: &str) -> Self {
        if self == Mode::Plain && text.ends_with('\n') {
            // A page of complete lines without any possible multiline
            // opener cannot affect later pages. Search with SIMD where
            // available. An escaped newline can continue a string.
            let b = text.as_bytes();
            let has = |needle| memchr::memmem::find(b, needle).is_some();
            let multiline = match lang.multiline_string() {
                Some(b'"') => has(b"\"\"\"") || (lang == Language::Python && has(b"'''")),
                Some(q) => memchr::memchr(q, b).is_some(),
                None => false,
            };
            if !multiline
                && !has(b"\\\n")
                && !has(b"\\\r\n")
                && !lang
                    .block_comment()
                    .is_some_and(|(open, _)| has(open.as_bytes()))
            {
                return Mode::Plain;
            }
        }
        scan(lang, text, self, |_, _| {}, false)
    }
}

pub(super) fn scan(
    lang: Language,
    body: &str,
    mut mode: Mode,
    mut emit: impl FnMut(Range<usize>, Role),
    colors: bool,
) -> Mode {
    let b = body.as_bytes();
    let mut i = 0;
    let comment = lang.block_comment();
    while i < b.len() {
        let start = i;
        let c = b[i];
        if mode == Mode::Plain {
            if let Some((open, _)) = comment.filter(|(open, _)| b[i..].starts_with(open.as_bytes()))
            {
                i += open.len();
                mode = Mode::Comment;
            } else if lang.line_comment(&b[i..]) {
                mode = Mode::Line;
            } else if matches!(c, b'"' | b'\'' | b'`') {
                i += 1;
                if c == b'\''
                    && matches!(lang, Language::Rust | Language::OCaml)
                    && b.get(i).is_some_and(u8::is_ascii_alphabetic)
                    && b.get(i + 1) != Some(&b'\'')
                {
                    continue;
                }
                let triple = (lang.multiline_string() == Some(b'"')
                    && (c == b'"' || (c == b'\'' && lang == Language::Python)))
                    && b[i..].starts_with(&[c, c]);
                if triple {
                    i += 2
                }
                mode = Mode::String {
                    quote: c,
                    triple,
                    escaped: false,
                };
            } else if !colors {
                i += 1;
                continue;
            }
        }
        let role = match mode {
            Mode::Line => {
                if let Some(n) = memchr::memchr(b'\n', &b[i..]) {
                    i += n;
                    mode = Mode::Plain;
                } else {
                    i = b.len()
                }
                Role::Marker
            }
            Mode::Comment => {
                let close = comment.expect("comment mode has a terminator").1;
                if let Some(n) = memchr::memmem::find(&b[i..], close.as_bytes()) {
                    i += n + close.len();
                    mode = Mode::Plain;
                } else {
                    i = b.len()
                }
                Role::Marker
            }
            Mode::String {
                quote,
                triple,
                mut escaped,
            } => {
                let multiline = triple || (quote == b'`' && lang.multiline_string() == Some(quote));
                while i < b.len() {
                    if escaped {
                        escaped = false;
                        if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') {
                            i += 1;
                        }
                        i += 1;
                    } else if b[i] == b'\\' {
                        escaped = true;
                        i += 1;
                    } else if b[i] == b'\n' && !multiline {
                        mode = Mode::Plain;
                        break;
                    } else if b[i] == quote && (!triple || b[i..].starts_with(&[quote; 3])) {
                        i += if triple { 3 } else { 1 };
                        mode = Mode::Plain;
                        break;
                    } else {
                        i += 1;
                    }
                }
                if mode != Mode::Plain {
                    mode = Mode::String {
                        quote,
                        triple,
                        escaped,
                    };
                }
                if lang == Language::Json
                    && body[i..].trim_start_matches([' ', '\t']).starts_with(':')
                {
                    Role::Widget
                } else {
                    Role::Code
                }
            }
            Mode::Plain => {
                i += 1;
                if lang.variable(c) {
                    let close = match b.get(i) {
                        Some(b'{') => Some(b'}'),
                        Some(b'(') if lang == Language::Makefile => Some(b')'),
                        _ => None,
                    };
                    let first = i + usize::from(close.is_some());
                    let mut j = first;
                    while j < b.len()
                        && (b[j].is_ascii_alphanumeric()
                            || b[j] == b'_'
                            || (matches!(lang, Language::Css | Language::Makefile)
                                && matches!(b[j], b'-' | b'.')))
                    {
                        j += 1;
                    }
                    if j == first || close.is_some_and(|end| b.get(j) != Some(&end)) {
                        continue;
                    }
                    i = j + usize::from(close.is_some());
                    Role::Text
                } else if c.is_ascii_digit() {
                    while i < b.len()
                        && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'.' | b'_'))
                    {
                        i += 1
                    }
                    Role::Math
                } else if c == b'#' && lang == Language::Css {
                    let mut j = i;
                    while j < b.len() && b[j].is_ascii_hexdigit() {
                        j += 1;
                    }
                    if !(3..=8).contains(&(j - i)) {
                        continue;
                    }
                    i = j;
                    Role::Math
                } else if c == b'[' && lang == Language::Toml && {
                    let before = body[..start].trim_end_matches([' ', '\t']);
                    before.is_empty() || before.ends_with('\n')
                } {
                    let mut j = i;
                    while j < b.len() && !matches!(b[j], b'\n' | b']') {
                        j += 1;
                    }
                    if b.get(j) != Some(&b']') {
                        continue;
                    }
                    i = j + 1;
                    Role::Link
                } else if c == b'<' && lang == Language::Php && b[start..].starts_with(b"<?php") {
                    i = start + 5;
                    Role::Link
                } else if c.is_ascii_alphabetic() || c == b'_' {
                    while i < b.len()
                        && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || lang.word_extra(b[i]))
                    {
                        i += 1;
                    }
                    let Some(role) = lang.word(&body[start..i], &body[i..], &body[..start]) else {
                        continue;
                    };
                    role
                } else {
                    continue;
                }
            }
        };
        if i > start {
            emit(start..i, role)
        }
    }
    mode
}
