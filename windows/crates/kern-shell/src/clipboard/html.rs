//! Microsoft HTML Format uses UTF-8 byte offsets, including the ASCII
//! description. Read enclosing tags for their formatting but paste only
//! the selected text. Tokenization does not fetch or execute anything.
use super::{monospace, Attributes, Markdown};
use html5gum::{DefaultEmitter, HtmlString, StartTag, Token, Tokenizer};
use std::ops::Range;

pub(crate) fn from_html(bytes: &[u8]) -> Option<String> {
    let bytes = bytes.split(|b| *b == 0).next()?;
    let input = std::str::from_utf8(bytes).ok()?;
    let first = input.find('<').unwrap_or(input.len());
    let header = &input[..first];
    let offset = |key: &str| -> Option<usize> {
        header.split(['\r', '\n']).find_map(|s| {
            let (name, value) = s.split_once(':')?;
            if !key.eq_ignore_ascii_case(name.trim()) {
                return None;
            }
            value.trim().parse().ok()
        })
    };
    let start =
        offset("StartHTML").unwrap_or_else(|| first.min(offset("StartFragment").unwrap_or(first)));
    let end = offset("EndHTML").unwrap_or(input.len());
    let context = input.get(start..end)?;
    let valid = |range: &Range<usize>| {
        range.start >= start
            && range.end <= end
            && range.start < range.end
            && input.is_char_boundary(range.start)
            && input.is_char_boundary(range.end)
    };
    let section = |a, b| Some(offset(a)?..offset(b)?).filter(valid);
    let markers = || {
        let tag = "<!--StartFragment-->";
        let a = context.find(tag)? + tag.len();
        let b = a + context[a..].find("<!--EndFragment-->")?;
        Some(start + a..start + b)
    };
    let fragment = section("StartFragment", "EndFragment")
        .or_else(markers)
        .or_else(|| {
            // Do not paste the surrounding page if a producer supplied a bad
            // byte offset. The next available clipboard format is more useful.
            (!header.to_ascii_lowercase().contains("startfragment:")).then_some(start..end)
        })?;
    let selected = section("StartSelection", "EndSelection")
        .filter(|r| r.start >= fragment.start && r.end <= fragment.end)
        .unwrap_or(fragment);
    let mut parser = Parser::default();
    parser.read(&input[start..selected.start], false);
    parser.read(&input[selected], true);
    parser.markdown.finish()
}

#[derive(Clone, Default)]
struct Format {
    attrs: Attributes,
    hidden: bool,
    pre: bool,
}

#[derive(Default)]
struct Parser {
    current: Format,
    stack: Vec<(HtmlString, Format)>,
    markdown: Markdown,
    has_text: bool,
    gap: &'static str,
}

impl Parser {
    fn read(&mut self, input: &str, emit: bool) {
        if input.is_empty() {
            return;
        }
        let mut emitter = DefaultEmitter::<()>::default();
        emitter.naively_switch_states(true);
        for token in Tokenizer::new_with_emitter(input, emitter).flatten() {
            match token {
                Token::StartTag(tag) => self.open(tag, emit),
                Token::EndTag(tag) => self.close(&tag.name, emit),
                Token::String(s) if emit && !self.current.hidden => {
                    if let Ok(raw) = std::str::from_utf8(&s) {
                        self.content(raw);
                    }
                }
                _ => {}
            }
        }
    }

    fn open(&mut self, tag: StartTag<()>, emit: bool) {
        let name = tag.name.as_slice();
        let attr =
            |key: &[u8]| -> Option<&str> { std::str::from_utf8(tag.attributes.get(key)?).ok() };
        if name == b"br" {
            if emit && !self.current.hidden {
                self.gap = "";
                self.markdown.text(&Attributes::default(), "\n");
                self.has_text = false;
            }
            return;
        }
        if matches!(
            name,
            b"img"
                | b"meta"
                | b"base"
                | b"link"
                | b"input"
                | b"area"
                | b"col"
                | b"embed"
                | b"hr"
                | b"source"
                | b"track"
                | b"wbr"
                | b"param"
        ) {
            if emit && !self.current.hidden && name == b"img" {
                if let Some(alt) = attr(b"alt") {
                    self.content(alt);
                }
            }
            return;
        }
        if tag.self_closing {
            return;
        }
        let mut next = self.current.clone();
        match name {
            b"head" | b"title" | b"script" | b"style" | b"noscript" | b"template" => {
                next.hidden = true
            }
            b"b" | b"strong" | b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" | b"th" => {
                next.attrs.bold = true
            }
            b"i" | b"em" | b"cite" | b"var" => next.attrs.italic = true,
            b"strike" | b"s" | b"del" => next.attrs.strike = true,
            b"pre" => {
                next.pre = true;
                next.attrs.mono = true;
            }
            b"code" | b"kbd" | b"tt" | b"samp" => next.attrs.mono = true,
            b"font" => {
                if let Some(family) = attr(b"face") {
                    next.attrs.mono = monospace(family);
                }
            }
            b"a" => {
                if let Some(link) = attr(b"href") {
                    next.attrs.link = Some(link.trim().into());
                }
            }
            _ => {}
        }
        if attr(b"hidden").is_some() {
            next.hidden = true;
        }
        if let Some(style) = attr(b"style") {
            next.style(style);
        }
        if emit && !next.hidden && block(name) {
            self.break_block();
        }
        self.stack
            .push((tag.name, std::mem::replace(&mut self.current, next)));
    }

    fn close(&mut self, name: &[u8], emit: bool) {
        if emit && !self.current.hidden {
            if block(name) {
                self.break_block();
            } else if matches!(name, b"td" | b"th") && self.has_text {
                self.gap = "\t";
            }
        }
        if let Some(i) = self.stack.iter().rposition(|(n, _)| n.as_slice() == name) {
            self.stack.truncate(i + 1);
            if let Some((_, parent)) = self.stack.pop() {
                self.current = parent;
            }
        }
    }

    fn break_block(&mut self) {
        if self.has_text {
            self.gap = "\n";
        }
    }

    fn literal(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if !self.gap.is_empty() {
            if self.gap == " " {
                self.markdown.text(&self.current.attrs, self.gap);
            } else {
                self.markdown.text(&Attributes::default(), self.gap);
            }
            self.gap = "";
        }
        self.markdown.text(&self.current.attrs, s);
        self.has_text = true;
    }

    fn content(&mut self, s: &str) {
        if self.current.pre {
            self.literal(s);
            return;
        }
        // Collapse HTML whitespace, but keep non-breaking spaces and
        // whitespace inside preformatted source intact.
        for part in s.split_inclusive([' ', '\n', '\r', '\t', '\x0c']) {
            let word = part.trim_end_matches([' ', '\n', '\r', '\t', '\x0c']);
            self.literal(word);
            if word.len() != part.len() && self.has_text && self.gap.is_empty() {
                self.gap = " ";
            }
        }
    }
}

fn block(tag: &[u8]) -> bool {
    matches!(
        tag,
        b"p" | b"div"
            | b"pre"
            | b"li"
            | b"section"
            | b"article"
            | b"header"
            | b"footer"
            | b"blockquote"
            | b"h1"
            | b"h2"
            | b"h3"
            | b"h4"
            | b"h5"
            | b"h6"
            | b"tr"
            | b"table"
            | b"ul"
            | b"ol"
    )
}

impl Format {
    fn style(&mut self, style: &str) {
        for declaration in style.split(';') {
            let Some((property, value)) = declaration.split_once(':') else {
                continue;
            };
            let value = value.trim().to_ascii_lowercase();
            let v = value.trim_end_matches("!important").trim();
            match property.trim().to_ascii_lowercase().as_str() {
                "font-weight" => {
                    self.attrs.bold =
                        matches!(v, "bold" | "bolder") || v.parse::<u16>().is_ok_and(|n| n >= 600)
                }
                "font-style" => self.attrs.italic = matches!(v, "italic" | "oblique"),
                "text-decoration" | "text-decoration-line" => {
                    self.attrs.strike = v.split_ascii_whitespace().any(|s| s == "line-through")
                }
                "font-family" => self.attrs.mono = monospace(v),
                "white-space" => self.pre = matches!(v, "pre" | "pre-wrap" | "break-spaces"),
                "display" if v == "none" => self.hidden = true,
                "visibility" if v == "hidden" => self.hidden = true,
                _ => {}
            }
        }
    }
}
