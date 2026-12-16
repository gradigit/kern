//! Baseline Markdown parsing over `pulldown-cmark`.
//!
//! This is the pure-Rust reference path. The Windows hot path will use MD4C
//! through FFI (see the Windows stack decision), but this wrapper defines the
//! event-level contract and gives every later unit something to compare
//! against.
//!
//! The enabled option set is explicit GFM: tables, strikethrough and task
//! lists, plus math (`$...$` / `$$...$$`), which the editor renders. Math is a
//! Kern extension with pulldown-cmark's own delimiter rules; the events keep
//! the source text, so parsing still never rewrites the author's text.
//! Angle-bracket autolinks (`<https://...>`, `<user@example.com>`) are core
//! CommonMark and always on; GFM bare-URL autolink literals are **not**
//! enabled. Smart punctuation, YAML metadata blocks and wikilinks are
//! deliberately off.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser};

/// The GFM extensions Kern enables, and nothing else.
pub(crate) const GFM_OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_MATH);

/// Parse `src` as GitHub-flavored Markdown and return every event.
pub fn parse_markdown(src: &str) -> Vec<Event<'_>> {
    Parser::new_ext(src, GFM_OPTIONS).collect()
}

/// Parse `src`, pairing every event with its source byte range.
pub fn parse_with_offsets(src: &str) -> Vec<(Event<'_>, Range<usize>)> {
    Parser::new_ext(src, GFM_OPTIONS)
        .into_offset_iter()
        .collect()
}

/// Number of events [`parse_markdown`] would produce, without collecting them.
pub fn count_events(src: &str) -> usize {
    Parser::new_ext(src, GFM_OPTIONS).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulldown_cmark::{Tag, TagEnd};

    #[test]
    fn parses_empty_document() {
        assert_eq!(count_events(""), 0);
        assert!(parse_markdown("").is_empty());
        assert!(parse_with_offsets("").is_empty());
    }

    #[test]
    fn parses_heading_and_text() {
        let events = parse_markdown("# Hello\n");
        assert!(matches!(
            events[0],
            Event::Start(Tag::Heading {
                level: pulldown_cmark::HeadingLevel::H1,
                ..
            })
        ));
        assert!(events
            .iter()
            .any(|event| matches!(event, Event::Text(text) if text.as_ref() == "Hello")));
        assert!(events
            .iter()
            .any(|event| matches!(event, Event::End(TagEnd::Heading(_)))));
    }

    #[test]
    fn parses_gfm_table() {
        let source = "| a | b |\n|---|---|\n| 1 | 2 |\n";
        let events = parse_markdown(source);
        assert!(events
            .iter()
            .any(|event| matches!(event, Event::Start(Tag::Table(_)))));
        assert_eq!(count_events(source), events.len());
    }

    #[test]
    fn does_not_rewrite_punctuation() {
        let source = "\"quoted\" -- ...";
        let events = parse_markdown(source);
        let text: String = events
            .iter()
            .filter_map(|event| match event {
                Event::Text(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(text, source, "smart punctuation must stay off");
    }

    #[test]
    fn does_not_enable_yaml_metadata_or_wikilinks() {
        // YAML frontmatter stays ordinary Markdown (thematic break + text).
        let yaml = "---\ntitle: x\n---\n";
        assert!(!parse_markdown(yaml)
            .iter()
            .any(|event| matches!(event, Event::Start(Tag::MetadataBlock(_)))));

        // Wikilinks stay literal text.
        let wikilink_events = parse_markdown("[[foo]]");
        assert!(!wikilink_events
            .iter()
            .any(|event| matches!(event, Event::Start(Tag::Link { .. }))));
        let wikilink_text: String = wikilink_events
            .iter()
            .filter_map(|event| match event {
                Event::Text(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(wikilink_text, "[[foo]]");
    }

    #[test]
    fn enables_math_but_keeps_the_source_text() {
        let inline = parse_markdown("$x^2$");
        assert!(inline
            .iter()
            .any(|event| matches!(event, Event::InlineMath(text) if text.as_ref() == "x^2")));
        let display = parse_markdown("$$\n\\frac{a}{b}\n$$");
        assert!(display
            .iter()
            .any(|event| matches!(event, Event::DisplayMath(_))));
        // The math text is the author's, not a rendered substitute.
        let text: String = inline
            .iter()
            .filter_map(|event| match event {
                Event::InlineMath(text) | Event::Text(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "x^2");
    }

    #[test]
    fn parses_task_lists_and_strikethrough() {
        let task = "- [x] done\n";
        assert!(parse_markdown(task)
            .iter()
            .any(|event| matches!(event, Event::TaskListMarker(true))));
        let strike = "~~gone~~\n";
        assert!(parse_markdown(strike)
            .iter()
            .any(|event| matches!(event, Event::Start(Tag::Strikethrough))));
    }

    #[test]
    fn offsets_point_back_into_the_source() {
        let source = "# Hi\n\npara *em*\n";
        let events = parse_with_offsets(source);
        assert_eq!(source[events[0].1.clone()].trim_end(), "# Hi");
        for (event, range) in &events {
            assert!(range.start <= range.end && range.end <= source.len());
            if let Event::Text(text) = event {
                assert_eq!(&source[range.clone()], text.as_ref());
            }
        }
        // Offsets cover the entire source for block-level events.
        let paragraph_start = events
            .iter()
            .find(|(event, _)| matches!(event, Event::Start(Tag::Paragraph)))
            .map(|(_, range)| range.start)
            .unwrap();
        assert_eq!(paragraph_start, 6);
    }

    #[test]
    fn handles_multibyte_and_unclosed_constructs() {
        let source = "## é中🙂\n\n```rust\nfn main() {}\n";
        assert!(count_events(source) > 0);
        // Must not panic on malformed input.
        let _ = parse_markdown("[unclosed](");
        let _ = parse_markdown("**unclosed");
    }
}
