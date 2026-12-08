//! Line construction, wrapping and tiling contracts.

mod common;

use common::{assert_tiling, index, mono, proportional};
use kern_layout::{Layout, LineBox, MockMetrics};

#[test]
fn greedy_word_wrap_breaks_after_the_last_fitting_space() {
    // "aa bb cc": the space after "bb" hangs past the width, so the break
    // lands after the first space.
    let layout = mono("aa bb cc", 40.0);
    let lines = layout.lines();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].source, 0..6);
    assert_eq!(lines[0].content_source, 0..6);
    assert_eq!(lines[0].width, 48.0);
    assert_eq!(lines[1].source, 6..8);
    assert_eq!(lines[1].width, 16.0);
    assert_tiling(&layout);
}

#[test]
fn long_words_hard_break() {
    let layout = mono("abcdefghij", 26.0);
    let lines = layout.lines();
    let sources: Vec<_> = lines.iter().map(|line| line.source.clone()).collect();
    assert_eq!(sources, vec![0..3, 3..6, 6..9, 9..10]);
    let widths: Vec<_> = lines.iter().map(|line| line.width).collect();
    assert_eq!(widths, vec![24.0, 24.0, 24.0, 8.0]);
    assert_tiling(&layout);
}

#[test]
fn explicit_breaks_start_new_lines() {
    let layout = mono("ab\ncd", 1000.0);
    let lines = layout.lines();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].source, 0..3);
    assert_eq!(lines[0].display, 0..3);
    assert_eq!(lines[0].content_source, 0..2);
    assert_eq!(lines[0].content_display, 0..2);
    assert_eq!(lines[0].width, 16.0);
    assert_eq!(lines[1].source, 3..5);
    assert_eq!(lines[1].display, 3..5);
    assert_eq!(lines[1].width, 16.0);
    assert_tiling(&layout);
}

#[test]
fn crlf_is_one_break_and_the_cr_is_never_content() {
    let layout = mono("a\r\nb", 1000.0);
    let lines = layout.lines();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].source, 0..3);
    assert_eq!(lines[0].display, 0..3);
    assert_eq!(lines[0].content_source, 0..1);
    assert_eq!(lines[0].content_display, 0..1);
    assert_eq!(lines[1].source, 3..4);
    assert_eq!(lines[1].display, 3..4);
    assert_tiling(&layout);
}

#[test]
fn hidden_breaks_still_start_a_line() {
    // A reference definition is hidden block syntax, break included: the
    // block has display width 0 but still occupies one visual line.
    let text = "[foo]: /url\n";
    let layout = mono(text, 1000.0);
    assert_eq!(layout.block_count(), 1);
    assert_eq!(layout.line_count(), 1);
    let line = &layout.lines()[0];
    assert_eq!(line.source, 0..text.len());
    assert!(line.display.is_empty(), "{:?}", line.display);
    assert!(line.content_display.is_empty());
    assert_eq!(line.width, 0.0);
    assert_eq!(line.height, 20.0);
    assert_tiling(&layout);
}

#[test]
fn tabs_advance_to_the_next_stop() {
    // Monospace: stop = 32. "a" 8, tab to 32, "b" 8 -> 40.
    let layout = mono("a\tb", 1000.0);
    assert_eq!(layout.lines()[0].width, 40.0);
    // A tab at the line start advances a full stop.
    let layout = mono("\tb", 1000.0);
    assert_eq!(layout.lines()[0].width, 40.0);
    // Proportional: stop = 16. "a" 8, tab 8, "b" 8 -> 24.
    let layout = proportional("a\tb", 1000.0);
    assert_eq!(layout.lines()[0].width, 24.0);
    // A tab is whitespace: it may hang past the width instead of breaking.
    let layout = mono("a\tb", 30.0);
    assert_eq!(layout.lines()[0].source, 0..2);
    assert_eq!(layout.lines()[0].width, 32.0);
    assert_eq!(layout.lines()[1].source, 2..3);
    assert_tiling(&layout);
}

#[test]
fn unicode_widths_come_from_metrics() {
    // Monospace: é and 中 one unit each, 🙂 two -> display 0..4, width 24.
    let layout = mono("é中🙂", 1000.0);
    let line = &layout.lines()[0];
    assert_eq!(line.display, 0..4);
    assert_eq!(line.width, 24.0);
    // Caret x after each char: the surrogate pair's second unit shares the
    // pair start x.
    assert_eq!(layout.caret_rect(0).unwrap().x, 0.0);
    assert_eq!(layout.caret_rect(2).unwrap().x, 8.0); // after é (2 bytes)
    assert_eq!(layout.caret_rect(5).unwrap().x, 16.0); // after 中 (3 bytes)
    assert_eq!(layout.caret_rect(9).unwrap().x, 24.0); // after 🙂 (4 bytes)
                                                       // Proportional: 中 and 🙂 are 16 wide, é is 8.
    let layout = proportional("中🙂", 1000.0);
    assert_eq!(layout.lines()[0].width, 32.0);
    assert_eq!(layout.caret_rect(3).unwrap().x, 16.0);
}

#[test]
fn empty_document_has_no_blocks_or_lines() {
    let layout = mono("", 100.0);
    assert_eq!(layout.block_count(), 0);
    assert_eq!(layout.line_count(), 0);
    assert_eq!(layout.total_height(), 0.0);
    assert_eq!(layout.display(), 0..0);
    assert!(layout.blocks().is_empty());
    let viewport = layout.viewport(0.0, 100.0);
    assert_eq!(viewport.lines, 0..0);
    assert_eq!(viewport.blocks, 0..0);
    assert_eq!(layout.caret_rect(0), None);
    assert_eq!(
        layout.offset_at_point(kern_layout::Point::new(0.0, 0.0)),
        None
    );
}

#[test]
fn blank_lines_between_blocks_are_not_blocks() {
    let layout = mono("\n\nabc\n\ndef", 1000.0);
    assert_eq!(layout.block_count(), 2);
    assert_eq!(layout.blocks()[0].source, 2..6);
    assert_eq!(layout.blocks()[1].source, 7..10);
    // Display is contiguous across blocks even though source is not.
    assert_eq!(layout.blocks()[0].display, 0..4);
    assert_eq!(layout.blocks()[1].display, 4..7);
    assert_tiling(&layout);
}

#[test]
fn line_boxes_tile_every_block() {
    let documents = [
        "plain text",
        "*em* **strong** `code` ~~gone~~",
        "[link](dest \"title\") and ![img](i.png)",
        "> quoted *em*\n> second `code`\n",
        "- item **strong**\n- [x] task\n",
        "# heading #\n\n---\n\n| a | b |\n|---|---|\n| `x|y` | *z* |\n",
        "a\r\nb\r\nc",
        "é中🙂 *ém* [é](中 \"🙂\")\r\n",
        "[foo]: /url\n\n[bar]: /other \"title\"\n",
        "```\ncode\twith tab\n```\n",
    ];
    for document in documents {
        for width in [0.0, 7.5, 16.0, 40.0, 100.0, 1000.0] {
            let layout = mono(document, width);
            assert_tiling(&layout);
        }
        let layout = proportional(document, 60.0);
        assert_tiling(&layout);
    }
}

#[test]
fn every_display_line_ends_in_a_line_box() {
    let documents = [
        "a\nb\nc",
        "> quote\n> more\n",
        "a\r\nb",
        "[foo]: /url\n[bar]: /other\n",
        "*em*\n\n# h\n",
    ];
    for document in documents {
        let layout = mono(document, 24.0);
        let mut matched = 0;
        for block in 0..layout.block_count() {
            let map = layout.display_map(block).unwrap();
            for display_line in map.lines() {
                matched += 1;
                assert!(
                    layout.lines().iter().any(|line| {
                        line.block == block
                            && line.source.end == display_line.source.end
                            && line.display.end == display_line.display.end
                    }),
                    "no line box ends display line {display_line:?} of {document:?}"
                );
            }
        }
        assert!(matched > 0);
    }
}

#[test]
fn width_exceeds_the_wrap_only_for_hanging_whitespace() {
    let document = "alpha beta gamma delta epsilon\n\n*one two* three four five\n";
    for width in [16.0, 24.0, 32.0, 40.0] {
        let layout = mono(document, width);
        for line in layout.lines() {
            if line.width <= width {
                continue;
            }
            let text = &layout.block_source(line.block).unwrap()[line.content_source.start
                - layout.blocks()[line.block].source.start
                ..line.content_source.end - layout.blocks()[line.block].source.start];
            assert!(
                text.chars().last().is_some_and(char::is_whitespace),
                "line {:?} of width {} exceeds {width} without trailing whitespace ({text:?})",
                line.source,
                line.width
            );
        }
    }
}

#[test]
fn zero_width_puts_one_atom_per_line() {
    let layout = mono("abc", 0.0);
    let sources: Vec<_> = layout
        .lines()
        .iter()
        .map(|line| line.source.clone())
        .collect();
    assert_eq!(sources, vec![0..1, 1..2, 2..3]);
    assert_tiling(&layout);
}

#[test]
fn widgets_are_atomic_and_use_widget_advance() {
    let text = "x ![alt](i.png) y";
    let layout = mono(text, 1000.0);
    let line = &layout.lines()[0];
    // x 8 + space 8 + widget 24 + space 8 + y 8.
    assert_eq!(line.width, 56.0);
    let map = layout.display_map(0).unwrap();
    let widget = map
        .entries()
        .iter()
        .find(|entry| matches!(entry.kind, kern_core::DisplayKind::Widget { .. }))
        .unwrap();
    // Narrow width: the widget never splits across line boxes.
    for width in [1.0, 8.0, 17.0, 24.0, 33.0] {
        let layout = mono(text, width);
        let owners: Vec<_> = layout
            .lines()
            .iter()
            .filter(|line| {
                line.source.start <= widget.source.start && widget.source.end <= line.source.end
            })
            .collect();
        assert_eq!(owners.len(), 1, "widget split at width {width}");
    }
}

#[test]
fn hidden_markers_attach_to_the_line_holding_their_display_position() {
    let layout = mono("*abcdef*", 20.0);
    // "*ab" on the first line: the leading marker is zero width at the line
    // start, so it belongs to the first visual line.
    assert_eq!(layout.lines()[0].source, 0..3);
    assert_eq!(layout.lines()[0].width, 16.0);
    assert_tiling(&layout);
}

#[test]
fn proportional_metrics_change_advances_not_ranges() {
    let text = "i am wide 中";
    let mono = mono(text, 1000.0);
    let prop = proportional(text, 1000.0);
    assert_eq!(mono.lines()[0].source, prop.lines()[0].source);
    assert_eq!(mono.lines()[0].display, prop.lines()[0].display);
    assert!(prop.lines()[0].width < mono.lines()[0].width);
}

#[test]
fn heights_and_baselines_are_uniform() {
    let layout = mono("a\nb\nc", 100.0);
    for (n, line) in layout.lines().iter().enumerate() {
        assert_eq!(line.height, 20.0);
        assert_eq!(line.baseline, 15.0);
        assert_eq!(line.y, 20.0 * n as f32);
    }
    assert_eq!(layout.total_height(), 60.0);
    assert_eq!(layout.blocks()[0].height, 60.0);
}

#[test]
fn line_at_source_and_display_match_line_boxes() {
    let layout = mono("ab\ncd", 1000.0);
    for (index, line) in layout.lines().iter().enumerate() {
        let middle_source = line.content_source.start;
        assert_eq!(layout.line_at_source(middle_source), Some(index));
        let middle_display = line.content_display.start;
        assert_eq!(layout.line_at_display(middle_display), Some(index));
    }
}

#[test]
fn line_box_bottom_is_y_plus_height() {
    let layout = mono("a\nb", 100.0);
    for line in layout.lines() {
        assert_eq!(line.bottom(), line.y + line.height);
    }
}

#[test]
fn empty_block_line_is_synthetic_only_for_an_empty_map() {
    // Blocks produced by BlockIndex always have at least one map line; the
    // synthetic branch is defensive. Check the normal case keeps one line per
    // display line.
    let layout = mono("one\n\ntwo\n", 100.0);
    assert_eq!(layout.line_count(), 2);
    for block in 0..layout.block_count() {
        assert_eq!(
            layout.blocks()[block].lines.len(),
            layout.display_map(block).unwrap().lines().len()
        );
    }
}

#[test]
fn display_ranges_chain_across_blocks() {
    let layout = mono("ab\n\ncd\n\nef", 1000.0);
    let mut base = 0;
    for block in 0..layout.block_count() {
        assert_eq!(layout.blocks()[block].display.start, base);
        base = layout.blocks()[block].display.end;
    }
    assert_eq!(layout.display(), 0..base);
}

#[test]
fn line_content_never_crosses_a_display_line() {
    let layout = mono("> a *b*\n> c\n\npara", 12.0);
    for block in 0..layout.block_count() {
        let map = layout.display_map(block).unwrap();
        for line in &layout.lines()[layout.blocks()[block].lines.clone()] {
            let owners: Vec<_> = map
                .lines()
                .iter()
                .filter(|display_line| {
                    display_line.source.start <= line.source.start
                        && line.source.end <= display_line.source.end
                })
                .collect();
            assert_eq!(owners.len(), 1, "line {line:?} crosses a display line");
        }
    }
}

#[test]
fn widget_line_never_breaks_a_surrogate_pair() {
    // A display line of astral chars at narrow widths: a line box boundary
    // never falls between the two units of a pair, i.e. every line's display
    // range starts and ends at even boundaries of the pair sequence.
    let layout = mono("🙂🙂🙂🙂", 12.0);
    for line in layout.lines() {
        assert_eq!(line.display.start % 2, 0);
        assert_eq!(line.display.end % 2, 0);
    }
}

#[test]
fn fractional_line_heights_tile_exactly() {
    // One numeric model at 18.4 px: the exposed tops agree with line_at_y,
    // adjacent boxes tile exactly, and the f32 running sum is the total.
    let text = "x\n".repeat(200);
    let layout = Layout::build_with_metrics(
        &index(&text),
        1000.0,
        MockMetrics::monospace().with_line_height(18.4),
    );
    assert_eq!(layout.line_count(), 200);
    for (line_index, line) in layout.lines().iter().enumerate() {
        assert_eq!(
            layout.summary().line_at_y(line.y),
            Some(line_index),
            "line {line_index} top {}",
            line.y
        );
        assert_eq!(layout.summary().y_for_line(line_index), line.y);
        if let Some(next) = layout.lines().get(line_index + 1) {
            assert_eq!(line.y + line.height, next.y, "tiling at {line_index}");
        }
    }
    let running: f32 = layout.lines().iter().map(|line| line.height).sum();
    assert_eq!(running, layout.total_height());
    for block in layout.blocks() {
        let sum: f32 = layout.lines()[block.lines.clone()]
            .iter()
            .map(|line| line.height)
            .sum();
        assert_eq!(sum, block.height);
    }
}

#[test]
fn non_finite_widths_are_documented() {
    // NaN is treated as 0: one atom per line.
    assert_eq!(mono("abc", f32::NAN).line_count(), 3);
    // +inf disables wrapping.
    assert_eq!(mono("abc", f32::INFINITY).line_count(), 1);
    // -inf is a negative width: one atom per line.
    assert_eq!(mono("abc", f32::NEG_INFINITY).line_count(), 3);
    assert_eq!(mono("abc", f32::NAN).width(), 0.0);
    assert_eq!(mono("abc", f32::INFINITY).width(), f32::INFINITY);
    assert_eq!(mono("abc", f32::NEG_INFINITY).width(), f32::NEG_INFINITY);
}

#[test]
fn line_box_fields_for_a_wrapped_line() {
    let layout = mono("abcdef", 20.0);
    let expected: Vec<LineBox> = vec![
        LineBox {
            block: 0,
            line: 0,
            source: 0..2,
            display: 0..2,
            content_source: 0..2,
            content_display: 0..2,
            x: 0.0,
            y: 0.0,
            width: 16.0,
            height: 20.0,
            baseline: 15.0,
        },
        LineBox {
            block: 0,
            line: 1,
            source: 2..4,
            display: 2..4,
            content_source: 2..4,
            content_display: 2..4,
            x: 0.0,
            y: 20.0,
            width: 16.0,
            height: 20.0,
            baseline: 15.0,
        },
        LineBox {
            block: 0,
            line: 2,
            source: 4..6,
            display: 4..6,
            content_source: 4..6,
            content_display: 4..6,
            x: 0.0,
            y: 40.0,
            width: 16.0,
            height: 20.0,
            baseline: 15.0,
        },
    ];
    assert_eq!(layout.lines(), expected.as_slice());
}
