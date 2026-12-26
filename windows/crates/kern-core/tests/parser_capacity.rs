//! Regression coverage for the vendored `pulldown-cmark` capacity tuning.
//!
//! The local patch starts each block's node vector and link stack small so
//! the common short block does not pre-allocate 6 KiB + 10 KiB. These tests
//! force both vectors well past those initial capacities and verify the
//! public parse tree/link results and document byte offsets still hold.

use kern_core::{
    parse_inline_tree_in_block, parse_inline_tree_in_block_with, DefinitionMap, InlineKind,
    LinkTarget,
};

#[test]
fn inline_tree_and_links_grow_past_small_initial_capacity() {
    const START: usize = 137;
    const CONSTRUCTS: usize = 96;

    let mut source = String::new();
    for i in 0..CONSTRUCTS {
        if i > 0 {
            source.push(' ');
        }
        source.push_str(&format!(
            "**b{i}** *i{i}* `c{i}` [l{i}](https://example.com/{i})"
        ));
    }

    let parse = parse_inline_tree_in_block(&source, START);
    assert_eq!(parse.links.len(), CONSTRUCTS, "one link per construct");
    for kind in [
        InlineKind::Strong,
        InlineKind::Emphasis,
        InlineKind::Code,
        InlineKind::Link,
    ] {
        assert_eq!(
            parse.nodes.iter().filter(|node| node.kind == kind).count(),
            CONSTRUCTS,
            "node count for {kind:?}"
        );
    }
    assert!(
        parse.nodes.len() > 32,
        "test must exceed the parser's small-block node capacity"
    );

    let mut previous_end = START;
    for span in &parse.spans {
        assert!(span.range.start < span.range.end);
        assert!(previous_end <= span.range.start, "overlapping spans");
        assert!(span.range.end <= START + source.len());
        previous_end = span.range.end;
    }
    for node in &parse.nodes {
        assert!(START <= node.range.start && node.range.end <= START + source.len());
    }
    for (i, link) in parse.links.iter().enumerate() {
        assert!(START <= link.range.start && link.range.end <= START + source.len());
        match &link.target {
            LinkTarget::Inline { destination, .. } => {
                assert_eq!(destination, &format!("https://example.com/{i}"));
            }
            other => panic!("expected inline link target, got {other:?}"),
        }
        assert_eq!(link.text, format!("l{i}"));
    }
}

#[test]
fn reference_links_use_grown_link_table_and_keep_definition_targets() {
    const START: usize = 512;
    const LINKS: usize = 64;

    let mut definitions = String::new();
    for i in 0..LINKS {
        definitions.push_str(&format!("[r{i}]: https://example.com/r{i}\n"));
    }
    let map = DefinitionMap::from_text(&definitions);

    let mut source = String::new();
    for i in 0..LINKS {
        if i > 0 {
            source.push(' ');
        }
        source.push_str(&format!("[r{i}]"));
    }

    let parse = parse_inline_tree_in_block_with(&source, START, &map);
    assert_eq!(parse.links.len(), LINKS);
    for (i, link) in parse.links.iter().enumerate() {
        match &link.target {
            LinkTarget::Reference {
                destination, label, ..
            } => {
                assert_eq!(destination, &format!("https://example.com/r{i}"));
                assert_eq!(label, &format!("r{i}"));
            }
            other => panic!("expected reference target, got {other:?}"),
        }
        assert_eq!(link.text, format!("r{i}"));
    }
}
