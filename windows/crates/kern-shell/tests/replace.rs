//! Replace and replace-all through the headless app: the replacement row and
//! its viewport accounting, field focus, replace-one advancing, one-undo
//! replace-all, the truncation refusal, and a seeded comparison with a naive
//! model.

mod common;

use common::{app_with, key, key_with, type_text};
use kern_shell::{App, Effect, Event, FindField, MouseEvent, MouseKind};
use kern_view::{Caret, Key, MockMetrics, Modifiers, Selection};

fn alt() -> Modifiers {
    Modifiers {
        alt: true,
        ..Modifiers::NONE
    }
}

fn open_find(app: &mut App<MockMetrics>) {
    key_with(app, Key::Char('f'), Modifiers::CTRL);
    assert!(app.find().is_some(), "Ctrl+F opens the find bar");
}

fn open_replace(app: &mut App<MockMetrics>) {
    key_with(app, Key::Char('h'), Modifiers::CTRL);
    assert!(app.find().is_some(), "Ctrl+H opens the find bar");
}

fn set_query(app: &mut App<MockMetrics>, text: &str) {
    app.handle(Event::FindQueryChanged(text.to_string()));
}

fn set_replace(app: &mut App<MockMetrics>, text: &str) {
    app.handle(Event::FindReplaceChanged(text.to_string()));
}

#[test]
fn ctrl_h_opens_the_replacement_row_and_shrinks_the_viewport() {
    let mut app = app_with("alpha", 320.0, 120.0);
    open_replace(&mut app);
    let find = app.find().expect("open");
    assert!(find.replace_visible());
    assert_eq!(find.field(), FindField::Replace);
    assert_eq!(app.find_strip_height(), 48.0, "two 20px rows plus padding");
    assert_eq!(
        app.state().viewport_height(),
        120.0 - 48.0 - app.status_height()
    );
    let strip = app.paint_plan().find.expect("strip data");
    assert!(strip.replace_visible);
    assert_eq!(strip.field, Some(FindField::Replace));
    assert_eq!(strip.height, 48.0);

    key(&mut app, Key::Escape);
    assert_eq!(
        app.state().viewport_height(),
        120.0 - app.status_height(),
        "closing restores it"
    );
}

#[test]
fn toggling_replace_resizes_between_one_and_two_rows() {
    let mut app = app_with("alpha", 320.0, 120.0);
    open_find(&mut app);
    assert_eq!(app.find_strip_height(), 28.0);
    assert_eq!(app.state().viewport_height(), 92.0 - app.status_height());

    key_with(&mut app, Key::Char('h'), Modifiers::CTRL);
    assert_eq!(app.find_strip_height(), 48.0);
    assert_eq!(app.state().viewport_height(), 72.0 - app.status_height());

    key_with(&mut app, Key::Char('h'), Modifiers::CTRL);
    assert_eq!(app.find_strip_height(), 28.0);
    assert_eq!(app.state().viewport_height(), 92.0 - app.status_height());

    // Resizing while the replacement row is open accounts for both rows.
    key_with(&mut app, Key::Char('h'), Modifiers::CTRL);
    app.handle(Event::Resize {
        width: 320.0,
        height: 200.0,
    });
    assert_eq!(
        app.state().viewport_height(),
        200.0 - 48.0 - app.status_height()
    );
}

#[test]
fn the_replacement_field_edits_and_tab_switches_fields() {
    let mut app = app_with("alpha", 320.0, 120.0);
    open_replace(&mut app);
    type_text(&mut app, "XY");
    assert_eq!(app.find().unwrap().replace(), "XY");

    key(&mut app, Key::Backspace);
    assert_eq!(app.find().unwrap().replace(), "X");

    key(&mut app, Key::Tab);
    assert_eq!(app.find_field(), Some(FindField::Query));
    type_text(&mut app, "al");
    assert_eq!(app.find().unwrap().query(), "al");
    assert_eq!(
        app.find().unwrap().replace(),
        "X",
        "the replacement is untouched"
    );

    key(&mut app, Key::Tab);
    assert_eq!(app.find_field(), Some(FindField::Replace));
}

#[test]
fn replace_one_replaces_the_active_match_and_advances() {
    let mut app = app_with("one two one", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "one");
    set_replace(&mut app, "1");

    // No active match yet: the first match from the caret is replaced.
    key_with(&mut app, Key::Char('r'), alt());
    assert_eq!(app.text(), "1 two one");
    assert_eq!(
        app.state().selection().range(),
        0..1,
        "the selection covers the replaced region"
    );
    assert_eq!(
        app.find().unwrap().state().active_range(),
        Some(6..9),
        "the next match is active"
    );

    key_with(&mut app, Key::Char('r'), alt());
    assert_eq!(app.text(), "1 two 1");
    assert_eq!(app.find().unwrap().active_index(), None);
    assert_eq!(app.state().history().undo_len(), 2, "one step per replace");

    // One undo reverses one replace; the selection comes back with it.
    key(&mut app, Key::Escape);
    key_with(&mut app, Key::Char('z'), Modifiers::CTRL);
    assert_eq!(app.text(), "1 two one");
    assert_eq!(app.state().selection().range(), 6..9);
    key_with(&mut app, Key::Char('z'), Modifiers::CTRL);
    assert_eq!(app.text(), "one two one");
}

#[test]
fn replace_one_with_an_empty_replacement_deletes() {
    let mut app = app_with("one two one", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "two");
    // The replacement field stays empty.
    key_with(&mut app, Key::Char('r'), alt());
    assert_eq!(app.text(), "one  one");
    key(&mut app, Key::Escape);
    key_with(&mut app, Key::Char('z'), Modifiers::CTRL);
    assert_eq!(app.text(), "one two one");
}

#[test]
fn enter_in_the_replacement_field_replaces_one() {
    let mut app = app_with("ab ab", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "ab");
    set_replace(&mut app, "x");
    key(&mut app, Key::Enter);
    assert_eq!(app.text(), "x ab");
}

#[test]
fn replace_all_is_one_undo_step() {
    let mut app = app_with("x one two one", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "one");
    set_replace(&mut app, "1");
    assert_eq!(app.state().history().undo_len(), 0);

    let effects = app.handle(Event::FindReplaceAll);
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(app.text(), "x 1 two 1");
    assert_eq!(
        app.state().caret().offset,
        2,
        "the caret parks at the first replaced match, not the document end"
    );
    assert_eq!(
        app.state().history().undo_len(),
        1,
        "replace-all is exactly one undo step"
    );
    assert!(
        app.find().unwrap().status().unwrap().contains("2"),
        "the strip reports the count: {:?}",
        app.find().unwrap().status()
    );

    key(&mut app, Key::Escape);
    key_with(&mut app, Key::Char('z'), Modifiers::CTRL);
    assert_eq!(app.text(), "x one two one");
    assert_eq!(app.state().history().undo_len(), 0);
    key_with(&mut app, Key::Char('y'), Modifiers::CTRL);
    assert_eq!(app.text(), "x 1 two 1", "redo re-applies the single step");
}

#[test]
fn replace_all_refuses_a_truncated_match_list() {
    let text = "a".repeat(10_005);
    let mut app = app_with(&text, 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "a");
    set_replace(&mut app, "b");
    app.handle(Event::FindReplaceAll);
    assert_eq!(app.text(), text, "nothing is replaced");
    assert_eq!(app.state().history().undo_len(), 0);
    assert!(
        app.find().unwrap().status().unwrap().contains("narrow"),
        "the strip explains the refusal: {:?}",
        app.find().unwrap().status()
    );
}

#[test]
fn replace_all_follows_the_query_case_sensitivity() {
    let mut app = app_with("Abc abc", 320.0, 120.0);
    open_find(&mut app);
    set_replace(&mut app, "X");

    set_query(&mut app, "Abc");
    assert!(app.find().unwrap().state().query().case_sensitive);
    app.handle(Event::FindReplaceAll);
    assert_eq!(app.text(), "X abc");

    set_query(&mut app, "abc");
    assert!(!app.find().unwrap().state().query().case_sensitive);
    app.handle(Event::FindReplaceAll);
    assert_eq!(app.text(), "X X");
}

#[test]
fn replace_all_with_no_matches_is_a_no_op() {
    let mut app = app_with("abc", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "zzz");
    set_replace(&mut app, "y");
    let effects = app.handle(Event::FindReplaceAll);
    assert!(!effects.contains(&Effect::Repaint));
    assert_eq!(app.text(), "abc");
    assert_eq!(app.state().history().undo_len(), 0);
}

#[test]
fn replace_events_without_the_bar() {
    let mut app = app_with("abc", 320.0, 120.0);
    assert!(app.handle(Event::FindReplaceOne).is_empty());
    assert!(app.handle(Event::FindReplaceAll).is_empty());
    app.handle(Event::FindReplaceChanged("x".into()));
    assert!(app.find().is_none(), "no bar, no replacement text");
    assert_eq!(app.text(), "abc");

    // Toggle is the exception: it opens the bar with the replacement row.
    app.handle(Event::FindToggleReplace);
    assert!(app.find().unwrap().replace_visible());
}

/// Naive model for the seeded test: an ASCII document, so case-insensitive
/// matching is a lowercase copy searched with `str::find`, applied
/// left-to-right on the original text.
fn naive_replace(document: &str, query: &str, replacement: &str) -> String {
    let lowered = document.to_ascii_lowercase();
    let needle = query.to_ascii_lowercase();
    if needle.is_empty() {
        return document.to_string();
    }
    let mut result = String::new();
    let mut cursor = 0;
    let mut from = 0;
    while let Some(relative) = lowered[from..].find(&needle) {
        let start = from + relative;
        result.push_str(&document[cursor..start]);
        result.push_str(replacement);
        cursor = start + needle.len();
        from = cursor;
    }
    result.push_str(&document[cursor..]);
    result
}

#[test]
fn seeded_app_replace_all_agrees_with_a_naive_model_and_undos() {
    use kern_core::rng::SplitMix64;

    const REPLACEMENTS: &[&str] = &["", "x", "aa", "$1", "é中", "a\nb", "one"];
    let mut rng = SplitMix64::new(0x5EED_2026);
    let mut replaced_rounds = 0;
    for round in 0..30u64 {
        let document = common::plain_document(&mut rng);
        let lowered = document.to_ascii_lowercase();
        let start = rng.below(lowered.len());
        let length = 1 + rng.below(4);
        let end = (start + length).min(lowered.len());
        let query = lowered[start..end].to_string();
        let replacement = REPLACEMENTS[rng.below(REPLACEMENTS.len())].to_string();

        let mut app = app_with(&document, 320.0, 120.0);
        app.handle(Event::FindOpen);
        set_query(&mut app, &query);
        set_replace(&mut app, &replacement);
        if app.find().unwrap().match_count() == 0 {
            continue;
        }
        app.handle(Event::FindReplaceAll);
        let expected = naive_replace(&document, &query, &replacement);
        assert_eq!(
            app.text(),
            expected,
            "round {round}: document {document:?}, query {query:?}, replacement {replacement:?}"
        );
        if expected == document {
            continue;
        }
        replaced_rounds += 1;
        key(&mut app, Key::Escape);
        key_with(&mut app, Key::Char('z'), Modifiers::CTRL);
        assert_eq!(
            app.text(),
            document,
            "round {round}: one undo restores the document"
        );
    }
    assert!(replaced_rounds > 10, "the seed actually replaced text");
}

#[test]
fn replace_one_inside_a_widget_replaces_exactly_the_match() {
    // F-AR-001 / F-TR-001: the selection normalizes to the widget's edges; the
    // replaced range must be the active match.
    let mut app = app_with("i ![image](pic.png) tail", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "i");
    set_replace(&mut app, "XX");
    key_with(&mut app, Key::Char('r'), alt());
    assert_eq!(app.text(), "XX ![image](pic.png) tail");
    key_with(&mut app, Key::Char('r'), alt());
    assert_eq!(
        app.text(),
        "XX ![XXmage](pic.png) tail",
        "only the matched 'i' is replaced, not the rest of the widget"
    );
}

#[test]
fn replace_one_of_a_line_break_replaces_exactly_it() {
    // A CRLF pair is atomic for selections; the range command edits the
    // matched LF alone.
    let mut app = app_with("a\r\nb\r\n", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "\n");
    set_replace(&mut app, "X");
    key_with(&mut app, Key::Char('r'), alt());
    assert_eq!(app.text(), "a\rXb\r\n");
}

#[test]
fn replace_one_does_not_wrap_into_its_own_output() {
    // F-AR-004: repeated replace must not inflate the document.
    let mut app = app_with("a", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "a");
    set_replace(&mut app, "aa");
    key_with(&mut app, Key::Char('r'), alt());
    assert_eq!(app.text(), "aa");
    key_with(&mut app, Key::Char('r'), alt());
    assert_eq!(app.text(), "aa", "the inserted text is not replaced again");
}

#[test]
fn altgr_chords_type_instead_of_replacing() {
    // F-TR-002: Ctrl+Alt is AltGr text, not an Alt chord.
    let mut app = app_with("a b", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "a");
    set_replace(&mut app, "b");
    key_with(&mut app, Key::Char('r'), Modifiers::ALT_GR);
    assert_eq!(app.text(), "a b", "AltGr+R does not replace one");
    assert_eq!(app.find().unwrap().replace(), "br");
    key_with(&mut app, Key::Char('a'), Modifiers::ALT_GR);
    assert_eq!(app.text(), "a b", "AltGr+A does not replace all");
    assert_eq!(app.find().unwrap().replace(), "bra");
    key_with(&mut app, Key::Char('@'), Modifiers::ALT_GR);
    assert_eq!(app.find().unwrap().replace(), "bra@");
}

#[test]
fn identity_replace_all_keeps_the_selection_and_reports_nothing() {
    // F-AR-003 / F-TR-005.
    let mut app = app_with("one two one", 320.0, 120.0);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(0), Caret::after(3)));
    let selection = app.state().selection();
    open_replace(&mut app);
    set_query(&mut app, "one");
    set_replace(&mut app, "one");
    app.handle(Event::FindReplaceAll);
    assert_eq!(app.text(), "one two one");
    assert_eq!(app.state().history().undo_len(), 0);
    assert_eq!(app.state().selection(), selection, "the selection is kept");
    assert_eq!(app.find().unwrap().status(), Some("Nothing to replace"));
}

#[test]
fn redo_restores_the_parked_caret() {
    // F-TR-004: forward and redo agree.
    let mut app = app_with("x one two one", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "one");
    set_replace(&mut app, "1");
    app.handle(Event::FindReplaceAll);
    assert_eq!(app.state().caret().offset, 2);
    key(&mut app, Key::Escape);
    key_with(&mut app, Key::Char('z'), Modifiers::CTRL);
    key_with(&mut app, Key::Char('y'), Modifiers::CTRL);
    assert_eq!(app.text(), "x 1 two 1");
    assert_eq!(
        app.state().caret().offset,
        2,
        "redo lands where the forward command did"
    );
}

#[test]
fn replace_all_is_one_primitive_edit() {
    let mut app = app_with("one two one", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "one");
    set_replace(&mut app, "1");
    app.handle(Event::FindReplaceAll);
    assert_eq!(app.state().last_edits().len(), 1);
}

#[test]
fn a_strip_click_focuses_the_row_it_hit() {
    let mut app = app_with("alpha", 320.0, 120.0);
    open_replace(&mut app);
    let strip_y = app.state().viewport_height();
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 4.0,
        y: strip_y + 6.0,
        modifiers: Modifiers::NONE,
    }));
    assert_eq!(app.find_field(), Some(FindField::Query), "first row");
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 4.0,
        y: strip_y + 30.0,
        modifiers: Modifiers::NONE,
    }));
    assert_eq!(app.find_field(), Some(FindField::Replace), "second row");
}

#[test]
fn the_strip_mirrors_the_replacement_and_status() {
    let mut app = app_with("one two one", 320.0, 120.0);
    open_replace(&mut app);
    set_query(&mut app, "one");
    set_replace(&mut app, "1");
    let strip = app.paint_plan().find.expect("strip data");
    assert!(strip.replace_visible);
    assert_eq!(strip.replace, "1");
    assert_eq!(strip.field, Some(FindField::Replace));
    assert_eq!(strip.status, None);
    app.handle(Event::FindReplaceAll);
    let strip = app.paint_plan().find.expect("strip data");
    assert_eq!(strip.status.as_deref(), Some("Replaced 2 matches"));
}

#[test]
fn seeded_app_replace_one_replaces_exactly_the_active_match() {
    use kern_core::rng::SplitMix64;
    use kern_view::{find_matches, Command, FindQuery, DEFAULT_MATCH_CAP};

    const REPLACEMENTS: &[&str] = &["", "X", "aa", "$1", "é中", "a\nb", "🙂"];
    let mut rng = SplitMix64::new(0x0E1_2026);
    let mut checked = 0;
    for round in 0..60u64 {
        let document = common::markdown_document(&mut rng);
        let boundaries: Vec<usize> = document
            .char_indices()
            .map(|(offset, _)| offset)
            .chain(std::iter::once(document.len()))
            .collect();
        let start = boundaries[rng.below(boundaries.len())];
        if start >= document.len() {
            continue;
        }
        let length = 1 + rng.below(4);
        let end = document[start..]
            .char_indices()
            .nth(length)
            .map_or(document.len(), |(offset, _)| start + offset);
        let query = &document[start..end];
        let replacement = REPLACEMENTS[rng.below(REPLACEMENTS.len())];

        let expected = find_matches(&document, &FindQuery::smart_case(query), DEFAULT_MATCH_CAP);
        let Some(first) = expected.first() else {
            continue;
        };
        checked += 1;
        let mut app = app_with(&document, 320.0, 120.0);
        app.handle(Event::FindOpen);
        set_query(&mut app, query);
        set_replace(&mut app, replacement);
        key_with(&mut app, Key::Char('r'), alt());

        let mut model = document.clone();
        model.replace_range(first.clone(), replacement);
        assert_eq!(
            app.text(),
            model,
            "round {round}: document {document:?}, query {query:?}, \
             replacement {replacement:?}, match {first:?}"
        );
        assert_eq!(
            app.state().history().undo_len(),
            1,
            "round {round}: one undo step per replace"
        );
        assert!(
            app.state().invariant_violations().is_empty(),
            "round {round}: {:?}",
            app.state().invariant_violations()
        );

        app.state_mut().apply(Command::Undo);
        assert_eq!(
            app.text(),
            document,
            "round {round}: undo restores the document"
        );
    }
    assert!(checked > 20, "the seed actually found matches");
}
