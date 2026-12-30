//! The rendered selection is also offered to other applications as HTML.
//! Both formats walk the same spans. Full-document Copy uses Markdown.
use super::*;
use kern_core::StyleSet;
use std::fmt::Write;

impl<M: TextMetrics + Clone> App<M> {
    pub(super) fn desktop_copy(&self, flavor: CopyFlavor) -> Option<Effect> {
        let state = &self.state;
        if state.selection().is_collapsed() {
            return None;
        }
        if flavor == CopyFlavor::Markdown || state.index().is_source() {
            return Some(Effect::SetMarkdownClipboard(state.selected_source()));
        }
        if state.selection().range() == (0..state.byte_len()) {
            let text = kern_core::export::export_index(state.index(), self.config.export_options());
            if !text.is_empty() {
                return Some(Effect::SetMarkdownClipboard(text));
            }
        }
        self.rendered_clipboard(None)
    }

    pub(super) fn rendered_clipboard(&self, cut: Option<CutTarget>) -> Option<Effect> {
        let Fragment { text, html, styled } = self
            .state
            .selected_runs()
            .collect(Fragment::read, Fragment::append);
        if text.is_empty() {
            return None;
        }
        Some(if styled {
            Effect::SetRichClipboard {
                text,
                html: cf_html(&html),
                cut,
            }
        } else if let Some(target) = cut {
            Effect::CutToClipboard { text, target }
        } else {
            Effect::SetClipboard(text)
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Fragment {
    text: String,
    html: String,
    styled: bool,
}

impl Fragment {
    fn read(runs: &kern_view::SelectedRuns<'_>) -> Self {
        let mut text = String::with_capacity(runs.range().len());
        let mut html = String::new();
        let mut styled = false;
        runs.visit(|_, leaf, styles, raw, link| {
            text.push_str(raw);
            let bold = styles.contains(StyleSet::STRONG)
                || matches!(leaf, BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_));
            let italic = styles.contains(StyleSet::EMPHASIS);
            let code = styles.contains(StyleSet::CODE)
                || matches!(leaf, BlockKind::FencedCode | BlockKind::IndentedCode);
            let strike = styles.contains(StyleSet::STRIKETHROUGH);

            if !styled {
                if !(bold || italic || code || strike || link.is_some()) {
                    return;
                }
                html.reserve(runs.range().len());
                escape(&mut html, &text[..text.len() - raw.len()]);
                styled = true;
            }
            if let Some(link) = link {
                html.push_str("<a href=\"");
                escape(&mut html, link_url(link));
                html.push_str("\">");
            }
            let tags = [
                (bold, "<strong>", "</strong>"),
                (italic, "<em>", "</em>"),
                (strike, "<s>", "</s>"),
                (code, "<code>", "</code>"),
            ];
            for (yes, start, _) in tags {
                if yes {
                    html.push_str(start);
                }
            }
            escape(&mut html, raw);
            for (yes, _, end) in tags.into_iter().rev() {
                if yes {
                    html.push_str(end);
                }
            }
            if link.is_some() {
                html.push_str("</a>");
            }
        });
        Self { text, html, styled }
    }

    fn append(&mut self, next: Self) {
        if next.styled {
            if !self.styled {
                escape(&mut self.html, &self.text);
                self.styled = true;
            }
            self.html.push_str(&next.html);
        } else if self.styled {
            escape(&mut self.html, &next.text);
        }
        self.text.push_str(&next.text);
    }
}

fn escape(out: &mut String, s: &str) {
    let mut start = 0;
    for (i, c) in s.bytes().enumerate() {
        let entity = match c {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            _ => continue,
        };
        out.push_str(&s[start..i]);
        out.push_str(entity);
        start = i + 1;
    }
    out.push_str(&s[start..]);
}

fn cf_html(body: &str) -> Vec<u8> {
    const BEFORE: &str = "<html><body><!--StartFragment--><span style=\"white-space:pre-wrap\">";
    const AFTER: &str = "</span><!--EndFragment--></body></html>";
    const HEADER:&str="Version:1.0\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let start = HEADER.len();
    let end = start + BEFORE.len() + body.len() + AFTER.len();
    let a = start + "<html><body><!--StartFragment-->".len();
    let b = end - "<!--EndFragment--></body></html>".len();
    let mut out = String::with_capacity(end);
    let _=write!(out,"Version:1.0\r\nStartHTML:{start:010}\r\nEndHTML:{end:010}\r\nStartFragment:{a:010}\r\nEndFragment:{b:010}\r\n");
    debug_assert_eq!(out.len(), start);
    out.push_str(BEFORE);
    out.push_str(body);
    out.push_str(AFTER);
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AccessibleAction, TabbedMetrics};
    use kern_view::MockMetrics;

    type Editor = App<TabbedMetrics<MockMetrics>>;
    fn open(text: &str) -> Editor {
        App::from_text(
            TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
            text,
            650.,
            300.,
        )
        .with_desktop()
    }

    fn select(app: &mut Editor, range: std::ops::Range<usize>) {
        app.handle(Event::Accessible(AccessibleAction::Select(range)));
    }

    #[test]
    fn full_copy_uses_export_options_but_source_and_explicit_markdown_stay_exact() {
        for raw in [
            "# Heading\n\n- [ ] task",
            "* alpha\n* beta\n\n7. A\n31. B\n",
            "[] standalone\n## [x] Title\n\n::note::\n",
        ] {
            let mut app = open(raw);
            for style in [
                crate::config::ExtensionExport::Portable,
                crate::config::ExtensionExport::Preserve,
                crate::config::ExtensionExport::Lint,
            ] {
                let mut c = app.config().clone();
                c.gfm_extension_export_strategy = style;
                app.handle(Event::SettingsChanged(c));
                select(&mut app, 0..raw.len());
                let expected = kern_core::export_markdown(
                    app.state().index().text_buffer(),
                    app.config().export_options(),
                );
                assert_eq!(
                    app.handle(Event::Copy),
                    vec![Effect::SetMarkdownClipboard(expected)]
                );
                assert_eq!(
                    app.desktop_copy(CopyFlavor::Markdown),
                    Some(Effect::SetMarkdownClipboard(raw.into()))
                );
                assert_eq!(app.text(), raw);
                assert!(!app.is_dirty());
            }
            let mut c = app.config().clone();
            c.source_mode = true;
            app.handle(Event::SettingsChanged(c));
            select(&mut app, 0..raw.len());
            assert_eq!(
                app.handle(Event::Copy),
                vec![Effect::SetMarkdownClipboard(raw.into())]
            );
        }
    }

    #[test]
    fn joining_large_selections_preserves_all_formatting_and_blank_lines() {
        let plain = format!("{} < < & \"\n\n", "한a🙂".repeat(120)).repeat(354);
        let rich = "[link **text**][id] *끝* $x^2$ ![img](file.png)\n\n".repeat(50);
        let raw = format!(
            "시작\n\n{plain}\n \n{rich}  \n{plain}\n\n**bold**\n\n{plain}끝\n\n[id]: https://example.org/?a=2&b=1\n"
        );
        let mut app = open(&raw);
        let begin = raw.find("한a").unwrap() + "한".len();
        let end = raw.rfind("끝").unwrap();
        select(&mut app, begin..end);
        let runs = app.state().selected_runs();
        let expected = Fragment::read(&runs);
        let mut count = 1;
        let actual = runs.collect(Fragment::read, |out, next| {
            count += 1;
            out.append(next);
        });
        assert!(count >= 3);
        assert_eq!(actual.text, expected.text);
        assert_eq!(actual.html, expected.html);
        assert_eq!(actual.styled, expected.styled);
        assert!(actual.html.starts_with("a🙂"));
        assert!(actual.html.contains("&lt; &lt; &amp; &quot;"));
        assert!(actual
            .html
            .contains("<a href=\"https://example.org/?a=2&amp;b=1\"><strong>text</strong></a>"));
        assert_eq!(actual.text.matches('\u{fffc}').count(), 50);
        assert!(actual.text.contains("\n\n\n\nlink text"));
        assert_eq!(app.text(), raw);
    }

    #[test]
    fn link_targets_are_borrowed_in_order_across_interleaved_styles_and_images() {
        let raw = "ab [**A** ![B](b.png) C](one.md) [D][second] [E](3) f\n\n[second]: dir/2\n";
        let mut app = open(raw);
        let begin = raw.find("A**").unwrap();
        let end = raw.find(" f\n").unwrap();
        select(&mut app, begin..end);
        let mut links = Vec::new();
        app.state().selected_runs().visit(|at, _, _, s, link| {
            if let Some(link) = link {
                assert_eq!(*link, app.state().link_at(at).unwrap());
                links.push((s.to_owned(), link_url(link).to_owned()));
            }
        });
        assert_eq!(
            links
                .iter()
                .map(|(s, t)| (s.as_str(), t.as_str()))
                .collect::<Vec<_>>(),
            [
                ("A", "one.md"),
                (" ", "one.md"),
                (" C", "one.md"),
                ("D", "dir/2"),
                ("E", "3")
            ]
        );
    }

    #[test]
    fn selected_rich_text_round_trips_as_markdown_and_as_plain_unicode() {
        for (raw, plain, markdown) in [
            ("A **two words** here", "two words", "**two words**"),
            ("A *italic* here", "italic", "*italic*"),
            ("A ***한🙂*** here", "한🙂", "***한🙂***"),
            ("A ~~strike~~ here", "strike", "~~strike~~"),
            ("A `a<b && c` here", "a<b && c", "`a<b && c`"),
            (
                "A [link](https://example.com?a=1&b=2) here",
                "link",
                "[link](https://example.com?a=1&b=2)",
            ),
            ("A **B** & *I* here", "B & I", "**B** & *I*"),
            ("A **B**\n\n*I* here", "B\n\nI", "**B**\n\n*I*"),
        ] {
            let mut app = open(raw);
            let start = raw.find("A ").unwrap() + 2;
            let end = raw.find(" here").unwrap();
            select(&mut app, start..end);
            let effects = app.handle(Event::Copy);
            let [Effect::SetRichClipboard {
                text,
                html,
                cut: None,
            }] = effects.as_slice()
            else {
                panic!("{raw} {effects:?}")
            };
            assert_eq!(text, plain, "{raw}");
            assert_eq!(
                crate::clipboard::from_html(html).as_deref(),
                Some(markdown),
                "{raw}"
            );
            let cut = app.handle(Event::Cut);
            let [Effect::SetRichClipboard {
                cut: Some(target), ..
            }] = cut.as_slice()
            else {
                panic!("{raw} {cut:?}")
            };
            assert_eq!(app.text(), raw);
            app.handle(Event::CutCopied(*target));
            assert_ne!(app.text(), raw);
            app.handle(Event::Key(
                KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL),
            ));
            assert_eq!(app.text(), raw);
        }
    }

    #[test]
    fn shift_paste_bypasses_semantics_and_altgr_is_unbound() {
        let mut app = open("plain");
        let mut key = KeyEvent::new(Key::Char('v')).with(Modifiers::CTRL);
        assert_eq!(app.handle(Event::Key(key)), vec![Effect::RequestClipboard]);
        key.modifiers.shift = true;
        assert_eq!(
            app.handle(Event::Key(key)),
            vec![Effect::RequestPlainClipboard]
        );
        key.modifiers.alt = true;
        assert_eq!(shell_shortcut(key), None);
        app.handle(Event::Clipboard(Some("first\r\nsecond".into())));
        assert_eq!(app.text(), "first\nsecondplain");
        app.handle(Event::Key(
            KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL),
        ));
        assert_eq!(app.text(), "plain");
    }
}
