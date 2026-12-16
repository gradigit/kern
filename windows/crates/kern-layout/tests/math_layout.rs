//! Math through layout: one unbreakable atom with the normalized advance.
//!
//! The display entry carries the LaTeX-to-Unicode text, so the layout measures
//! `x²`, not `$x^2$`: the dollars are hidden and the formula is a single atom
//! whose advance is the shaped width of the whole normalized string.

mod common;

use common::{assert_tiling, mono};
use kern_core::Affinity;

#[test]
fn inline_math_is_one_atom_with_the_normalized_advance() {
    // `$x^2$` renders `x²`: two UTF-16 units, 8 px each in the monospace mock.
    let layout = mono("$x^2$", 1000.0);
    assert_tiling(&layout);
    let line = &layout.lines()[0];
    assert_eq!(line.display, 0..2, "display is the normalized text");
    assert_eq!(line.width, 16.0);

    // The formula is one atom: its only caret stops are the two ends.
    let stops = layout.line_stops(0).expect("stops");
    let displays: Vec<usize> = stops.stops().iter().map(|stop| stop.display).collect();
    assert_eq!(displays, vec![0, 0, 2, 2]);
    // The `$` delimiters are hidden: both ends of the formula share a display
    // offset with the delimiter around them.
    assert_eq!(stops.source_at(0, Affinity::Before), Some(0));
    assert_eq!(stops.source_at(0, Affinity::After), Some(1));
    assert_eq!(stops.source_at(2, Affinity::Before), Some(4));
    assert_eq!(stops.source_at(2, Affinity::After), Some(5));

    // Interior source positions clamp to the atom edges (no stop inside).
    assert_eq!(layout.caret_rect(2).expect("caret").x, 0.0);
    assert_eq!(layout.caret_rect(4).expect("caret").x, 16.0);
}

#[test]
fn a_formula_wider_than_the_line_overflows_as_one_atom() {
    // `abcdefgh` is 64 px at 8 px per char: wider than the 20 px line, so the
    // text before it wraps first, but the formula itself is never split
    // (v1: no line breaking inside a formula).
    let layout = mono("aa $abcdefgh$", 20.0);
    assert_tiling(&layout);
    // Exactly one line carries the whole formula: 8 display units, 64 px.
    let formula: Vec<_> = layout
        .lines()
        .iter()
        .filter(|line| line.width == 64.0)
        .collect();
    assert_eq!(formula.len(), 1, "{:?}", layout.lines());
    assert_eq!(formula[0].display.end - formula[0].display.start, 8);
    // The text before it wrapped first.
    assert!(layout.lines().len() >= 2);
}

#[test]
fn text_around_math_still_wraps() {
    // "aa ", the formula, " bb": the formula is an atom, the words around it
    // keep their break opportunities.
    let layout = mono("aa $x+1$ bb", 40.0);
    assert_tiling(&layout);
    assert!(
        layout.lines().len() > 1,
        "the paragraph wraps: {:?}",
        layout.lines()
    );
    let text = layout.display_map(0).expect("display map").display_text();
    // The display of the formula is `x+1`, not the source.
    assert!(text.contains("x+1"), "{text:?}");
    assert!(!text.contains('$'), "{text:?}");
}
