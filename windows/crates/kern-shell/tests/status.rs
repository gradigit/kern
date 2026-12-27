//! The status line: its content after every kind of state change, the
//! viewport shrink it causes, and the paint strip's geometry.

mod common;

use std::ops::Range;
use std::path::PathBuf;

use common::{app, app_with, scratch, type_text};
use kern_shell::{
    App, Config, Effect, Encoding, Event, LineEnding, MouseEvent, MouseKind, Palette, StatusInfo,
    ThemeChoice,
};
use kern_view::{Caret, Key, KeyEvent, MockMetrics, Modifiers, Selection, TextMetrics};

/// The status height of the default mock metrics: 20 px line + 4 px padding.
const STATUS: f32 = 24.0;

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent::new(key).with(Modifiers::CTRL)
}

/// The value of one labelled status item.
fn item(info: &StatusInfo, label: &str) -> Option<String> {
    info.items()
        .into_iter()
        .find_map(|(name, value)| (name == label).then_some(value))
}

#[test]
fn an_untitled_document_shows_its_defaults() {
    let app = app(400.0, 200.0);
    let info = app.status_info();
    assert_eq!(info.path, None);
    assert!(!info.dirty);
    assert_eq!((info.line, info.column), (1, 1));
    assert_eq!(info.selection_chars, 0);
    assert_eq!(info.encoding, Encoding::Utf8);
    assert_eq!(info.line_ending, LineEnding::Lf);
    assert_eq!(info.file_label(), "Untitled");
    assert_eq!(item(&info, "position").as_deref(), Some("Ln 1, Col 1"));
    assert_eq!(item(&info, "selection").as_deref(), Some("0 sel"));
    assert_eq!(item(&info, "encoding").as_deref(), Some("UTF-8"));
    assert_eq!(item(&info, "eol").as_deref(), Some("LF"));
}

#[test]
fn position_and_selection_follow_moves_and_edits() {
    let mut app = app_with("ab\nc中d\n", 400.0, 200.0);
    // Byte offset 7: after "中" (a is 0, b is 1, \n is 2, c is 3, 中 is 4..7).
    app.state_mut().set_caret(Caret::before(7));
    let info = app.status_info();
    assert_eq!(
        (info.line, info.column),
        (2, 3),
        "1-based line and char column"
    );

    app.state_mut()
        .set_selection(Selection::new(Caret::before(0), Caret::before(8)));
    let info = app.status_info();
    assert_eq!(info.selection_chars, 6, "ab\\nc中d is six chars");

    // An edit after the caret keeps the position correct.
    app.state_mut().set_caret(Caret::before(0));
    type_text(&mut app, "xy");
    let info = app.status_info();
    assert_eq!((info.line, info.column), (1, 3));
}

#[test]
fn path_and_dirty_follow_open_edit_and_save() {
    // A short path is shown exactly.
    let mut app = app_with("alpha\n", 400.0, 200.0);
    app.open_text(PathBuf::from("notes.md"), "alpha\n");
    assert_eq!(app.status_info().file_label(), "notes.md");

    // A long path is middle-elided: the file name survives, the head is
    // kept, and the budget is never exceeded.
    let dir = common::scratch_dir(&"long".repeat(kern_shell::STATUS_PATH_BUDGET / 4 + 1));
    let path = dir.join("status-doc.md");
    std::fs::write(&path, "alpha\n").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 400.0, 200.0).expect("open");
    let info = app.status_info();
    assert_eq!(info.path.as_deref(), Some(path.as_path()));
    assert!(!info.dirty);
    let label = info.file_label();
    assert!(label.ends_with("status-doc.md"), "{label:?}");
    let (prefix, _) = label.split_once('…').expect("long path elided");
    assert!(
        !prefix.is_empty() && path.to_string_lossy().starts_with(prefix),
        "{label:?}"
    );
    assert!(label.contains('…'), "{label:?}");
    assert!(
        label.chars().count() <= kern_shell::STATUS_PATH_BUDGET,
        "{label:?}"
    );

    type_text(&mut app, "x");
    let info = app.status_info();
    assert!(info.dirty);
    assert!(info.file_label().starts_with('*'), "{}", info.file_label());

    app.handle(Event::Key(ctrl(Key::Char('s'))));
    app.handle(Event::Saved);
    assert!(!app.status_info().dirty);
    assert!(!app.status_info().file_label().starts_with('*'));
}

#[test]
fn encoding_and_line_ending_describe_the_file() {
    let path = scratch("status-crlf.md");
    std::fs::write(&path, b"a\r\nb\r\n").expect("write fixture");
    let app = App::open(MockMetrics::monospace(), &path, 400.0, 200.0).expect("open");
    let info = app.status_info();
    assert_eq!(info.line_ending, LineEnding::CrLf);
    assert_eq!(info.encoding, Encoding::Utf8);

    // UTF-16 LE with a BOM decodes to the same buffer but remembers its form.
    let path = scratch("status-utf16.md");
    std::fs::write(&path, [0xFF, 0xFE, b'a', 0, b'\r', 0, b'\n', 0]).expect("write fixture");
    let app = App::open(MockMetrics::monospace(), &path, 400.0, 200.0).expect("open");
    let info = app.status_info();
    assert_eq!(info.encoding, Encoding::Utf16Le);
    assert_eq!(info.line_ending, LineEnding::CrLf);
    assert_eq!(item(&info, "encoding").as_deref(), Some("UTF-16 LE"));
    assert_eq!(item(&info, "eol").as_deref(), Some("CRLF"));
}

#[test]
fn a_theme_change_reprojects_the_status_with_the_new_palette() {
    let mut app = app_with("one\ntwo\n", 400.0, 200.0);
    assert_eq!(app.paint_plan().palette, Palette::LIGHT);
    let info_before = app.status_info();

    let effects = app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Dark,
        ..Config::default()
    }));
    assert!(effects.contains(&Effect::Repaint));
    let plan = app.paint_plan();
    assert_eq!(plan.palette, Palette::DARK);
    let status = plan.status.expect("status line");
    assert_eq!(
        status.items,
        info_before.items(),
        "the content is unchanged"
    );
    // The strip is drawn from the plan's palette, so every item resolves in
    // the new theme.
    assert_eq!(plan.palette.text, Palette::DARK.text);
    assert_eq!(plan.palette.find_bar, Palette::DARK.find_bar);
}

#[test]
fn the_status_strip_is_the_bottom_row_and_shrinks_the_viewport() {
    let mut app = app_with("one\ntwo\n", 400.0, 200.0);
    // Pinned independently of the app: one mock line plus the 4 px padding.
    assert_eq!(app.state().metrics().line_height(), 20.0);
    assert_eq!(app.status_height(), STATUS);
    assert_eq!(app.state().viewport_height(), 200.0 - STATUS);

    let plan = app.paint_plan();
    let status = plan.status.expect("status line");
    assert_eq!(status.rect.x, 0.0);
    assert_eq!(status.rect.width, 400.0);
    assert_eq!(status.rect.height, STATUS);
    assert_eq!(status.rect.y, 200.0 - STATUS);
    assert_eq!(status.rect.y + status.rect.height, 200.0, "the bottom row");

    // The find strip stacks directly above it and both shrink the editor.
    app.handle(Event::FindOpen);
    let strip_height = app.find_strip_height();
    assert_eq!(app.state().viewport_height(), 200.0 - STATUS - strip_height);
    let plan = app.paint_plan();
    let strip = plan.find.expect("find strip");
    let status = plan.status.expect("status line");
    assert_eq!(strip.y, plan.height);
    assert_eq!(strip.y + strip.height, status.rect.y, "no gap, no overlap");

    // A resize re-derives everything from the new client height.
    app.handle(Event::Resize {
        width: 400.0,
        height: 300.0,
    });
    assert_eq!(app.state().viewport_height(), 300.0 - STATUS - strip_height);

    // Closing the find bar gives its height back to the editor, not the
    // status line.
    app.handle(Event::FindClose);
    assert_eq!(app.state().viewport_height(), 300.0 - STATUS);
}

#[test]
fn a_tiny_client_never_overlaps_the_find_strip_and_the_status_row() {
    // 20 px client: the status row takes it all, the find strip is clamped
    // to nothing instead of painting over it.
    let mut app = app_with("one\ntwo\n", 400.0, 20.0);
    app.handle(Event::FindOpen);
    let plan = app.paint_plan();
    assert_eq!(plan.height, 0.0);
    let find = plan.find.expect("the strip is still planned");
    let status = plan.status.expect("status line");
    assert!(find.y + find.height <= status.rect.y, "{find:?} {status:?}");
    assert_eq!(status.rect.y + status.rect.height, 20.0);
    assert_eq!(find.height, 0.0, "no room above the status row");

    // A client with room for both stacks them exactly.
    let mut app = app_with("one\ntwo\n", 400.0, 100.0);
    app.handle(Event::FindOpen);
    let plan = app.paint_plan();
    let find = plan.find.expect("find strip");
    let status = plan.status.expect("status line");
    assert_eq!(find.y + find.height, status.rect.y);
    assert_eq!(find.height, app.find_strip_height());
}

#[test]
fn a_zero_height_client_still_plans_a_zero_height_status() {
    let app = app_with("some text", 400.0, 0.0);
    let plan = app.paint_plan();
    assert!(plan.lines.is_empty());
    let status = plan.status.expect("status line is always planned");
    assert_eq!(status.rect.height, 0.0);
}

#[test]
fn the_status_items_track_the_caret_across_a_line_boundary() {
    let mut app = app_with("ab\ncd", 400.0, 200.0);
    for (offset, expected) in [(0, "Ln 1, Col 1"), (2, "Ln 1, Col 3"), (3, "Ln 2, Col 1")] {
        app.state_mut().set_caret(Caret::before(offset));
        assert_eq!(
            item(&app.status_info(), "position").as_deref(),
            Some(expected),
            "offset {offset}"
        );
    }
}

/// Append `text` to the document and record the link it is, if it is one.
///
/// The document for the link phase is built from these known pieces, so the
/// expected links come from construction, not from parsing the result.
fn segment(
    document: &mut String,
    links: &mut Vec<(Range<usize>, String)>,
    text: &str,
    destination: Option<&str>,
) {
    let start = document.len();
    document.push_str(text);
    if let Some(destination) = destination {
        links.push((start..document.len(), destination.to_string()));
    }
}

/// The expected link at `offset`: the smallest recorded span containing it.
fn expected_link(links: &[(Range<usize>, String)], offset: usize) -> Option<String> {
    links
        .iter()
        .filter(|(range, _)| range.start <= offset && offset < range.end)
        .min_by_key(|(range, _)| range.end - range.start)
        .map(|(_, destination)| destination.clone())
}

#[test]
fn seeded_edits_moves_and_clicks_keep_link_and_status_invariants() {
    use kern_core::rng::SplitMix64;

    let mut rng = SplitMix64::new(0x5EED_0029);

    // -- phase 1: a document with links known by construction --------------
    let mut document = String::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    for (text, destination) in [
        ("plain words ", None),
        ("[a](https://a.example)", Some("https://a.example")),
        (" ", None),
        ("[b][ref]", Some("https://ref.example")),
        ("\n\n", None),
        ("[ref]: https://ref.example\n\n", None),
        ("<https://auto.example>", Some("https://auto.example")),
        (" ", None),
        ("**bold** ", None),
        ("é中🙂 ", None),
        ("[c](http://c.example)", Some("http://c.example")),
    ] {
        segment(&mut document, &mut links, text, destination);
    }
    let mut app = app_with(&document, 320.0, 200.0);
    let mut opened = 0usize;
    for step in 0..80 {
        let text = app.text();
        let chars = text.chars().count();
        let random_offset = |rng: &mut SplitMix64| {
            text.char_indices()
                .map(|(byte, _)| byte)
                .chain(std::iter::once(text.len()))
                .nth(rng.below(chars + 1))
                .unwrap_or(0)
        };
        let probe = random_offset(&mut rng);
        let expected = expected_link(&links, probe);
        let modifiers = if rng.below(2) == 0 {
            Modifiers::CTRL
        } else {
            Modifiers::NONE
        };
        let effects = app.handle(Event::LinkClick {
            offset: probe,
            modifiers,
        });
        let open = effects.iter().find_map(|effect| match effect {
            Effect::OpenUrl(url) => Some(url.clone()),
            _ => None,
        });
        if modifiers == Modifiers::CTRL {
            assert_eq!(open, expected, "step {step}, probe {probe}");
            if open.is_some() {
                opened += 1;
            }
        } else {
            assert_eq!(open, None, "a plain click opens nothing: step {step}");
        }
        // A random motion keeps the caret moving between clicks.
        let key = [
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::Home,
            Key::End,
        ][rng.below(6)];
        app.handle(Event::Key(KeyEvent::new(key)));
        let info = app.status_info();
        let caret = app.state().caret().offset;
        let prefix = &text[..caret];
        assert_eq!(
            (info.line, info.column),
            (
                prefix.matches('\n').count() + 1,
                prefix.rsplit('\n').next().unwrap().chars().count() + 1
            ),
            "step {step}"
        );
        let range = app.state().selection().range();
        assert_eq!(info.selection_chars, text[range].chars().count());
    }
    assert!(
        opened > 0,
        "the seeded run never opened a link: the positive path is untested"
    );

    // -- phase 2: random edits and clicks, invariants after each -----------
    let initial = app.text();
    const FRAGMENTS: &[&str] = &[
        "plain ",
        "[a](https://a.example) ",
        "[b][ref] ",
        "[ref]: https://ref.example\n",
        "<https://auto.example> ",
        "![img](pic.png) ",
        "**bold** ",
        "é中🙂 ",
        "\n",
        "word ",
    ];
    for step in 0..120 {
        match rng.below(12) {
            0..=3 => {
                let fragment = FRAGMENTS[rng.below(FRAGMENTS.len())];
                app.handle(Event::Text(fragment.to_string()));
            }
            4 => {
                app.handle(Event::Key(KeyEvent::new(Key::Backspace)));
            }
            5..=6 => {
                let key = [
                    Key::Left,
                    Key::Right,
                    Key::Up,
                    Key::Down,
                    Key::Home,
                    Key::End,
                ][rng.below(6)];
                app.handle(Event::Key(KeyEvent::new(key)));
            }
            7..=8 => {
                let text = app.text();
                let chars = text.chars().count();
                let offset = text
                    .char_indices()
                    .map(|(byte, _)| byte)
                    .chain(std::iter::once(text.len()))
                    .nth(rng.below(chars + 1))
                    .unwrap_or(0);
                let modifiers = if rng.below(2) == 0 {
                    Modifiers::CTRL
                } else {
                    Modifiers::NONE
                };
                let effects = app.handle(Event::LinkClick { offset, modifiers });
                // A click never panics and never opens without an allowed URL.
                for effect in &effects {
                    if let Effect::OpenUrl(url) = effect {
                        assert!(
                            kern_shell::link_scheme_allowed(url),
                            "step {step}: opened a disallowed URL {url:?}"
                        );
                    }
                }
            }
            9 => {
                app.handle(Event::Resize {
                    width: 200.0 + rng.below(300) as f32,
                    height: 80.0 + rng.below(200) as f32,
                });
            }
            _ => {
                app.handle(Event::Mouse(MouseEvent {
                    kind: MouseKind::Down,
                    x: rng.below(300) as f32,
                    y: rng.below(150) as f32,
                    modifiers: Modifiers::NONE,
                }));
            }
        }

        let text = app.text();
        let info = app.status_info();
        let caret = app.state().caret().offset;
        assert!(caret <= text.len() && text.is_char_boundary(caret));

        // Independent position oracle: count lines and chars before the caret.
        let prefix = &text[..caret];
        let line = prefix.matches('\n').count() + 1;
        let column = prefix.rsplit('\n').next().unwrap().chars().count() + 1;
        assert_eq!((info.line, info.column), (line, column), "step {step}");

        // Selection size oracle.
        let range = app.state().selection().range();
        assert_eq!(
            info.selection_chars,
            text[range].chars().count(),
            "step {step}"
        );

        // Status fields: the document is untitled and the buffer is LF/UTF-8,
        // and the dirty flag is the save-point difference (nothing saved here).
        assert_eq!(info.dirty, text != initial, "step {step}");
        assert_eq!(info.encoding, Encoding::Utf8, "step {step}");
        assert_eq!(info.line_ending, LineEnding::Lf, "step {step}");
        assert_eq!(
            info.file_label(),
            if info.dirty { "*Untitled" } else { "Untitled" },
            "step {step}"
        );

        // Viewport and plan invariants: the strips tile the bottom without
        // overlap and the viewport is everything above them.
        let plan = app.paint_plan();
        let status = plan.status.expect("status line");
        assert_eq!(
            status.rect.y + status.rect.height,
            app.client_height(),
            "step {step}: status is bottom-anchored"
        );
        match &plan.find {
            Some(find) => {
                assert_eq!(find.y, plan.height, "step {step}");
                assert_eq!(find.y + find.height, status.rect.y, "step {step}");
                assert_eq!(app.state().viewport_height(), find.y, "step {step}");
            }
            None => {
                assert_eq!(app.state().viewport_height(), status.rect.y, "step {step}");
            }
        }
        assert!(status
            .items
            .iter()
            .any(|(label, value)| label == "position" && value == &info.position_label()));
        assert!(app.state().invariant_violations().is_empty(), "step {step}");
    }
}
