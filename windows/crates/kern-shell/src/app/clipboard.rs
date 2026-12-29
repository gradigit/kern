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
        let mut text = String::new();
        let mut html = String::new();
        let mut styled = false;
        self.state.visit_selected_text(|offset, leaf, styles, raw| {
            text.push_str(raw);
            let bold = styles.contains(StyleSet::STRONG)
                || matches!(leaf, BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_));
            let italic = styles.contains(StyleSet::EMPHASIS);
            let code = styles.contains(StyleSet::CODE)
                || matches!(leaf, BlockKind::FencedCode | BlockKind::IndentedCode);
            let strike = styles.contains(StyleSet::STRIKETHROUGH);
            let link = if styles.contains(StyleSet::LINK) {
                self.state.link_at(offset)
            } else {
                None
            };
            if !styled {
                if !(bold || italic || code || strike || link.is_some()) {
                    return;
                }
                escape(&mut html, &text[..text.len() - raw.len()]);
                styled = true;
            }
            if let Some(link) = &link {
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
