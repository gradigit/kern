//! Semantic paste follows NativeMarkdownTextView.markdownInlineFragment.
//! RTF and HTML producers supply the same small set of text attributes.
//! No fonts, colors or other application-specific formatting enter the file.
use std::rc::Rc;
mod html;
pub(crate) use html::from_html;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Attributes {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mono: bool,
    pub link: Option<Rc<str>>,
}

pub(crate) fn monospace(family: &str) -> bool {
    family.split(',').any(|font| {
        let font = font.trim().trim_matches(['\'', '"']).to_ascii_lowercase();
        font.contains("mono")
            || matches!(
                font.as_str(),
                "courier"
                    | "courier new"
                    | "consolas"
                    | "menlo"
                    | "lucida console"
                    | "cascadia code"
                    | "sfmono-regular"
                    | "fixedsys"
            )
    })
}

#[derive(Default)]
pub(crate) struct Markdown {
    out: String,
    pending: String,
    current: Attributes,
}

impl Markdown {
    pub fn text(&mut self, attrs: &Attributes, raw: &str) {
        if raw.is_empty() {
            return;
        }
        if &self.current != attrs {
            self.flush();
            self.current.clone_from(attrs);
        }
        self.pending.push_str(raw);
    }

    fn flush(&mut self) {
        let s = &self.pending;
        let core = s.trim();
        let out = &mut self.out;
        if core.is_empty() {
            out.push_str(s);
        } else {
            let leading = s.len() - s.trim_start().len();
            out.push_str(&s[..leading]);
            self.current.write(out, core);
            out.push_str(&s[leading + core.len()..]);
        }
        self.pending.clear();
    }

    pub fn finish(mut self) -> Option<String> {
        self.flush();
        (!self.out.is_empty()).then_some(self.out)
    }
}

impl Attributes {
    fn write(&self, out: &mut String, core: &str) {
        if self.mono {
            let marker = if core.contains('`') { "``" } else { "`" };
            out.push_str(marker);
            out.push_str(core);
            out.push_str(marker);
        } else if let Some(link) = self
            .link
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if link == core && !core.chars().any(escaped) {
                out.push('<');
                out.push_str(link);
                out.push('>');
            } else {
                out.push('[');
                write_escaped(out, core);
                out.push_str("](");
                out.push_str(link);
                out.push(')');
            }
        } else {
            let marker = match (self.strike, self.bold, self.italic) {
                (false, false, false) => "",
                (false, false, true) => "*",
                (false, true, false) => "**",
                (false, true, true) => "***",
                (true, false, false) => "~~",
                (true, false, true) => "~~*",
                (true, true, false) => "~~**",
                (true, true, true) => "~~***",
            };
            out.push_str(marker);
            write_escaped(out, core);
            out.extend(marker.chars().rev());
        }
    }
}

fn escaped(c: char) -> bool {
    matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '(' | ')' | '~')
}

fn write_escaped(out: &mut String, s: &str) {
    let mut start = 0;
    for (i, c) in s.char_indices().filter(|&(_, c)| escaped(c)) {
        out.push_str(&s[start..i]);
        out.push('\\');
        out.push(c);
        start = i + 1;
    }
    out.push_str(&s[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_mac_paste_normalization_and_style_precedence() {
        let mut m = Markdown::default();
        let mut a = Attributes {
            bold: true,
            ..Default::default()
        };
        m.text(&a, "Bold ");
        a.bold = false;
        a.italic = true;
        m.text(&a, "Italic ");
        a.link = Some("https://example.com/docs".into());
        m.text(&a, "Link");
        assert_eq!(
            m.finish().unwrap(),
            "**Bold** *Italic* [Link](https://example.com/docs)"
        );
        let mut m = Markdown::default();
        a.link = None;
        a.bold = true;
        a.strike = true;
        m.text(&a, " \n한 ");
        m.text(&a, "é🙂\t");
        a.link = Some("https://example.org".into());
        m.text(&a, "https://example.org ");
        a.mono = true;
        m.text(&a, "a`b");
        assert_eq!(
            m.finish().unwrap(),
            " \n~~***한 é🙂***~~\t<https://example.org> ``a`b``"
        );
    }

    #[test]
    fn preserves_whitespace_and_escapes_text_without_copying_the_source_style() {
        let mut m = Markdown::default();
        m.text(
            &Attributes {
                strike: true,
                ..Default::default()
            },
            "\n\t  ",
        );
        m.text(&Attributes::default(), r"\*hello_ [A](B)~ ``!");
        assert_eq!(
            m.finish().unwrap(),
            concat!("\n\t  ", r"\\\*hello\_ \[A\]\(B\)\~ \`\`!")
        );
    }
}

#[cfg(test)]
mod html_tests {
    use super::*;

    fn cf_html(prefix: &str, fragment: &str, suffix: &str) -> Vec<u8> {
        let header = |a, b, c, d| {
            format!("Version:1.0\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n")
        };
        let a = header(0, 0, 0, 0).len();
        let c = a + prefix.len();
        let d = c + fragment.len();
        let b = d + suffix.len();
        format!("{}{prefix}{fragment}{suffix}\0", header(a, b, c, d)).into_bytes()
    }

    #[test]
    fn cf_html_uses_byte_offsets_enclosing_tags_and_an_optional_selection() {
        let data = cf_html(
            "<html><head><title>title</title></head><body>한🙂<strong>before ",
            "two words &amp; 한",
            " after</strong></body></html>",
        );
        assert_eq!(from_html(&data).unwrap(), "**two words & 한**");
        let mut data = String::from_utf8(cf_html(
            "<a href='https://example.org/?k=1&amp;v=2'>",
            "before 🙂quote words after",
            "</a>",
        ))
        .unwrap();
        let sub = "🙂quote words";
        let start = data.find(sub).unwrap();
        let end = start + sub.len();
        data.replace_range(
            0..0,
            &format!(
                "StartSelection:{:010}\r\nEndSelection:{:010}\r\n",
                start + 52,
                end + 52
            ),
        );
        // Header insertion shifts both the context and the fragment.
        for key in ["StartHTML:", "EndHTML:", "StartFragment:", "EndFragment:"] {
            let i = data.find(key).unwrap() + key.len();
            let n = data[i..i + 10].parse::<usize>().unwrap() + 52;
            data.replace_range(i..i + 10, &format!("{n:010}"));
        }
        assert_eq!(
            from_html(data.as_bytes()).unwrap(),
            "[🙂quote words](https://example.org/?k=1&v=2)"
        );
    }

    #[test]
    fn html_supports_mac_semantics_office_inline_styles_and_monospace() {
        for (html, expected) in [
            ("<b>Bold</b> <i>Italic</i> <a href='https://example.com/docs'>Link</a>","**Bold** *Italic* [Link](https://example.com/docs)"),
            ("<p> <strong>bold text</strong>  <s>gone</s></p><div>A <code>_b</code></div>","**bold text** ~~gone~~\nA `_b`"),
            ("<span style='font-weight:700;font-style:italic;text-decoration:line-through'> x </span><br>y","~~***x***~~\ny"),
            ("<pre>abc  x\ny</pre><span style='font-family:Consolas'>f`g</span>","`abc  x\ny`\n``f`g``"),
            ("<table><tr><th>K</th><th>V</th></tr><tr><td>1</td><td>two</td></tr></table>", "**K**\t**V**\n1\ttwo"),
            ("<style>b { color: blue; }</style><script>fetch('ignored')</script><p>&#x1F642; [ok]</p><span hidden>bad</span>", "🙂 \\[ok\\]"),
            ("<div>ignore<!--StartFragment--><em>yes</em><!--EndFragment-->ignore</div>", "*yes*"),
        ]{
            assert_eq!(from_html(html.as_bytes()).as_deref(),Some(expected),"{html:?}");
        }
    }

    #[test]
    fn incomplete_or_invalid_metadata_falls_back_instead_of_pasting_context() {
        for bad in [
            b"\xff".as_slice(),
            b"",
            b"<style>ignore this</style>",
            b"StartFragment:0\r\nEndFragment:9999999\r\n<body>private context</body>",
        ] {
            assert!(from_html(bad).is_none());
        }
        let data = cf_html("<h2>", "후속 text", "</h2>");
        for end in 0..=data.len() {
            let _ = from_html(&data[..end]);
        }
    }
}
