//! The outline overlay: heading extraction through the app, the shared list
//! overlay (open, filter, move, accept, cancel), indented paint rows, modal
//! stacking with quick open, the find strip and the settings sheet, and a
//! seeded randomized document/edit/event driver.
//!
//! No files are touched: the outline is a pure read of the document, so every
//! test runs on an in-memory app.

mod common;

use common::app_with;
use kern_core::rng::SplitMix64;
use kern_core::{BlockIndex, BlockKind};
use kern_shell::{
    outline_items, outline_rows, App, Config, Effect, Event, OutlineItem, EMPTY_HEADING,
};
use kern_view::{Caret, Command, Key, KeyEvent, MockMetrics, Modifiers, TextMetrics};

use common::scratch_dir;

/// One key press with no modifier.
fn press(app: &mut App<MockMetrics>, key: Key) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key)))
}

/// One key press with modifiers.
fn press_with(app: &mut App<MockMetrics>, key: Key, modifiers: Modifiers) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key).with(modifiers)))
}

/// Ctrl+Shift+O, the outline shortcut.
fn ctrl_shift_o(app: &mut App<MockMetrics>) -> Vec<Effect> {
    press_with(app, Key::Char('o'), Modifiers::CTRL_SHIFT)
}

/// The outline's filtered labels, asserted open.
fn labels(app: &App<MockMetrics>) -> Vec<String> {
    let overlay = app.outline().expect("the outline is open");
    overlay
        .filtered()
        .iter()
        .map(|index| overlay.items()[*index].label.clone())
        .collect()
}

// -- open, close, routing -------------------------------------------------

#[test]
fn ctrl_shift_o_opens_and_escape_closes_without_touching_the_document() {
    let mut app = app_with("# One\n\n## Two\n", 400.0, 240.0);
    app.state_mut().set_caret(Caret::before(3));
    let caret = app.state().caret();
    let document = app.text();

    let effects = ctrl_shift_o(&mut app);
    let overlay = app.outline().expect("Ctrl+Shift+O opens the outline");
    assert_eq!(overlay.query(), "");
    assert_eq!(overlay.items().len(), 2);
    assert!(app.quick_open().is_none(), "one overlay page at a time");
    assert!(effects.contains(&Effect::Repaint));

    let effects = press(&mut app, Key::Escape);
    assert!(app.outline().is_none());
    assert!(effects.contains(&Effect::Repaint));

    // Ctrl+Shift+O toggles what it opened.
    ctrl_shift_o(&mut app);
    assert!(app.outline().is_some());
    ctrl_shift_o(&mut app);
    assert!(app.outline().is_none());

    // The dedicated events drive the same state machine.
    app.handle(Event::OutlineRequested);
    assert!(app.outline().is_some());
    app.handle(Event::OverlayCancel);
    assert!(app.outline().is_none());

    assert_eq!(app.text(), document);
    assert_eq!(app.state().caret(), caret);
}

#[test]
fn the_shortcut_table_keeps_ctrl_o_and_adds_ctrl_shift_o() {
    assert_eq!(
        kern_shell::shell_shortcut(KeyEvent::new(Key::Char('o')).with(Modifiers::CTRL)),
        Some(kern_shell::ShellAction::Open)
    );
    assert_eq!(
        kern_shell::shell_shortcut(KeyEvent::new(Key::Char('o')).with(Modifiers::CTRL_SHIFT)),
        Some(kern_shell::ShellAction::Outline)
    );
    // Alt is never a shell chord.
    assert_eq!(
        kern_shell::shell_shortcut(KeyEvent::new(Key::Char('o')).with(Modifiers {
            ctrl: true,
            shift: true,
            alt: true,
        })),
        None
    );
}

#[test]
fn opening_a_document_closes_the_outline() {
    let mut app = app_with("# Old\n", 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    assert!(app.outline().is_some());
    app.open_text(std::path::PathBuf::from("new.md"), "# New\n");
    assert!(app.outline().is_none());
    // The next open lists the new document's headings.
    app.handle(Event::OutlineRequested);
    assert_eq!(labels(&app), ["New"]);
}

// -- extraction through the app ------------------------------------------

#[test]
fn atx_setext_and_container_headings_are_listed_in_document_order() {
    let document = concat!(
        "# Alpha\n",
        "## Beta\n",
        "### Gamma\n",
        "#### Delta\n",
        "##### Epsilon\n",
        "###### Zeta\n",
        "Setext One\n",
        "==========\n",
        "Setext Two\n",
        "----------\n",
        "\n",
        "> ## Quoted\n",
        "\n",
        "- ### Listed\n",
    );
    let app = app_with(document, 400.0, 240.0);
    let items = outline_items(app.state().index());
    let levels: Vec<u8> = items.iter().map(|item| item.level).collect();
    assert_eq!(levels, [1, 2, 3, 4, 5, 6, 1, 2, 2, 3]);
    let texts: Vec<&str> = items.iter().map(|item| item.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Alpha",
            "Beta",
            "Gamma",
            "Delta",
            "Epsilon",
            "Zeta",
            "Setext One",
            "Setext Two",
            "Quoted",
            "Listed"
        ]
    );
    // Source offsets are the content starts of the heading blocks, in order.
    for item in &items {
        assert!(document.is_char_boundary(item.source));
    }
    assert_eq!(items[0].source, document.find("Alpha").unwrap());
    assert_eq!(items[6].source, document.find("Setext One").unwrap());
    assert_eq!(items[8].source, document.find("Quoted").unwrap());
    assert_eq!(items[9].source, document.find("Listed").unwrap());
    let sources: Vec<usize> = items.iter().map(|item| item.source).collect();
    assert!(sources.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn an_empty_document_and_a_headingless_one_open_with_no_rows() {
    for document in ["", "plain text\n\nmore\n"] {
        let mut app = app_with(document, 400.0, 240.0);
        app.handle(Event::OutlineRequested);
        let overlay = app.outline().expect("still opens");
        assert!(overlay.items().is_empty(), "{document:?}");
        assert!(overlay.is_empty(), "{document:?}");
        let paint = app.paint_plan().overlay.expect("painted");
        assert_eq!(paint.empty_message.as_deref(), Some("No headings"));
    }
}

#[test]
fn an_empty_heading_is_a_selectable_row() {
    let mut app = app_with("#\n", 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    assert_eq!(labels(&app), [EMPTY_HEADING]);
    press(&mut app, Key::Enter);
    assert!(
        app.outline().is_none(),
        "accept closes even for a placeholder"
    );
    // The empty heading's fallback is after its hash run, before the break.
    assert_eq!(app.state().caret().offset, 1);
}

// -- filtering ------------------------------------------------------------

#[test]
fn filtering_is_the_shared_subsequence_policy_over_heading_text() {
    let document = "# Introduction\n\n## Install\n\n## Configuration\n\n## Installed plugins\n";
    let mut app = app_with(document, 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    assert_eq!(labels(&app).len(), 4);

    for ch in "inst".chars() {
        press(&mut app, Key::Char(ch));
    }
    // Introduction has no `s`; Configuration no `s` after `in` either. The two
    // Install headings match, the shorter label first.
    assert_eq!(labels(&app), ["  Install", "  Installed plugins"]);
    assert_eq!(
        app.outline().unwrap().selected_item().unwrap().label,
        "  Install"
    );

    // Case-insensitive, and Backspace edits the query.
    app.handle(Event::OverlayQueryChanged("INSTALLED".into()));
    assert_eq!(labels(&app), ["  Installed plugins"]);
    press(&mut app, Key::Backspace);
    assert_eq!(app.outline().unwrap().query(), "INSTALLE");

    // No match: no rows, the outline stays open, the message names it.
    app.handle(Event::OverlayQueryChanged("zzz".into()));
    let paint = app.paint_plan().overlay.expect("painted");
    assert!(paint.rows.is_empty());
    assert_eq!(paint.empty_message.as_deref(), Some("No matching headings"));
    press(&mut app, Key::Enter);
    assert!(app.outline().is_some(), "Enter on an empty list stays open");
}

#[test]
fn the_query_is_one_line_from_every_path() {
    let mut app = app_with("# One\n", 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    app.handle(Event::OverlayQueryChanged("a\nb\tc".into()));
    assert_eq!(app.outline().unwrap().query(), "abc");
    app.handle(Event::Text("d\ne".into()));
    assert_eq!(app.outline().unwrap().query(), "abcde");
}

// -- accept: jump ---------------------------------------------------------

#[test]
fn accept_jumps_the_caret_to_the_heading_and_scrolls_it_into_view() {
    let mut document = String::new();
    for line in 0..100 {
        document.push_str(&format!("line {line}\n"));
    }
    document.push_str("## Target heading\n");
    document.push_str("tail\n");
    let source = document.find("Target heading").unwrap();
    let target_line = document[..source].matches('\n').count();

    let mut app = app_with(&document, 400.0, 120.0);
    assert_eq!(app.state().scroll(), 0.0, "starts at the top");
    app.handle(Event::OutlineRequested);
    let effects = press(&mut app, Key::Enter);

    assert!(app.outline().is_none(), "accept closes the outline");
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(app.state().caret().offset, source);
    // The viewport followed the caret: the heading line is visible and the
    // document scrolled to it.
    assert!(app.state().scroll() > 0.0);
    let viewport = app.state().viewport();
    assert!(viewport.lines.contains(&target_line), "{viewport:?}");
    let caret = app.state().caret_rect().expect("caret is laid out");
    assert!(caret.y >= viewport.top - 0.01);
    assert!(caret.bottom() <= viewport.top + viewport.height + 0.01);

    // The document itself did not change.
    assert_eq!(app.text(), document);
}

#[test]
fn accept_of_an_already_visible_heading_does_not_scroll() {
    let document = "# One\n\n## Two\n\n### Three\n";
    let source = document.find("Two").unwrap();
    let mut app = app_with(document, 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    press(&mut app, Key::Down);
    press(&mut app, Key::Enter);
    assert_eq!(app.state().caret().offset, source);
    assert_eq!(app.state().scroll(), 0.0);
}

#[test]
fn accept_of_a_container_heading_lands_inside_the_heading_text() {
    // F-TR-001: the jump is the first visible content, not the block start,
    // so the next keystroke edits the heading instead of displacing markers.
    for (document, content, after_typing) in [
        ("# Top\n", "Top", "# xTop\n"),
        ("> ## Quoted\n", "Quoted", "> ## xQuoted\n"),
        ("- #### Listed\n", "Listed", "- #### xListed\n"),
        ("> - ### Deep\n", "Deep", "> - ### xDeep\n"),
    ] {
        let source = document.find(content).unwrap();
        let mut app = app_with(document, 400.0, 240.0);
        app.handle(Event::OutlineRequested);
        press(&mut app, Key::Enter);
        assert_eq!(app.state().caret().offset, source, "{document:?}");
        app.handle(Event::Text("x".into()));
        assert_eq!(app.text(), after_typing, "{document:?}");
    }
}

#[test]
fn accept_jumps_up_from_below_the_viewport() {
    let mut document = String::from("# First\n\n");
    for line in 0..100 {
        document.push_str(&format!("line {line}\n"));
    }
    document.push_str("## Last\n");
    let first = document.find("First").unwrap();
    let last = document.find("Last").unwrap();
    let mut app = app_with(&document, 400.0, 120.0);

    // Jump down first, so the upward branch of the caret follow runs after.
    app.handle(Event::OutlineRequested);
    press(&mut app, Key::End);
    press(&mut app, Key::Enter);
    assert_eq!(app.state().caret().offset, last);
    assert!(app.state().scroll() > 0.0);

    app.handle(Event::OutlineRequested);
    press(&mut app, Key::Home);
    press(&mut app, Key::Enter);
    assert_eq!(app.state().caret().offset, first);
    assert_eq!(app.state().scroll(), 0.0);
    let viewport = app.state().viewport();
    let caret = app.state().caret_rect().expect("caret is laid out");
    assert!(caret.y >= viewport.top - 0.01);
    assert!(caret.bottom() <= viewport.top + viewport.height + 0.01);
}

#[test]
fn multibyte_prefix_offsets_are_byte_offsets() {
    let document = "é🎉\n# Heading\n";
    let app = app_with(document, 400.0, 240.0);
    let items = outline_items(app.state().index());
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].source, document.find("Heading").unwrap());
    assert_eq!(items[0].source, "é🎉\n# ".len());
}

#[test]
fn crlf_documents_extract_and_jump_to_the_content() {
    let document = "# One\r\n\r\n## Two\r\n";
    let mut app = app_with(document, 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    assert_eq!(labels(&app), ["One", "  Two"]);
    press(&mut app, Key::Down);
    press(&mut app, Key::Enter);
    assert_eq!(app.state().caret().offset, document.find("Two").unwrap());
}

#[test]
fn reopening_after_a_filter_starts_at_the_first_row() {
    let mut app = app_with("# Alpha\n\n## Beta\n\n### Gamma\n", 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    for ch in "gamma".chars() {
        press(&mut app, Key::Char(ch));
    }
    assert_eq!(labels(&app), ["    Gamma"]);
    press(&mut app, Key::Escape);
    app.handle(Event::OutlineRequested);
    assert_eq!(app.outline().unwrap().query(), "");
    assert_eq!(app.outline().unwrap().selected(), Some(0));
    assert_eq!(labels(&app), ["Alpha", "  Beta", "    Gamma"]);
}

#[test]
fn clear_recent_files_leaves_the_outline_page_alone() {
    let config = Config {
        recent_files: vec!["/nonexistent/recent.md".to_string()],
        ..Config::default()
    };
    let mut app = app_with("# One\n\n## Two\n", 400.0, 240.0).with_config(config);
    app.handle(Event::OutlineRequested);
    for ch in "two".chars() {
        press(&mut app, Key::Char(ch));
    }
    let before = labels(&app);
    app.handle(Event::ClearRecentFiles);
    assert!(app.outline().is_some());
    assert_eq!(app.outline().unwrap().query(), "two");
    assert_eq!(labels(&app), before);
    assert!(app.config().recent_files.is_empty());
}

#[test]
fn the_host_open_event_closes_the_outline() {
    let dir = scratch_dir("open-path");
    let path = dir.join("other.md");
    std::fs::write(&path, "# Other\n").expect("write fixture");
    let mut app = app_with("# One\n", 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    app.handle(Event::OpenPath(Some(path)));
    assert!(app.outline().is_none());
    assert_eq!(app.text(), "# Other\n");
}

#[test]
fn a_nbsp_query_matches_its_heading() {
    // F-AR-002: NBSP is content, so the pasted heading text still filters.
    let mut app = app_with("# a\u{a0}b\n\n## other\n", 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    for ch in "a\u{a0}b".chars() {
        press(&mut app, Key::Char(ch));
    }
    assert_eq!(labels(&app), ["a\u{a0}b"]);
}

// -- paint ----------------------------------------------------------------

#[test]
fn paint_rows_indent_by_level_flag_the_selection_and_elide_long_headings() {
    let document = format!("# {}\n\n## Two\n\n### Three\n", "x".repeat(200));
    let mut app = app_with(&document, 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    let plan = app.paint_plan();
    let overlay = plan
        .overlay
        .expect("the outline paints through the overlay");
    assert_eq!(overlay.total_count, 3);
    assert_eq!(overlay.filtered_count, 3);
    assert_eq!(overlay.rows.len(), 3);

    // Indentation lives in the label: two spaces per level below 1.
    assert!(overlay.rows[0].label.starts_with('x'));
    assert!(overlay.rows[1].label.starts_with("  Two"));
    assert!(overlay.rows[2].label.starts_with("    Three"));

    // The long heading is elided to the panel content width.
    assert!(overlay.rows[0].label.ends_with('…'));
    let metrics = app.state().metrics();
    let content = (overlay.rect.width - 16.0).max(0.0);
    assert!(metrics.run_advance(&overlay.rows[0].label) <= content + 0.01);

    // Exactly the selected row is distinguished, and the selection follows
    // the keys.
    assert_eq!(overlay.rows.iter().filter(|row| row.selected).count(), 1);
    assert!(overlay.rows[0].selected);
    press(&mut app, Key::Down);
    let overlay = app.paint_plan().overlay.expect("painted");
    assert!(overlay.rows[1].selected);
    assert!(!overlay.rows[0].selected);
    assert_eq!(overlay.count, "3/3");
    assert_eq!(overlay.footer, "Up/Down | Enter jump | Esc close");

    // Rows stack top to bottom inside the panel, like quick open's.
    let mut last_y = overlay.query_y;
    for row in &overlay.rows {
        assert!(row.y > last_y);
        assert!(row.y + row.height <= overlay.rect.y + overlay.rect.height + 0.01);
        last_y = row.y;
    }
    assert!(overlay.footer_y > last_y);
}

#[test]
fn the_selected_row_scrolls_into_the_window() {
    let mut document = String::new();
    for level in 1..=2 {
        for row in 0..15 {
            document.push_str(&format!("{} Heading {level}-{row}\n\n", "#".repeat(level)));
        }
    }
    let mut app = app_with(&document, 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    let capacity = app.paint_plan().overlay.unwrap().rows.len();
    assert!(capacity < 30, "the list is windowed: {capacity}");
    for _ in 0..capacity + 3 {
        press(&mut app, Key::Down);
    }
    let overlay = app.paint_plan().overlay.unwrap();
    assert!(overlay.rows.iter().any(|row| row.selected));
    assert_ne!(overlay.rows[0].label, "Heading 1-0", "the window scrolled");
}

#[test]
fn narrow_windows_keep_some_heading_text_visible() {
    // F-AR-003: the indentation yields to the heading text, capped at a third
    // of the label budget, instead of eliding to spaces plus `…`.
    let mut app = app_with("# One\n\n###### Six\n", 100.0, 240.0);
    app.handle(Event::OutlineRequested);
    let overlay = app.paint_plan().overlay.expect("painted");
    let row = overlay.rows.last().expect("the level-6 row");
    let text = row.label.trim_start_matches(' ');
    assert!(!text.is_empty() && text != "…", "label {:?}", row.label);
    assert!(text.starts_with('S'), "label {:?}", row.label);
    let indent = row.label.len() - row.label.trim_start_matches(' ').len();
    assert!(indent < 10, "the level-6 indent is capped: {:?}", row.label);

    // At a comfortable width the full indentation is kept.
    let mut app = app_with("# One\n\n###### Six\n", 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    let overlay = app.paint_plan().overlay.expect("painted");
    assert!(overlay.rows[1].label.starts_with("          Six"));
}

// -- modal stacking -------------------------------------------------------

#[test]
fn stacking_settles_sheet_over_the_list_overlay_over_find() {
    let mut app = app_with("# One\n\n## Two\n", 400.0, 240.0);

    // The find strip opens first.
    press_with(&mut app, Key::Char('f'), Modifiers::CTRL);
    assert!(app.find().is_some());
    assert!(app.find_focused());

    // The outline takes focus from it but leaves it open.
    ctrl_shift_o(&mut app);
    assert!(app.find().is_some());
    assert!(!app.find_focused());
    assert!(app.outline().is_some());

    // Quick open replaces the outline: one overlay slot, one page.
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    assert!(app.outline().is_none());
    assert!(app.quick_open().is_some());
    // Ctrl+Shift+O switches back.
    ctrl_shift_o(&mut app);
    assert!(app.outline().is_some());
    assert!(app.quick_open().is_none());

    // The sheet opens above the overlay and takes the keyboard.
    press_with(&mut app, Key::Char(','), Modifiers::CTRL);
    assert!(app.settings_open());
    assert!(app.outline().is_some());
    let plan = app.paint_plan();
    assert!(plan.overlay.is_some() && plan.sheet.is_some() && plan.find.is_some());

    // Ctrl+P and Ctrl+Shift+O under the sheet are swallowed: the outline is
    // unchanged, and so are the dedicated overlay events.
    let query = app.outline().unwrap().query().to_string();
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    ctrl_shift_o(&mut app);
    assert!(app.settings_open());
    assert!(app.outline().is_some());
    assert_eq!(app.outline().unwrap().query(), query);
    app.handle(Event::OverlayCancel);
    assert!(app.outline().is_some());

    // Escape closes the sheet only; the outline resumes.
    press(&mut app, Key::Escape);
    assert!(!app.settings_open());
    assert!(app.outline().is_some());
    press(&mut app, Key::Char('T'));
    assert_eq!(app.outline().unwrap().query(), "T");

    // Escape closes the outline; the find bar is still open, unfocused.
    press(&mut app, Key::Escape);
    assert!(app.outline().is_none());
    assert!(app.find().is_some());
    assert!(!app.find_focused());
}

// -- seeded randomized invariants -----------------------------------------

/// One heading the generator planted, with what the outline must report.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Expected {
    level: u8,
    text: String,
    source: usize,
}

/// A random Markdown document and the headings planted in it.
///
/// Every fragment ends with a blank line, so a setext pair never swallows the
/// previous paragraph and a list heading never continues an earlier list.
fn random_outline_document(rng: &mut SplitMix64) -> (String, Vec<Expected>) {
    let mut document = String::new();
    let mut expected = Vec::new();
    let mut counter = 0usize;
    for _ in 0..(3 + rng.below(8)) {
        let source = document.len();
        let level = 1 + rng.below(6) as u8;
        match rng.below(12) {
            0..=3 => {
                counter += 1;
                document.push_str(&format!(
                    "{} Heading {counter}\n\n",
                    "#".repeat(level as usize)
                ));
                expected.push(Expected {
                    level,
                    text: format!("Heading {counter}"),
                    // After the hash run and its space.
                    source: source + level as usize + 1,
                });
            }
            4 => {
                counter += 1;
                document.push_str(&format!(
                    "> {} Quoted {counter}\n\n",
                    "#".repeat(level as usize)
                ));
                expected.push(Expected {
                    level,
                    text: format!("Quoted {counter}"),
                    // After "> " and the hash run and its space.
                    source: source + 2 + level as usize + 1,
                });
            }
            5 => {
                counter += 1;
                document.push_str(&format!(
                    "- {} Listed {counter}\n\n",
                    "#".repeat(level as usize)
                ));
                expected.push(Expected {
                    level,
                    text: format!("Listed {counter}"),
                    // After "- " and the hash run and its space.
                    source: source + 2 + level as usize + 1,
                });
            }
            6 => {
                counter += 1;
                document.push_str(&format!("Setext {counter}\n=====\n\n"));
                expected.push(Expected {
                    level: 1,
                    text: format!("Setext {counter}"),
                    // A setext heading has no marker before its text.
                    source,
                });
            }
            7 => {
                counter += 1;
                document.push_str(&format!("Sub {counter}\n-----\n\n"));
                expected.push(Expected {
                    level: 2,
                    text: format!("Sub {counter}"),
                    source,
                });
            }
            8 => {
                counter += 1;
                document.push_str(&format!("## *Em* and **bold** {counter}\n\n"));
                expected.push(Expected {
                    level: 2,
                    text: format!("Em and bold {counter}"),
                    // After "## " and the hidden `*` emphasis opener.
                    source: source + 4,
                });
            }
            9 => {
                counter += 1;
                document.push_str(&format!("{}\n\n", "#".repeat(level as usize)));
                expected.push(Expected {
                    level,
                    text: EMPTY_HEADING.to_string(),
                    // Nothing visible: the fallback is the end of the hash run.
                    source: source + level as usize,
                });
            }
            10 => document.push_str("```\n# not a heading\n```\n\n"),
            _ => document.push_str(&format!("plain paragraph {counter}\n\n")),
        }
    }
    (document, expected)
}

/// Apply one random replacement edit to the document.
fn random_edit(app: &mut App<MockMetrics>, rng: &mut SplitMix64) {
    const FRAGMENTS: [&str; 10] = [
        "\n# New heading\n",
        "\n## Another\n",
        "word ",
        "\n\n",
        "> ### Quoted\n",
        "- item\n",
        "```\n",
        "é",
        "\n===\n",
        "",
    ];
    let text = app.text();
    let mut start = rng.below(text.len() + 1);
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + rng.below(24)).min(text.len());
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    app.state_mut().apply(Command::ReplaceRange {
        range: start..end,
        text: FRAGMENTS[rng.below(FRAGMENTS.len())].to_string(),
    });
}

/// Whether `key` is the outline shortcut.
fn is_ctrl_shift_o(key: KeyEvent) -> bool {
    key.key == Key::Char('o') && key.modifiers.ctrl && key.modifiers.shift && !key.modifiers.alt
}

/// Whether `key` is the quick-open shortcut.
fn is_ctrl_p(key: KeyEvent) -> bool {
    key.key == Key::Char('p') && key.modifiers.ctrl && !key.modifiers.alt
}

/// One random event for the outline driver.
fn random_outline_event(rng: &mut SplitMix64) -> Event {
    const CHARS: [char; 6] = ['a', 'e', ' ', '#', 'é', 'x'];
    match rng.below(18) {
        0 | 1 => Event::Key(KeyEvent::new(Key::Char('o')).with(Modifiers::CTRL_SHIFT)),
        2 => Event::OutlineRequested,
        3 => Event::Key(KeyEvent::new(Key::Char('p')).with(Modifiers::CTRL)),
        4 => Event::QuickOpenRequested,
        5 => Event::Key(KeyEvent::new(Key::Escape)),
        6 => Event::Key(KeyEvent::new(Key::Enter)),
        7 => Event::OverlayAccept,
        8 => Event::OverlayCancel,
        9 => Event::Key(KeyEvent::new(Key::Down)),
        10 => Event::Key(KeyEvent::new(Key::Up)),
        11 => Event::Key(KeyEvent::new(Key::PageDown)),
        12 => Event::Key(KeyEvent::new(Key::Home)),
        13 => Event::Key(KeyEvent::new(Key::Backspace)),
        14 => Event::Key(KeyEvent::new(Key::Backspace).with(Modifiers::CTRL)),
        15 | 16 => Event::OverlayQueryChanged(
            (0..rng.below(8))
                .map(|_| CHARS[rng.below(CHARS.len())])
                .collect(),
        ),
        _ => Event::Key(KeyEvent::new(Key::Char(CHARS[rng.below(CHARS.len())]))),
    }
}

/// Assert that the app's outline is exactly `expected`.
fn assert_extraction(app: &App<MockMetrics>, expected: &[Expected], context: &str) {
    let items = outline_items(app.state().index());
    assert_eq!(items.len(), expected.len(), "{context}: {items:?}");
    for (item, expected) in items.iter().zip(expected) {
        assert_eq!(item.level, expected.level, "{context}");
        assert_eq!(item.text, expected.text, "{context}");
        assert_eq!(item.source, expected.source, "{context}");
    }
}

/// The structural invariants of any extracted outline.
fn assert_outline_structure(app: &App<MockMetrics>, context: &str) {
    let index = app.state().index();
    let items = outline_items(index);
    let mut last = None;
    for (position, item) in items.iter().enumerate() {
        let OutlineItem {
            level,
            text,
            source,
        } = item;
        assert!((1..=6).contains(level), "{context}");
        assert!(!text.is_empty(), "{context}");
        assert!(app.text().is_char_boundary(*source), "{context}");
        if let Some(last) = last {
            assert!(last < *source, "{context}: offsets are strictly increasing");
        }
        last = Some(*source);
        // The source lies inside a heading block (content start: at or after
        // the block start, at most the block end for an empty heading).
        let block = index
            .blocks()
            .iter()
            .enumerate()
            .find(|(block, _)| {
                index
                    .block_byte_range(*block)
                    .is_some_and(|range| range.start <= *source && *source <= range.end)
            })
            .map(|(_, block)| block)
            .unwrap_or_else(|| panic!("{context}: source {source} is in no block"));
        assert!(
            matches!(
                block.leaf,
                BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_)
            ),
            "{context}: block {position} is {:?}, not a heading",
            block.leaf
        );
    }
    // The overlay rows are the items: unique ids (zero-padded, so string
    // order is document order), indented labels.
    let rows = outline_rows(index);
    assert_eq!(rows.len(), items.len(), "{context}");
    for (row, item) in rows.iter().zip(&items) {
        assert_eq!(row.id.len(), 20, "{context}");
        assert_eq!(row.id.parse::<usize>().unwrap(), item.source, "{context}");
        assert_eq!(row.label, item.label(), "{context}");
        assert_eq!(
            row.label.len() - row.label.trim_start_matches(' ').len(),
            2 * (item.level.saturating_sub(1) as usize),
            "{context}"
        );
    }
    let mut ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), rows.len(), "{context}: ids are unique");
    // Lexicographic id order is document order.
    assert!(
        rows.windows(2).all(|pair| pair[0].id < pair[1].id),
        "{context}"
    );
}

#[test]
fn seeded_randomized_documents_edits_and_outline_events() {
    let mut rng = SplitMix64::new(0x5EED_0032);
    for round in 0..10 {
        let (document, expected) = random_outline_document(&mut rng);
        let context = format!("round {round}: {document:?}");
        let mut app = app_with(&document, 400.0, 240.0);
        assert_extraction(&app, &expected, &context);
        assert_outline_structure(&app, &context);

        // Random edits: the incremental block index keeps the full parse's
        // answer and the structure stays sound.
        for _ in 0..4 {
            random_edit(&mut app, &mut rng);
            let full = BlockIndex::new(&app.text());
            assert_eq!(
                outline_items(app.state().index()),
                outline_items(&full),
                "{context} after an edit: {:?}",
                app.text()
            );
            assert_outline_structure(&app, &format!("{context} after an edit"));
        }

        // Random outline events, with a model of the page and its query.
        let mut open = false;
        let mut query = String::new();
        for step in 0..80 {
            let event = random_outline_event(&mut rng);
            let step_context = format!("{context} step {step}: {event:?}");
            let open_before = app.outline().is_some();
            let selected_before = app
                .outline()
                .and_then(|overlay| overlay.selected_item().cloned());
            let caret_before = app.state().caret();
            let document_before = app.text();

            let _effects = app.handle(event.clone());

            // Model the page transition. Ctrl+Shift+O toggles the outline;
            // the dedicated event only opens it (an already open outline is
            // left alone). Ctrl+P or its event switches to quick open, which
            // closes the outline page.
            let enter_key = matches!(&event, Event::Key(key) if is_ctrl_shift_o(*key));
            let enter_event = matches!(event, Event::OutlineRequested);
            let leave = matches!(event, Event::QuickOpenRequested)
                || matches!(&event, Event::Key(key) if is_ctrl_p(*key));
            let accepted = matches!(event, Event::OverlayAccept)
                || matches!(&event, Event::Key(key) if key.key == Key::Enter);
            if enter_key {
                if open_before {
                    open = false;
                } else {
                    open = true;
                    query.clear();
                }
            } else if enter_event {
                if !open_before {
                    open = true;
                    query.clear();
                }
            } else if leave {
                open = false;
            } else if open_before {
                match &event {
                    Event::Key(key) => match key.key {
                        Key::Escape => open = false,
                        Key::Enter if selected_before.is_some() => open = false,
                        Key::Char(ch) if !key.modifiers.ctrl && !key.modifiers.alt => {
                            query.push(ch)
                        }
                        Key::Backspace if key.modifiers.ctrl => {
                            while query.chars().last().is_some_and(char::is_whitespace) {
                                query.pop();
                            }
                            while query.chars().last().is_some_and(|ch| !ch.is_whitespace()) {
                                query.pop();
                            }
                        }
                        Key::Backspace => {
                            query.pop();
                        }
                        _ => {}
                    },
                    Event::OverlayQueryChanged(text) => {
                        query = text.chars().filter(|ch| !ch.is_control()).collect();
                    }
                    Event::OverlayAccept if selected_before.is_some() => open = false,
                    Event::OverlayCancel => open = false,
                    _ => {}
                }
            }

            // The page model holds.
            assert_eq!(app.outline().is_some(), open, "{step_context}");
            if let Some(overlay) = app.outline() {
                assert_eq!(overlay.query(), query, "{step_context}");
                assert!(overlay.len() <= overlay.items().len(), "{step_context}");
                for index in overlay.filtered() {
                    let item = &overlay.items()[*index];
                    assert!(item.id.parse::<usize>().is_ok(), "{step_context}");
                    assert!(!item.label.trim().is_empty(), "{step_context}");
                }
                // The paint plan agrees with the overlay state.
                let paint = app.paint_plan().overlay.expect("an open outline paints");
                assert_eq!(paint.query, overlay.query(), "{step_context}");
                assert_eq!(paint.total_count, overlay.items().len(), "{step_context}");
                assert_eq!(paint.filtered_count, overlay.len(), "{step_context}");
                assert_eq!(
                    paint.rows.iter().filter(|row| row.selected).count(),
                    usize::from(!overlay.is_empty()),
                    "{step_context}"
                );
                assert!(paint.rows.len() <= 10, "{step_context}");
            }

            // A modal outline never edits the document; accepting the outline
            // moves the caret to the row's source, cancelling leaves it.
            if open_before {
                assert_eq!(app.text(), document_before, "{step_context}");
                if accepted {
                    match selected_before {
                        Some(row) => {
                            assert!(!open, "{step_context}: accept closes");
                            assert_eq!(
                                app.state().caret().offset,
                                row.id.parse::<usize>().unwrap(),
                                "{step_context}"
                            );
                        }
                        None => {
                            assert!(open, "{step_context}: Enter on an empty list stays open");
                            assert_eq!(app.state().caret(), caret_before, "{step_context}");
                        }
                    }
                } else if open {
                    assert_eq!(app.state().caret(), caret_before, "{step_context}");
                }
            }
        }
    }
}

#[test]
fn sidebar_preserves_source_projection_history_and_unicode_positions() {
    let doc = format!(
        "# One\n\n{}> ## **둘**\n\n{}",
        "Body\n\n".repeat(80),
        "tail\n\n".repeat(30)
    );
    let mut app = app_with(&doc, 400., 170.);
    for source in [false, true] {
        app.state_mut().set_source_mode(source);
        app.state_mut().set_caret(Caret::before(0));
        let offset = doc.find('둘').unwrap();
        app.handle(Event::GoToHeading(offset));
        assert_eq!(app.state().caret().offset, offset);
        let bad = offset + 1;
        app.handle(Event::GoToHeading(bad));
        assert_eq!(app.state().caret().offset, offset);
        assert!(app.state().scroll() > 0.);
        assert_eq!(app.state().index().is_source(), source);
        assert_eq!(app.text(), doc);
        assert!(!app.state().can_undo());
    }
    for enabled in [false, true] {
        let effects = press_with(&mut app, Key::Char('b'), Modifiers::CTRL_SHIFT);
        assert_eq!(app.config().heading_outline, enabled);
        assert!(effects
            .iter()
            .any(|e| matches!(e,Effect::SaveConfig(c) if c.heading_outline==enabled)));
        assert!(!app.is_dirty());
    }
}
