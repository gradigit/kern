//! Readable-width insets in the shell: config application at construction and
//! on settings changes, recentering on resize, chrome staying full width, the
//! empty-document caret/composition and seeded randomized paint invariants.

mod common;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use common::{app_with, markdown_document, numbered_lines};
use kern_core::rng::SplitMix64;
use kern_core::WidgetKind;
use kern_shell::{CompositionEvent, Config, ConfigMetrics, Effect, Event};
use kern_view::{Caret, Composition, MockMetrics, Selection, TextMetrics};

/// The inset a readable column of `readable` leaves in `width`, written as the
/// literal formula (not through the implementation).
fn expected_inset(width: f32, readable: Option<f32>) -> f32 {
    match readable {
        Some(readable)
            if readable.is_finite() && readable > 0.0 && width.is_finite() && width > 0.0 =>
        {
            ((width - readable) / 2.0).max(0.0)
        }
        _ => 0.0,
    }
}

fn readable_config(readable: Option<f32>) -> Config {
    Config {
        readable_width: readable,
        ..Config::default()
    }
}

#[test]
fn with_config_applies_the_readable_width() {
    let app = app_with("hello world", 400.0, 300.0).with_config(readable_config(Some(160.0)));
    assert_eq!(app.state().readable_width(), Some(160.0));
    assert_eq!(app.state().inset(), 120.0);
    for line in app.state().layout().lines() {
        assert_eq!(line.x, 120.0);
    }
}

#[test]
fn a_document_opened_later_keeps_the_apps_column() {
    let mut app = app_with("hello", 400.0, 300.0).with_config(readable_config(Some(160.0)));
    app.open_text(PathBuf::from("notes.md"), "alpha beta gamma delta");
    assert_eq!(app.state().readable_width(), Some(160.0));
    assert_eq!(app.state().inset(), 120.0);
    for line in app.state().layout().lines() {
        assert_eq!(line.x, 120.0);
    }
}

#[test]
fn a_settings_change_relayouts_and_preserves_the_caret() {
    let mut app = app_with("alpha beta gamma delta epsilon zeta", 400.0, 300.0);
    app.state_mut().set_caret(Caret::before(12));
    let effects = app.handle(Event::SettingsChanged(readable_config(Some(160.0))));
    assert_eq!(app.state().inset(), 120.0);
    assert_eq!(app.state().caret().offset, 12, "the caret is preserved");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::SaveConfig(_))),
        "the setting is saved: {effects:?}"
    );
    assert!(effects.contains(&Effect::Repaint));
    for line in app.state().layout().lines() {
        assert_eq!(line.x, 120.0);
    }
    // Turning it off returns to full width through the same path.
    let effects = app.handle(Event::SettingsChanged(Config::default()));
    assert_eq!(app.state().inset(), 0.0);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::SaveConfig(_))),
        "{effects:?}"
    );
}

#[test]
fn the_readable_width_is_logical_and_follows_the_dpi() {
    // Like `font_size`, `readable_width` is logical at 96 DPI: the physical
    // column scales with the window DPI, so its character count does not.
    let mut app = app_with("hello world", 400.0, 300.0).with_config(readable_config(Some(160.0)));
    assert_eq!(app.state().inset(), 120.0, "96 DPI");
    app.handle(Event::DpiChanged(144));
    // 160 logical px = 240 physical px at 144 DPI: (400 - 240) / 2.
    assert_eq!(app.state().inset(), 80.0);
    app.handle(Event::DpiChanged(192));
    // 160 logical px = 320 physical px at 192 DPI: (400 - 320) / 2.
    assert_eq!(app.state().inset(), 40.0);
    app.handle(Event::DpiChanged(96));
    assert_eq!(app.state().inset(), 120.0);
}

/// Metrics that count measured chars, to observe how many layout passes a
/// settings change costs.
#[derive(Debug, Clone)]
struct CountingMetrics {
    base: MockMetrics,
    chars: Rc<Cell<u64>>,
}

impl TextMetrics for CountingMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.chars.set(self.chars.get() + 1);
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
}

impl ConfigMetrics for CountingMetrics {
    fn with_config(&self, config: &Config) -> Option<Self> {
        Some(Self {
            base: self.base.with_config(config)?,
            chars: Rc::clone(&self.chars),
        })
    }
}

#[test]
fn a_combined_settings_change_lays_out_once() {
    let chars = Rc::new(Cell::new(0));
    let metrics = CountingMetrics {
        base: MockMetrics::monospace(),
        chars: Rc::clone(&chars),
    };
    let mut app = kern_shell::App::from_text(metrics, &numbered_lines(60), 400.0, 300.0);
    // Baseline: a metrics-only change is one wrap pass.
    chars.set(0);
    app.handle(Event::SettingsChanged(Config {
        font_size: 20.0,
        ..Config::default()
    }));
    let one_pass = chars.get();
    assert!(one_pass > 0);
    // Font size and readable width in one event: still one pass. Two passes
    // (metrics, then inset) would measure every char again.
    chars.set(0);
    app.handle(Event::SettingsChanged(Config {
        font_size: 24.0,
        readable_width: Some(160.0),
        ..Config::default()
    }));
    let combined = chars.get();
    assert_eq!(app.state().inset(), 120.0);
    assert!(
        combined <= one_pass + one_pass / 4,
        "combined change measured {combined} chars, one pass is {one_pass}: \
         the font-size and inset layouts were not batched"
    );
}

#[test]
fn a_resize_recenters_the_column() {
    let mut app = app_with("hello world", 400.0, 300.0).with_config(readable_config(Some(160.0)));
    assert_eq!(app.state().inset(), 120.0);
    app.handle(Event::Resize {
        width: 500.0,
        height: 300.0,
    });
    assert_eq!(app.state().inset(), 170.0);
    app.handle(Event::Resize {
        width: 100.0,
        height: 300.0,
    });
    assert_eq!(app.state().inset(), 0.0, "no negative margin");
    app.handle(Event::Resize {
        width: 400.0,
        height: 300.0,
    });
    assert_eq!(app.state().inset(), 120.0);
}

#[test]
fn chrome_is_full_width_and_unaffected_by_the_column() {
    let mut narrow =
        app_with("alpha beta gamma", 400.0, 300.0).with_config(readable_config(Some(160.0)));
    let mut full = app_with("alpha beta gamma", 400.0, 300.0);
    for app in [&mut narrow, &mut full] {
        app.handle(Event::FindOpen);
        app.handle(Event::SettingsOpen);
    }
    let narrow_plan = narrow.paint_plan();
    let full_plan = full.paint_plan();
    let narrow_status = narrow_plan.status.as_ref().expect("status is always shown");
    let full_status = full_plan.status.as_ref().expect("status is always shown");
    assert_eq!(narrow_status.rect, full_status.rect, "status row unchanged");
    assert_eq!(narrow_status.rect.x, 0.0);
    assert_eq!(narrow_status.rect.width, 400.0);
    let narrow_find = narrow_plan.find.as_ref().expect("find strip open");
    let full_find = full_plan.find.as_ref().expect("find strip open");
    assert_eq!(
        (narrow_find.y, narrow_find.height),
        (full_find.y, full_find.height)
    );
    let narrow_sheet = narrow_plan.sheet.as_ref().expect("sheet open");
    let full_sheet = full_plan.sheet.as_ref().expect("sheet open");
    assert_eq!(narrow_sheet.rect, full_sheet.rect, "sheet unchanged");
    // The sheet centers on the client, not on the readable column (whose
    // left edge would be 120 here).
    assert_eq!(narrow_sheet.rect.x, 16.0);
}

#[test]
fn the_empty_document_caret_and_composition_use_the_inset() {
    let mut app = app_with("", 400.0, 300.0).with_config(readable_config(Some(200.0)));
    assert_eq!(app.state().inset(), 100.0);
    let plan = app.paint_plan();
    let caret = plan.caret().expect("an empty document paints a caret line");
    assert_eq!(caret.x, 100.0);
    app.handle(Event::Composition(CompositionEvent::Start));
    app.handle(Event::Composition(CompositionEvent::Update("ab".into())));
    let plan = app.paint_plan();
    let composition = plan
        .lines
        .iter()
        .find_map(|line| line.composition.as_ref())
        .expect("the composition is painted");
    assert_eq!(composition.x, 100.0);
}

#[test]
fn seeded_randomized_columns_and_resizes() {
    let readables = [
        None,
        Some(120.0f32),
        Some(640.0),
        Some(800.0),
        Some(f32::INFINITY),
        Some(f32::NAN),
        Some(-5.0),
        Some(0.0),
    ];
    let widths = [80.0f32, 200.0, 320.0, 500.0, 1000.0];
    let heights = [80.0f32, 120.0, 300.0];
    let mut rng = SplitMix64::new(0x1D5E_7000_0032);
    for round in 0..30 {
        // A known prefix guarantees the find hit, the selection and the
        // composition below are on visible line 0 whatever the random body is.
        let document = format!("alpha beta\n{}", markdown_document(&mut rng));
        let width = widths[rng.below(widths.len())];
        let height = heights[rng.below(heights.len())];
        let readable = readables[rng.below(readables.len())];
        let mut app = app_with(&document, width, height);
        app.handle(Event::SettingsChanged(readable_config(readable)));
        let expected_readable = readable.filter(|value| value.is_finite() && *value > 0.0);
        let inset = expected_inset(width, expected_readable);
        let context = format!("round {round} width {width} readable {readable:?}");
        assert_eq!(app.state().readable_width(), expected_readable, "{context}");
        assert_eq!(app.state().inset(), inset, "{context}");

        // Make the plan carry every painted geometry, not just runs and caret:
        // a find hit ("a" occurs in the prefix), a selection and an IME
        // composition, all anchored on line 0 and scrolled into view.
        app.handle(Event::FindOpen);
        app.handle(Event::FindQueryChanged("a".to_string()));
        let end = app.state().byte_len();
        app.state_mut()
            .set_selection(Selection::new(Caret::before(0), Caret::before(3.min(end))));
        app.state_mut().set_composition(Some(Composition {
            range: 0..0,
            text: "zz".to_string(),
        }));
        app.state_mut().scroll_to(0.0);

        let plan = app.paint_plan();
        assert_eq!(plan.width, width, "{context}");
        for line in &plan.lines {
            for run in &line.runs {
                assert!(run.x >= inset, "{context}: {run:?}");
            }
            for hit in &line.hits {
                assert!(hit.x >= inset, "{context}: {hit:?}");
            }
            for span in &line.selection {
                assert!(span.x >= inset, "{context}: {span:?}");
            }
            if let Some(caret) = line.caret {
                assert!(caret.x >= inset, "{context}: {caret:?}");
            }
            if let Some(composition) = &line.composition {
                assert!(composition.x >= inset, "{context}: {composition:?}");
            }
        }
        // The assertions above are only meaningful if the plan really carries
        // each geometry kind.
        if !plan.lines.is_empty() {
            let hits: usize = plan.lines.iter().map(|line| line.hits.len()).sum();
            let spans: usize = plan.lines.iter().map(|line| line.selection.len()).sum();
            let compositions = plan
                .lines
                .iter()
                .filter(|line| line.composition.is_some())
                .count();
            assert!(hits > 0, "{context}: the find query hits a visible line");
            assert!(spans > 0, "{context}: the selection is painted");
            assert!(compositions > 0, "{context}: the composition is painted");
        }
        let status = plan.status.as_ref().expect("status is always shown");
        assert_eq!(status.rect.x, 0.0, "{context}");
        assert_eq!(status.rect.width, width, "{context}");
        // A resize re-derives the column from the same readable width.
        let new_width = widths[rng.below(widths.len())];
        app.handle(Event::Resize {
            width: new_width,
            height,
        });
        assert_eq!(
            app.state().inset(),
            expected_inset(new_width, expected_readable),
            "{context} after resize to {new_width}"
        );
        for line in app.state().layout().lines() {
            assert_eq!(line.x, app.state().inset(), "{context}");
        }
        // The caret stays a legal position through all of it.
        let caret = app.state().caret();
        assert_eq!(
            app.state().layout().caret_rect(caret.offset).is_some(),
            app.state().layout().line_count() > 0,
            "{context}"
        );
    }
}
