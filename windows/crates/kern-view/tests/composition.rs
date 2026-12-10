//! IME composition policy: the provisional string is an overlay that never
//! enters the document, commit inserts it once, cancel drops it - plus the
//! seeded random mix of composition, edits, reveal and DPI changes.

mod common;

use common::{
    assert_caret_legal, assert_layout_is_fresh_with_metrics, assert_valid, generate_markdown,
    generate_plain_text, random_command, replay_edits, state, state_with, state_with_metrics,
    ShapedMetrics,
};
use kern_core::rng::SplitMix64;
use kern_view::{Caret, Command, Composition, EditorState, MockMetrics, Motion, Selection};

fn composition(range: std::ops::Range<usize>, text: &str) -> Composition {
    Composition {
        range,
        text: text.to_string(),
    }
}

#[test]
fn composition_is_an_overlay_until_commit() {
    let mut state = state("hello world");
    state.set_caret(Caret::before(5));
    let outcome = state.set_composition(Some(composition(5..5, "にほ")));
    assert!(outcome.composition_changed && outcome.needs_repaint());
    assert_eq!(
        state.text(),
        "hello world",
        "the provisional text never enters the document"
    );
    assert_eq!(state.history().undo_len(), 0, "no history for an overlay");

    // The paint piece is the underlined overlay: line-relative geometry,
    // measured with the layout's metrics.
    let paint = state
        .composition_paint()
        .expect("a non-empty composition paints");
    assert_eq!(paint.text, "にほ");
    assert_eq!(paint.line, 0);
    assert_eq!(paint.x, 5.0 * MockMetrics::MONOSPACE_ADVANCE);
    assert_eq!(paint.width, 2.0 * MockMetrics::MONOSPACE_ADVANCE);

    let outcome = state.update_composition("にほん");
    assert!(outcome.composition_changed);
    assert_eq!(
        state.composition_paint().unwrap().width,
        3.0 * MockMetrics::MONOSPACE_ADVANCE
    );
    assert_eq!(state.text(), "hello world");

    let outcome = state.commit_composition();
    assert!(outcome.document_changed && outcome.composition_changed);
    assert_eq!(state.text(), "helloにほん world");
    assert!(state.composition().is_none(), "commit clears it");
    assert_eq!(state.history().undo_len(), 1, "one undo step");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "hello world");
}

#[test]
fn commit_inserts_once_and_a_second_commit_is_a_no_op() {
    let mut state = state("ab");
    state.set_caret(Caret::before(1));
    state.set_composition(Some(composition(1..1, "X")));
    let first = state.commit_composition();
    let second = state.commit_composition();
    assert_eq!(state.text(), "aXb", "inserted exactly once");
    assert!(first.document_changed);
    assert!(!second.document_changed, "{second:?}");
    assert!(!second.composition_changed, "{second:?}");
    assert_eq!(state.history().undo_len(), 1);
}

#[test]
fn cancel_drops_the_composition_without_editing() {
    let mut state = state("abc");
    state.set_composition(Some(composition(1..2, "zz")));
    let outcome = state.cancel_composition();
    assert!(outcome.composition_changed);
    assert!(!outcome.document_changed && !outcome.selection_changed);
    assert_eq!(state.text(), "abc");
    assert_eq!(state.history().undo_len(), 0);
    assert!(state.composition_paint().is_none());
    // Cancelling nothing reports nothing.
    let outcome = state.cancel_composition();
    assert!(!outcome.composition_changed);
}

#[test]
fn composition_over_a_selection_replaces_it_on_commit() {
    let mut state = state("hello world");
    state.set_selection(Selection::new(Caret::before(0), Caret::before(5)));
    state.set_composition(Some(composition(state.selection().range(), "bye")));
    // The selection can move while composing; the anchored range wins.
    state.set_caret(Caret::before(9));
    state.commit_composition();
    assert_eq!(state.text(), "bye world");
    assert_eq!(state.history().undo_len(), 1);
}

#[test]
fn an_edit_clears_the_composition() {
    let mut state = state("abc");
    state.set_caret(Caret::before(1));
    state.set_composition(Some(composition(1..1, "x")));
    let outcome = state.apply(Command::Insert("Q".to_string()));
    assert!(outcome.composition_changed, "the host repaints it away");
    assert!(state.composition().is_none());
    assert_eq!(state.text(), "aQbc");
}

#[test]
fn update_without_a_composition_is_a_no_op() {
    let mut state = state("abc");
    let outcome = state.update_composition("x");
    assert!(!outcome.composition_changed && !outcome.needs_repaint());
    assert!(state.composition().is_none());
}

#[test]
fn composition_paint_follows_the_anchor_line_and_clamps() {
    let mut state = state("one\ntwo\nthree");
    // Offset 4 is the start of the second line.
    let outcome = state.set_composition(Some(composition(4..4, "か")));
    assert!(outcome.composition_changed);
    let paint = state.composition_paint().unwrap();
    assert_eq!(paint.line, 1);
    assert_eq!(paint.x, 0.0);
    assert_eq!(paint.width, MockMetrics::MONOSPACE_ADVANCE);

    // An out-of-range anchor clamps to the document end.
    state.set_composition(Some(composition(99_999..99_999, "x")));
    let end = state.byte_len();
    assert_eq!(state.composition().unwrap().range, end..end);
    assert_eq!(state.composition_paint().unwrap().line, 2);

    // Empty text paints nothing (there is no underline to draw).
    state.set_composition(Some(composition(0..0, "")));
    assert!(state.composition_paint().is_none());
}

#[test]
fn composition_geometry_uses_the_shaped_stop_walk() {
    // "e" + combining acute is one 10 px cluster: the caret after it sits at
    // x 10, not at the per-char 16. The composition "x" is its own 6 px
    // cluster, not the mock's 8.
    let mut state = state_with_metrics("e\u{301}x", 400.0, 120.0, ShapedMetrics::new());
    state.set_caret(Caret::before(3));
    state.set_composition(Some(composition(3..3, "x")));
    let paint = state.composition_paint().unwrap();
    assert_eq!(paint.x, 10.0);
    assert_eq!(paint.width, 6.0);
}

#[test]
fn multi_line_composition_paints_its_first_line_and_commits_all() {
    let mut state = state("ab");
    state.set_caret(Caret::before(1));
    state.set_composition(Some(composition(1..1, "x\ny")));
    assert_eq!(state.composition_paint().unwrap().text, "x");
    state.commit_composition();
    assert_eq!(state.text(), "ax\nyb");
}

#[test]
fn empty_result_over_a_selection_cancels() {
    // F-AR-002: an empty IME result carries no text; silently deleting the
    // pre-composition selection is data loss.
    let mut state = state("hello world");
    state.set_selection(Selection::new(Caret::before(0), Caret::before(5)));
    state.set_composition(Some(composition(0..5, "")));
    let outcome = state.commit_composition_with("");
    assert_eq!(state.text(), "hello world", "the selection survives");
    assert!(state.composition().is_none());
    assert!(outcome.composition_changed);
    assert!(!outcome.document_changed);
    assert_eq!(state.history().undo_len(), 0);
}

#[test]
fn an_identity_edit_cancels_the_composition() {
    // F-AR-003: the edit consumes the selection and moves the caret even
    // when the replacement text is identical; the overlay must not survive.
    let mut state = state("abc");
    state.set_selection(Selection::new(Caret::before(0), Caret::before(1)));
    state.set_composition(Some(composition(0..1, "X")));
    let outcome = state.apply(Command::Insert("a".to_string()));
    assert!(state.composition().is_none(), "an edit cancels it");
    assert!(outcome.composition_changed);
    state.commit_composition();
    assert_eq!(
        state.text(),
        "abc",
        "the later commit does not overwrite the edit"
    );
}

#[test]
fn commit_never_splits_a_widget_the_anchor_fell_into() {
    // F-AR-004: a composition anchored on revealed widget source survives a
    // motion; commit must re-normalize the range against the current layout.
    let text = "![img](x.png) tail";
    let widget_end = text.find(')').unwrap() + 1;
    let mut state = state(text);
    state.set_caret(Caret::before(5));
    state.set_composition(Some(composition(5..8, "Z")));
    // The caret moves away: the image is an atomic widget again.
    state.apply(Command::Move(kern_view::Motion::DocumentEnd));
    state.commit_composition();
    // The commit snapped to a widget edge (start or end), never inside:
    // `word_range_at` reads an unrevealed map, so the widget is still whole.
    let text = state.text();
    assert!(
        text == "![img](x.png)Z tail" || text == "Z![img](x.png) tail",
        "the commit snapped to a widget edge: {text:?}"
    );
    let widget_start = text.find("![img]").expect("the image source survives");
    assert_eq!(
        state.word_range_at(widget_start),
        widget_start..widget_start + widget_end,
        "the widget source is intact"
    );
}

// -- seeded random mix --------------------------------------------------

/// A random short composition string (single line: IMEs compose one line).
fn random_composition_text(rng: &mut SplitMix64) -> String {
    const CHARS: &[char] = &['a', 'b', ' ', 'に', 'ほ', 'é', '🙂'];
    let len = 1 + rng.below(4);
    (0..len).map(|_| CHARS[rng.below(CHARS.len())]).collect()
}

/// One random metrics table, as a DPI change would hand in.
fn random_metrics(rng: &mut SplitMix64) -> MockMetrics {
    match rng.below(4) {
        0 => MockMetrics::monospace()
            .with_line_height(9.0)
            .with_ascent(7.0),
        1 => MockMetrics::monospace()
            .with_line_height(44.0)
            .with_ascent(34.0),
        2 => MockMetrics::proportional(),
        _ => MockMetrics::proportional()
            .with_line_height(31.0)
            .with_ascent(24.0),
    }
}

/// Every operation keeps these true: the document invariants, a legal caret,
/// and a composition range that is a clamped, ordered slice of the document.
fn assert_composition_sane(state: &EditorState<MockMetrics>, context: &str) {
    assert_valid(state);
    assert_caret_legal(state, state.caret());
    if let Some(composition) = state.composition() {
        let text = state.text();
        assert!(
            composition.range.start <= composition.range.end,
            "{context}: composition range is ordered"
        );
        assert!(
            composition.range.end <= state.byte_len(),
            "{context}: composition range is inside the document"
        );
        assert!(
            text.is_char_boundary(composition.range.start)
                && text.is_char_boundary(composition.range.end),
            "{context}: composition range is on char boundaries"
        );
    }
}

#[test]
fn seeded_random_markdown_composition_consistency() {
    // A consistency check over Markdown: the document model is replayed from
    // the state's own primitive trace, while composition commit/cancel are
    // modeled independently. The independent oracle lives in the plain-text
    // mix below; this one covers Markdown structure, undo and reveal.
    let mut rng = SplitMix64::new(0x23C0_0023);
    let widths = [37.0f32, 64.0, 120.0];
    for seed in 0..4u64 {
        let document = generate_markdown(&mut rng);
        let mut state = state_with(&document, widths[seed as usize % widths.len()], 160.0);
        let mut model = state.text();
        for step in 0..150 {
            let context = format!("seed {seed} step {step}");
            match rng.below(12) {
                0..=2 => {
                    let range = state.selection().range();
                    let text = random_composition_text(&mut rng);
                    state.set_composition(Some(composition(range, &text)));
                    assert_eq!(state.text(), model, "{context}: set is an overlay");
                }
                3..=4 => {
                    if state.composition().is_some() {
                        let text = random_composition_text(&mut rng);
                        state.update_composition(&text);
                        assert_eq!(state.text(), model, "{context}: update is an overlay");
                    }
                }
                5 => {
                    if let Some(composition) = state.composition().cloned() {
                        let range = composition.range.clone();
                        let final_text =
                            (rng.below(2) == 0).then(|| random_composition_text(&mut rng));
                        let inserted = final_text
                            .clone()
                            .unwrap_or_else(|| composition.text.clone());
                        let outcome = match final_text {
                            Some(text) => state.commit_composition_with(&text),
                            None => state.commit_composition(),
                        };
                        // An empty result over a non-empty range cancels.
                        if !inserted.is_empty() || range.is_empty() {
                            model.replace_range(range, &inserted);
                        }
                        assert_eq!(state.text(), model, "{context}: commit is modeled");
                        assert!(state.composition().is_none(), "{context}");
                        assert!(outcome.composition_changed, "{context}");
                    }
                }
                6 => {
                    state.cancel_composition();
                    assert_eq!(state.text(), model, "{context}: cancel edits nothing");
                }
                7..=9 => {
                    // Ordinary edit/motion/undo: replay the primitive edits.
                    let command = random_command(&mut rng, &state);
                    state.apply(command);
                    replay_edits(&mut model, state.last_edits(), &context);
                    assert_eq!(state.text(), model, "{context}: edit replay");
                    // A command that actually edited the document cancels the
                    // composition; a no-op (nothing to undo, no match) is not
                    // an edit. Identity edits are covered by the independent
                    // plain-text model below.
                    if !state.last_edits().is_empty() {
                        assert!(
                            state.composition().is_none(),
                            "{context}: a document edit cancels the composition"
                        );
                    }
                }
                _ => {
                    // A DPI change: re-layout with different metrics, the
                    // document is untouched (an identical metrics value is a
                    // no-op by fingerprint).
                    let metrics = random_metrics(&mut rng);
                    state.set_metrics(metrics);
                    assert_eq!(state.text(), model, "{context}: DPI edits nothing");
                }
            }
            assert_composition_sane(&state, &context);
            assert_layout_is_fresh_with_metrics(&state);
        }
    }
}

/// A naive char editor: document chars plus an ordered selection and the
/// composition the view should be holding. No layout, no display map, no
/// index - the independent oracle for the plain-text mix.
struct CharModel {
    chars: Vec<char>,
    anchor: usize,
    head: usize,
    composition: Option<(std::ops::Range<usize>, String)>,
}

impl CharModel {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
            anchor: 0,
            head: 0,
            composition: None,
        }
    }

    fn text(&self) -> String {
        self.chars.iter().collect()
    }

    fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// Byte offset of a char index, for comparing with the view's offsets.
    fn byte_offset(&self, char_index: usize) -> usize {
        self.chars[..char_index]
            .iter()
            .map(|ch| ch.len_utf8())
            .sum()
    }

    fn collapse(&mut self, at: usize) {
        self.anchor = at;
        self.head = at;
    }

    fn left(&mut self, extend: bool) {
        if !extend {
            if self.anchor != self.head {
                self.collapse(self.range().start);
            } else {
                self.head = self.head.saturating_sub(1);
                self.anchor = self.head;
            }
            return;
        }
        self.head = self.head.saturating_sub(1);
    }

    fn right(&mut self, extend: bool) {
        if !extend {
            if self.anchor != self.head {
                self.collapse(self.range().end);
            } else {
                self.head = (self.head + 1).min(self.chars.len());
                self.anchor = self.head;
            }
            return;
        }
        self.head = (self.head + 1).min(self.chars.len());
    }

    fn insert(&mut self, text: &str) {
        // Any document edit cancels the composition.
        self.composition = None;
        let range = self.range();
        let inserted: Vec<char> = text.chars().collect();
        let count = inserted.len();
        self.chars.splice(range.clone(), inserted);
        self.collapse(range.start + count);
    }

    fn backspace(&mut self) {
        self.composition = None;
        let range = self.range();
        if !range.is_empty() {
            self.chars.drain(range.clone());
            self.collapse(range.start);
        } else if self.head > 0 {
            self.chars.remove(self.head - 1);
            self.collapse(self.head - 1);
        }
    }

    fn delete(&mut self) {
        self.composition = None;
        let range = self.range();
        if !range.is_empty() {
            self.chars.drain(range.clone());
            self.collapse(range.start);
        } else if self.head < self.chars.len() {
            self.chars.remove(self.head);
        }
    }
}

/// A random short insert over Markdown-inert characters: no marker can pair
/// into a hidden run and no line break splits the single source line, so the
/// naive model stays exact.
fn random_plain_insert(rng: &mut SplitMix64) -> String {
    const CHARS: &[char] = &['a', 'b', 'z', ' ', 'é', '中', '🙂'];
    let len = 1 + rng.below(3);
    (0..len).map(|_| CHARS[rng.below(CHARS.len())]).collect()
}

#[test]
fn seeded_random_plain_composition_edits_reveal_and_dpi_match_an_independent_model() {
    let mut rng = SplitMix64::new(0x23C0_2027);
    for seed in 0..4u64 {
        // One source line: with no hidden line break or block gap, every
        // Left/Right is exactly one caret stop and the naive char model is
        // exact (soft wraps still exercise the layout).
        let document = generate_plain_text(&mut rng).replace('\n', " ");
        let mut state = state_with(&document, 53.0 + seed as f32 * 17.0, 140.0);
        let mut model = CharModel::new(&document);
        for step in 0..150 {
            let op;
            match rng.below(12) {
                0..=1 => {
                    op = "insert";
                    let text = random_plain_insert(&mut rng);
                    state.apply(Command::Insert(text.clone()));
                    model.insert(&text);
                }
                2 => {
                    op = "backspace";
                    state.apply(Command::Backspace);
                    model.backspace();
                }
                3 => {
                    op = "delete";
                    state.apply(Command::Delete);
                    model.delete();
                }
                4..=6 => {
                    op = "move";
                    let extend = rng.below(3) == 0;
                    match (rng.below(2) == 0, extend) {
                        (true, false) => {
                            state.apply(Command::Move(Motion::Left));
                            model.left(false);
                        }
                        (true, true) => {
                            state.apply(Command::Select(Motion::Left));
                            model.left(true);
                        }
                        (false, false) => {
                            state.apply(Command::Move(Motion::Right));
                            model.right(false);
                        }
                        (false, true) => {
                            state.apply(Command::Select(Motion::Right));
                            model.right(true);
                        }
                    }
                }
                7..=8 => match rng.below(4) {
                    0 => {
                        op = "composition set";
                        let range = model.range();
                        let text = random_composition_text(&mut rng);
                        let byte_range =
                            model.byte_offset(range.start)..model.byte_offset(range.end);
                        state.set_composition(Some(composition(byte_range, &text)));
                        model.composition = Some((range, text));
                    }
                    1 => {
                        op = "composition update";
                        if let Some((_, text)) = &mut model.composition {
                            let next = random_composition_text(&mut rng);
                            state.update_composition(&next);
                            *text = next;
                        }
                    }
                    2 => {
                        op = "composition commit";
                        if let Some((range, text)) = model.composition.take() {
                            let final_text =
                                (rng.below(2) == 0).then(|| random_composition_text(&mut rng));
                            let inserted = final_text.clone().unwrap_or(text);
                            match final_text {
                                Some(text) => {
                                    state.commit_composition_with(&text);
                                }
                                None => {
                                    state.commit_composition();
                                }
                            }
                            // An empty result over a non-empty range cancels.
                            if !inserted.is_empty() || range.is_empty() {
                                let inserted_chars: Vec<char> = inserted.chars().collect();
                                let count = inserted_chars.len();
                                model.chars.splice(range.clone(), inserted_chars);
                                model.collapse(range.start + count);
                            }
                        }
                    }
                    _ => {
                        op = "composition cancel";
                        state.cancel_composition();
                        model.composition = None;
                    }
                },
                9..=10 => {
                    op = "dpi";
                    // A DPI change: re-layout, nothing else.
                    state.set_metrics(random_metrics(&mut rng));
                }
                _ => {
                    op = "set caret";
                    // Reveal: park the caret at a random char boundary; the
                    // layout must re-decorate at the new caret.
                    let at = if model.chars.is_empty() {
                        0
                    } else {
                        rng.below(model.chars.len() + 1)
                    };
                    let byte = model.byte_offset(at);
                    // `After` is the affinity that keeps a line-start offset on
                    // the later line, matching the model's char index.
                    state.set_caret(Caret::after(byte));
                    model.collapse(at);
                }
            }
            let context = format!("seed {seed} step {step} ({op})");
            assert_eq!(state.text(), model.text(), "{context}: text");
            assert_eq!(
                state.caret().offset,
                model.byte_offset(model.head),
                "{context}: caret"
            );
            let range = model.range();
            assert_eq!(
                state.selection().range(),
                model.byte_offset(range.start)..model.byte_offset(range.end),
                "{context}: selection"
            );
            match (&state.composition(), &model.composition) {
                (None, None) => {}
                (Some(view), Some((range, text))) => {
                    assert_eq!(
                        view.range,
                        model.byte_offset(range.start)..model.byte_offset(range.end),
                        "{context}: composition range"
                    );
                    assert_eq!(&view.text, text, "{context}: composition text");
                }
                (view, model_composition) => panic!(
                    "{context}: composition mismatch: view {view:?}, model {model_composition:?}"
                ),
            }
            assert_composition_sane(&state, &context);
            assert_layout_is_fresh_with_metrics(&state);
        }
    }
}
