//! Heading extraction for the outline overlay.
//!
//! The outline is a pure read of the block index: every block whose *leaf* is
//! an ATX or setext heading becomes one [`OutlineItem`], in document order.
//! The level comes from the leaf - a container does not change it, so a `###`
//! inside a blockquote or a list item is still level 3 - the display text is
//! the block's display map with every hidden marker removed, and the source
//! offset is the first byte the heading shows.
//!
//! # Display text
//!
//! [`DisplayMap::display_text`] over [`Reveal::NONE`] is exactly what the
//! editor draws for the block: container markers (`> `, list bullets), the
//! ATX `#` run (opening and closing) and the setext underline are hidden, so
//! are inline delimiters (`**`, backticks, link destinations), and the visible
//! remainder stays raw Markdown source (entities are not decoded, a code span
//! keeps its interior). The text is then folded onto one line by collapsing
//! **ASCII** whitespace (`split_ascii_whitespace`): a multi-line setext heading
//! becomes one row and the block's trailing line break disappears. Non-ASCII
//! whitespace is content and survives - U+00A0 (NBSP) is not a line break, and
//! collapsing it would make a heading unpasteable as a filter query. An image
//! inside a heading is the display map's `U+FFFC` placeholder.
//!
//! A heading with no visible content (`#` alone, or `> ##`) is kept: it is a
//! real document position and still worth jumping to. Its text is
//! [`EMPTY_HEADING`] so the row is visible and selectable instead of blank.
//!
//! # Source offset
//!
//! `source` is the first source byte the heading shows: the display map's
//! first visible entry (text or widget) over [`Reveal::NONE`]. Container
//! markers (`> `, `- `), the ATX hash run and its space, and leading inline
//! delimiters are all hidden, so for `> ## Quoted` it is the byte of `Q` and a
//! jump lands in the heading text, not before the quote marker. The caret
//! reveal at that offset then shows only the heading's own line markers, and
//! typing edits the heading instead of displacing `> `.
//!
//! A heading with nothing visible (`#`) falls back to the end of its first
//! line's content - after the hash run, before the line break. The offset is an
//! absolute UTF-8 byte offset (the [`Caret`](kern_view::Caret) unit), always a
//! char boundary; blocks are disjoint, so it is unique per heading.
//!
//! # Rows
//!
//! [`outline_rows`] turns the items into [`ListItem`]s for the shared list
//! overlay: the id is the source offset zero-padded to a fixed width (so the
//! overlay's lexicographic id tie-break is document order, not `"16" < "8"`),
//! the label is the text indented two spaces per level below 1. The overlay's
//! filter matches the label as usual, so the indentation is part of the
//! haystack; a query still matches the heading text itself.

use kern_core::{BlockIndex, BlockKind, DisplayKind, DisplayMap, Reveal};

use crate::overlay::ListItem;

/// The text a heading with no visible content is listed under.
pub const EMPTY_HEADING: &str = "(empty heading)";

/// Decimal digits of a zero-padded source id: enough for any `usize` offset.
const SOURCE_ID_DIGITS: usize = 20;

/// One heading of the outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    /// Heading level, 1..=6 (from the block's leaf kind).
    pub level: u8,
    /// Display text: markers stripped, ASCII whitespace folded to one line.
    pub text: String,
    /// Absolute UTF-8 byte offset of the heading's first visible content.
    pub source: usize,
}

impl OutlineItem {
    /// The overlay label: the text indented two spaces per level below 1.
    pub fn label(&self) -> String {
        format!(
            "{}{}",
            "  ".repeat(self.level.saturating_sub(1) as usize),
            self.text
        )
    }
}

/// Extract the document's headings, in document order.
///
/// Every block whose leaf is [`BlockKind::AtxHeading`] or
/// [`BlockKind::SetextHeading`] is one item. Headings inside containers are
/// included with their leaf level.
pub fn outline_items(index: &BlockIndex) -> Vec<OutlineItem> {
    headings(index, None).collect()
}

fn headings<'a>(
    index: &'a BlockIndex,
    definitions: Option<&'a kern_core::DefinitionMap>,
) -> impl Iterator<Item = OutlineItem> + 'a {
    let mut cache = kern_core::InlineCache::with_capacity(1);
    index
        .blocks()
        .iter()
        .enumerate()
        .filter_map(move |(position, _)| heading_at(&mut cache, index, position, definitions))
}

pub(crate) fn heading_at(
    cache: &mut kern_core::InlineCache,
    index: &BlockIndex,
    position: usize,
    definitions: Option<&kern_core::DefinitionMap>,
) -> Option<OutlineItem> {
    let block = index.blocks().get(position)?;
    if !block.starts_block() {
        return None;
    }
    let level = match block.semantic_leaf() {
        BlockKind::AtxHeading(level) | BlockKind::SetextHeading(level) => level,
        _ => return None,
    };
    let map = DisplayMap::build_with_definitions(
        cache,
        index,
        position,
        Reveal::NONE,
        0,
        true,
        definitions,
    );
    let mut text = map.display_text();
    let mut source = first_visible(&map);
    if !block.ends_block() {
        for at in index.logical_blocks(position).skip(1) {
            let page = DisplayMap::build_with_definitions(
                cache,
                index,
                at,
                Reveal::NONE,
                0,
                true,
                definitions,
            );
            if source.is_none() {
                source = first_visible(&page);
            }
            text.push_str(&page.display_text());
        }
    }
    Some(OutlineItem {
        level: level.clamp(1, 6),
        text: heading_text(&text),
        source: source.unwrap_or_else(|| {
            map.lines()
                .first()
                .map_or(map.block().start, |line| line.content_source.end)
        }),
    })
}

#[cfg(any(windows, test))]
pub(crate) mod sidebar;

/// Find a same-document Markdown heading. Use the rendered heading, including
/// text inside emphasis and links. A task checkbox is not part of the label.
pub(crate) fn fragment_target(index: &BlockIndex, fragment: &str) -> Option<usize> {
    if fragment.is_empty() {
        return Some(0);
    }
    let decoded = crate::image::percent_decode(fragment);
    let wanted = decoded.to_lowercase().replace(' ', "-");
    let mut ids = std::collections::HashMap::<String, usize>::new();
    for heading in headings(index, None) {
        let base: String = heading
            .text
            .to_lowercase()
            .chars()
            .filter(|ch| ch.is_alphanumeric() || ch.is_whitespace() || matches!(ch, '-' | '_'))
            .map(|ch| if ch.is_whitespace() { '-' } else { ch })
            .collect();
        if base.is_empty() {
            continue;
        }
        let id = if let Some(&last) = ids.get(&base) {
            let mut next = last;
            loop {
                next += 1;
                let candidate = format!("{base}-{next}");
                if !ids.contains_key(&candidate) {
                    ids.insert(base, next);
                    break candidate;
                }
            }
        } else {
            base
        };
        if id == wanted {
            return Some(heading.source);
        }
        ids.insert(id, 0);
    }
    None
}

/// The outline as rows of the shared list overlay (see [`outline_items`]).
pub fn outline_rows(index: &BlockIndex) -> Vec<ListItem> {
    rows_with_definitions(index, None)
}

pub(crate) fn rows_with_definitions(
    index: &BlockIndex,
    definitions: Option<&kern_core::DefinitionMap>,
) -> Vec<ListItem> {
    headings(index, definitions)
        .map(|item| {
            // Zero-padded so the overlay's final id tie-break (a string
            // compare) orders equal labels by document position.
            let id = format!("{:0width$}", item.source, width = SOURCE_ID_DIGITS);
            ListItem::new(id, item.label())
        })
        .collect()
}

/// The one-line display text of a heading block.
///
/// Only ASCII whitespace is folded: it is the line structure (`\n`, `\r`,
/// `\t`) plus ordinary spaces, while U+00A0 and other Unicode whitespace are
/// Markdown content and must survive so a query pasted from the heading still
/// matches it.
fn heading_text(text: &str) -> String {
    let text = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        EMPTY_HEADING.to_string()
    } else {
        text
    }
}

/// The first source byte a heading shows: its first visible text, widget or
/// normalized math.
///
/// Container markers, the ATX hash run and leading inline delimiters are
/// hidden entries, so this lands on the heading content. A heading with
/// nothing visible falls back to the end of its first line's content (after
/// the hashes, before the line break).
fn first_visible(map: &DisplayMap) -> Option<usize> {
    for entry in map.entries() {
        if matches!(
            entry.kind,
            DisplayKind::Text { .. } | DisplayKind::Widget { .. } | DisplayKind::Math { .. }
        ) {
            return Some(entry.source.start);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(text: &str) -> Vec<OutlineItem> {
        outline_items(&BlockIndex::new(text))
    }

    fn rows(text: &str) -> Vec<(u8, String, usize)> {
        items(text)
            .into_iter()
            .map(|item| (item.level, item.text, item.source))
            .collect()
    }

    #[test]
    fn atx_headings_cover_levels_one_to_six() {
        let document = "# One\n## Two\n### Three\n#### Four\n##### Five\n###### Six\n";
        let extracted = items(document);
        assert_eq!(
            extracted.iter().map(|item| item.level).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6]
        );
        assert_eq!(
            extracted
                .iter()
                .map(|item| item.text.as_str())
                .collect::<Vec<_>>(),
            ["One", "Two", "Three", "Four", "Five", "Six"]
        );
        // Source offsets are the content starts: the hashes and their space
        // are hidden, so each line start plus its level plus one.
        let mut offset = 0;
        for (index, item) in extracted.iter().enumerate() {
            assert_eq!(item.source, offset + index + 2);
            offset += document.lines().nth(index).unwrap().len() + 1;
        }
    }

    #[test]
    fn setext_headings_are_level_one_and_two() {
        let document = "Title\n=====\n\nSubtitle\n---\n";
        assert_eq!(
            rows(document),
            [(1, "Title".to_string(), 0), (2, "Subtitle".to_string(), 13),]
        );
    }

    #[test]
    fn headings_inside_containers_keep_the_leaf_level() {
        // A quote and a list item: the outer kind is the container, the leaf
        // the heading, and the source is the first visible content byte.
        let document = "> ### Quoted\n\n- #### Listed\n\n> Setext\n> =====\n";
        let extracted = items(document);
        let levels: Vec<u8> = extracted.iter().map(|item| item.level).collect();
        assert_eq!(levels, [3, 4, 1]);
        let texts: Vec<&str> = extracted.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(texts, ["Quoted", "Listed", "Setext"]);
        assert_eq!(extracted[0].source, document.find("Quoted").unwrap());
        assert_eq!(extracted[1].source, document.find("Listed").unwrap());
        assert_eq!(extracted[2].source, document.find("Setext").unwrap());
    }

    #[test]
    fn source_is_the_content_start_after_every_marker() {
        let cases = [
            "# Top\n",
            "> ## Quoted\n",
            "- #### Listed\n",
            "> - ### Deep\n",
            "###### Six\n",
        ];
        for document in cases {
            let extracted = items(document);
            assert_eq!(extracted.len(), 1, "{document:?}");
            let content = document
                .trim_start_matches(['>', '-', ' ', '#'])
                .trim_start_matches(' ');
            let expected = document.find(content).expect("content exists");
            assert_eq!(extracted[0].source, expected, "{document:?}");
            // The offset is a char boundary and points at visible text.
            assert!(document.is_char_boundary(extracted[0].source));
        }
    }

    #[test]
    fn inline_markers_are_stripped_from_the_display_text() {
        let document =
            "# **bold** *em* `code` [link](https://example.com)\n\n## ~~gone~~ and ![img](x.png)\n";
        let extracted = items(document);
        assert_eq!(extracted[0].text, "bold em code link");
        // A widget is the display map's placeholder.
        assert_eq!(extracted[1].text, "gone and \u{FFFC}");
    }

    #[test]
    fn closing_hashes_and_multiline_setext_normalize_to_one_row() {
        let document = "# Title ###\n\nFirst line\nsecond line\n=====\n";
        let extracted = items(document);
        assert_eq!(extracted[0].text, "Title");
        assert_eq!(extracted[1].text, "First line second line");
        assert_eq!(extracted[1].level, 1);
    }

    #[test]
    fn an_empty_heading_is_kept_with_a_placeholder() {
        let document = "#\n\n> ##\n";
        let extracted = items(document);
        assert_eq!(extracted.len(), 2);
        assert_eq!(extracted[0].text, EMPTY_HEADING);
        assert_eq!(extracted[1].text, EMPTY_HEADING);
        assert_eq!(extracted[1].level, 2);
        // Nothing visible: the fallback is the end of the line's content,
        // after the hashes (and before the line break).
        assert_eq!(extracted[0].source, 1);
        assert_eq!(extracted[1].source, document.find("> ##").unwrap() + 4);
    }

    #[test]
    fn empty_and_headingless_documents_have_no_items() {
        assert!(items("").is_empty());
        assert!(items("plain text\n\nmore text\n").is_empty());
        // A `#` in code is not a heading.
        assert!(items("```\n# not a heading\n```\n").is_empty());
        assert!(items("    # indented code\n").is_empty());
        // Nor is a thematic break after a blank line.
        assert!(items("---\n").is_empty());
    }

    #[test]
    fn duplicate_texts_stay_distinct_rows_keyed_by_source() {
        let document = "# Same\n\n# Same\n";
        let extracted = items(document);
        assert_eq!(extracted.len(), 2);
        assert_eq!(extracted[0].text, extracted[1].text);
        assert!(extracted[0].source < extracted[1].source);
        let rows = outline_rows(&BlockIndex::new(document));
        assert_ne!(rows[0].id, rows[1].id);
        assert_eq!(rows[0].id.parse::<usize>().unwrap(), extracted[0].source);
    }

    #[test]
    fn duplicate_rows_filter_in_document_order() {
        // F-AR-004: the id is zero-padded, so the overlay's lexicographic
        // final tie-break is document order, not "16" < "8".
        use crate::overlay::ListOverlay;
        let document = "# Same\n\n# Same\n\n# Same\n";
        let mut overlay = ListOverlay::new(outline_rows(&BlockIndex::new(document)));
        overlay.set_query("same");
        let sources: Vec<usize> = overlay
            .filtered()
            .iter()
            .map(|index| overlay.items()[*index].id.parse::<usize>().unwrap())
            .collect();
        assert_eq!(sources, [2, 10, 18]);
        assert!(sources.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn non_ascii_whitespace_is_content_and_survives() {
        // F-AR-002: NBSP is not a line break; collapsing it would make the
        // heading unmatchable by its own pasted text.
        let extracted = items("# a\u{a0}b\n");
        assert_eq!(extracted[0].text, "a\u{a0}b");
        let extracted = items("# \u{a0}\n");
        assert_eq!(extracted[0].text, "\u{a0}");
        assert_ne!(extracted[0].text, EMPTY_HEADING);
        // ASCII line structure still folds.
        assert_eq!(items("# a\tb  c\n")[0].text, "a b c");
    }

    #[test]
    fn crlf_offsets_are_byte_offsets_of_the_content() {
        let document = "# One\r\n\r\n## Two\r\n";
        let extracted = items(document);
        assert_eq!(extracted[0].source, document.find("One").unwrap());
        assert_eq!(extracted[1].source, document.find("Two").unwrap());
        assert_eq!(extracted[0].text, "One");
        assert_eq!(extracted[1].text, "Two");
    }

    #[test]
    fn setext_line_after_a_paragraph_is_a_heading_but_a_break_alone_is_not() {
        assert_eq!(rows("a\n---\n"), [(2, "a".to_string(), 0)]);
        assert_eq!(rows("a\n===\n"), [(1, "a".to_string(), 0)]);
        assert!(items("---\n").is_empty());
        assert!(items("a\n\n---\n").is_empty());
        // A heading's own line cannot start a second setext heading.
        assert_eq!(rows("# h\n---\n"), [(1, "h".to_string(), 2)]);
    }

    #[test]
    fn tab_indented_heading_is_a_known_core_divergence() {
        // F-AR-001 (deferred): kern-core counts a tab as one column, so this
        // is treated as an ATX heading although CommonMark expands the tab to
        // four columns (indented code). Pinned so a kern-core tab-stop fix
        // fails this test and updates the outline's expectations with it.
        let extracted = items("\t## tab\n");
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].level, 2);
        // The leading tab is visible text, not a hidden marker, so the
        // content start stays at the block start.
        assert_eq!(extracted[0].text, "## tab");
        assert_eq!(extracted[0].source, 0);
    }

    #[test]
    fn rows_are_indented_two_spaces_per_level() {
        let document = "# One\n\n## Two\n\n### Three\n";
        let rows = outline_rows(&BlockIndex::new(document));
        let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["One", "  Two", "    Three"]);
        assert!(rows.iter().all(|row| row.detail.is_none()));
        // Every id parses back to a source offset.
        for row in &rows {
            assert!(row.id.parse::<usize>().is_ok());
        }
    }

    #[test]
    fn unicode_and_entities_survive_as_raw_display_text() {
        let extracted = items("# 世界 and &amp; more\n");
        assert_eq!(extracted[0].text, "世界 and &amp; more");
    }
}
