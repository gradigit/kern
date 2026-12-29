//! Find-bar behavior in the headless app: strip/viewport, query edits, focus
//! routing, Enter/Shift+Enter navigation, Escape restoring the pre-find
//! selection and the hit spans of the paint plan (partial lines and wraps).

mod common;

use common::{app_with, key, key_with, scratch};
use kern_shell::{Effect, Event, MouseEvent, MouseKind};
use kern_view::{Caret, Key, Modifiers, Selection};

fn ctrl_f(app: &mut kern_shell::App<kern_view::MockMetrics>) -> Vec<Effect> {
    key_with(app, Key::Char('f'), Modifiers::CTRL)
}

fn open_find(app: &mut kern_shell::App<kern_view::MockMetrics>) {
    ctrl_f(app);
    assert!(app.find().is_some(), "Ctrl+F opens the find bar");
}

#[test]
fn opening_shrinks_the_viewport_and_closing_restores_it() {
    let mut app = app_with("alpha beta", 320.0, 120.0);
    let full = app.state().viewport_height();

    let effects = ctrl_f(&mut app);
    assert!(
        effects.contains(&Effect::SetFindStrip(true)),
        "opening shows the strip: {effects:?}"
    );
    assert!(effects.contains(&Effect::Repaint), "opening repaints");
    assert!(app.find().is_some());
    assert!(app.find_focused(), "the query field takes focus");

    let strip = app.find_strip_height();
    assert_eq!(strip, 28.0, "one 20px line plus 8px padding");
    assert_eq!(app.state().viewport_height(), full - strip);
    let plan = app.paint_plan();
    let find = plan.find.as_ref().expect("the plan carries the strip");
    assert_eq!(
        find.y,
        full - strip,
        "the strip starts at the editor bottom"
    );
    assert_eq!(find.height, strip);
    assert_eq!(plan.height, full - strip, "the plan is the editor area");

    let effects = key(&mut app, Key::Escape);
    assert!(
        effects.contains(&Effect::SetFindStrip(false)),
        "closing hides the strip: {effects:?}"
    );
    assert_eq!(app.state().viewport_height(), full);
    assert!(app.find().is_none());
    assert!(app.paint_plan().find.is_none());
}

#[test]
fn query_edits_recompute_matches_with_smart_case() {
    let mut app = app_with("ab ab ab", 320.0, 120.0);
    open_find(&mut app);
    assert_eq!(app.find().unwrap().query(), "");

    app.handle(Event::Text("ab".into()));
    assert_eq!(app.find().unwrap().query(), "ab");
    assert_eq!(app.find().unwrap().match_count(), 3);
    assert!(!app.find().unwrap().state().query().case_sensitive);

    key(&mut app, Key::Backspace);
    assert_eq!(app.find().unwrap().query(), "a");
    assert_eq!(app.find().unwrap().match_count(), 3);

    // An uppercase char flips smart case to sensitive: "aB" matches nothing.
    key(&mut app, Key::Char('B'));
    assert_eq!(app.find().unwrap().query(), "aB");
    assert!(app.find().unwrap().state().query().case_sensitive);
    assert_eq!(app.find().unwrap().match_count(), 0);

    // The host can replace the whole query.
    app.handle(Event::FindQueryChanged("ab".into()));
    assert_eq!(app.find().unwrap().query(), "ab");
    assert_eq!(app.find().unwrap().match_count(), 3);
}

#[test]
fn enter_and_shift_enter_walk_the_matches_with_wrap() {
    let mut app = app_with("one two one two one", 320.0, 120.0);
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("one".into()));
    assert_eq!(app.find().unwrap().active_index(), None);

    key(&mut app, Key::Enter);
    assert_eq!(app.state().selection().range(), 0..3);
    assert_eq!(app.find().unwrap().active_index(), Some(0));
    key(&mut app, Key::Enter);
    assert_eq!(app.state().selection().range(), 8..11);
    key(&mut app, Key::Enter);
    assert_eq!(app.state().selection().range(), 16..19);
    key(&mut app, Key::Enter);
    assert_eq!(app.state().selection().range(), 0..3, "next wraps");
    key_with(&mut app, Key::Enter, Modifiers::SHIFT);
    assert_eq!(app.state().selection().range(), 16..19, "prev wraps");

    // The host-facing events are the same navigation.
    app.handle(Event::FindNext);
    assert_eq!(app.state().selection().range(), 0..3);
    app.handle(Event::FindPrev);
    assert_eq!(app.state().selection().range(), 16..19);
}

#[test]
fn escape_restores_the_pre_find_selection() {
    let mut app = app_with("alpha beta gamma", 320.0, 120.0);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(6), Caret::before(10)));
    let pre = app.state().selection();

    open_find(&mut app);
    app.handle(Event::FindQueryChanged("gamma".into()));
    key(&mut app, Key::Enter);
    assert_eq!(app.state().selection().range(), 11..16);

    key(&mut app, Key::Escape);
    assert_eq!(app.state().selection(), pre, "the whole selection is back");
    assert!(app.find().is_none());
}

#[test]
fn focus_moves_between_the_query_field_and_the_editor() {
    let mut app = app_with("alpha", 320.0, 120.0);
    open_find(&mut app);
    assert!(app.find_focused());

    // A click in the editor takes focus back: the bar stays open but typing
    // edits the document again.
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 0.0,
        y: 5.0,
        modifiers: Modifiers::NONE,
    }));
    assert!(!app.find_focused());
    assert!(app.find().is_some());
    app.handle(Event::Text("X".into()));
    assert_eq!(app.text(), "Xalpha");

    // Ctrl+F refocuses the query field.
    ctrl_f(&mut app);
    assert!(app.find_focused());

    // A click in the strip below the editor focuses it again.
    let strip_y = app.state().viewport_height() + 2.0;
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 10.0,
        y: strip_y,
        modifiers: Modifiers::NONE,
    }));
    assert!(app.find_focused());
}

#[test]
fn hit_spans_follow_the_matches_and_the_active_one_is_marked() {
    let mut app = app_with("abc abc abc", 320.0, 120.0);
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("abc".into()));

    let line = &app.paint_plan().lines[0];
    let hits = &line.hits;
    assert_eq!(hits.len(), 3);
    for (index, hit) in hits.iter().enumerate() {
        assert_eq!(hit.x, index as f32 * 32.0, "monospace 8px cells");
        assert_eq!(hit.width, 24.0);
        assert!(!hit.active, "nothing is active before Enter");
    }

    key(&mut app, Key::Enter);
    let plan = app.paint_plan();
    let strip = plan.find.as_ref().expect("strip data");
    assert_eq!(strip.match_count, 3);
    assert_eq!(strip.active, Some(0));
    let line = &plan.lines[0];
    assert!(line.hits[0].active, "the active match is marked");
    assert!(!line.hits[1].active);
    assert_eq!(app.find().unwrap().active_index(), Some(0));
}

#[test]
fn a_match_across_a_soft_wrap_paints_one_span_per_line() {
    let mut app = app_with("abcdefghijklmnopqrst", 80.0, 200.0);
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("defghijklmn".into()));
    key(&mut app, Key::Enter);

    let plan = app.paint_plan();
    // "abcdefghij" is line 0, "klmnopqrst" line 1 (10 monospace cells each).
    let first = &plan.lines[0].hits;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].x, 24.0, "starts after abc");
    assert_eq!(first[0].width, 56.0, "defghij to the line end");
    assert!(first[0].active);
    let second = &plan.lines[1].hits;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].x, 0.0);
    assert_eq!(second[0].width, 32.0, "klmn at the next line start");
    assert!(second[0].active);
    assert_eq!(
        first[0].width + second[0].width,
        11.0 * 8.0,
        "the spans tile the 11-char match"
    );
}

#[test]
fn resizing_while_open_keeps_the_strip_and_restores_the_new_height() {
    let mut app = app_with("alpha", 320.0, 120.0);
    open_find(&mut app);
    let strip = app.find_strip_height();
    app.handle(Event::Resize {
        width: 320.0,
        height: 200.0,
    });
    assert_eq!(
        app.state().viewport_height(),
        200.0 - strip - app.status_height()
    );
    key(&mut app, Key::Escape);
    assert_eq!(app.state().viewport_height(), 200.0 - app.status_height());
}

#[test]
fn direct_find_events_match_the_shortcuts() {
    let mut app = app_with("ab ab", 320.0, 120.0);
    let effects = app.handle(Event::FindOpen);
    assert!(effects.contains(&Effect::SetFindStrip(true)));
    assert!(app.find_focused());

    // No query: next/prev are no-ops.
    let effects = app.handle(Event::FindNext);
    assert!(!effects.contains(&Effect::Repaint));
    app.handle(Event::FindQueryChanged("ab".into()));
    app.handle(Event::FindNext);
    assert_eq!(app.state().selection().range(), 0..2);

    let effects = app.handle(Event::FindClose);
    assert!(effects.contains(&Effect::SetFindStrip(false)));
    assert!(app.find().is_none());
}

#[test]
fn a_query_change_continues_from_the_caret() {
    let mut app = app_with("ab ab ab", 320.0, 120.0);
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("a".into()));
    key(&mut app, Key::Enter);
    key(&mut app, Key::Enter);
    assert_eq!(app.state().selection().range(), 3..4, "second 'a'");
    // "ab" matches at 0, 3 and 6; the first step after the query change
    // starts at the caret (4), so it lands on 6..8 instead of restarting at 0.
    app.handle(Event::FindQueryChanged("ab".into()));
    key(&mut app, Key::Enter);
    assert_eq!(app.state().selection().range(), 6..8);
}

#[test]
fn ctrl_backspace_deletes_a_query_word() {
    let mut app = app_with("alpha beta", 320.0, 120.0);
    open_find(&mut app);
    app.handle(Event::Text("alpha beta".into()));
    key_with(&mut app, Key::Backspace, Modifiers::CTRL);
    assert_eq!(app.find().unwrap().query(), "alpha ");
    key_with(&mut app, Key::Backspace, Modifiers::SHIFT);
    assert_eq!(app.find().unwrap().query(), "alpha");
    key_with(
        &mut app,
        Key::Backspace,
        Modifiers {
            alt: true,
            ..Modifiers::NONE
        },
    );
    assert_eq!(
        app.find().unwrap().query(),
        "alpha",
        "an unhandled chord is swallowed"
    );
}

#[test]
fn escape_after_an_edit_does_not_restore_stale_offsets() {
    let mut app = app_with("alpha beta gamma", 320.0, 120.0);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(6), Caret::before(10)));
    open_find(&mut app);

    // Click into the editor (focus leaves the query), then edit at 0: the
    // saved 6..10 now covers different text.
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 0.0,
        y: 5.0,
        modifiers: Modifiers::NONE,
    }));
    app.handle(Event::Text("XXXXX".into()));
    assert_eq!(app.state().caret().offset, 5);

    key(&mut app, Key::Escape);
    assert_eq!(
        app.state().selection().range(),
        5..5,
        "the current legal selection is kept, not the stale offsets"
    );
    assert!(app.find().is_none());
}

#[test]
fn editing_while_open_refreshes_matches_and_keeps_a_surviving_active_one() {
    let mut app = app_with("one two one", 320.0, 120.0);
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("one".into()));
    key(&mut app, Key::Enter);
    assert_eq!(app.find().unwrap().active_index(), Some(0));

    // Leave the query field, append text at the end: the active range 0..3
    // does not move, so it survives the refresh.
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 0.0,
        y: 5.0,
        modifiers: Modifiers::NONE,
    }));
    let end = app.state().byte_len();
    app.state_mut().set_caret(Caret::after(end));
    app.handle(Event::Text(" one".into()));
    assert_eq!(app.find().unwrap().match_count(), 3);
    assert_eq!(app.find().unwrap().active_index(), Some(0));
    assert_eq!(
        app.find().unwrap().state().active_range(),
        Some(0..3),
        "the exact range survived"
    );

    // Insert at 0: every range shifts, so the stale active range is dropped.
    app.state_mut().set_caret(Caret::before(0));
    app.handle(Event::Text("X".into()));
    assert_eq!(app.find().unwrap().match_count(), 3);
    assert_eq!(app.find().unwrap().active_index(), None);
}

#[test]
fn hidden_only_matches_are_counted_but_not_painted_until_selected() {
    // The caret sits in the second block, so the first block's markers are
    // hidden when the query is painted.
    let mut app = app_with("**bold**\n\nplain", 320.0, 120.0);
    app.state_mut().set_caret(Caret::before(10));
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("**".into()));
    assert_eq!(app.find().unwrap().match_count(), 2);
    let painted = |app: &kern_shell::App<kern_view::MockMetrics>| {
        app.paint_plan()
            .lines
            .iter()
            .map(|line| line.hits.len())
            .sum::<usize>()
    };
    assert_eq!(painted(&app), 0, "hidden markers have no display width");

    key(&mut app, Key::Enter);
    assert!(
        painted(&app) > 0,
        "selecting the match reveals its markers, so the next frame paints them"
    );
    assert!(app.state().reveal_syntax());
    assert!(!app.config().reveal_syntax);
    key(&mut app, Key::Escape);
    assert!(!app.state().reveal_syntax());
}

#[test]
fn a_scrolled_viewport_paints_no_hits_for_offscreen_matches() {
    let mut text = String::from("needle\n");
    for line in 0..80 {
        text.push_str(&format!("plain line {line}\n"));
    }
    let mut app = app_with(&text, 320.0, 100.0);
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("needle".into()));
    assert!(app
        .paint_plan()
        .lines
        .iter()
        .any(|line| !line.hits.is_empty()));
    app.handle(Event::Wheel(500.0));
    assert!(
        app.paint_plan()
            .lines
            .iter()
            .all(|line| line.hits.is_empty()),
        "the match scrolled out of the viewport"
    );
}

#[test]
fn the_strip_reports_a_truncated_match_list() {
    let text = "a".repeat(10_005);
    let mut app = app_with(&text, 320.0, 120.0);
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("a".into()));
    assert_eq!(app.find().unwrap().match_count(), 10_000);
    assert!(app.find().unwrap().truncated());
    assert!(app.paint_plan().find.unwrap().truncated);
}

/// Hit spans the selection geometry predicts for the current find state:
/// one entry per painted line, in match order, with the active flag.
fn expected_hits(app: &kern_shell::App<kern_view::MockMetrics>) -> Vec<Vec<(f32, f32, bool)>> {
    let viewport = app.state().viewport();
    let mut expected = vec![Vec::new(); viewport.lines.len()];
    let Some(find) = app.find() else {
        return expected;
    };
    let layout = app.state().layout();
    for (index, m) in find.state().matches().iter().enumerate() {
        for span in app.state().range_lines(m.clone(), viewport.lines.clone()) {
            if span.width <= 0.0 {
                continue;
            }
            let Some(line) = layout.line(span.line) else {
                continue;
            };
            if line.width <= 0.0 {
                continue;
            }
            expected[span.line - viewport.lines.start].push((
                line.x + span.x,
                span.width,
                find.active_index() == Some(index),
            ));
        }
    }
    expected
}

fn actual_hits(app: &kern_shell::App<kern_view::MockMetrics>) -> Vec<Vec<(f32, f32, bool)>> {
    app.paint_plan()
        .lines
        .iter()
        .map(|line| {
            line.hits
                .iter()
                .map(|hit| (hit.x, hit.width, hit.active))
                .collect()
        })
        .collect()
}

#[test]
fn seeded_hit_spans_agree_with_the_selection_geometry() {
    use kern_core::rng::SplitMix64;
    use kern_shell::Event;

    let mut rng = SplitMix64::new(0x417_2026);
    for round in 0..40u64 {
        let document = common::markdown_document(&mut rng);
        let mut app = app_with(&document, 160.0, 120.0);
        let boundaries: Vec<(usize, char)> = document.char_indices().collect();
        if boundaries.is_empty() {
            continue;
        }
        let start = boundaries[rng.below(boundaries.len())].0;
        let length = 1 + rng.below(4);
        let end_char = document[start..]
            .char_indices()
            .nth(length)
            .map_or(document.len(), |(offset, _)| start + offset);
        let query = &document[start..end_char];

        app.handle(Event::FindOpen);
        app.handle(Event::FindQueryChanged(query.to_string()));
        assert_eq!(
            actual_hits(&app),
            expected_hits(&app),
            "round {round}: query {query:?} in {document:?}"
        );
        app.handle(Event::FindNext);
        assert_eq!(
            actual_hits(&app),
            expected_hits(&app),
            "round {round} active: query {query:?} in {document:?}"
        );
    }
}

#[test]
fn opening_another_document_closes_the_find_bar() {
    let path = scratch("find-open-other.md");
    std::fs::write(&path, "another document").expect("write fixture");
    let mut app = app_with("alpha beta", 320.0, 120.0);
    open_find(&mut app);
    app.handle(Event::FindQueryChanged("alpha".into()));

    let effects = app.handle(Event::Open(path));
    assert!(
        effects.contains(&Effect::SetFindStrip(false)),
        "opening a document hides the strip: {effects:?}"
    );
    assert!(app.find().is_none());
    assert_eq!(app.state().viewport_height(), 120.0 - app.status_height());
    assert_eq!(app.text(), "another document");
}

#[test]
fn f3_uses_both_selection_ends_wraps_and_keeps_queries_local_to_the_document() {
    use kern_shell::desktop::FindCommand::*;
    let mut app = app_with("α one ⛵ one α one", 480., 300.);
    let positions: Vec<_> = app
        .text()
        .match_indices("one")
        .map(|(at, _)| at..at + 3)
        .collect();
    let select = |i: usize| {
        Selection::new(
            Caret::before(positions[i].end),
            Caret::after(positions[i].start),
        )
    };
    app.state_mut().set_selection(select(1));
    for (cmd, index) in [
        (NextSelection, 2),
        (Next, 0),
        (Previous, 2),
        (PreviousSelection, 1),
        (Next, 2),
    ] {
        app.handle(Event::FindCommand(cmd));
        assert_eq!(app.find().unwrap().query(), "one");
        assert_eq!(app.state().selection().range(), positions[index]);
        assert!(app.find_focused());
    }
    app.handle(Event::FindClose);
    assert_eq!(app.state().selection().range(), positions[1]);
    app.state_mut()
        .set_selection(Selection::caret(Caret::before(0)));
    app.handle(Event::FindCommand(Previous));
    assert_eq!(app.state().selection().range(), positions[2]);
    app.handle(Event::FindClose);
    app.open_text("unrelated.md".into(), "one two");
    app.handle(Event::FindCommand(Next));
    assert_eq!(app.find().unwrap().query(), "");
    assert!(app.state().selection().range().is_empty());
}

#[test]
fn find_and_replace_seed_the_selection_and_escape_restores_the_direction() {
    for key in ['f', 'h'] {
        let mut app = app_with("🇰🇷 one 한글", 480., 250.);
        let end = app.text().len();
        let selection = Selection::new(Caret::before(end), Caret::after(end - 6));
        app.state_mut().set_selection(selection);
        let original = app.state().selection();
        key_with(&mut app, Key::Char(key), Modifiers::CTRL);
        assert_eq!(app.find().unwrap().query(), "한글");
        assert_eq!(app.find().unwrap().match_count(), 1);
        assert_eq!(app.find().unwrap().replace_visible(), key == 'h');
        app.handle(Event::FindClose);
        assert_eq!(app.state().selection(), original);
    }
}

#[test]
fn find_shortcuts_leave_the_palette_in_charge_and_never_replace_text() {
    use kern_shell::desktop::FindCommand::*;
    let source = "yes and yes";
    let mut app = app_with(source, 480., 220.);
    app.handle(Event::CommandPaletteRequested);
    app.handle(Event::FindCommand(Next));
    assert!(app.picker_open() && app.find().is_none());
    app.handle(Event::OverlayCancel);
    app.handle(Event::FindOpen);
    app.handle(Event::FindQueryChanged("yes".into()));
    app.handle(Event::FindToggleReplace);
    app.handle(Event::FindReplaceChanged("no".into()));
    app.handle(Event::FindCommand(Previous));
    assert_eq!(app.state().selection().range(), 8..11);
    assert_eq!(app.find().unwrap().replace(), "no");
    assert_eq!(app.text(), source);
    assert!(!app.is_dirty());
}

#[test]
fn typing_over_a_seeded_query_matches_native_select_all() {
    let mut app = app_with("one two", 480., 250.);
    app.state_mut()
        .set_selection(Selection::new(Caret::after(3), Caret::before(0)));
    app.handle(Event::FindOpen);
    assert_eq!(app.find().unwrap().query(), "one");
    app.handle(Event::Text("t".into()));
    app.handle(Event::Text("wo".into()));
    assert_eq!(app.find().unwrap().query(), "two");
    assert_eq!(app.find().unwrap().match_count(), 1);
    app.handle(Event::FindClose);
    app.handle(Event::FindOpen);
    key_with(&mut app, Key::Backspace, Modifiers::NONE);
    assert!(app.find().unwrap().query().is_empty());
}
