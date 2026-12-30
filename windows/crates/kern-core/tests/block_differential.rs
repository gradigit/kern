//! Differential test of the block index against pulldown-cmark's block
//! structure.
//!
//! Both sides are projected to one comparable form: for every line, the
//! outermost block construct that *starts* there - a container kind if any
//! container is open, otherwise the leaf kind. Known, accepted divergences
//! are frozen in [`ALLOWED_DIVERGENCES`]; the test fails when a divergence
//! appears or disappears, so the allowlist cannot rot silently.
//!
//! This is the independent oracle the incremental invariant test cannot be
//! (that test compares the scanner with itself).

use kern_core::{BlockIndex, BlockKind};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

const GFM: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);

/// Coarse block role used to compare the two parsers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Quote,
    List,
    Paragraph,
    Heading,
    Code,
    Table,
    Html,
    Rule,
    RefDef,
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (offset, ch) in text.char_indices() {
        if ch == '\n' {
            starts.push(offset + 1);
        }
    }
    starts
}

fn line_of(starts: &[usize], byte: usize) -> usize {
    starts
        .partition_point(|start| *start <= byte)
        .saturating_sub(1)
}

fn record(roles: &mut [Option<Role>], line: usize, containers: &[Role], leaf: Role) {
    if roles[line].is_none() {
        roles[line] = Some(containers.first().copied().unwrap_or(leaf));
    }
}

/// Role of every line according to pulldown-cmark.
fn pulldown_roles(text: &str) -> Vec<Option<Role>> {
    let starts = line_starts(text);
    let mut roles = vec![None; starts.len()];
    let mut containers: Vec<Role> = Vec::new();
    for (event, range) in Parser::new_ext(text, GFM).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                let line = line_of(&starts, range.start);
                match tag {
                    Tag::BlockQuote(_) => {
                        containers.push(Role::Quote);
                        record(&mut roles, line, &containers, Role::Quote);
                    }
                    Tag::List(_) => {
                        containers.push(Role::List);
                        record(&mut roles, line, &containers, Role::List);
                    }
                    Tag::Item => record(&mut roles, line, &containers, Role::List),
                    Tag::Paragraph => record(&mut roles, line, &containers, Role::Paragraph),
                    Tag::Heading { .. } => record(&mut roles, line, &containers, Role::Heading),
                    Tag::CodeBlock(_) => record(&mut roles, line, &containers, Role::Code),
                    Tag::Table(_) => record(&mut roles, line, &containers, Role::Table),
                    Tag::HtmlBlock => record(&mut roles, line, &containers, Role::Html),
                    Tag::FootnoteDefinition(_) => {
                        record(&mut roles, line, &containers, Role::RefDef)
                    }
                    _ => {}
                }
            }
            Event::End(TagEnd::BlockQuote(_)) | Event::End(TagEnd::List(_)) => {
                containers.pop();
            }
            Event::Rule => {
                let line = line_of(&starts, range.start);
                record(&mut roles, line, &containers, Role::Rule);
            }
            _ => {}
        }
    }
    roles
}

/// Role of every line according to the block index.
fn index_roles(index: &BlockIndex) -> Vec<Option<Role>> {
    let buffer = index.text_buffer();
    let mut roles = vec![None; buffer.len_lines()];
    for block in index.blocks() {
        let line = buffer.char_to_line(block.range.start);
        roles[line] = Some(match block.kind {
            BlockKind::SourceLine | BlockKind::TextPage | BlockKind::CodePage => {
                unreachable!("strict Markdown scan emitted an editor-only block")
            }
            BlockKind::BlockQuote => Role::Quote,
            BlockKind::UnorderedList | BlockKind::OrderedList | BlockKind::TaskList => Role::List,
            BlockKind::Paragraph => Role::Paragraph,
            BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_) => Role::Heading,
            BlockKind::FencedCode | BlockKind::IndentedCode => Role::Code,
            BlockKind::Table => Role::Table,
            BlockKind::HtmlBlock => Role::Html,
            BlockKind::ThematicBreak => Role::Rule,
            BlockKind::ReferenceDefinition => Role::RefDef,
        });
    }
    roles
}

/// CommonMark and GFM 2.2 define a structural tab by the spaces
/// needed to reach the next multiple of four. Use expanded source as
/// an independent reference for every mixed prefix up to five bytes.
fn expanded(source: &str) -> String {
    let mut column = 0;
    let mut result = String::new();
    for ch in source.chars() {
        match ch {
            '\n' => {
                result.push(ch);
                column = 0;
            }
            '\t' => {
                let spaces = 4 - column % 4;
                result.push_str(&"    "[..spaces]);
                column += spaces;
            }
            _ => {
                result.push(ch);
                column += 1;
            }
        }
    }
    result
}

fn syntax(source: &str) -> Vec<BlockKind> {
    Parser::new_ext(source, GFM)
        .filter_map(|event| match event {
            Event::Start(Tag::Heading { level, .. }) => Some(BlockKind::AtxHeading(level as u8)),
            Event::Start(Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Indented)) => {
                Some(BlockKind::IndentedCode)
            }
            Event::Start(Tag::CodeBlock(_)) => Some(BlockKind::FencedCode),
            Event::Rule => Some(BlockKind::ThematicBreak),
            _ => None,
        })
        .collect()
}

#[test]
fn tab_stops_match_the_block_parser_inside_nested_prefixes() {
    for parent in [
        "",
        ">",
        "> ",
        "- ",
        "-\t",
        "1. ",
        "   > ",
        "> - ",
        "- > ",
        "> > ",
        "- item\n\n",
        "  - item\n\n",
        "-\titem\n\n",
        ">\t-\titem\n>\n> ",
        "- first\n  - child\n- ",
        "- first\n  - child\n-\t",
        "> - first\n>   - child\n> -\t",
        "1. first\n   - child\n2.\t",
    ] {
        for pattern in 1u32..64 {
            let indent: String = (0..pattern.ilog2())
                .map(|i| if (pattern >> i) & 1 == 1 { '\t' } else { ' ' })
                .collect();
            for suffix in ["## 제목", "~~~rs", "___", "> # H", "1. # H"] {
                let doc = format!("{parent}{indent}{suffix}\n");
                let expected = syntax(&expanded(&doc));
                let index = BlockIndex::new(&doc);
                let actual: Vec<_> = index
                    .blocks()
                    .iter()
                    .map(|b| b.leaf)
                    .filter(|k| {
                        matches!(
                            k,
                            BlockKind::AtxHeading(_)
                                | BlockKind::IndentedCode
                                | BlockKind::FencedCode
                                | BlockKind::ThematicBreak
                        )
                    })
                    .collect();
                assert_eq!(actual, expected, "{doc:?} expanded to {:?}", expanded(&doc));
            }
        }
    }
}

/// A frozen, accepted difference: `(document, line, pulldown, block index)`.
type Divergence = (&'static str, usize, Option<Role>, Option<Role>);

/// Known divergences from pulldown-cmark, each with a reason:
///
/// - `refdef*`: pulldown-cmark consumes link reference definitions and emits
///   no block event; the index records them as `ReferenceDefinition`.
/// - `empty_quote*`: a bare `>` opens a blockquote in pulldown-cmark; the index
///   only records blocks with content.
const ALLOWED_DIVERGENCES: &[Divergence] = &[
    ("refdef", 0, None, Some(Role::RefDef)),
    ("refdef", 2, None, Some(Role::RefDef)),
    ("mixed", 13, None, Some(Role::RefDef)),
];

const CORPUS: &[(&str, &str)] = &[
    ("empty", ""),
    ("blank", "\n\n\n"),
    ("paragraph", "alpha beta\ngamma\n\nsecond paragraph\n"),
    (
        "heading",
        "# h1\n\n### h3\n\n###### h6\n\n####### not a heading\n",
    ),
    ("heading_closing", "## closed ##\n"),
    ("setext", "title\n=====\n\nsubtitle\n---\n\nplain\n"),
    ("setext_multiline", "a\nb\n===\n"),
    ("rule", "---\n\n***\n\n___\n\n- - -\n"),
    ("fence", "```rust\n# not a heading\n```\n\n~~~\n```\n~~~~\n"),
    ("fence_unclosed", "```\ncode\n\nstill code\n"),
    ("fence_in_list", "- ```\n  code\n  ```\n"),
    ("indented", "    code\n    more\n\ntext\n"),
    ("indented_after_blank", "    code\n\n    more\n"),
    ("tab_code", "\t## tab\n\t# two\n\n\tx\n\n# heading\n"),
    ("tab_after_spaces_code", "    one\n\t## x\n    three\n\nend"),
    ("tab_paragraph", "paragraph\n\t# still prose\n\t---\n"),
    ("tab_fence", "\t```rust\n\tfn x() {}\n\t```\n"),
    ("tab_ref", "\t[a]: /not-a-definition\n\n[a]\n"),
    ("list", "- one\n- two\n\n1. first\n2. second\n"),
    ("list_nested", "- one\n  - two\n- three\n"),
    ("list_task", "- [ ] todo\n- [x] done\n"),
    ("list_empty", "-\n\n x\n"),
    ("list_interrupt", "para\n1. item\n"),
    ("list_no_interrupt_ordered", "para\n2. item\n"),
    ("list_no_interrupt_empty", "para\n*\n"),
    ("quote", "> outer\n> > inner\n> back\n"),
    ("quote_empty", ">\n\ntext\n"),
    ("quote_blank", "> a\n>\n> b\n"),
    ("quote_lazy_setext", "> foo\n===\n"),
    ("list_lazy_setext", "- a\n===\n"),
    // A setext underline cannot be a lazy continuation after another lazy
    // line (CommonMark example 93).
    ("quote_lazy_setext_after_lazy", "> foo\nbar\n===\n"),
    // A list marker more than three columns past the parent content start is
    // text or code, not an item (CommonMark examples 312/313).
    (
        "list_deep_marker_is_text",
        "- a\n - b\n  - c\n   - d\n    - e\n",
    ),
    (
        "list_deep_marker_after_blank_is_code",
        "1. a\n\n  2. b\n\n    3. c\n",
    ),
    ("quote_list", "> - item\n>   more\n"),
    ("table", "| a | b |\n|---|---|\n| 1 | 2 |\n\npara\n"),
    (
        "table_after_paragraph",
        "intro\n| a | b |\n|---|---|\n| 1 | 2 |\n",
    ),
    ("table_broken", "| a | b |\n|---|x|\n| 1 | 2 |\n"),
    ("html", "<div>\ncontent\n</div>\n\npara\n"),
    ("html_type7", "<span>\n\npara\n"),
    ("html_type7_no_interrupt", "para\n<span>\n"),
    ("html_type7_not_alone", "<span>text>\n"),
    ("html_script", "<scriptx>\n\n<script>\n\n</script>\n"),
    ("html_comment", "<!-- comment -->\nafter\n"),
    ("refdef", "[foo]: /url\n\n[bar]: /other \"title\"\n"),
    ("refdef_after_paragraph", "para\n[a]: /x\n"),
    ("quote_fence", "> ```\n> code\n> ```\n"),
    ("quote_html", "> <div>\n> x\n"),
    ("quote_setext_marked", "> foo\n> ---\n"),
    ("quote_lazy_list", "> - a\nb\n"),
    ("nested_quote_blank", "> > a\n>\n> b\n"),
    ("list_fence_blank", "- ```\n\n  code\n  ```\n"),
    ("list_indented_code", "- a\n\n      code\n"),
    ("list_loose", "- a\n\n- b\n"),
    ("table_in_list", "- | a |\n  |---|\n"),
    ("table_no_body", "| a |\n|---|\n"),
    ("html_type6_interrupt", "para\n<div>\n"),
    ("html_type1_interrupt", "para\n<script>\n"),
    ("html_div_text", "<div>text\nmore\n</div>\n\npara\n"),
    ("ordered_start", "3. item\n"),
    ("fence_empty", "```\n```\n"),
    ("paragraph_then_indented", "para\n    indented\n"),
    ("hard_break", "a  \nb\n"),
    ("backslash", "a\\\nb\n"),
    (
        "mixed",
        "# Title\n\n- item\n\n> quote\n\n```\ncode\n```\n\n| a |\n|---|\n\n[ref]: /u\n\nend\n",
    ),
    ("crlf", "# Title\r\n\r\n- item\r\n\r\npara\r\n"),
    ("cr", "a\rb\n\nc\r\n"),
    ("unicode", "# é中🙂\n\npara é中🙂\n"),
];

#[test]
fn block_structure_matches_pulldown_cmark() {
    let mut divergences: Vec<Divergence> = Vec::new();
    for (name, text) in CORPUS {
        let expected = pulldown_roles(text);
        let index = BlockIndex::new(text);
        let actual = index_roles(&index);
        assert_eq!(expected.len(), actual.len(), "{name}: line counts disagree");
        for line in 0..expected.len() {
            if expected[line] != actual[line] {
                divergences.push((name, line, expected[line], actual[line]));
            }
        }
    }
    assert_eq!(
        divergences, ALLOWED_DIVERGENCES,
        "differential divergences changed (actual, left; allowlist, right)"
    );
}

/// In source mode the independent model is split_inclusive, even on lines
/// that Markdown would elide. Cross checkpoint boundaries in both directions.
#[test]
fn source_index_tracks_literal_lines_across_checkpoint_edits() {
    use kern_core::rng::SplitMix64;
    let mut rng = SplitMix64::new(0x613d_731a);
    let mut model = "# Hello\n\n[y]: https://example.org\n\t\n한글\n\n~~~\n".repeat(20);
    let mut index = BlockIndex::source(&model);
    let edits = [
        "",
        " ",
        "🙂",
        "[]\n",
        "\r\n",
        "**",
        "\n\n",
        "a\nb\nc\nd\n",
        "# \t",
        "한",
    ];
    for step in 0..400 {
        let at = rng.below(model.chars().count() + 1);
        let end = (at + rng.below(5)).min(model.chars().count());
        let offset = |n| model.char_indices().nth(n).map_or(model.len(), |(i, _)| i);
        let inserted = edits[rng.below(edits.len())];
        let bytes = offset(at)..offset(end);
        model.replace_range(bytes, inserted);
        index.apply_edit(at..end, inserted);
        assert_eq!(index.revision(), step + 1);
        let mut cursor = 0;
        let mut lines = model.split_inclusive('\n');
        for block in index.blocks() {
            let expected = lines.next().expect("no extra blocks");
            assert_eq!(block.kind, BlockKind::SourceLine);
            assert_eq!(block.leaf, BlockKind::SourceLine);
            assert_eq!(block.range.start, cursor, "step {step}");
            cursor += expected.chars().count();
            assert_eq!(block.range.end, cursor, "step {step}");
            assert_eq!(index.text_buffer().slice(block.range.clone()), expected);
        }
        assert_eq!(lines.next(), None, "step {step}");
        if step % 41 == 0 {
            let markdown = index.reindexed(false);
            assert_eq!(markdown.blocks(), BlockIndex::new(&model).blocks());
            assert_eq!(markdown.revision(), index.revision());
            let source = markdown.reindexed(true);
            assert_eq!(source.blocks(), index.full_parse());
            assert_eq!(source.revision(), index.revision());
        }
    }
}
