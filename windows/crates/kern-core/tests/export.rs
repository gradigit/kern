//! Compatibility examples follow NativeMarkdownCodecOptionsTests and
//! NativeMarkdownCodecCalloutTests in the macOS suite.
use kern_core::{export_markdown, DocumentOptions, ExportOptions, ExportStyle::*, TextBuffer};

fn render(text: &str, style: kern_core::ExportStyle) -> String {
    let buffer = TextBuffer::from_text(text);
    let result = export_markdown(
        &buffer,
        ExportOptions {
            style,
            ..Default::default()
        },
    );
    assert!(buffer.eq_str(text), "export edited the source buffer");
    result
}

#[test]
fn mac_task_and_heading_examples() {
    let text = "1. [ ] one\n2. [x] two\n\n## [x] Heading\n";
    assert_eq!(render(text, Gfm), text);
    assert_eq!(
        render(text, Portable),
        "1. ☐ one\n2. ☑ two\n\n## ☑ Heading\n"
    );
    assert_eq!(
        render(text, Lint),
        "- [ ] 1. one\n- [x] 2. two\n\n- [x] Heading\n"
    );
    assert_eq!(render("## [X] 한글 ###\n", Lint), "- [x] 한글\n");
}

#[test]
fn ordinary_links_do_not_trigger_an_export_parse_but_later_task_boxes_still_do() {
    use kern_core::{export::export_index, BlockIndex};

    let raw = "# [Example](one)\n\n[alpha](url) and ![alt](two)\n\n> [link][id]\n";
    let index = BlockIndex::new(raw);
    assert!(index.cached_definitions().is_none());
    assert_eq!(export_index(&index, ExportOptions::default()), raw);
    assert!(index.cached_definitions().is_none());

    for (marker, expected) in [
        ("[]", "[ ]"),
        ("[ ]", "[ ]"),
        ("[x]", "[x]"),
        ("[X]", "[x]"),
    ] {
        let raw = format!("[link](two) 한\n{marker} task [link](url)\n");
        assert_eq!(
            render(&raw, Gfm),
            format!("[link](two) 한\n- {expected} task [link](url)\n")
        );
    }
    assert_eq!(render("> [!hint] note\n", Gfm), "> [!TIP] note\n");
}

#[test]
fn tasks_honor_disabled_extensions() {
    let text = "1. [X] one\n\n## [ ] Heading\n";
    let options = ExportOptions {
        style: Lint,
        document: DocumentOptions {
            ordered_tasks: false,
            heading_checkboxes: false,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(export_markdown(&TextBuffer::from_text(text), options), text);
}

#[test]
fn ordered_runs_restart_after_a_numbered_task_and_a_blank_line() {
    let text = "1. one\n5. five\n8. [ ] task\n7. seven\n7. eight\n\n5. five";
    assert_eq!(
        render(text, Gfm),
        "1. one\n2. five\n8. [ ] task\n7. seven\n8. eight\n\n5. five"
    );
    assert_eq!(
        export_markdown(
            &TextBuffer::from_text(text),
            ExportOptions {
                preserve_numbers: true,
                ..Default::default()
            }
        ),
        text
    );
    assert_eq!(
        render("> 4. one\n> 9. two\n3. outside\n", Gfm),
        "> 4. one\n> 5. two\n3. outside\n"
    );
}

#[test]
fn unnumbered_items_and_standalone_checkboxes_follow_the_dialect() {
    let text = "+   one\n* two\n* [X] checked\n\n[ ] standalone\n[] next\n";
    assert_eq!(
        render(text, Gfm),
        "- one\n- two\n- [x] checked\n\n- [ ] standalone\n- [ ] next\n"
    );
    assert_eq!(
        render(text, Kern),
        "+   one\n* two\n* [x] checked\n\n[ ] standalone\n[ ] next\n"
    );
}

#[test]
fn list_continuations_and_nested_lists_keep_their_depth_when_width_changes() {
    let text = "9. start\n2. later\n   wrapped\n   1. inner\n   1. more\n4. end\n";
    assert_eq!(
        render(text, Gfm),
        "9. start\n10. later\n    wrapped\n    1. inner\n    2. more\n11. end\n"
    );
    assert_eq!(
        render("*   top\n    + inner\n    + next\n* end", Gfm),
        "- top\n  - inner\n  - next\n- end"
    );
}

#[test]
fn changing_a_list_prefix_keeps_tabbed_children_in_the_same_container() {
    use pulldown_cmark::{Event, Options, Parser, Tag};

    for (text, expected) in [
        (
            "*\ttop\n\t- child\n\t- child2\n",
            "- top\n  - child\n  - child2\n",
        ),
        ("+   top\n\t# 하위\n", "- top\n  # 하위\n"),
        (
            "*\ttop\n\n\t\tcode\tliteral\n",
            "- top\n\n      code\tliteral\n",
        ),
        (">\t-\ttop\n>\t\t+ branch\n", ">\t- top\n>\t  - branch\n"),
        (
            "9. item\n2. two\n\t- inner\n",
            "9. item\n10. two\n     - inner\n",
        ),
        ("*\t\tfoo\tinside\n", "-   \tfoo\tinside\n"),
    ] {
        // Compare actual parser events as well as the spelling. List
        // digits, bullets and indentation have no text of their own.
        let events = |s: &str| {
            Parser::new_ext(s, Options::ENABLE_TASKLISTS)
                .filter(|e| {
                    matches!(
                        e,
                        Event::Start(
                            Tag::Item
                                | Tag::BlockQuote(_)
                                | Tag::CodeBlock(_)
                                | Tag::Heading { .. }
                        ) | Event::Text(_)
                            | Event::End(_)
                    )
                })
                .map(|e| format!("{e:?}"))
                .collect::<Vec<_>>()
        };
        for style in [Gfm, Portable, Lint] {
            let out = render(text, style);
            assert_eq!(events(&out), events(text), "{text:?} -> {out:?}");
            assert_eq!(out, expected, "{text:?}");
        }
        let exact = ExportOptions {
            style: Kern,
            preserve_numbers: true,
            ..Default::default()
        };
        assert_eq!(export_markdown(&TextBuffer::from_text(text), exact), text);
    }
}

#[test]
fn mixed_indentation_export_preserves_structure_and_code_text() {
    use pulldown_cmark::{Event, Parser};
    let shape = |s: &str| {
        let mut out = String::new();
        for e in Parser::new(s) {
            match e {
                Event::Text(t) => out.push_str(&t),
                _ => out.push_str(&format!("{e:?}")),
            }
        }
        out
    };
    let mut mismatch = Vec::new();
    for (parent, prefix) in [
        ("-\t", ""),
        ("-   ", ""),
        (" > \t-\t", " > "),
        ("-    ", ""),
        ("1.\t", ""),
        ("  -   ", ""),
        ("> -\t", "> "),
        (">\t-\t", ">\t"),
        ("- -\t", "  "),
        ("-\t- ", "\t"),
    ] {
        for mask in 1u32..256 {
            let gap: String = (0..mask.ilog2())
                .map(|i| if (mask >> i) & 1 == 1 { '\t' } else { ' ' })
                .collect();
            for body in ["# 제목", "- item", "code\tliteral", "> # Title"] {
                let doc = format!("{parent}top\n\n{prefix}{gap}{body}\n");
                let output = render(&doc, Gfm);
                if shape(&doc) != shape(&output) {
                    mismatch.push(format!("{doc:?} -> {output:?}"));
                }
            }
        }
    }
    assert!(
        mismatch.is_empty(),
        "{} failures\n{}",
        mismatch.len(),
        mismatch.join("\n")
    );
}

#[test]
fn callout_aliases_fold_suffix_and_quoted_body() {
    let text = "> [!danger]+ Stop\n> Body `203.0.113.0/29`.\n";
    for style in [Portable, Lint] {
        assert_eq!(render(text, style), "> Stop\n> Body `203.0.113.0/29`.\n");
    }
    for style in [Kern, Gfm] {
        assert_eq!(
            render(text, style),
            "> [!CAUTION]+ Stop\n> Body `203.0.113.0/29`.\n"
        );
    }
}

#[test]
fn protected_syntax_and_unrelated_bytes_survive_export() {
    let text="\n[x] reference\n\n[x]: https://example.org\n\n\\[x] escaped\n\n    * [x] code\n\n<div>\n1. [ ] html\n</div>\n\n```md\n## [ ] Heading\n* [X] item\n```\n\n| Task |\n| --- |\n| [x] done |\n\n";
    for style in [Gfm, Portable, Lint, Kern] {
        assert_eq!(render(text, style), text);
    }
    let line = "* appears on a literal code line\n".repeat(2500);
    let text = format!("~~~md\n{line}```\n~~~\n");
    let output = render(&text, Gfm);
    assert!(output.starts_with("````md\n"));
    assert!(output.contains(&line));
    assert!(output.ends_with("\n```\n````\n"));
    assert_eq!(render(&text, Kern), text);
}

#[test]
fn fences_and_breaks_are_converted_only_when_unambiguous() {
    assert_eq!(
        render("  * * *  \n\n___\n\n~~~rs\nlet x = 1;\n~~~\n", Gfm),
        "---\n\n___\n\n```rs\nlet x = 1;\n```\n"
    );
    for text in [
        "~~~lang`x\nsample\n~~~\n",
        "~~~\n* text\nend~~~",
        "~~~\n~~~ is literal\n",
    ] {
        assert_eq!(render(text, Gfm), text);
    }
}

#[test]
fn empty_and_unicode_documents_round_trip() {
    for text in ["", "\n \n\t\n", "재미있는 글\n\n表\n==\n", "☑\n\n💬\n\n"] {
        assert_eq!(render(text, Gfm), text);
    }
}

#[test]
fn generated_nested_prefixes_keep_every_content_line_and_unicode_scalar() {
    use kern_core::rng::SplitMix64;
    let mut rng = SplitMix64::new(0x5845_504f_5254);
    let prefixes = [
        "*  ", "  + ", "+  ", "\t", "- ", "9. ", "1. ", "  7) ", "999. ", "   ", "> ", ">   ",
        " >", "## ", "", "~~", "    ", " -   ", "\t> ",
    ];
    let parts = [
        "",
        "[x] ",
        "[X] ",
        "[] ",
        "[ ] ",
        "[!note] ",
        "[!TIP]+ ",
        "\\[x] ",
        "`[x]` ",
        "* [x] ",
        "[x](file) ",
        "```",
        "\t",
        "~~~",
        "## ",
    ];
    for _ in 0..128 {
        let mut source = String::new();
        for i in 0..32 {
            if rng.below(4) == 0 {
                source.push('\n');
            }
            for _ in 0..rng.below(4) {
                source.push_str(prefixes[rng.below(prefixes.len())]);
            }
            source.push_str(parts[rng.below(parts.len())]);
            source.push_str(&format!("한글{i} Ω💬\n"));
        }
        let mut live =
            kern_core::BlockIndex::interactive_snapshot(TextBuffer::from_text(&source), false);
        live.apply_edit(0..0, "- [ ] appended\n\n");
        live.apply_edit(0.."- [ ] appended\n\n".chars().count(), "");
        for style in [Kern, Gfm, Portable, Lint] {
            let output = render(&source, style);
            assert_eq!(
                output,
                kern_core::export::export_index(
                    &live,
                    ExportOptions {
                        style,
                        ..Default::default()
                    }
                )
            );
            assert_eq!(output.lines().count(), source.lines().count());
            for (before, after) in source.lines().zip(output.lines()) {
                assert_eq!(
                    before.split_once('한').map(|(_, s)| s),
                    after.split_once('한').map(|(_, s)| s),
                    "{before:?} {after:?}"
                );
            }
        }
    }
}

#[test]
fn copying_from_interactive_pages_matches_the_unpaged_export() {
    let source = format!(
        "9. head\n7. next\n\n~~~rust\n{}\n~~~\n\n## [x] {}\n",
        "let i=1;\n".repeat(5000),
        "한👋".repeat(20000)
    );
    for literal in [false, true] {
        let index =
            kern_core::BlockIndex::interactive_snapshot(TextBuffer::from_text(&source), literal);
        for style in [Kern, Portable] {
            let options = ExportOptions {
                style,
                ..Default::default()
            };
            assert_eq!(
                kern_core::export::export_index(&index, options),
                export_markdown(index.text_buffer(), options)
            );
        }
    }
}

#[test]
fn nested_callout_aliases_keep_every_quote_marker_and_quoted_gap() {
    let text = "> > [!danger]+ Stop\n> >\n> > Body\n";
    for style in [Portable, Lint] {
        assert_eq!(render(text, style), "> > Stop\n> >\n> > Body\n");
    }
    assert_eq!(render(text, Gfm), "> > [!CAUTION]+ Stop\n> >\n> > Body\n");
}
