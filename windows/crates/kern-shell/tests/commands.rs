//! The command palette: the registry through the app, filtering over labels
//! and shortcut details, dispatch of every action to its entry point, modal
//! stacking with quick open, the outline, the find strip and the settings
//! sheet, and a seeded randomized page driver.
//!
//! Everything is headless and in-memory: no file is touched.

mod common;

use common::app_with;
use kern_core::rng::SplitMix64;
use kern_shell::{
    command_for, shell_shortcut, Action, App, Config, Effect, Event, ListItem, ShellAction,
    COMMANDS,
};
use kern_view::{Caret, Key, KeyEvent, MockMetrics, Modifiers};

/// One key press with no modifier.
fn press(app: &mut App<MockMetrics>, key: Key) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key)))
}

/// One key press with modifiers.
fn press_with(app: &mut App<MockMetrics>, key: Key, modifiers: Modifiers) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key).with(modifiers)))
}

/// Ctrl+Shift+P, the palette shortcut.
fn ctrl_shift_p(app: &mut App<MockMetrics>) -> Vec<Effect> {
    press_with(app, Key::Char('p'), Modifiers::CTRL_SHIFT)
}

/// Type `text` as individual character keys.
fn type_query(app: &mut App<MockMetrics>, text: &str) {
    for ch in text.chars() {
        press(app, Key::Char(ch));
    }
}

/// The palette's filtered labels, asserted open.
fn labels(app: &App<MockMetrics>) -> Vec<String> {
    let overlay = app.command_palette().expect("the palette is open");
    overlay
        .filtered()
        .iter()
        .map(|index| overlay.items()[*index].label.clone())
        .collect()
}

/// The action of a command row id, from a table written out here.
///
/// The registry's own `Action::from_id` must not be the oracle for its own
/// output: this table is the independent side of the round trip.
fn action_of(id: &str) -> Option<Action> {
    Some(match id {
        "file.new" => Action::New,
        "file.open" => Action::OpenFile,
        "file.save" => Action::Save,
        "file.save-as" => Action::SaveAs,
        "file.export-markdown" => Action::ExportMarkdown,
        "edit.find" => Action::Find,
        "edit.find-next" => Action::FindNext,
        "edit.find-previous" => Action::FindPrevious,
        "edit.find-next-selected" => Action::FindNextSelection,
        "edit.find-previous-selected" => Action::FindPreviousSelection,
        "edit.replace" => Action::Replace,
        "app.quick-open" => Action::QuickOpen,
        "file.open-recent" => Action::OpenRecent,
        "app.outline" => Action::Outline,
        "view.source" => Action::ToggleSource,
        "view.reveal" => Action::ToggleReveal,
        "view.sidebar" => Action::ToggleSidebar,
        "file.reload" => Action::Reload,
        "view.zoom-in" => Action::ZoomIn,
        "view.zoom-out" => Action::ZoomOut,
        "view.zoom-reset" => Action::ResetZoom,
        "view.font" => Action::ChooseFont,
        "format.link" => Action::EditLink,
        "format.image" => Action::InsertImage,
        "file.autosave" => Action::ToggleAutosave,
        "app.settings" => Action::Settings,
        "app.clear-recents" => Action::ClearRecents,
        "app.close-picker" => Action::ClosePicker,
        "app.quit" => Action::Quit,
        _ => return None,
    })
}

/// The action of the selected palette row, asserted open.
fn selected_action(app: &App<MockMetrics>) -> Option<Action> {
    let overlay = app.command_palette().expect("the palette is open");
    overlay.selected_item().and_then(|item| action_of(&item.id))
}

/// Open the palette, filter to `query` and press Enter; returns the effects.
fn run(app: &mut App<MockMetrics>, query: &str) -> Vec<Effect> {
    app.handle(Event::CommandPaletteRequested);
    type_query(app, query);
    press(app, Key::Enter)
}

// -- open, close, routing -------------------------------------------------

#[test]
fn ctrl_shift_p_opens_and_escape_closes_without_touching_the_document() {
    let mut app = app_with("hello", 400.0, 240.0);
    app.state_mut().set_caret(Caret::before(3));
    let caret = app.state().caret();
    let document = app.text();

    let effects = ctrl_shift_p(&mut app);
    let overlay = app
        .command_palette()
        .expect("Ctrl+Shift+P opens the palette");
    assert_eq!(overlay.query(), "");
    assert!(!overlay.items().is_empty());
    assert!(app.quick_open().is_none(), "not quick open");
    assert!(app.outline().is_none(), "one overlay page at a time");
    assert!(effects.contains(&Effect::Repaint));

    let effects = press(&mut app, Key::Escape);
    assert!(app.command_palette().is_none());
    assert!(effects.contains(&Effect::Repaint));

    // The shortcut closes what it opened.
    ctrl_shift_p(&mut app);
    assert!(app.command_palette().is_some());
    ctrl_shift_p(&mut app);
    assert!(app.command_palette().is_none());

    // The dedicated event drives the same page (idempotent open).
    app.handle(Event::CommandPaletteRequested);
    assert!(app.command_palette().is_some());
    app.handle(Event::CommandPaletteRequested);
    assert!(app.command_palette().is_some());
    app.handle(Event::OverlayCancel);
    assert!(app.command_palette().is_none());

    assert_eq!(app.text(), document);
    assert_eq!(app.state().caret(), caret);
}

#[test]
fn the_shortcut_table_routes_ctrl_shift_p_to_the_palette() {
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('p')).with(Modifiers::CTRL)),
        Some(ShellAction::QuickOpen)
    );
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('p')).with(Modifiers::CTRL_SHIFT)),
        Some(ShellAction::Commands)
    );
    // The character case does not matter.
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('P')).with(Modifiers::CTRL_SHIFT)),
        Some(ShellAction::Commands)
    );
    // Alt is never a shell chord.
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('p')).with(Modifiers {
            ctrl: true,
            shift: true,
            alt: true,
        })),
        None
    );
    // Ctrl+P still opens quick open, Ctrl+Shift+P the palette.
    let mut app = app_with("x", 400.0, 240.0);
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    assert!(app.quick_open().is_some());
    assert!(app.command_palette().is_none());
    press(&mut app, Key::Escape);
    ctrl_shift_p(&mut app);
    assert!(app.command_palette().is_some());
    assert!(app.quick_open().is_none());
}

/// Parse a palette detail like `Ctrl+Shift+S` into the key event it names.
fn chord(detail: &str) -> KeyEvent {
    let mut modifiers = Modifiers::default();
    let mut key = None;
    for part in detail.split('+') {
        match part {
            "Ctrl" => modifiers.ctrl = true,
            "Shift" => modifiers.shift = true,
            "Alt" => modifiers.alt = true,
            other => key = other.chars().next(),
        }
    }
    KeyEvent::new(Key::Char(key.expect("a chord names a character"))).with(modifiers)
}

#[test]
fn shortcut_details_agree_with_the_key_table() {
    // One source of truth for the chord: the detail shown in the palette must
    // be the key the shell actually dispatches.
    let pairs = [
        (Action::New, ShellAction::New),
        (Action::OpenFile, ShellAction::Open),
        (Action::Save, ShellAction::Save),
        (Action::SaveAs, ShellAction::SaveAs),
        (Action::Find, ShellAction::Find),
        (Action::Replace, ShellAction::Replace),
        (Action::QuickOpen, ShellAction::QuickOpen),
        (Action::Outline, ShellAction::Outline),
        (Action::ToggleSource, ShellAction::ToggleSource),
        (Action::ToggleReveal, ShellAction::ToggleReveal),
        (Action::ToggleSidebar, ShellAction::ToggleSidebar),
        (Action::Reload, ShellAction::Reload),
        (Action::ToggleAutosave, ShellAction::ToggleAutosave),
        (Action::ZoomIn, ShellAction::ZoomIn),
        (Action::ZoomOut, ShellAction::ZoomOut),
        (Action::ResetZoom, ShellAction::ResetZoom),
        (Action::ChooseFont, ShellAction::ChooseFont),
        (Action::EditLink, ShellAction::EditLink),
        (Action::InsertImage, ShellAction::InsertImage),
        (Action::Settings, ShellAction::Settings),
    ];
    for (action, shell) in pairs {
        let detail = command_for(action)
            .detail
            .expect("a shortcut command carries its chord");
        assert_eq!(
            shell_shortcut(chord(detail)),
            Some(shell),
            "{action:?} {detail}"
        );
    }
    // The commands without a shell chord carry no detail.
    assert_eq!(command_for(Action::Quit).detail, None);
    assert_eq!(command_for(Action::ClearRecents).detail, None);
    assert_eq!(command_for(Action::OpenRecent).detail, None);
    // Ctrl+Shift+N is not a second New chord: Shift is distinguished like
    // every neighbouring chord (Ctrl+Shift+S is Save as).
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('n')).with(Modifiers::CTRL_SHIFT)),
        None
    );
}

// -- filtering and availability ------------------------------------------

#[test]
fn a_displayed_chord_selects_its_own_row() {
    // F-TR-001: the detail is filter text, so typing the chord a row shows
    // must select that row - not a row that happens to scatter the same
    // characters over its label and detail (`"ctrl+s"` used to select
    // Outline, `"esc"` Settings).
    let mut app = app_with("hello", 400.0, 240.0);
    app.open_text("doc.md".into(), "hello"); // Reload needs a named file
    app.handle(Event::Text("!".into())); // dirty, so Save is listed too
    for command in COMMANDS {
        let Some(detail) = command.detail else {
            continue;
        };
        // A fresh page per chord: the selection policy keeps a still-matching
        // row across query edits, and this test is about the ranking.
        app.handle(Event::CommandPaletteRequested);
        app.handle(Event::OverlayQueryChanged(detail.into()));
        assert_eq!(
            selected_action(&app),
            Some(command.action),
            "{detail:?} selects the wrong row (rows {:?})",
            labels(&app)
        );
        app.handle(Event::OverlayCancel);
    }
}

#[test]
fn filtering_matches_label_and_detail_case_insensitively() {
    let mut app = app_with("hello", 400.0, 240.0);
    app.handle(Event::CommandPaletteRequested);
    // A label match.
    type_query(&mut app, "outline");
    assert_eq!(labels(&app), ["Outline"]);
    // Case-insensitive.
    app.handle(Event::OverlayQueryChanged("OUTLINE".into()));
    assert_eq!(labels(&app), ["Outline"]);
    // A detail-only match: only Save as carries Shift+S.
    app.handle(Event::OverlayQueryChanged("shift+s".into()));
    assert_eq!(labels(&app), ["Save as"]);
    // The shortcut text matches with its own characters.
    app.handle(Event::OverlayQueryChanged("ctrl+o".into()));
    assert!(labels(&app).contains(&"Open file".to_string()));
    // Backspace edits the query.
    press(&mut app, Key::Backspace);
    assert_eq!(app.command_palette().unwrap().query(), "ctrl+");
    // No match: no rows, a message, and Enter stays open.
    app.handle(Event::OverlayQueryChanged("zzz".into()));
    assert!(labels(&app).is_empty());
    let paint = app.paint_plan().overlay.expect("painted");
    assert_eq!(paint.empty_message.as_deref(), Some("No matching commands"));
    press(&mut app, Key::Enter);
    assert!(
        app.command_palette().is_some(),
        "Enter on an empty list stays open"
    );
}

#[test]
fn the_palette_lists_the_commands_available_in_the_current_context() {
    let mut app = app_with("hello", 400.0, 240.0);
    app.handle(Event::CommandPaletteRequested);
    let listed = labels(&app);
    for label in [
        "New",
        "Open file",
        // Untitled: Save asks for a path, it is not a no-op, so it is listed
        // even though the document is clean.
        "Save",
        "Save as",
        "Export Markdown",
        "Find",
        "Replace",
        "Quick open",
        "Outline",
        "Settings",
        "Close picker",
        "Quit",
    ] {
        assert!(listed.contains(&label.to_string()), "{label} in {listed:?}");
    }
    assert!(
        !listed.contains(&"Clear recent files".to_string()),
        "nothing to clear"
    );

    // A saved path plus a clean document: Save has nothing to write.
    press(&mut app, Key::Escape);
    app.open_text(std::path::PathBuf::from("doc.md"), "hello");
    app.handle(Event::CommandPaletteRequested);
    assert!(
        !labels(&app).contains(&"Save".to_string()),
        "clean and saved: nothing to save"
    );

    // Editing brings it back.
    press(&mut app, Key::Escape);
    app.handle(Event::Text("x".into()));
    assert!(app.is_dirty());
    app.handle(Event::CommandPaletteRequested);
    assert!(labels(&app).contains(&"Save".to_string()));

    // Recents give Clear recent files something to clear; a read-only
    // settings file takes it away again (the clear could not persist).
    press(&mut app, Key::Escape);
    let mut app = app.with_config(Config {
        recent_files: vec!["C:/gone.md".to_string()],
        ..Config::default()
    });
    app.handle(Event::CommandPaletteRequested);
    assert!(labels(&app).contains(&"Clear recent files".to_string()));
    press(&mut app, Key::Escape);
    app.set_config_read_only(true);
    app.handle(Event::CommandPaletteRequested);
    assert!(!labels(&app).contains(&"Clear recent files".to_string()));
}

// -- dispatch: every action ----------------------------------------------

/// The query that selects `action`'s row: unique enough in the palette.
fn query_for(action: Action) -> &'static str {
    match action {
        Action::New => "new",
        Action::OpenFile => "open file",
        // Save ranks before Save as (same match start, shorter label).
        Action::Save => "save",
        Action::SaveAs => "save as",
        Action::ExportMarkdown => "export markdown",
        Action::Find => "find",
        Action::FindNext => "find next",
        Action::FindPrevious => "find previous",
        Action::FindNextSelection => "find next selected",
        Action::FindPreviousSelection => "find previous selected",
        Action::Replace => "replace",
        Action::QuickOpen => "quick open",
        Action::OpenRecent => "open recent file",
        Action::Outline => "outline",
        Action::ToggleSource => "markdown source",
        Action::ToggleReveal => "reveal syntax",
        Action::ToggleSidebar => "heading sidebar",
        Action::Reload => "reload from disk",
        Action::ZoomIn => "zoom in",
        Action::ZoomOut => "zoom out",
        Action::ResetZoom => "reset zoom",
        Action::ChooseFont => "choose font",
        Action::EditLink => "insert or edit link",
        Action::InsertImage => "insert image",
        Action::ToggleAutosave => "toggle autosave",
        Action::Settings => "settings",
        Action::ClearRecents => "clear",
        Action::ClosePicker => "close",
        Action::Quit => "quit",
    }
}

#[test]
fn selecting_and_activating_a_filtered_row_match_the_keyboard() {
    for (entry, query, needle) in [
        (Event::OutlineRequested, "a", "Beta"),
        (
            Event::CommandPaletteRequested,
            "source",
            "Toggle Markdown source",
        ),
    ] {
        let mut direct = app_with("# Alpha\n\n## Beta\n\nText", 740., 600.).with_desktop();
        let mut keys = app_with("# Alpha\n\n## Beta\n\nText", 740., 600.).with_desktop();
        for app in [&mut direct, &mut keys] {
            app.handle(entry.clone());
            app.handle(Event::OverlayQueryChanged(query.into()));
        }
        let (_, list) = direct.picker().unwrap();
        let position = list
            .filtered()
            .iter()
            .position(|&i| list.items()[i].label.trim() == needle)
            .unwrap();
        let at = list.selected().unwrap();
        direct.handle(Event::OverlaySelect {
            position: usize::MAX,
            activate: true,
        });
        assert_eq!(direct.picker().unwrap().1.selected(), Some(at));
        direct.handle(Event::OverlaySelect {
            position,
            activate: false,
        });
        assert_eq!(direct.picker().unwrap().1.selected(), Some(position));
        assert_eq!(direct.text(), keys.text());
        assert_eq!(direct.state().selection(), keys.state().selection());
        press(&mut keys, Key::Home);
        for _ in 0..position {
            press(&mut keys, Key::Down);
        }
        let actions = direct.handle(Event::OverlaySelect {
            position,
            activate: true,
        });
        let expected = press(&mut keys, Key::Enter);
        assert_eq!(actions, expected);
        assert!(!direct.picker_open());
        assert_eq!(direct.state().selection(), keys.state().selection());
        assert_eq!(
            direct.state().index().is_source(),
            keys.state().index().is_source()
        );
        let before = direct.text();
        direct.handle(Event::OverlaySelect {
            position,
            activate: true,
        });
        assert_eq!(direct.text(), before);
    }
}

#[test]
fn every_action_dispatches_to_its_entry_point() {
    for action in Action::ALL {
        // The setup that makes the action available and observable.
        let config = if matches!(action, Action::OpenRecent | Action::ClearRecents) {
            Config {
                recent_files: vec!["C:/gone.md".to_string()],
                ..Config::default()
            }
        } else {
            Config::default()
        };
        let mut app = app_with("hello", 400.0, 240.0).with_config(config);
        if matches!(action, Action::Save | Action::Reload) {
            // A saved path plus an edit: Save has something to write.
            app.open_text(std::path::PathBuf::from("doc.md"), "hello");
            app.handle(Event::Text("!".into()));
            assert!(app.is_dirty());
        }

        app.handle(Event::CommandPaletteRequested);
        type_query(&mut app, query_for(action));
        assert_eq!(
            selected_action(&app),
            Some(action),
            "{action:?} selects its row (rows {:?})",
            labels(&app)
        );
        let effects = press(&mut app, Key::Enter);
        assert!(
            app.command_palette().is_none(),
            "{action:?}: accepting closes the palette"
        );

        match action {
            Action::New => {
                assert!(
                    !effects.contains(&Effect::ConfirmNew),
                    "the document is clean here: no prompt: {effects:?}"
                );
                assert!(app.text().is_empty(), "{effects:?}");
                assert_eq!(app.path(), None);
            }
            Action::OpenFile => assert!(effects.contains(&Effect::OpenDialog), "{effects:?}"),
            Action::Save => assert!(
                effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Save { .. })),
                "{effects:?}"
            ),
            Action::SaveAs => assert!(effects.contains(&Effect::SaveAsDialog), "{effects:?}"),
            Action::ExportMarkdown => {
                assert!(effects.contains(&Effect::ExportDialog), "{effects:?}")
            }
            Action::Find
            | Action::FindNext
            | Action::FindPrevious
            | Action::FindNextSelection
            | Action::FindPreviousSelection => {
                assert!(app.find().is_some(), "the find strip opened");
                assert!(
                    !app.find().unwrap().replace_visible(),
                    "Find must not run the Ctrl+H toggle"
                );
            }
            Action::Replace => assert!(app.find().is_some_and(|find| find.replace_visible())),
            Action::QuickOpen | Action::OpenRecent => {
                assert!(app.quick_open().is_some(), "the files page opened")
            }
            Action::Outline => assert!(app.outline().is_some(), "the outline page opened"),
            Action::ToggleSource => assert!(app.state().index().is_source()),
            Action::ToggleReveal => assert!(app.state().reveal_syntax()),
            Action::ToggleSidebar => assert!(!app.config().heading_outline),
            Action::ZoomIn => assert_eq!(app.config().font_size, 17.),
            Action::ZoomOut => assert_eq!(app.config().font_size, 15.),
            Action::ResetZoom => assert_eq!(app.config().font_size, 16.),
            Action::ChooseFont => assert!(effects.contains(&Effect::ChooseFont)),
            Action::EditLink => assert!(effects.iter().any(|e| matches!(e, Effect::EditLink(_)))),
            Action::InsertImage => {
                assert!(effects.iter().any(|e| matches!(e, Effect::EditLink(_))))
            }
            Action::ToggleAutosave => assert!(app.config().autosave),
            Action::Reload => assert!(effects
                .iter()
                .any(|e| matches!(e, Effect::ConfirmDiscard(_)))),
            Action::Settings => assert!(app.settings_open(), "the sheet opened"),
            Action::ClearRecents => {
                assert!(app.config().recent_files.is_empty());
                assert!(
                    effects
                        .iter()
                        .any(|effect| matches!(effect, Effect::SaveConfig(_))),
                    "the cleared list is persisted: {effects:?}"
                );
            }
            // Accept already closed the page, so this cannot observe the arm;
            // `app.rs`'s `close_picker_command_closes_an_open_overlay` does.
            Action::ClosePicker => assert!(!app.picker_open()),
            Action::Quit => assert!(effects.contains(&Effect::Close), "clean: {effects:?}"),
        }
    }
}

#[test]
fn replace_command_shows_the_row_instead_of_toggling_it() {
    // F-AR-003: Ctrl+H toggles, the "Replace" command shows.
    let mut app = app_with("hello", 400.0, 240.0);
    press_with(&mut app, Key::Char('h'), Modifiers::CTRL);
    assert!(app.find().unwrap().replace_visible());
    let effects = run(&mut app, "replace");
    assert!(effects.contains(&Effect::Repaint));
    assert!(
        app.find().unwrap().replace_visible(),
        "an already visible replacement row stays visible"
    );
    // From no find bar it opens the row.
    let mut app = app_with("hello", 400.0, 240.0);
    run(&mut app, "replace");
    assert!(app.find().is_some_and(|find| find.replace_visible()));
}

#[test]
fn quit_from_the_palette_prompts_before_discarding_unsaved_work() {
    let mut app = app_with("hello", 400.0, 240.0);
    app.handle(Event::Text("!".into()));
    assert!(app.is_dirty());
    let effects = run(&mut app, "quit");
    assert!(effects.contains(&Effect::ConfirmClose), "{effects:?}");
    assert!(
        !effects.iter().any(|effect| matches!(effect, Effect::Close)),
        "a dirty document is never closed silently: {effects:?}"
    );
    // The host answers like a WM_CLOSE prompt: discard closes.
    let effects = app.handle(Event::CloseConfirmed(kern_shell::ConfirmChoice::Discard));
    assert!(effects.contains(&Effect::Close));
}

// -- paint ----------------------------------------------------------------

#[test]
fn paint_shows_the_command_rows_their_details_and_the_footer() {
    let mut app = app_with("hello", 400.0, 240.0);
    app.handle(Event::CommandPaletteRequested);
    let overlay = app.command_palette().unwrap();
    let total = overlay.items().len();
    let paint = app
        .paint_plan()
        .overlay
        .expect("the palette paints through the overlay");
    assert_eq!(paint.total_count, total);
    assert_eq!(paint.filtered_count, total);
    assert_eq!(paint.count, format!("{total}/{total}"));
    assert_eq!(paint.footer, "Up/Down | Enter run | Esc close");
    assert_eq!(paint.rows.iter().filter(|row| row.selected).count(), 1);
    assert!(paint.rows[0].selected);
    for row in &paint.rows {
        assert!(!row.label.is_empty());
    }
    let save_as = paint
        .rows
        .iter()
        .find(|row| row.label == "Save as")
        .expect("Save as is listed");
    assert_eq!(save_as.detail.as_deref(), Some("Ctrl+Shift+S"));

    // The selection follows the keys and the query row shows the filter.
    press(&mut app, Key::Down);
    press(&mut app, Key::Char('a'));
    let paint = app.paint_plan().overlay.expect("painted");
    assert_eq!(paint.query, "a");
    assert_eq!(paint.rows.iter().filter(|row| row.selected).count(), 1);
    assert_eq!(paint.filtered_count, app.command_palette().unwrap().len());
}

// -- modal stacking -------------------------------------------------------

#[test]
fn stacking_settles_sheet_over_palette_over_find() {
    let mut app = app_with("# One\n\n## Two\n", 400.0, 240.0);

    // The find strip opens first.
    press_with(&mut app, Key::Char('f'), Modifiers::CTRL);
    assert!(app.find().is_some());
    assert!(app.find_focused());

    // The palette takes focus from it but leaves it open.
    ctrl_shift_p(&mut app);
    assert!(app.find().is_some());
    assert!(!app.find_focused());
    assert!(app.command_palette().is_some());

    // Page switches: quick open, outline, back to the palette.
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    assert!(app.quick_open().is_some());
    assert!(app.command_palette().is_none());
    press_with(&mut app, Key::Char('o'), Modifiers::CTRL_SHIFT);
    assert!(app.outline().is_some());
    ctrl_shift_p(&mut app);
    assert!(app.command_palette().is_some());
    assert!(app.outline().is_none());

    // The sheet opens above the palette and swallows its shortcuts.
    press_with(&mut app, Key::Char(','), Modifiers::CTRL);
    assert!(app.settings_open());
    assert!(app.command_palette().is_some());
    let plan = app.paint_plan();
    assert!(plan.find.is_some() && plan.overlay.is_some() && plan.sheet.is_some());
    let query = app.command_palette().unwrap().query().to_string();
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL_SHIFT);
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    assert!(app.settings_open());
    assert_eq!(app.command_palette().unwrap().query(), query);
    app.handle(Event::OverlayCancel);
    assert!(app.command_palette().is_some());

    // Escape unwinds one layer at a time: the sheet, then the palette.
    press(&mut app, Key::Escape);
    assert!(!app.settings_open());
    assert!(app.command_palette().is_some());
    press(&mut app, Key::Char('T'));
    assert_eq!(app.command_palette().unwrap().query(), "T");
    press(&mut app, Key::Escape);
    assert!(app.command_palette().is_none());
    // The find strip stayed open and unfocused underneath.
    assert!(app.find().is_some());
    assert!(!app.find_focused());
}

// -- seeded randomized invariants -----------------------------------------

/// One random event for the palette driver.
fn random_event(rng: &mut SplitMix64) -> Event {
    // Chord characters included, so random queries reach the detail
    // ranking (`ctrl+s`, `esc`, ...).
    const CHARS: [char; 10] = ['a', 's', 'e', ' ', 'é', 'x', 'c', 't', 'r', '+'];
    match rng.below(24) {
        0 | 1 => Event::Key(KeyEvent::new(Key::Char('p')).with(Modifiers::CTRL_SHIFT)),
        2 => Event::CommandPaletteRequested,
        3 => Event::Key(KeyEvent::new(Key::Char('p')).with(Modifiers::CTRL)),
        4 => Event::QuickOpenRequested,
        5 => Event::Key(KeyEvent::new(Key::Char('o')).with(Modifiers::CTRL_SHIFT)),
        6 => Event::OutlineRequested,
        7 => Event::Key(KeyEvent::new(Key::Escape)),
        8 => Event::Key(KeyEvent::new(Key::Enter)),
        9 => Event::OverlayAccept,
        10 => Event::OverlayCancel,
        11 => Event::Key(KeyEvent::new(Key::Down)),
        12 => Event::Key(KeyEvent::new(Key::Up)),
        13 => Event::Key(KeyEvent::new(Key::Home)),
        14 => Event::Key(KeyEvent::new(Key::End)),
        15 => Event::Key(KeyEvent::new(Key::Backspace)),
        16 => Event::Key(KeyEvent::new(Key::Backspace).with(Modifiers::CTRL)),
        17 | 18 => Event::OverlayQueryChanged(
            (0..rng.below(6))
                .map(|_| CHARS[rng.below(CHARS.len())])
                .collect(),
        ),
        19 => Event::Key(KeyEvent::new(Key::Char(',')).with(Modifiers::CTRL)),
        20 => Event::SettingsOpen,
        21 => Event::SettingsClose,
        22 => Event::Text(
            (0..1 + rng.below(3))
                .map(|_| CHARS[rng.below(CHARS.len())])
                .collect(),
        ),
        _ => Event::Key(KeyEvent::new(Key::Char(CHARS[rng.below(CHARS.len())]))),
    }
}

/// An independent subsequence matcher: try every possible start, then greedily
/// match the rest after it. It shares no code with the overlay's matcher.
///
/// Command rows have no path separators, so the oracle ignores the overlay's
/// `/`-matches-`\` rule.
fn oracle_match(query: &str, haystack: &str) -> Option<usize> {
    let query: Vec<char> = query.to_lowercase().chars().collect();
    let haystack: Vec<char> = haystack.to_lowercase().chars().collect();
    if query.is_empty() {
        return Some(0);
    }
    for start in 0..haystack.len() {
        if query[0] != haystack[start] {
            continue;
        }
        let mut wanted = 1;
        for ch in &haystack[start + 1..] {
            if wanted == query.len() {
                break;
            }
            if query[wanted] == *ch {
                wanted += 1;
            }
        }
        if wanted == query.len() {
            return Some(start);
        }
    }
    None
}

/// The documented ranking of `items` for `query`, recomputed here from the
/// spec: exact detail, match start, label length, label, id.
fn oracle_order(items: &[ListItem], query: &str) -> Vec<usize> {
    if query.is_empty() {
        return (0..items.len()).collect();
    }
    let query_lower = query.to_lowercase();
    let mut ranked: Vec<(usize, usize, usize, usize, String, String)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let haystack = match &item.detail {
                Some(detail) => format!("{} {detail}", item.label),
                None => item.label.clone(),
            };
            let start = oracle_match(query, &haystack)?;
            let exact_detail = match item.detail.as_deref() {
                Some(detail) if detail.to_lowercase() == query_lower => 0,
                _ => 1,
            };
            Some((
                index,
                exact_detail,
                start,
                item.label.chars().count(),
                item.label.clone(),
                item.id.clone(),
            ))
        })
        .collect();
    ranked.sort_by(|a, b| (a.1, a.2, a.3, &a.4, &a.5).cmp(&(b.1, b.2, b.3, &b.4, &b.5)));
    ranked.into_iter().map(|row| row.0).collect()
}

/// The model of the palette page in the randomized driver: which layers are
/// open, what the query holds and which row is selected.
///
/// It predicts the filtered order and the selection from the documented
/// policy - it never reads them back from the app.
#[derive(Debug, Default)]
struct Model {
    palette: bool,
    query: String,
    sheet: bool,
    /// The selected row's id; `None` only on a fresh page (rank 0).
    selected: Option<String>,
}

impl Model {
    /// The id the overlay must have selected over `items`.
    fn expected_selected(&self, items: &[ListItem]) -> Option<String> {
        if self.selected.is_some() {
            return self.selected.clone();
        }
        oracle_order(items, &self.query)
            .first()
            .map(|index| items[*index].id.clone())
    }

    /// Whether the palette has rows for the current query.
    fn has_rows(&self, items: &[ListItem]) -> bool {
        !oracle_order(items, &self.query).is_empty()
    }

    /// A fresh page: empty query, first row.
    fn open(&mut self) {
        self.palette = true;
        self.query.clear();
        self.selected = None;
    }

    /// Replace the query and re-rank, keeping the selected row when it still
    /// matches and selecting the best row otherwise (the overlay's policy).
    fn set_query(&mut self, items: &[ListItem], query: String) {
        let current = self.expected_selected(items);
        self.query = query;
        let filtered = oracle_order(items, &self.query);
        self.selected = match current {
            Some(id) if filtered.iter().any(|index| items[*index].id == id) => Some(id),
            _ => filtered.first().map(|index| items[*index].id.clone()),
        };
    }

    /// Move the selection `delta` rows, wrapping (the overlay's policy).
    fn move_by(&mut self, items: &[ListItem], delta: i32) {
        let filtered = oracle_order(items, &self.query);
        if filtered.is_empty() {
            return;
        }
        let current = self
            .expected_selected(items)
            .and_then(|id| filtered.iter().position(|index| items[*index].id == id))
            .unwrap_or(0);
        let len = filtered.len() as i64;
        let next = (current as i64 + i64::from(delta)).rem_euclid(len) as usize;
        self.selected = Some(items[filtered[next]].id.clone());
    }

    /// Select the first row.
    fn select_first(&mut self, items: &[ListItem]) {
        let filtered = oracle_order(items, &self.query);
        self.selected = filtered.first().map(|index| items[*index].id.clone());
    }

    /// Select the last row.
    fn select_last(&mut self, items: &[ListItem]) {
        let filtered = oracle_order(items, &self.query);
        self.selected = filtered.last().map(|index| items[*index].id.clone());
    }

    /// Accept the selected row: the page closes, and `Settings` opens the
    /// sheet after it.
    fn accept(&mut self, items: &[ListItem]) {
        let selected = self.expected_selected(items).and_then(|id| action_of(&id));
        self.palette = false;
        if selected == Some(Action::Settings) {
            self.sheet = true;
        }
        self.selected = None;
    }

    /// Apply `event` to the model; `items` are the rows shown before it (the
    /// overlay's input, not its output).
    fn apply(&mut self, event: &Event, items: &[ListItem]) {
        let key = match event {
            Event::Key(key) => Some(*key),
            _ => None,
        };
        let ctrl = |key: KeyEvent| key.modifiers.ctrl && !key.modifiers.alt;
        // The settings events are not modal-captured: they open or close the
        // sheet from any layer.
        match event {
            Event::SettingsOpen => {
                self.sheet = true;
                return;
            }
            Event::SettingsClose => {
                self.sheet = false;
                return;
            }
            _ => {}
        }
        // The sheet is topmost: it owns Escape and Ctrl+, and swallows
        // everything else (keys and overlay events alike).
        if self.sheet {
            match key {
                Some(key) if key.key == Key::Escape => self.sheet = false,
                Some(key) if ctrl(key) && key.key == Key::Char(',') => self.sheet = false,
                _ => {}
            }
            return;
        }
        match event {
            Event::Key(key) if ctrl(*key) && key.key == Key::Char(',') => self.sheet = true,
            Event::Key(key) if ctrl(*key) && matches!(key.key, Key::Char('p' | 'P')) => {
                if key.modifiers.shift {
                    if self.palette {
                        self.palette = false;
                    } else {
                        self.open();
                    }
                } else {
                    self.palette = false;
                }
            }
            Event::CommandPaletteRequested => {
                if !self.palette {
                    self.open();
                }
            }
            Event::QuickOpenRequested | Event::OutlineRequested => self.palette = false,
            Event::Key(key)
                if ctrl(*key) && key.modifiers.shift && matches!(key.key, Key::Char('o' | 'O')) =>
            {
                self.palette = false;
            }
            _ if !self.palette => {}
            Event::Key(key) => match key.key {
                Key::Escape => self.palette = false,
                Key::Enter if self.has_rows(items) => self.accept(items),
                Key::Char(ch) if !key.modifiers.ctrl && !key.modifiers.alt => {
                    let query = format!("{}{ch}", self.query);
                    self.set_query(items, query);
                }
                Key::Backspace if key.modifiers.ctrl => {
                    let mut query = self.query.clone();
                    while query.chars().last().is_some_and(char::is_whitespace) {
                        query.pop();
                    }
                    while query.chars().last().is_some_and(|ch| !ch.is_whitespace()) {
                        query.pop();
                    }
                    self.set_query(items, query);
                }
                Key::Backspace => {
                    let mut query = self.query.clone();
                    query.pop();
                    self.set_query(items, query);
                }
                Key::Up => self.move_by(items, -1),
                Key::Down => self.move_by(items, 1),
                Key::Home => self.select_first(items),
                Key::End => self.select_last(items),
                _ => {}
            },
            Event::OverlayQueryChanged(text) => {
                let query = text.chars().filter(|ch| !ch.is_control()).collect();
                self.set_query(items, query);
            }
            Event::OverlayAccept if self.has_rows(items) => self.accept(items),
            Event::OverlayCancel => self.palette = false,
            Event::Text(text) => {
                for ch in text.chars().filter(|ch| !ch.is_control()) {
                    let query = format!("{}{ch}", self.query);
                    self.set_query(items, query);
                }
            }
            _ => {}
        }
    }
}

#[test]
fn seeded_randomized_palette_events_keep_invariants() {
    let mut rng = SplitMix64::new(0x5EED_0033);
    for round in 0..10 {
        let mut app = app_with("hello", 400.0, 240.0);
        if round % 2 == 0 {
            // Half the rounds start dirty, so Save's availability varies.
            app.handle(Event::Text("x".into()));
        }
        let mut model = Model::default();
        for step in 0..120 {
            let event = random_event(&mut rng);
            let context = format!("round {round} step {step}: {event:?} (model {model:?})");
            let document_before = app.text();
            let modal_before = app.command_palette().is_some() || app.settings_open();
            let items_before: Vec<ListItem> = app
                .command_palette()
                .map(|overlay| overlay.items().to_vec())
                .unwrap_or_default();
            // The command a plain accept would run, decided before the event.
            let accepts = match &event {
                Event::Key(key) => key.key == Key::Enter,
                Event::OverlayAccept => true,
                _ => false,
            };
            let dispatched = if accepts && !app.settings_open() {
                app.command_palette().and_then(|_| selected_action(&app))
            } else {
                None
            };

            model.apply(&event, &items_before);
            let effects = app.handle(event);

            // The layer model holds.
            assert_eq!(app.command_palette().is_some(), model.palette, "{context}");
            assert_eq!(app.settings_open(), model.sheet, "{context}");

            if let Some(overlay) = app.command_palette() {
                assert_eq!(overlay.query(), model.query, "{context}");
                // The filtered order is the independently computed one...
                let expected = oracle_order(overlay.items(), &model.query);
                assert_eq!(overlay.filtered(), expected.as_slice(), "{context}");
                // ...and the selected row is the model's, not read back.
                assert_eq!(
                    overlay.selected_item().map(|item| item.id.clone()),
                    model.expected_selected(overlay.items()),
                    "{context}"
                );
                // Every row maps to an action through the local table.
                for item in overlay.items() {
                    assert!(action_of(&item.id).is_some(), "{context}: {:?}", item.id);
                }
                // The paint plan agrees with the overlay state.
                let paint = app.paint_plan().overlay.expect("an open palette paints");
                assert_eq!(paint.query, overlay.query(), "{context}");
                assert_eq!(paint.total_count, overlay.items().len(), "{context}");
                assert_eq!(paint.filtered_count, overlay.len(), "{context}");
                assert_eq!(
                    paint.rows.iter().filter(|row| row.selected).count(),
                    usize::from(!overlay.is_empty()),
                    "{context}"
                );
                assert!(paint.rows.len() <= 10, "{context}");
            }

            // A dispatched command's own effect, for the ones observable here.
            if let Some(action) = dispatched {
                match action {
                    Action::OpenFile => {
                        assert!(effects.contains(&Effect::OpenDialog), "{context}")
                    }
                    Action::Save => assert!(
                        effects.iter().any(|effect| matches!(
                            effect,
                            Effect::Save { .. } | Effect::SaveAsDialog
                        )),
                        "{context}"
                    ),
                    Action::ExportMarkdown => {
                        assert!(effects.contains(&Effect::ExportDialog), "{context}")
                    }
                    Action::SaveAs => {
                        assert!(effects.contains(&Effect::SaveAsDialog), "{context}")
                    }
                    Action::Find
                    | Action::FindNext
                    | Action::FindPrevious
                    | Action::FindNextSelection
                    | Action::FindPreviousSelection => {
                        assert!(app.find().is_some(), "{context}: Find opens the strip")
                    }
                    Action::Replace => assert!(
                        app.find().is_some_and(|find| find.replace_visible()),
                        "{context}"
                    ),
                    Action::QuickOpen | Action::OpenRecent => {
                        assert!(app.quick_open().is_some(), "{context}")
                    }
                    Action::Outline => assert!(app.outline().is_some(), "{context}"),
                    Action::Reload => assert!(effects.iter().any(|e| matches!(
                        e,
                        Effect::ConfirmDiscard(_) | Effect::Repaint | Effect::ShowError(_)
                    ))),
                    Action::ToggleReveal | Action::ToggleSidebar | Action::ToggleAutosave => {
                        assert!(
                            effects.iter().any(|e| matches!(
                                e,
                                Effect::SaveConfig(_) | Effect::ShowWarning(_)
                            )),
                            "{context}"
                        )
                    }
                    Action::ToggleSource => {
                        assert!(effects.contains(&Effect::Repaint), "{context}")
                    }
                    Action::ZoomIn => assert_eq!(app.config().font_size, 17.),
                    Action::ZoomOut => assert_eq!(app.config().font_size, 15.),
                    Action::ResetZoom => assert_eq!(app.config().font_size, 16.),
                    Action::ChooseFont => assert!(effects.contains(&Effect::ChooseFont)),
                    Action::EditLink => {
                        assert!(effects.iter().any(|e| matches!(e, Effect::EditLink(_))))
                    }
                    Action::InsertImage => {
                        assert!(effects.iter().any(|e| matches!(e, Effect::EditLink(_))))
                    }
                    Action::Settings => assert!(app.settings_open(), "{context}"),
                    Action::Quit => assert!(
                        effects
                            .iter()
                            .any(|effect| matches!(effect, Effect::Close | Effect::ConfirmClose)),
                        "{context}"
                    ),
                    Action::New => {
                        if effects.contains(&Effect::ConfirmNew) {
                            assert_eq!(
                                app.text(),
                                document_before,
                                "{context}: the prompt changes nothing"
                            );
                        } else {
                            assert!(app.text().is_empty(), "{context}");
                        }
                    }
                    // `ClosePicker` and `ClearRecents` have no observable
                    // effect after the accept already closed the page.
                    Action::ClosePicker | Action::ClearRecents => {}
                }
            }

            // A modal layer never edits the document: the palette's keys
            // filter and dispatch, the sheet swallows them. `New` is the one
            // dispatched command that replaces the document by design.
            if modal_before && !matches!(dispatched, Some(Action::New)) {
                assert_eq!(app.text(), document_before, "{context}");
            }
        }
    }
}

#[test]
fn desktop_new_preserves_the_dirty_document_and_its_history() {
    use kern_shell::desktop::WindowCommand;
    let mut app = App::from_text(MockMetrics::monospace(), "one", 500., 250.).with_desktop();
    app.handle(Event::Text("x".into()));
    let original = app.text();
    assert!(app.is_dirty());
    let effects = app.handle(Event::Key(
        KeyEvent::new(Key::Char('n')).with(Modifiers::CTRL),
    ));
    assert!(effects.contains(&Effect::Window(WindowCommand::NewWindow)));
    assert_eq!(app.text(), original);
    assert!(app.state().can_undo());
    assert!(app.is_dirty());
}
