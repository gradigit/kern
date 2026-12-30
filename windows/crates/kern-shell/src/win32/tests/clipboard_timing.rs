//! Reproducible timings of the desktop clipboard path. The adapter in
//! clipboard.rs uses movable global blocks and a private clipboard in tests.
use super::clipboard::{put, read, Content};
use crate::{AccessibleAction, App, Effect, Event, TabbedMetrics};
use kern_view::MockMetrics;
use std::{path::Path, ptr, time::Instant};

fn measure<T>(run: impl FnOnce() -> T) -> (T, f64) {
    let start = Instant::now();
    let value = run();
    (value, start.elapsed().as_secs_f64() * 1000.)
}

#[test]
#[ignore = "release timing on a large fixture, uses isolated clipboard storage"]
fn large_clipboard_timing() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test-fixtures/native-editor-benchmark.md");
    let fixture = std::fs::read_to_string(path).unwrap();
    let source = [fixture.as_str(); 10].join("\n");
    let open = |s: &str| {
        App::from_text(
            TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
            s,
            650.,
            300.,
        )
        .with_desktop()
    };
    let mut app = open(&source);
    let window = ptr::null_mut();
    println!("round,bytes,export_ms,write_ms,markdown_ms,plain_ms,paste_ms,partial_ms,html_bytes");
    for round in 0..=5 {
        app.handle(Event::Accessible(AccessibleAction::Select(0..source.len())));
        let (effects, export) = measure(|| app.handle(Event::Copy));
        let [Effect::SetMarkdownClipboard(text)] = &effects[..] else {
            panic!("expected a whole-document copy");
        };
        let (_, write) = measure(|| assert!(put(window, text, Content::Markdown)));
        let (copy, markdown) = measure(|| read(window, false).unwrap());
        assert_eq!(copy.as_str(), text);
        drop(copy);
        let (plain, plain_read) = measure(|| read(window, true).unwrap());
        assert_eq!(plain, text.replace('\n', "\r\n"));
        let mut dest = open("");
        let (_, paste) = measure(|| dest.handle(Event::Clipboard(Some(plain))));
        assert_eq!(dest.text(), *text);
        drop(dest);
        app.handle(Event::Accessible(AccessibleAction::Select(
            0..fixture.len(),
        )));
        let (partial, rich) = measure(|| app.handle(Event::Copy));
        let [Effect::SetRichClipboard {
            html,
            markdown: private,
            ..
        }] = &partial[..]
        else {
            panic!("expected a formatted selection");
        };
        assert_eq!(private, &fixture);
        println!(
            "{round},{},{export:.3},{write:.3},{markdown:.3},{plain_read:.3},{paste:.3},{rich:.3},{}",
            text.len(),
            html.len()
        );
    }
}
