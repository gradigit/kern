//! The opt-in latency log: with the log attached the app must do exactly what
//! it does without one, and the log must carry one row per instrumented phase.
//!
//! The differential is the point: every event is fed to two identical apps -
//! one with a [`LatencyLog`], one without - and the returned effects, the
//! document, the caret, the dirty flag and the painted frame must stay equal.
//! Only then does the log's content prove the instrumentation is honest.
//!
//! The content assertions are value-based, not shape-based: a timer stuck at
//! zero (or a row that always says one phase) must fail them.

mod common;

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use common::scratch;
use kern_shell::{App, Event, LatencyLog, Phase, LATENCY_COLUMNS, LATENCY_HEADER};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};

/// Distinguishes log files within one test process.
static NEXT_LOG: AtomicU64 = AtomicU64::new(0);

/// A unique scratch path per test call, so parallel tests and reruns never
/// share a log.
fn unique(name: &str) -> std::path::PathBuf {
    scratch(&format!(
        "{name}-{}-{}.csv",
        std::process::id(),
        NEXT_LOG.fetch_add(1, Ordering::Relaxed)
    ))
}

/// The query typed into the find bar; it is also document text, so its absence
/// from the log proves the query itself is never logged.
const FIND_QUERY: &str = "second";
/// The replacement text: same privacy argument (it never appears in any
/// static vocabulary).
const REPLACE_TEXT: &str = "SECRET";

/// The shared event script: open, edit, find, replace, save, layout, undo.
fn script(path: &Path) -> Vec<Event> {
    vec![
        Event::OpenPath(Some(path.to_path_buf())),
        Event::Text("hello ".to_string()),
        Event::Key(KeyEvent::new(Key::Left)),
        Event::Key(KeyEvent::new(Key::Backspace)),
        Event::FindOpen,
        Event::FindQueryChanged(FIND_QUERY.to_string()),
        Event::FindNext,
        Event::FindReplaceChanged(REPLACE_TEXT.to_string()),
        Event::FindReplaceOne,
        Event::FindReplaceAll,
        Event::Save,
        Event::Saved,
        Event::FindClose,
        Event::Wheel(30.0),
        Event::Resize {
            width: 400.0,
            height: 140.0,
        },
        Event::Key(KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL)),
        // A trailing text event keeps the last edit inside the script even if
        // the keymap changes what Ctrl+Z means.
        Event::Text("!".to_string()),
    ]
}

#[test]
fn the_log_does_not_change_what_the_app_does() {
    let doc = scratch(&format!("latency-doc-{}.md", std::process::id()));
    std::fs::write(&doc, "# Title\n\nalpha beta gamma\nsecond line\n").expect("write document");
    let log_path = unique("latency-differential");

    let mut plain = App::open(MockMetrics::monospace(), &doc, 320.0, 120.0).expect("open");
    let log = LatencyLog::open(&log_path).expect("open log");
    let mut logged = App::open(MockMetrics::monospace(), &doc, 320.0, 120.0)
        .expect("open")
        .with_latency_log(Some(log));
    assert!(
        plain.latency_log().is_none(),
        "the reference app logs nothing"
    );
    assert!(logged.latency_log().is_some());

    for event in script(&doc) {
        let plain_effects = plain.handle(event.clone());
        let logged_effects = logged.handle(event);
        assert_eq!(
            plain_effects, logged_effects,
            "the effects must not depend on the log"
        );
        assert_eq!(
            plain.paint_plan(),
            logged.paint_plan(),
            "the painted frame must not depend on the log"
        );
        assert_eq!(plain.text(), logged.text(), "the document must not change");
        assert_eq!(
            plain.state().caret().offset,
            logged.state().caret().offset,
            "the caret must not change"
        );
        assert_eq!(
            plain.is_dirty(),
            logged.is_dirty(),
            "the dirty flag must not change"
        );
    }

    let text = std::fs::read_to_string(&log_path).expect("read the log");
    assert_eq!(
        text.matches(LATENCY_HEADER).count(),
        1,
        "exactly one header:\n{text}"
    );
    assert!(text.contains(LATENCY_COLUMNS));
    let phase_names: Vec<&str> = Phase::ALL.iter().map(|phase| phase.name()).collect();
    let rows: Vec<Vec<&str>> = text
        .lines()
        .filter(|line| !line.starts_with('#') && *line != LATENCY_COLUMNS)
        .map(|line| line.split(',').collect())
        .collect();
    assert!(!rows.is_empty(), "the app recorded rows");
    let mut last_timestamp = 0;
    let mut last_duration = 0;
    for row in &rows {
        assert_eq!(row.len(), 4, "row is four fields: {row:?}");
        let timestamp: u64 = row[0].parse().expect("timestamp");
        assert!(timestamp >= last_timestamp, "timestamps never go back");
        last_timestamp = timestamp;
        assert!(
            phase_names.contains(&row[2]),
            "phase {:?} is in the documented vocabulary",
            row[2]
        );
        assert!(
            row[1]
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_'),
            "event {:?} is a static vocabulary word",
            row[1]
        );
        let duration: u64 = row[3].parse().expect("duration");
        // A value range, not just a parse: a timer stuck at zero (or one
        // overflowing) must fail.
        assert!(duration < 60_000_000, "duration is bounded: {duration}");
        last_duration = last_duration.max(duration);
    }
    assert!(
        last_duration > 0,
        "at least one section measured a non-zero duration:\n{text}"
    );
    assert!(last_timestamp > 0, "the timeline advanced:\n{text}");
    // These two phases occur only on WM_PAINT in the native host.
    for phase in Phase::ALL
        .into_iter()
        .filter(|p| !matches!(p, Phase::Raster | Phase::Present))
    {
        assert!(
            rows.iter().any(|row| row[2] == phase.name()),
            "phase {} has a row:\n{text}",
            phase.name()
        );
    }
    // The event vocabulary is static: the `event` column never carries a path,
    // a query or document text.
    assert!(
        !text.contains(&doc.display().to_string()),
        "no path may reach the log"
    );
    assert!(
        !text.contains(FIND_QUERY) && !text.contains(REPLACE_TEXT),
        "no find query or replacement may reach the log"
    );
    assert!(
        rows.iter().any(|row| row[1] == "key"),
        "key events are named"
    );
    assert!(
        rows.iter().any(|row| row[1] == "find_query_changed"),
        "find events are named"
    );
}

#[test]
fn a_detached_log_records_nothing() {
    let app = App::from_text(MockMetrics::monospace(), "text", 320.0, 120.0);
    assert!(app.latency_log().is_none());
    assert!(app.with_latency_log(None).latency_log().is_none());
}
