//! Shared helpers for the kern-view integration tests.

#![allow(dead_code)]

use kern_core::rng::SplitMix64;
use kern_core::{BlockIndex, WidgetKind};
use kern_layout::{Cluster, ShapedRun};
use kern_view::{Affinity, Caret, Command, EditorState, MockMetrics, Motion, TextMetrics};

/// Default wrap width of the tests.
pub const WIDTH: f32 = 40.0;
/// Default viewport height of the tests.
pub const VIEWPORT: f32 = 200.0;

/// Monospace editor over `text` at the default width and viewport.
pub fn state(text: &str) -> EditorState {
    EditorState::from_text(text, WIDTH, VIEWPORT)
}

/// Monospace editor over `text` at an explicit width and viewport.
pub fn state_with(text: &str, width: f32, viewport: f32) -> EditorState {
    EditorState::from_text(text, width, viewport)
}

/// Editor over `text` with explicit metrics.
pub fn state_with_metrics<M: TextMetrics + Clone>(
    text: &str,
    width: f32,
    viewport: f32,
    metrics: M,
) -> EditorState<M> {
    EditorState::new(BlockIndex::new(text), width, viewport, metrics)
}

/// Monospace metrics with shaped clusters: a base and its following combining
/// marks are one cluster advancing `4 + 2 * bytes` px, and the run total kerns
/// 0.5 px off per junction. Every width differs from the per-char sum, so a
/// geometry test can tell the shaped walk from a per-char re-measure.
#[derive(Debug, Clone)]
pub struct ShapedMetrics {
    base: MockMetrics,
}

impl ShapedMetrics {
    /// The shaped double.
    pub fn new() -> Self {
        Self {
            base: MockMetrics::monospace(),
        }
    }
}

impl Default for ShapedMetrics {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `ch` continues the previous cluster (a combining mark).
fn continues_cluster(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

impl TextMetrics for ShapedMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.base.advance(ch)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        self.base.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.base.line_height()
    }

    fn ascent(&self) -> f32 {
        self.base.ascent()
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        let mut starts = vec![0];
        for (offset, ch) in text.char_indices() {
            if offset > 0 && !continues_cluster(ch) {
                starts.push(offset);
            }
        }
        starts.push(text.len());
        starts.sort_unstable();
        starts.dedup();
        starts
    }

    fn shape(&self, text: &str) -> ShapedRun {
        let starts = self.cluster_starts(text);
        let mut clusters = Vec::new();
        for pair in starts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            clusters.push(Cluster {
                range: start..end,
                advance: 4.0 + 2.0 * (end - start) as f32,
            });
        }
        let sum: f32 = clusters.iter().map(|cluster| cluster.advance).sum();
        // A kerning residual per junction, bounded so it can never undercut
        // the last cluster (the shape contract: the last atom stays
        // non-negative).
        let last = clusters.last().map_or(0.0, |cluster| cluster.advance);
        let residual = (0.5 * clusters.len().saturating_sub(1) as f32).min(last);
        ShapedRun {
            clusters,
            advance: (sum - residual).max(0.0),
        }
    }
}

/// A pseudo-random Markdown document mixing every construct the display map
/// distinguishes.
pub fn generate_markdown(rng: &mut SplitMix64) -> String {
    const FRAGMENTS: &[&str] = &[
        "plain text ",
        "**strong** ",
        "*em* ",
        "`code` ",
        "[link](https://example.com) ",
        "![image](pic.png) ",
        "é中🙂 ",
        "tab\there ",
        "a\r\nb\r\n",
        "> quote ",
        "- item ",
        "# heading ",
        "[ref]: /url\n",
        "```\ncode\n```\n",
        "| a | b |\n|---|---|\n| 1 | 2 |\n",
        "\n",
        "word ",
        "averylongwordwithoutanyspaces ",
        "trailing   ",
    ];
    let mut document = String::new();
    let fragments = 4 + rng.below(10);
    for _ in 0..fragments {
        document.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
        if rng.below(4) == 0 {
            document.push('\n');
        }
    }
    document
}

/// A pseudo-random plain prose document: ASCII letters, digits, spaces and
/// line breaks only - no Markdown marker, no widget, no astral char - so a
/// naive reference model can predict every edit exactly.
pub fn generate_plain_text(rng: &mut SplitMix64) -> String {
    const WORDS: &[&str] = &[
        "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa",
        "lambda", "mu", "nu", "xi", "omicron", "pi", "rho", "sigma", "tau", "upsilon",
    ];
    let mut document = String::new();
    let lines = 2 + rng.below(8);
    for _ in 0..lines {
        let words = 1 + rng.below(6);
        for word in 0..words {
            if word > 0 {
                document.push(' ');
            }
            document.push_str(WORDS[rng.below(WORDS.len())]);
        }
        document.push('\n');
        if rng.below(3) == 0 {
            document.push('\n');
        }
    }
    document
}

/// Every byte offset of the document that is a char boundary.
pub fn char_boundaries(state: &EditorState) -> Vec<usize> {
    let text = state.text();
    text.char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(text.len()))
        .collect()
}

/// Assert the state's structural invariants with a readable message.
pub fn assert_valid(state: &EditorState) {
    let violations = state.invariant_violations();
    assert!(
        violations.is_empty(),
        "invariants violated: {violations:?}\ntext: {:?}\ncaret: {:?}",
        state.text(),
        state.caret()
    );
}

/// Assert `caret` is a legal caret of the current layout: a char boundary and
/// a display-map caret position, never inside a widget.
pub fn assert_caret_legal(state: &EditorState, caret: Caret) {
    let text = state.text();
    assert!(
        caret.offset <= text.len() && text.is_char_boundary(caret.offset),
        "caret {:?} is not a char boundary of {:?}",
        caret,
        text
    );
    let Some(block) = state.block_at_source(caret.offset) else {
        return;
    };
    let layout = state.layout();
    let map = layout
        .block_display_map(block)
        .expect("block has a display map");
    let range = map.block();
    if caret.offset < range.start || caret.offset > range.end {
        return; // a gap between blocks
    }
    let display = map.source_to_display(caret.offset, caret.affinity);
    assert!(
        map.is_caret_position(display),
        "caret {:?} maps to display {display}, not a caret position of {:?}",
        caret,
        text
    );
    if let Some(entry) = map
        .entry_at_source(caret.offset)
        .map(|index| &map.entries()[index])
    {
        // Entries are block-relative; the caret is absolute.
        let source = range.start + entry.source.start..range.start + entry.source.end;
        assert!(
            !(matches!(entry.kind, kern_core::DisplayKind::Widget { .. })
                && source.start < caret.offset
                && caret.offset < source.end),
            "caret {:?} is inside widget {source:?}",
            caret
        );
    }
}

/// Every motion, for matrix tests.
pub const MOTIONS: &[Motion] = &[
    Motion::Left,
    Motion::Right,
    Motion::Up,
    Motion::Down,
    Motion::WordLeft,
    Motion::WordRight,
    Motion::LineStart,
    Motion::LineEnd,
    Motion::HardLineStart,
    Motion::HardLineEnd,
    Motion::DocumentStart,
    Motion::DocumentEnd,
    Motion::PageUp,
    Motion::PageDown,
];

/// A random motion.
pub fn random_motion(rng: &mut SplitMix64) -> Motion {
    MOTIONS[rng.below(MOTIONS.len())]
}

/// A random short insert text, occasionally multi-line or astral.
pub fn random_insert(rng: &mut SplitMix64) -> String {
    const CHARS: &[char] = &[
        'a', 'b', 'z', ' ', '\n', '*', '_', '`', '[', ']', '(', ')', '#', '-', '|', 'é', '中', '🙂',
    ];
    match rng.below(40) {
        0 => "\n\n".to_string(),
        1 => "\r\n".to_string(),
        _ => {
            let len = 1 + rng.below(3);
            (0..len).map(|_| CHARS[rng.below(CHARS.len())]).collect()
        }
    }
}

/// A random command, biased towards edits when the document is short and
/// towards deletions when it is large, so a long replay stays bounded.
pub fn random_command(rng: &mut SplitMix64, state: &EditorState) -> Command {
    let large = state.byte_len() > 4000;
    match rng.below(100) {
        0..=19 => Command::Move(random_motion(rng)),
        20..=29 => Command::Select(random_motion(rng)),
        30..=49 if !large => Command::Insert(random_insert(rng)),
        50..=59 => Command::Backspace,
        60..=66 => Command::Delete,
        67..=71 => Command::Enter,
        72..=75 => Command::Join,
        76..=84 => Command::Undo,
        85..=91 => Command::Redo,
        92..=96 => Command::Scroll(rng.below(200) as f32 - 100.0),
        _ => Command::ScrollTo(rng.below(4000) as f32),
    }
}

/// Assert the state's layout equals a fresh build at the same width and
/// reveal, block for block and line for line.
pub fn assert_layout_is_fresh(state: &kern_view::EditorState) {
    use kern_view::{BlockIndex, Layout, Reveal};
    let index = BlockIndex::new(&state.text());
    let fresh =
        Layout::build_with_reveal(&index, state.width(), Reveal::caret(state.caret().offset));
    let view = state.layout();
    assert_eq!(fresh.block_count(), view.block_count(), "block count");
    assert_eq!(fresh.line_count(), view.line_count(), "line count");
    assert_eq!(fresh.display(), view.display(), "display range");
    assert_eq!(fresh.total_height(), view.total_height(), "total height");
    for block in 0..fresh.block_count() {
        assert_eq!(
            view.block(block).unwrap(),
            fresh.blocks()[block],
            "block {block}"
        );
        assert_eq!(
            view.block_source_range(block).unwrap(),
            fresh.blocks()[block].source,
            "block {block} source"
        );
    }
    for line in 0..fresh.line_count() {
        assert_eq!(view.line(line).unwrap(), fresh.lines()[line], "line {line}");
    }
}

/// [`assert_layout_is_fresh`] with the state's own metrics instead of the
/// default monospace ones (for metrics-change tests).
pub fn assert_layout_is_fresh_with_metrics<M: kern_view::TextMetrics + Clone>(
    state: &kern_view::EditorState<M>,
) {
    use kern_view::{BlockIndex, Layout, Reveal};
    let index = BlockIndex::new(&state.text());
    let fresh = Layout::build_with_metrics_and_reveal(
        &index,
        state.width(),
        state.metrics().clone(),
        Reveal::caret(state.caret().offset),
    );
    let view = state.layout();
    assert_eq!(fresh.block_count(), view.block_count(), "block count");
    assert_eq!(fresh.line_count(), view.line_count(), "line count");
    assert_eq!(fresh.display(), view.display(), "display range");
    assert_eq!(fresh.total_height(), view.total_height(), "total height");
    for block in 0..fresh.block_count() {
        assert_eq!(
            view.block(block).unwrap(),
            fresh.blocks()[block],
            "block {block}"
        );
    }
    for line in 0..fresh.line_count() {
        assert_eq!(view.line(line).unwrap(), fresh.lines()[line], "line {line}");
    }
}

/// Apply the state's primitive edits of one command to the reference model.
///
/// The edits' ranges are char offsets (the block index's addressing), the
/// model is a `String` indexed by bytes: convert through the model itself.
pub fn replay_edits(model: &mut String, edits: &[kern_view::AppliedEdit], context: &str) {
    for edit in edits {
        let to_byte = |char_offset: usize| {
            model
                .char_indices()
                .map(|(byte, _)| byte)
                .chain(std::iter::once(model.len()))
                .nth(char_offset)
                .unwrap_or_else(|| {
                    panic!(
                        "{context}: char offset {char_offset} is past the model end {}",
                        model.len()
                    )
                })
        };
        let range = to_byte(edit.range.start)..to_byte(edit.range.end);
        assert_eq!(
            &model[range.clone()],
            edit.removed.as_str(),
            "{context}: the reference model disagrees about the removed text at {:?}",
            edit.range
        );
        model.replace_range(range, &edit.inserted);
    }
}

/// [`generate_markdown`] plus multi-line link labels, whose definition spans
/// cross block boundaries (the shape that under-invalidated the old `]:`-based
/// definitions stamp).
pub fn generate_markdown_with_multiline_definitions(rng: &mut SplitMix64) -> String {
    let mut document = generate_markdown(rng);
    document.push_str("[a\nup\n]: /two\n\n");
    if rng.below(2) == 0 {
        document.push_str("see [a up] ");
    }
    document
}

/// Affinity of a random edge, for caret construction.
pub fn random_affinity(rng: &mut SplitMix64) -> Affinity {
    if rng.below(2) == 0 {
        Affinity::Before
    } else {
        Affinity::After
    }
}
