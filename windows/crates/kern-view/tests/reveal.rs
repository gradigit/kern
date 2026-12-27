//! Reveal-aware layout: the caret's line shows its markers, everything else
//! stays hidden, and the layout height follows.

mod common;

use common::state_with;
use kern_view::{BlockIndex, Caret, Layout, Reveal};

fn block_display_len(state: &kern_view::EditorState, block: usize) -> usize {
    state
        .layout()
        .block_display_map(block)
        .expect("block has a display map")
        .display_len()
}

fn block_line_count(state: &kern_view::EditorState, block: usize) -> usize {
    let lines = state.layout().block(block).expect("block exists").lines;
    lines.end - lines.start
}

fn block_height(state: &kern_view::EditorState, block: usize) -> f32 {
    state.layout().block(block).expect("block exists").height
}

fn hidden_entries(state: &kern_view::EditorState, block: usize) -> usize {
    state
        .layout()
        .block_display_map(block)
        .expect("block has a display map")
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, kern_core::DisplayKind::Hidden(_)))
        .count()
}

#[test]
fn caret_reveals_its_line_and_away_collapses_it() {
    let text =
        "# Heading with **bold** [link](https://example.com/x) and `code` tail\n\nplain paragraph\n";
    let mut state = state_with(text, 60.0, 400.0);

    state.set_caret(Caret::before(0));
    let revealed_display = block_display_len(&state, 0);
    let revealed_lines = block_line_count(&state, 0);
    let revealed_height = block_height(&state, 0);
    let revealed_hidden = hidden_entries(&state, 0);

    state.set_caret(Caret::before(text.len()));
    let hidden_display = block_display_len(&state, 0);
    let hidden_lines = block_line_count(&state, 0);
    let hidden_height = block_height(&state, 0);
    let collapsed_hidden = hidden_entries(&state, 0);

    assert!(
        revealed_display > hidden_display,
        "revealed {revealed_display} vs hidden {hidden_display} display units"
    );
    assert!(
        revealed_lines > hidden_lines,
        "revealed {revealed_lines} vs hidden {hidden_lines} visual lines"
    );
    assert!(
        revealed_height > hidden_height,
        "revealed {revealed_height} vs hidden {hidden_height} px"
    );
    assert!(
        revealed_hidden < collapsed_hidden,
        "revealing must turn hidden entries into text"
    );
    assert!(collapsed_hidden > 0);
}

#[test]
fn only_the_caret_block_reveals() {
    let text = "# first heading\n\n# second heading\n";
    let mut state = state_with(text, 400.0, 200.0);
    state.set_caret(Caret::before(0));
    assert_eq!(hidden_entries(&state, 0), 0, "the caret's block reveals");
    assert!(
        hidden_entries(&state, 1) > 0,
        "the other block stays hidden"
    );

    let second = state.index().block_byte_range(1).unwrap().start;
    state.set_caret(Caret::before(second));
    assert!(hidden_entries(&state, 0) > 0);
    assert_eq!(hidden_entries(&state, 1), 0);
}

#[test]
fn quote_markers_reveal_per_line() {
    let text = "> a\n> b\n> c\n";
    let mut state = state_with(text, 400.0, 200.0);
    // Caret on the second line (the `b`).
    let b = text.find('b').unwrap();
    state.set_caret(Caret::before(b));
    let layout = state.layout();
    let map = layout.block_display_map(0).expect("a display map");
    let base = map.block().start;
    let hidden: Vec<std::ops::Range<usize>> = map
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, kern_core::DisplayKind::Hidden(_)))
        .map(|entry| base + entry.source.start..base + entry.source.end)
        .collect();
    let line_starts: Vec<usize> = text
        .match_indices('\n')
        .map(|(offset, _)| offset + 1)
        .collect();
    let second_line = line_starts[0]..line_starts.get(1).copied().unwrap_or(text.len());
    for range in &hidden {
        assert!(
            !(second_line.start <= range.start && range.end <= second_line.end),
            "the caret's line has hidden markers: {range:?} in {second_line:?}"
        );
    }
    assert!(
        hidden.iter().any(|range| range.start < second_line.start),
        "the previous line's marker stays hidden"
    );
    assert!(
        hidden.iter().any(|range| range.start >= second_line.end),
        "the next line's marker stays hidden"
    );
}

#[test]
fn build_with_reveal_agrees_with_the_state_layout() {
    let text = "## heading **strong** and [link](u)\n\nsecond *em* block\n";
    let index = BlockIndex::new(text);
    for caret in [0, 5, text.len()] {
        let reveal = Reveal::caret(caret);
        let layout = Layout::build_with_reveal(&index, 60.0, reveal);
        let state = {
            let mut state = state_with(text, 60.0, 200.0);
            state.set_caret(Caret::before(caret));
            state
        };
        assert_eq!(layout.block_count(), state.layout().block_count());
        assert_eq!(
            layout.line_count(),
            state.layout().line_count(),
            "caret {caret}"
        );
        assert_eq!(
            layout.total_height(),
            state.layout().total_height(),
            "caret {caret}"
        );
        for block in 0..layout.block_count() {
            assert_eq!(
                layout.display_map(block).unwrap().display_len(),
                block_display_len(&state, block),
                "caret {caret} block {block}"
            );
        }
    }
}

#[test]
fn reveal_never_hides_content() {
    // Revealing markers only turns Hidden entries into Text: the display map
    // of a caret line still maps every source offset somewhere legal.
    let text = "# t **b** [l](u) `c`\n\nplain\n";
    let mut state = state_with(text, 60.0, 200.0);
    for offset in 0..=text.len() {
        if !text.is_char_boundary(offset) {
            continue;
        }
        state.set_caret(Caret::before(offset));
        common::assert_valid(&state);
    }
}
