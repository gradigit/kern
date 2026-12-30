//! The rendered selection is also offered to other applications as HTML.
//! Full-document Copy uses the selected Markdown export options.
use super::*;
use kern_core::StyleSet;
use std::io::Write;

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
        let runs = self.state.selected_runs();
        let (parts, prepared) = Fragment::prepare(&runs);
        let size = parts.iter().map(|part| part.text.len()).sum::<usize>();
        if size == 0 {
            return None;
        }
        let styled = parts.iter().any(|part| part.styled);
        let html = styled.then(|| cf_html(&parts));
        let mut iter = parts.into_iter();
        let mut merged = iter.next()?;
        merged.text.reserve_exact(size - merged.text.len());
        for part in iter {
            merged.text.push_str(&part.text);
        }
        let html = html.or_else(|| {
            (!runs.matches_source(&merged.text)).then(|| cf_html(std::slice::from_ref(&merged)))
        });
        let text = merged.text;
        Some(if let Some(html) = html {
            let markdown = prepared
                .or_else(|| runs.markdown())
                // A partial heading or fenced code selection can have only
                // block-level formatting. Keep the existing rich conversion
                // for that case when there is no Markdown syntax to retain.
                .filter(|md| !styled || *md != text)
                .or_else(|| crate::clipboard::from_html(&html))
                .unwrap_or_else(|| text.clone());
            Effect::SetRichClipboard {
                text,
                html,
                markdown,
                cut,
            }
        } else if let Some(target) = cut {
            Effect::CutToClipboard { text, target }
        } else {
            Effect::SetClipboard(text)
        })
    }

    pub(super) fn paste_markdown(&mut self, text: String, serial: u32, effects: &mut Vec<Effect>) {
        // A rendered cut can leave paired delimiters behind, or insert new
        // ones at the cut. If nothing has moved, invert that exact edit as
        // a fresh replacement. No clipboard metadata can supply its range.
        if self.find_focused() || self.state.index().is_source() {
            self.handle_clipboard(Some(text), effects);
            return;
        }
        if self.cut_location == Some((self.cut_target(), serial)) {
            if let Some(edit) = self.state.index().last_edit() {
                let start = edit.byte_range.start;
                let range = start..start + edit.inserted.len();
                let text = if text == edit.removed {
                    text
                } else {
                    edit.removed.clone()
                };
                let outcome = self.apply_edit(Command::ReplaceRange { range, text }, "paste");
                self.note_outcome(outcome, effects);
                return;
            }
        }
        if !self.state.selection().is_collapsed() {
            let runs = self.state.selected_runs();
            let range = runs.range();
            let exact = runs.matches_source(&text);
            // Copy then Paste over the same range consumes the selection
            // without nesting its formatting or changing the Markdown.
            let same_fragment = || {
                if range.len() > text.len() || range.len() == self.state.byte_len() {
                    return false;
                }
                let Some(md) = runs.markdown() else {
                    return false;
                };
                if md == text {
                    return true;
                }
                // Only block formatting went through the HTML converter.
                // Its punctuation escapes may differ from the source.
                let block = self.state.block_at_source(range.start);
                let block_style = block.is_some_and(|i| {
                    matches!(
                        self.state.index().blocks()[i].semantic_leaf(),
                        BlockKind::AtxHeading(_)
                            | BlockKind::SetextHeading(_)
                            | BlockKind::FencedCode
                            | BlockKind::IndentedCode
                    )
                });
                block_style
                    && runs.matches_source(&md)
                    && matches!(self.rendered_clipboard(None),
                        Some(Effect::SetRichClipboard { markdown, .. }) if markdown == text)
            };
            if exact || same_fragment() {
                let text = if exact {
                    text
                } else {
                    self.state.selected_source()
                };
                let outcome = self.apply_edit(Command::ReplaceRange { range, text }, "paste");
                self.note_outcome(outcome, effects);
                return;
            }
        }
        if let Some(command) = self.state.markdown_paste(&text) {
            let outcome = self.apply_edit(command, "paste");
            self.note_outcome(outcome, effects);
        } else {
            self.handle_clipboard(Some(text), effects);
        }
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

    // Copy the source in parallel with producing the two visible formats
    // when the selection is large enough to be split into worker batches.
    fn prepare(runs: &kern_view::SelectedRuns<'_>) -> (Vec<Self>, Option<String>) {
        if runs.range().len() < 512 * 1024
            || std::thread::available_parallelism().map_or(true, |n| n.get() < 2)
        {
            return (Self::sections(runs), None);
        }
        std::thread::scope(|scope| {
            let worker = std::thread::Builder::new()
                .name("Kern clipboard".into())
                .spawn_scoped(scope, || runs.markdown())
                .ok();
            let parts = Self::sections(runs);
            let md = worker.and_then(|w| w.join().expect("selection worker panicked"));
            (parts, md)
        })
    }

    fn sections(runs: &kern_view::SelectedRuns<'_>) -> Vec<Self> {
        runs.collect(
            |runs| vec![Self::read(runs)],
            |all, mut next| all.append(&mut next),
        )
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

fn cf_html(parts: &[Fragment]) -> Vec<u8> {
    const BEFORE: &str = "<html><body><!--StartFragment--><span style=\"white-space:pre-wrap\">";
    const AFTER: &str = "</span><!--EndFragment--></body></html>";
    const LABELS: &str =
        "Version:1.0\r\nStartHTML:\r\nEndHTML:\r\nStartFragment:\r\nEndFragment:\r\n";
    // Write each worker's output straight to its final byte buffer.
    // Unstyled sections need escaping only if the selection is rich.
    let estimate = parts
        .iter()
        .map(|p| if p.styled { p.html.len() } else { p.text.len() })
        .sum::<usize>();
    // An escaped byte can expand to six bytes. Leave room for up
    // to twenty digits if a ten-digit absolute byte offset may overflow.
    let width = if estimate > 1_600_000_000 { 20 } else { 10 };
    let start = LABELS.len() + 4 * width;
    let mut out = String::with_capacity(start + BEFORE.len() + estimate + AFTER.len());
    out.extend(std::iter::repeat_n(' ', start));
    out.push_str(BEFORE);
    for p in parts {
        if p.styled {
            out.push_str(&p.html);
        } else {
            escape(&mut out, &p.text);
        }
    }
    out.push_str(AFTER);
    let end = out.len();
    let a = start + "<html><body><!--StartFragment-->".len();
    let b = end - "<!--EndFragment--></body></html>".len();
    let mut bytes = out.into_bytes();
    write!(
        &mut bytes[..start],
        "Version:1.0\r\nStartHTML:{start:0width$}\r\nEndHTML:{end:0width$}\r\n\
         StartFragment:{a:0width$}\r\nEndFragment:{b:0width$}\r\n"
    )
    .expect("fixed-width HTML header");
    bytes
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
        let parts = Fragment::sections(&runs);
        assert!(parts.len() >= 3);
        let actual = app.handle(Event::Copy);
        let [Effect::SetRichClipboard {
            text,
            markdown,
            html,
            ..
        }] = actual.as_slice()
        else {
            panic!("expected three formats")
        };
        assert_eq!(text, &expected.text);
        assert_eq!(markdown, &raw[begin..end]);
        assert_eq!(*html, cf_html(std::slice::from_ref(&expected)));
        let html = std::str::from_utf8(html).unwrap();
        let offset = |key: &str| -> usize {
            html.lines()
                .find_map(|line| line.strip_prefix(key))
                .unwrap()
                .parse()
                .unwrap()
        };
        assert!(html[offset("StartHTML:")..].starts_with("<html>"));
        assert_eq!(offset("EndHTML:"), html.len());
        let selection = &html[offset("StartFragment:")..offset("EndFragment:")];
        assert!(selection.starts_with("<span style="));
        assert!(selection.ends_with("</span>"));
        let actual = expected;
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
                markdown: private,
                cut: None,
            }] = effects.as_slice()
            else {
                panic!("{raw} {effects:?}")
            };
            assert_eq!(text, plain, "{raw}");
            assert_eq!(private, markdown, "{raw}");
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

    fn mark(text: &str) -> (String, Range<usize>) {
        let (left, rest) = text.split_once('|').unwrap();
        let (mid, right) = rest.split_once('|').unwrap();
        (
            format!("{left}{mid}{right}"),
            left.len()..left.len() + mid.len(),
        )
    }

    fn check_fragment(text: &str, expected: &str) {
        let (raw, span) = mark(text);
        let mut app = open(&raw);
        select(&mut app, span.clone());
        let visible = app.state().selected_display_text();
        let effects = app.handle(Event::Copy);
        let [Effect::SetRichClipboard {
            text: plain,
            html,
            markdown,
            cut: None,
        }] = effects.as_slice()
        else {
            panic!("{text}: {effects:?}")
        };
        assert_eq!(markdown, expected, "{text}");
        assert_eq!(plain, &visible, "{text}");
        assert!(!html.is_empty());
        assert_eq!(app.text(), raw);
        let mut other = open("");
        other.handle(Event::ClipboardMarkdown(markdown.clone(), 11));
        assert_eq!(other.text(), expected, "{text}");
        let cut = app.handle(Event::Cut);
        let [Effect::SetRichClipboard {
            markdown,
            cut: Some(target),
            ..
        }] = cut.as_slice()
        else {
            panic!("{cut:?}")
        };
        assert_eq!(markdown, expected, "{text}");
        assert_eq!(app.text(), raw);
        app.handle(Event::FragmentCopied(*target, 12));
        let after = app.text();
        assert_ne!(after, raw, "{text}");
        app.handle(Event::ClipboardMarkdown(markdown.clone(), 12));
        assert_eq!(app.text(), raw, "paste at cut site {text}");
        let undo = || Event::Key(KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL));
        app.handle(undo());
        assert_eq!(app.text(), after, "undo paste {text}");
        app.handle(undo());
        assert_eq!(app.text(), raw, "undo cut {text}");
        assert_eq!(app.state().selection().range(), span);
        assert!(!app.is_dirty());
    }

    #[test]
    fn native_markdown_preserves_selected_objects_and_partial_inline_pairs() {
        for (text, expected) in [
            (
                "A |![대체](assets/a%20b.jpg \"My title\")| here",
                "![대체](assets/a%20b.jpg \"My title\")",
            ),
            (
                "A |[![alt](x.png)](home \"T\")| here",
                "[![alt](x.png)](home \"T\")",
            ),
            (
                "A |![alt][photo]| here\n\n[photo]: dir/image.png",
                "![alt][photo]",
            ),
            ("A |$x^2 + y_1$| here", "$x^2 + y_1$"),
            (
                "A\n\n|```mermaid\nflowchart TD\nA --> B\n```\n|\nlast",
                "```mermaid\nflowchart TD\nA --> B\n```\n",
            ),
            (
                "A\n\n|~~~rust\nlet value = 12;\n~~~|\n\nlast",
                "~~~rust\nlet value = 12;\n~~~",
            ),
            (
                "A\n\n|## Title\n\n* [x] item\n* two|\n\nend",
                "## Title\n\n* [x] item\n* two",
            ),
            ("A **b|ol|d** here", "**ol**"),
            ("# Hello |world|\n\nbody", "**world**"),
            ("~~~txt\nsome |text| here\n~~~\n", "`text`"),
            ("A ***w|or|d*** here", "***or***"),
            ("A __|word|__ here", "__word__"),
            ("A `c|od|e` here", "`od`"),
            ("A ~~str|uck|~~ here", "~~uck~~"),
            (
                "A [p|art|ial](dir/file \"Title\") here",
                "[art](dir/file \"Title\")",
            ),
            (
                "A [|**bold** 🙂|](dir/file \"Title\") here",
                "[**bold** 🙂](dir/file \"Title\")",
            ),
            (
                "A **one |two** and *three| four* here",
                "**two** and *three*",
            ),
            (
                "A **b|ol** ![a](a.png) _한|글_ here",
                "**ol** ![a](a.png) _한_",
            ),
            ("A [**b|ol|d**](page) here", "[**ol**](page)"),
            (
                "A [p|art|ial][] here\n\n[partial]: /page \"T\"",
                "[art][partial]",
            ),
            (
                "A [p|art|ial] here\n\n[partial]: /page \"T\"",
                "[art][partial]",
            ),
            (
                "A <http://ex|ample.com> ![img](a.png)| end",
                "[ample.com](<http://example.com>) ![img](a.png)",
            ),
            (
                "A |![img](a.png) <user|@example.com> end",
                "![img](a.png) [user](<mailto:user@example.com>)",
            ),
            ("A **one| two |three** end", " **two** "),
            ("A **one |two |three** end", "**two** "),
            (
                "A *one| two* and **three |four** here",
                " *two* and **three** ",
            ),
            (
                "A |![a](a.png) [xy|z][] end\n\n[xyz]: /url",
                "![a](a.png) [xy][xyz]",
            ),
        ] {
            check_fragment(text, expected);
        }
    }

    #[test]
    fn copying_over_the_same_selection_never_doubles_delimiters() {
        for sample in [
            "A **b|ol|d** text",
            "A **|bold|** text",
            "A |**bold**| text",
            "A [**b|ol|d**](address \"Title\") text",
            "A **one |two** and *three| four* end",
            "A |![logo](image.png)| end",
            "# Hello |world|\n\nbody",
            "~~~txt\nsome |text| here\n~~~\n",
            "# Hello |(world)|\n\nbody",
            "# Hello |there  |you\n\nbody",
        ] {
            let (raw, span) = mark(sample);
            let mut app = open(&raw);
            select(&mut app, span);
            let copy = app.handle(Event::Copy);
            let [Effect::SetRichClipboard { markdown, .. }] = copy.as_slice() else {
                panic!("{copy:?}")
            };
            app.handle(Event::ClipboardMarkdown(markdown.clone(), 18));
            assert_eq!(app.text(), raw, "{sample}");
            assert!(app.state().selection().is_collapsed());
            assert!(!app.is_dirty());
        }
    }

    #[test]
    fn paste_into_a_matching_run_keeps_one_layer_of_markers() {
        for (target, fragment, expected) in [
            ("A **a||b** Z", "**x**", "A **axb** Z"),
            (
                "A [|old|](a) Z",
                "[new](b \"title\")",
                "A [new](b \"title\") Z",
            ),
            ("A |[old](a)| Z", "[new](b)", "A [new](b) Z"),
            ("A **a|x|b** Z", "__두__", "A **a두b** Z"),
            ("A **|old|** Z", "**new**", "A **new** Z"),
            ("A _a||b_ Z", "*x*", "A _axb_ Z"),
            ("A ~~a||b~~ Z", "~~x~~", "A ~~axb~~ Z"),
            ("A `a||b` Z", "`x`", "A `axb` Z"),
            ("A ***a||b*** Z", "***x***", "A ***axb*** Z"),
            ("A [a||b](target) Z", "[x](target)", "A [axb](target) Z"),
            (
                "A [**a||b**](target) Z",
                "[**x**](target)",
                "A [**axb**](target) Z",
            ),
            ("A **a||b** Z", "*new*", "A **a*new*b** Z"),
            ("A **a||b** Z", "**x** and **y**", "A **ax** and **yb** Z"),
            ("A **ab**|| Z", "**x**", "A **abx** Z"),
            ("||A **ab** Z", "**x**", "**x**A **ab** Z"),
            ("|**ab**|", "**x**", "**x**"),
            ("# Hi t||here\n", "**wo**", "# Hi twohere\n"),
            ("~~~\nlet ||x;\n~~~", "`mut`", "~~~\nlet mutx;\n~~~"),
        ] {
            let (raw, span) = mark(target);
            let mut app = open(&raw);
            select(&mut app, span.clone());
            app.handle(Event::ClipboardMarkdown(fragment.into(), 18));
            assert_eq!(app.text(), expected, "{target}: {fragment}");
            app.handle(Event::Key(
                KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL),
            ));
            assert_eq!(app.text(), raw, "{target}: undo");
            assert_eq!(app.state().selection().range(), span);
        }
    }

    #[test]
    fn fragment_checks_caret_clipboard_and_pending_cut_identity() {
        let (raw, span) = mark("A **b|ol|d** Z");
        for change in ["caret", "sequence", "plain", "revision", "late"] {
            let mut app = open(&raw);
            select(&mut app, span.clone());
            let cut = app.handle(Event::Cut);
            let [Effect::SetRichClipboard {
                markdown,
                cut: Some(target),
                ..
            }] = cut.as_slice()
            else {
                panic!("{cut:?}")
            };
            if change == "late" {
                select(&mut app, 0..0);
                app.handle(Event::FragmentCopied(*target, 11));
                assert_eq!(app.text(), raw);
                continue;
            }
            app.handle(Event::FragmentCopied(*target, 11));
            assert_eq!(app.text(), "A **bd** Z");
            let (paste, expected) = match change {
                "caret" => {
                    select(&mut app, 0..0);
                    (
                        Event::ClipboardMarkdown(markdown.clone(), 11),
                        "**ol**A **bd** Z",
                    )
                }
                "sequence" => (Event::ClipboardMarkdown("new".into(), 12), "A **bnewd** Z"),
                "revision" => {
                    app.handle(Event::Text("X".into()));
                    select(&mut app, span.start..span.start);
                    (
                        Event::ClipboardMarkdown("more".into(), 11),
                        "A **bmoreXd** Z",
                    )
                }
                _ => (Event::Clipboard(Some("plain".into())), "A **bplaind** Z"),
            };
            app.handle(paste);
            assert_eq!(app.text(), expected, "{change}");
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
