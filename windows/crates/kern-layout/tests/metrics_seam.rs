//! The metrics seam: [`LayoutEngine::set_metrics`] re-measures every block on
//! the next sync, and the result equals a fresh layout with the new metrics.

mod common;

use common::index;
use kern_core::Reveal;
use kern_layout::{Layout, LayoutEngine, MockMetrics, TextMetrics};

const TEXT: &str = "alpha beta gamma delta\n\nsecond paragraph with words\n\n- a list item\n\n```\ncode line\n```\n";

#[test]
fn set_metrics_re_measures_every_block() {
    let index = index(TEXT);
    let mut engine = LayoutEngine::new(&index, 60.0, MockMetrics::monospace());
    assert!(engine.block_count() > 1, "the fixture has several blocks");
    let before: Vec<_> = engine.layout().lines().collect();
    assert!(!before.is_empty());
    let generations: Vec<u64> = (0..engine.block_count())
        .map(|block| engine.block_generation(block).expect("block exists"))
        .collect();

    let taller = MockMetrics::monospace()
        .with_line_height(40.0)
        .with_ascent(30.0);
    engine.set_metrics(taller);
    let stats = engine.sync(&index, 60.0, Reveal::NONE);
    assert!(stats.metrics_changed, "the sync reports the metric change");
    assert_eq!(
        stats.blocks_rewrapped,
        engine.block_count(),
        "every block is re-measured"
    );
    assert_eq!(stats.blocks_reused, 0, "nothing is reused across metrics");
    assert!(!stats.is_empty());

    let after: Vec<_> = engine.layout().lines().collect();
    assert_eq!(
        after.len(),
        before.len(),
        "the monospace advance is unchanged, so wrapping is unchanged"
    );
    for (old, new) in before.iter().zip(&after) {
        assert_eq!(new.height, 40.0, "line {} uses the new height", new.block);
        assert_eq!(
            new.baseline, 30.0,
            "line {} uses the new baseline",
            new.block
        );
        assert_eq!(new.width, old.width, "widths are unchanged");
        assert_eq!(new.source, old.source, "source ranges are unchanged");
    }
    for (block, generation) in generations.iter().enumerate() {
        assert_ne!(
            engine.block_generation(block).unwrap(),
            *generation,
            "block {block} was re-laid out"
        );
    }
    assert_eq!(engine.metrics().line_height(), 40.0);

    // The re-measure is one-shot: the next sync is idle again.
    let idle = engine.sync(&index, 60.0, Reveal::NONE);
    assert!(idle.is_empty(), "no work after the metric change: {idle:?}");
}

#[test]
fn set_metrics_matches_a_fresh_layout() {
    let index = index(TEXT);
    let mut engine = LayoutEngine::new(&index, 50.0, MockMetrics::monospace());
    let proportional = MockMetrics::proportional().with_line_height(25.0);
    engine.set_metrics(proportional);
    engine.sync(&index, 50.0, Reveal::NONE);

    let fresh = Layout::build_with_metrics(&index, 50.0, proportional);
    let view = engine.layout();
    assert_eq!(view.block_count(), fresh.block_count());
    assert_eq!(view.line_count(), fresh.line_count());
    assert_eq!(view.display(), fresh.display());
    assert_eq!(view.total_height(), fresh.total_height());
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

#[test]
fn set_metrics_keeps_display_maps_and_block_ids() {
    let index = index(TEXT);
    let mut engine = LayoutEngine::new(&index, 60.0, MockMetrics::monospace());
    let display_before = engine.layout().display();
    let sources: Vec<_> = (0..engine.block_count())
        .map(|block| engine.layout().block(block).unwrap().source)
        .collect();

    engine.set_metrics(MockMetrics::proportional().with_line_height(12.0));
    engine.sync(&index, 60.0, Reveal::NONE);

    assert_eq!(
        engine.layout().display(),
        display_before,
        "the display map does not depend on metrics"
    );
    let sources_after: Vec<_> = (0..engine.block_count())
        .map(|block| engine.layout().block(block).unwrap().source)
        .collect();
    assert_eq!(sources_after, sources, "blocks keep their source ranges");
}

#[test]
fn identical_metrics_are_a_no_op() {
    use kern_layout::CountingMetrics;

    let index = index(TEXT);
    let metrics = CountingMetrics::new(MockMetrics::monospace());
    let mut engine = LayoutEngine::new(&index, 60.0, metrics.clone());
    metrics.reset();
    engine.set_metrics(metrics.clone());
    let stats = engine.sync(&index, 60.0, Reveal::NONE);
    assert!(!stats.metrics_changed, "the fingerprint matched");
    assert_eq!(stats.blocks_reused, engine.block_count());
    assert_eq!(
        metrics.counts().total(),
        0,
        "an identical metrics value measures nothing"
    );

    // A different value still re-measures.
    engine.set_metrics(CountingMetrics::new(
        MockMetrics::monospace().with_line_height(30.0),
    ));
    let stats = engine.sync(&index, 60.0, Reveal::NONE);
    assert!(stats.metrics_changed);
    assert_eq!(stats.blocks_rewrapped, engine.block_count());
}

#[test]
fn is_empty_counts_metric_and_width_changes() {
    let index = index(TEXT);
    let mut engine = LayoutEngine::new(&index, 60.0, MockMetrics::monospace());
    engine.set_metrics(MockMetrics::monospace().with_line_height(30.0));
    let stats = engine.sync(&index, 60.0, Reveal::NONE);
    assert!(stats.metrics_changed);
    assert!(!stats.is_empty(), "a metric change is layout work");

    let stats = engine.sync(&index, 61.0, Reveal::NONE);
    assert!(stats.width_changed);
    assert!(!stats.is_empty(), "a width change is layout work");

    let idle = engine.sync(&index, 61.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
}
