//! Quick open and the generic list overlay: open/close routing, filtering,
//! movement, accept/cancel through the host round trip, recents bookkeeping,
//! paint-plan geometry and seeded randomized invariants.
//!
//! Tests use isolated directories in the Cargo target tree.

mod common;

use std::path::{Path, PathBuf};

use common::app_with;
use kern_core::rng::SplitMix64;
use kern_shell::{
    recent_key, App, Config, Effect, Event, MouseEvent, MouseKind, PaintPlan, MAX_RECENT_FILES,
};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers, TextMetrics};

use common::scratch_dir;

/// Write `text` to `dir/name` (creating parents) and return the path.
fn file(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create fixture dir");
    }
    std::fs::write(&path, text).expect("write fixture");
    path
}

/// An app over `hello` whose settings remember `paths` as recent files, in
/// order.
fn app_with_recents(paths: &[PathBuf]) -> App<MockMetrics> {
    let config = Config {
        recent_files: paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        ..Config::default()
    };
    app_with("hello", 400.0, 240.0).with_config(config)
}

/// One key press with no modifier.
fn press(app: &mut App<MockMetrics>, key: Key) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key)))
}

/// One key press with modifiers.
fn press_with(app: &mut App<MockMetrics>, key: Key, modifiers: Modifiers) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key).with(modifiers)))
}

/// Type `text` as individual character keys.
fn type_query(app: &mut App<MockMetrics>, text: &str) {
    for ch in text.chars() {
        press(app, Key::Char(ch));
    }
}

/// The quick-open query, asserted open.
fn query(app: &App<MockMetrics>) -> String {
    app.quick_open()
        .expect("quick open is open")
        .query()
        .to_string()
}

/// The paths an effect list asks the host to open.
fn opened(effects: &[Effect]) -> Vec<PathBuf> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::OpenPath(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
}

/// Whether an effect list asks to persist the config.
fn saves(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::SaveConfig(_)))
}

// -- open, close, routing -------------------------------------------------

#[test]
fn desktop_palette_routes_recent_files_independently_of_ctrl_p() {
    let dir = scratch_dir("palette-recents");
    let a = file(&dir, "first/한글.md", "one");
    let b = file(&dir, "second/한글.md", "two");
    let missing = dir.join("deleted.md");
    let mut app = app_with_recents(&[a.clone(), missing, b.clone()]).with_desktop();
    app.set_config_read_only(true);
    app.handle(Event::Text("editing".into()));
    let before = app.text();
    let recents = app.config().recent_files.clone();
    let open_list = |app: &mut App<MockMetrics>| {
        app.handle(Event::CommandPaletteRequested);
        type_query(app, "Open recent file");
        let effects = press(app, Key::Enter);
        assert!(!effects
            .iter()
            .any(|e| matches!(e, Effect::QuickOpenDialog(_))));
        let list = app.quick_open().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list.query(), "");
        assert_eq!(list.selected_item().unwrap().id, a.to_string_lossy());
    };
    open_list(&mut app);
    type_query(&mut app, "second");
    assert_eq!(opened(&press(&mut app, Key::Enter)), [b]);
    assert!(!app.picker_open());
    open_list(&mut app);
    assert!(press_with(&mut app, Key::Char('p'), Modifiers::CTRL)
        .contains(&Effect::QuickOpenDialog(None)));
    assert!(!app.picker_open());
    assert_eq!(app.text(), before);
    assert!(app.is_dirty());
    assert_eq!(app.config().recent_files, recents);
    let mut empty = app_with_recents(&[]).with_desktop();
    empty.handle(Event::CommandPaletteRequested);
    assert!(!empty
        .command_palette()
        .unwrap()
        .items()
        .iter()
        .any(|i| i.id == "file.open-recent"));
}

#[test]
fn desktop_quick_open_chooses_a_single_neighbor_from_every_entry_point() {
    let mut app = app_with_recents(&[]).with_desktop();
    let ctrl_p = |app: &mut App<MockMetrics>| press_with(app, Key::Char('p'), Modifiers::CTRL);
    assert!(ctrl_p(&mut app).contains(&Effect::QuickOpenDialog(None)));
    assert!(!app.picker_open());
    for path in [
        PathBuf::from("report.md"),
        PathBuf::from("한 글").join("a.md"),
        std::env::temp_dir().join("other").join("next.md"),
    ] {
        app.open_text(path.clone(), "# Saved\n\nWork");
        let directory = std::env::current_dir()
            .unwrap()
            .join(&path)
            .parent()
            .unwrap()
            .to_owned();
        app.handle(Event::Text("Z".into()));
        assert!(app.is_dirty());
        let before = app.text();
        for how in 0..4 {
            let effects = match how {
                0 => ctrl_p(&mut app),
                1 => app.handle(Event::QuickOpenRequested),
                2 => {
                    app.handle(Event::OutlineRequested);
                    assert!(app.picker_open());
                    ctrl_p(&mut app)
                }
                _ => {
                    app.handle(Event::CommandPaletteRequested);
                    app.handle(Event::OverlayQueryChanged("quick open".into()));
                    app.handle(Event::OverlayAccept)
                }
            };
            assert!(
                effects.contains(&Effect::QuickOpenDialog(Some(directory.clone()))),
                "{effects:?}"
            );
            assert!(!app.picker_open());
            app.handle(Event::OpenPath(None));
            assert_eq!(app.text(), before);
            assert!(app.is_dirty());
            assert_eq!(app.path(), Some(path.as_path()));
        }
    }
}

#[test]
fn ctrl_p_opens_and_escape_closes_without_touching_the_document() {
    let dir = scratch_dir("open-close");
    let alpha = file(&dir, "alpha.md", "");
    let mut app = app_with_recents(&[alpha]);
    app.state_mut().set_caret(kern_view::Caret::before(3));
    let caret = app.state().caret();
    let document = app.text();

    let effects = press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    let overlay = app.quick_open().expect("Ctrl+P opens quick open");
    assert_eq!(overlay.query(), "");
    assert_eq!(overlay.items().len(), 1);
    assert!(effects.contains(&Effect::Repaint));
    assert!(opened(&effects).is_empty());

    let effects = press(&mut app, Key::Escape);
    assert!(app.quick_open().is_none());
    assert!(effects.contains(&Effect::Repaint));
    assert!(opened(&effects).is_empty());

    // Ctrl+P toggles what it opened.
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    assert!(app.quick_open().is_some());
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    assert!(app.quick_open().is_none());

    // The dedicated events drive the same state machine.
    app.handle(Event::QuickOpenRequested);
    assert!(app.quick_open().is_some());
    app.handle(Event::OverlayCancel);
    assert!(app.quick_open().is_none());

    assert_eq!(app.text(), document);
    assert_eq!(app.state().caret(), caret);
}

#[test]
fn reopening_after_a_filter_starts_at_the_first_row() {
    // F-AR-001 at the app level: filtering down to the last recent and
    // reopening must not leave that row selected - an immediate Enter would
    // open the wrong file.
    let dir = scratch_dir("reopen");
    let paths: Vec<PathBuf> = (0..10)
        .map(|index| file(&dir, &format!("row-{index:02}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    // `row-09.md`, not `row-09`: the filter haystack includes the directory
    // detail, whose scratch path embeds the process id. A pid containing a `9`
    // completes `row-09` from `row-00.md` + the directory, matching every row;
    // no `.md` follows the pid, so the extension keeps the query unique.
    type_query(&mut app, "row-09.md");
    assert_eq!(app.quick_open().unwrap().filtered(), [9]);
    press(&mut app, Key::Escape);
    assert!(app.quick_open().is_none());

    app.handle(Event::QuickOpenRequested);
    assert_eq!(app.quick_open().unwrap().query(), "");
    assert_eq!(app.quick_open().unwrap().selected(), Some(0));
    let effects = press(&mut app, Key::Enter);
    assert_eq!(opened(&effects), vec![paths[0].clone()]);
}

#[test]
fn enter_opens_the_selected_path_through_the_host_round_trip() {
    let dir = scratch_dir("accept");
    let alpha = file(&dir, "alpha.md", "alpha document");
    let beta = file(&dir, "sub/beta.md", "beta document");
    // Most recent first: beta is the first row.
    let mut app = app_with_recents(&[beta.clone(), alpha.clone()]);
    app.handle(Event::QuickOpenRequested);
    assert_eq!(
        app.quick_open().unwrap().selected_item().unwrap().id,
        beta.to_string_lossy()
    );

    // Arrow to alpha and accept it.
    press(&mut app, Key::Down);
    let effects = press(&mut app, Key::Enter);
    assert_eq!(opened(&effects), vec![alpha.clone()]);
    assert!(app.quick_open().is_none(), "accept closes the overlay");
    // The app has not opened anything yet: the host owns the open.
    assert_eq!(app.text(), "hello");

    // The host answers with the dialog's own event: the file opens and the
    // recents move it to the front.
    let effects = app.handle(Event::OpenPath(Some(alpha.clone())));
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(app.text(), "alpha document");
    assert_eq!(app.config().recent_files[0], alpha.to_string_lossy());
}

#[test]
fn accept_respects_the_dirty_guard() {
    let dir = scratch_dir("dirty");
    let other = file(&dir, "other.md", "other document");
    let mut app = app_with_recents(std::slice::from_ref(&other));
    app.handle(Event::Text("!".into()));
    assert!(app.is_dirty());

    app.handle(Event::QuickOpenRequested);
    let effects = press(&mut app, Key::Enter);
    assert_eq!(opened(&effects), vec![other.clone()]);

    // The host's open round trip asks before discarding, exactly like the
    // dialog's path.
    let effects = app.handle(Event::OpenPath(Some(other.clone())));
    assert_eq!(
        effects,
        vec![Effect::ConfirmDiscard(kern_shell::Discard::Open(
            other.clone()
        ))]
    );
    assert_eq!(
        app.text(),
        "!hello",
        "nothing is discarded before the answer"
    );

    // Confirmed: the file opens.
    let effects = app.handle(Event::OpenDiscarding(other.clone()));
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(app.text(), "other document");
}

#[test]
fn enter_with_no_selection_does_nothing() {
    let dir = scratch_dir("empty");
    let only = file(&dir, "only.md", "");
    let mut app = app_with_recents(&[only]);
    app.handle(Event::QuickOpenRequested);
    type_query(&mut app, "zzz");
    let effects = press(&mut app, Key::Enter);
    assert!(opened(&effects).is_empty());
    assert!(
        app.quick_open().is_some(),
        "the overlay stays for a new query"
    );

    // No recents at all: the overlay still opens, Enter still does nothing.
    let mut empty = app_with_recents(&[]);
    empty.handle(Event::QuickOpenRequested);
    assert_eq!(empty.quick_open().unwrap().items().len(), 0);
    let effects = press(&mut empty, Key::Enter);
    assert!(opened(&effects).is_empty());
    assert!(empty.quick_open().is_some());
}

#[test]
fn opening_a_document_closes_quick_open() {
    let dir = scratch_dir("open-closes");
    let path = file(&dir, "a.md", "document a");
    let mut app = app_with_recents(std::slice::from_ref(&path));
    app.handle(Event::QuickOpenRequested);
    assert!(app.quick_open().is_some());
    app.handle(Event::OpenPath(Some(path)));
    assert!(app.quick_open().is_none());
    assert_eq!(app.text(), "document a");
}

// -- query editing and movement -------------------------------------------

#[test]
fn query_editing_from_keys_text_and_events() {
    let dir = scratch_dir("query");
    let alpha = file(&dir, "alpha.md", "");
    let beta = file(&dir, "beta-Ω.md", "");
    let mut app = app_with_recents(&[alpha, beta]);
    app.handle(Event::QuickOpenRequested);

    type_query(&mut app, "al");
    assert_eq!(query(&app), "al");
    // The detail is part of the haystack, so a directory can match too: the
    // label match must rank first.
    assert_eq!(
        app.quick_open().unwrap().selected_item().unwrap().label,
        "alpha.md"
    );
    press(&mut app, Key::Backspace);
    assert_eq!(query(&app), "a");
    type_query(&mut app, "lpha beta");
    press_with(&mut app, Key::Backspace, Modifiers::CTRL);
    assert_eq!(query(&app), "alpha ");

    // The trusted-text path appends, dropping control characters.
    app.handle(Event::Text("be\nta".into()));
    assert_eq!(query(&app), "alpha beta");

    // The dedicated event replaces the whole query.
    app.handle(Event::OverlayQueryChanged("BETA-Ω".into()));
    assert_eq!(query(&app), "BETA-Ω");
    assert_eq!(app.quick_open().unwrap().len(), 1);

    // AltGr is text (Ctrl+Alt), not a chord: it types like a plain key.
    press_with(&mut app, Key::Char('@'), Modifiers::ALT_GR);
    assert_eq!(query(&app), "BETA-Ω@");

    // A shell shortcut the overlay does not own is swallowed, not typed.
    let before_shortcut = query(&app);
    press_with(&mut app, Key::Char('f'), Modifiers::CTRL);
    assert_eq!(query(&app), before_shortcut);
    assert!(app.find().is_none(), "find stays behind quick open");
}

#[test]
fn the_dedicated_query_event_is_one_line() {
    // F-AR-006: the event path agrees with the key and text paths.
    let dir = scratch_dir("control");
    let path = file(&dir, "a.md", "");
    let mut app = app_with_recents(&[path]);
    app.handle(Event::QuickOpenRequested);
    app.handle(Event::OverlayQueryChanged("a\nb\tc".into()));
    assert_eq!(query(&app), "abc");
}

#[test]
fn movement_wraps_and_pages_by_the_visible_rows() {
    let dir = scratch_dir("move");
    let paths: Vec<PathBuf> = (0..12)
        .map(|index| file(&dir, &format!("file-{index:02}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);

    assert_eq!(app.quick_open().unwrap().selected(), Some(0));
    press(&mut app, Key::Up);
    assert_eq!(app.quick_open().unwrap().selected(), Some(11), "Up wraps");
    press(&mut app, Key::Down);
    assert_eq!(app.quick_open().unwrap().selected(), Some(0), "Down wraps");

    // A page is however many rows the panel shows.
    let rows = app.paint_plan().overlay.expect("painted").rows.len();
    assert!((1..=10).contains(&rows));
    press(&mut app, Key::PageDown);
    assert_eq!(app.quick_open().unwrap().selected(), Some(rows % 12));
    press(&mut app, Key::PageUp);
    assert_eq!(app.quick_open().unwrap().selected(), Some(0));

    press(&mut app, Key::End);
    assert_eq!(app.quick_open().unwrap().selected(), Some(11));
    press(&mut app, Key::Home);
    assert_eq!(app.quick_open().unwrap().selected(), Some(0));

    // The dedicated move event is the same movement.
    app.handle(Event::OverlayMove(-1));
    assert_eq!(app.quick_open().unwrap().selected(), Some(11));
}

// -- recents --------------------------------------------------------------

#[test]
fn recents_are_recorded_on_open_and_save_and_persisted() {
    let dir = scratch_dir("recents");
    let first = file(&dir, "first.md", "one");
    let second = file(&dir, "second.md", "two");
    let third = dir.join("third.md");

    let mut app = app_with_recents(&[]);
    let effects = app.handle(Event::Open(first.clone()));
    assert_eq!(app.config().recent_files, [first.to_string_lossy()]);
    assert!(saves(&effects), "a new recent is persisted: {effects:?}");

    let effects = app.handle(Event::Open(second.clone()));
    assert_eq!(
        app.config().recent_files,
        [second.to_string_lossy(), first.to_string_lossy()]
    );
    assert!(saves(&effects));

    // Opening the first again moves it to the front without duplicating it.
    let effects = app.handle(Event::Open(first.clone()));
    assert_eq!(
        app.config().recent_files,
        [first.to_string_lossy(), second.to_string_lossy()]
    );
    assert!(saves(&effects));
    // It is already first: nothing changed, so nothing is written.
    let effects = app.handle(Event::Open(first.clone()));
    assert!(!saves(&effects), "{effects:?}");

    // Saving a document records its path too (Save As here: the current path
    // is already first).
    app.handle(Event::Text("x".into()));
    app.handle(Event::SaveAsPath(Some(third.clone())));
    let effects = app.handle(Event::Saved);
    assert!(saves(&effects), "the saved path is persisted: {effects:?}");
    assert_eq!(app.config().recent_files[0], third.to_string_lossy());

    // The config file round-trips the list.
    let config_path = dir.join("config.json");
    app.config().save(&config_path).expect("save config");
    let loaded = Config::load(&config_path);
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.config.recent_files, app.config().recent_files);
}

#[test]
fn missing_recents_are_kept_in_config_but_not_offered() {
    let dir = scratch_dir("missing");
    let existing = file(&dir, "exists.md", "");
    let missing = dir.join("never-created.md");
    let mut app = app_with_recents(&[missing.clone(), existing.clone()]);
    app.handle(Event::QuickOpenRequested);
    let ids: Vec<String> = app
        .quick_open()
        .unwrap()
        .items()
        .iter()
        .map(|item| item.id.clone())
        .collect();
    assert_eq!(ids, [existing.to_string_lossy().into_owned()]);
    // The config keeps the missing entry for when the file is back.
    assert_eq!(app.config().recent_files.len(), 2);
}

#[test]
fn a_read_only_settings_file_keeps_recents_in_memory_without_saving() {
    // F-TR-003: the read-only skip must be real, not just documented.
    let dir = scratch_dir("read-only");
    let path = file(&dir, "ro.md", "");
    let mut app = app_with_recents(&[]);
    app.set_config_read_only(true);
    let effects = app.handle(Event::Open(path.clone()));
    assert_eq!(app.config().recent_files, [path.to_string_lossy()]);
    assert!(
        !saves(&effects),
        "a read-only file is never saved over: {effects:?}"
    );
}

#[test]
fn clear_recent_files_forgets_them_in_config_and_in_quick_open() {
    // F-TR-008: the privacy action.
    let dir = scratch_dir("clear");
    let a = file(&dir, "a.md", "");
    let b = file(&dir, "b.md", "");
    let mut app = app_with_recents(&[a, b]);
    app.handle(Event::QuickOpenRequested);
    assert_eq!(app.quick_open().unwrap().items().len(), 2);
    let effects = app.handle(Event::ClearRecentFiles);
    assert!(app.config().recent_files.is_empty());
    assert!(app.quick_open().unwrap().items().is_empty());
    assert!(saves(&effects), "the cleared list is persisted");
    // Nothing left to forget: no second save.
    let effects = app.handle(Event::ClearRecentFiles);
    assert!(!saves(&effects));
}

#[test]
fn with_config_merges_recents_recorded_by_a_constructor_open() {
    // F-TR-007: `App::open` records before the host installs the settings.
    let dir = scratch_dir("with-config");
    let opened = file(&dir, "opened.md", "");
    let loaded = file(&dir, "loaded.md", "");
    let app = App::open(MockMetrics::monospace(), &opened, 400.0, 240.0)
        .expect("open")
        .with_config(Config {
            recent_files: vec![loaded.to_string_lossy().into_owned()],
            ..Config::default()
        });
    assert_eq!(
        app.config().recent_files,
        [opened.to_string_lossy(), loaded.to_string_lossy()]
    );
    // A loaded list that already holds the opened file does not duplicate it.
    let app = App::open(MockMetrics::monospace(), &opened, 400.0, 240.0)
        .expect("open")
        .with_config(Config {
            recent_files: vec![opened.to_string_lossy().into_owned()],
            ..Config::default()
        });
    assert_eq!(app.config().recent_files, [opened.to_string_lossy()]);
}

#[test]
fn the_recent_list_is_capped_and_deduped_by_key() {
    let dir = scratch_dir("cap");
    let paths: Vec<PathBuf> = (0..MAX_RECENT_FILES + 5)
        .map(|index| file(&dir, &format!("cap-{index}.md"), ""))
        .collect();
    // Loading a hand-edited file over the cap normalizes it.
    let mut app = app_with_recents(&paths);
    assert_eq!(app.config().recent_files.len(), MAX_RECENT_FILES);
    // Opening a file pushes the oldest out.
    app.handle(Event::Open(paths[MAX_RECENT_FILES + 4].clone()));
    assert_eq!(app.config().recent_files.len(), MAX_RECENT_FILES);
    assert_eq!(
        app.config().recent_files[0],
        paths[MAX_RECENT_FILES + 4].to_string_lossy()
    );
    // Dedupe really reaches the duplicate: a short list with an alternate
    // separator spelling at index 1 keeps the first spelling and drops the
    // second (F-TR-004: the old check only saw the cap).
    let first = app.config().recent_files[0].clone();
    let config = Config {
        recent_files: vec![
            first.clone(),
            first.replace('/', "\\"),
            "/unique.md".to_string(),
        ],
        ..Config::default()
    };
    let (config, warnings) = config.normalized();
    assert!(warnings.is_empty());
    assert_eq!(config.recent_files, [first, "/unique.md".to_string()]);
}

#[test]
fn a_coalesced_sheet_save_never_clobbers_recents() {
    // F-AR-002: a sheet change coalesces its save; a document open while the
    // sheet is open persists recents immediately; closing the sheet must not
    // write the older snapshot last.
    let dir = scratch_dir("coalesced");
    let a = file(&dir, "a.md", "aaa");
    let b = file(&dir, "b.md", "bbb");
    let mut app = app_with_recents(std::slice::from_ref(&a));
    press_with(&mut app, Key::Char(','), Modifiers::CTRL);
    assert!(app.settings_open());
    // One setting change: a save is now coalesced for the sheet close.
    press(&mut app, Key::Right);
    // Opening a document while the sheet is open persists its recents now.
    let open_effects = app.handle(Event::OpenPath(Some(b.clone())));
    let during: Vec<Config> = open_effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SaveConfig(config) => Some(config.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(during.len(), 1, "{open_effects:?}");
    assert_eq!(during[0].recent_files[0], b.to_string_lossy());

    // Closing the sheet flushes the coalesced save: it must carry the live
    // recents, not the snapshot taken before the open.
    let close_effects = press(&mut app, Key::Escape);
    assert!(!app.settings_open());
    let saved: Vec<Config> = close_effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SaveConfig(config) => Some(config.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(saved.len(), 1, "{close_effects:?}");
    assert_eq!(saved[0].recent_files, app.config().recent_files);
    assert_eq!(saved[0].recent_files[0], b.to_string_lossy());
    // The sheet's setting is in the same payload.
    assert_eq!(saved[0].theme, app.config().theme);
}

// -- filtering over real recent lists -------------------------------------

#[test]
fn duplicate_basenames_are_told_apart_by_their_directory() {
    let dir = scratch_dir("duplicates");
    let one = file(&dir, "one/notes.md", "");
    let two = file(&dir, "two-Ψ/notes.md", "");
    let mut app = app_with_recents(&[two.clone(), one.clone()]);
    app.handle(Event::QuickOpenRequested);
    let overlay = app.quick_open().unwrap();
    let labels: Vec<&str> = overlay
        .items()
        .iter()
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(labels, ["notes.md", "notes.md"]);
    let details: Vec<&str> = overlay
        .items()
        .iter()
        .map(|item| item.detail.as_deref().expect("a directory detail"))
        .collect();
    assert_ne!(details[0], details[1]);

    // A character only the second directory has narrows to it.
    type_query(&mut app, "Ψ");
    let overlay = app.quick_open().unwrap();
    assert_eq!(overlay.len(), 1, "{:?}", overlay.filtered());
    assert_eq!(overlay.selected_item().unwrap().id, two.to_string_lossy());
}

#[test]
fn unicode_names_and_case_insensitive_queries_filter() {
    let dir = scratch_dir("unicode");
    let café = file(&dir, "Notes/Été/Café-世界.md", "");
    let mut app = app_with_recents(&[café]);
    app.handle(Event::QuickOpenRequested);

    type_query(&mut app, "CAFÉ");
    assert_eq!(app.quick_open().unwrap().len(), 1);
    app.handle(Event::OverlayQueryChanged("世界".into()));
    assert_eq!(app.quick_open().unwrap().len(), 1);
    app.handle(Event::OverlayQueryChanged("不存在".into()));
    assert_eq!(app.quick_open().unwrap().len(), 0);

    // Match the fixture's own directory, independent of Cargo's target path.
    for query in ["notes\\été", "NOTES/ÉTÉ"] {
        app.handle(Event::OverlayQueryChanged(query.into()));
        assert_eq!(app.quick_open().unwrap().len(), 1, "{query}");
    }
}

// -- paint plan -----------------------------------------------------------

#[test]
fn paint_plan_has_rows_selection_counts_and_stays_in_the_client() {
    let dir = scratch_dir("paint");
    let paths: Vec<PathBuf> = (0..3)
        .map(|index| file(&dir, &format!("doc-{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let plan = app.paint_plan();
    let overlay = plan.overlay.expect("quick open paints");
    assert_eq!(overlay.total_count, 3);
    assert_eq!(overlay.filtered_count, 3);
    assert_eq!(overlay.rows.len(), 3);
    assert_eq!(overlay.rows.iter().filter(|row| row.selected).count(), 1);
    assert_eq!(overlay.rows.iter().position(|row| row.selected), Some(0));
    assert!(overlay.empty_message.is_none());
    assert!(!overlay.footer.is_empty());

    // Geometry: inside the client, rows stacking inside the panel.
    assert!(overlay.rect.x >= 0.0);
    assert!(overlay.rect.x + overlay.rect.width <= plan.width + 0.01);
    assert!(overlay.rect.y >= 0.0);
    assert!(overlay.rect.y + overlay.rect.height <= app.client_height() + 0.01);
    let mut last_y = overlay.query_y;
    for row in &overlay.rows {
        assert!(row.y > last_y, "rows stack top to bottom");
        assert!(row.height > 0.0);
        assert!(row.y + row.height <= overlay.rect.y + overlay.rect.height + 0.01);
        last_y = row.y;
    }
    assert!(overlay.footer_y > last_y);
    assert!(
        overlay.footer_y + app.state().metrics().line_height()
            <= overlay.rect.y + overlay.rect.height + 0.01
    );

    // No matches: no rows, one message, the counts still honest.
    type_query(&mut app, "zzz");
    let overlay = app.paint_plan().overlay.expect("still painted");
    assert!(overlay.rows.is_empty());
    assert_eq!(overlay.empty_message.as_deref(), Some("No matching files"));
    assert_eq!(overlay.filtered_count, 0);
    assert_eq!(overlay.total_count, 3);

    // No items at all: the other message.
    let mut empty = app_with_recents(&[]);
    empty.handle(Event::QuickOpenRequested);
    let overlay = empty.paint_plan().overlay.expect("painted");
    assert_eq!(overlay.empty_message.as_deref(), Some("No recent files"));
}

#[test]
fn long_paths_are_elided_to_the_panel() {
    let dir = scratch_dir("elide");
    let path = file(
        &dir,
        "a-very-long-directory-name-that-goes-on-and-on/and-another-level/and-one-more",
        "",
    );
    let path = path.with_file_name("a-file-with-a-long-name-too.md");
    std::fs::write(&path, "").expect("write fixture");
    let mut app = app_with_recents(&[path]);
    app.handle(Event::QuickOpenRequested);
    let plan = app.paint_plan();
    let overlay = plan.overlay.expect("painted");
    let metrics = app.state().metrics();
    let content = (overlay.rect.width - 16.0).max(0.0);
    let row = &overlay.rows[0];
    let detail = row.detail.as_deref().expect("a directory detail");
    assert!(
        detail.ends_with('…'),
        "the long directory is elided: {detail:?}"
    );
    assert!(metrics.run_advance(detail) <= content * 0.5 + 0.01);
    assert!(metrics.run_advance(&row.label) + metrics.run_advance(detail) <= content + 0.01);
}

#[test]
fn a_long_query_never_overlaps_the_count() {
    // F-TR-001/F-AR-005: marker + query + gap + count all fit the content.
    let dir = scratch_dir("query-budget");
    let path = file(&dir, "only.md", "");
    let mut app = app_with_recents(&[path]);
    app.handle(Event::QuickOpenRequested);
    let long = "x".repeat(200) + "e\u{301}👩🏽‍💻last";
    app.handle(Event::OverlayQueryChanged(long.clone()));
    let plan = app.paint_plan();
    let overlay = plan.overlay.expect("painted");
    let metrics = app.state().metrics();
    let content = (overlay.rect.width - 16.0).max(0.0);
    let marker = metrics.run_advance("> ");
    let gap = metrics.advance(' ').max(0.0);
    let query_width = metrics.run_advance(&overlay.query);
    let count_width = metrics.run_advance(&overlay.count);
    assert!(overlay.query.starts_with('…'), "{:?}", overlay.query);
    assert!(overlay.query.ends_with("e\u{301}👩🏽‍💻last"));
    assert_eq!(app.picker().unwrap().1.query(), long);
    assert!(
        marker + query_width + gap + count_width <= content + 0.01,
        "{marker} + {query_width} + {gap} + {count_width} > {content}"
    );
    assert_eq!(
        overlay.count,
        format!("{}/{}", overlay.filtered_count, overlay.total_count)
    );
}

#[test]
fn overlay_geometry_stays_in_the_client_at_every_size() {
    let dir = scratch_dir("geometry");
    let paths: Vec<PathBuf> = (0..5)
        .map(|index| file(&dir, &format!("g-{index}.md"), ""))
        .collect();
    let config = Config {
        recent_files: paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        ..Config::default()
    };
    for (width, height) in [(40.0, 30.0), (120.0, 80.0), (400.0, 240.0), (900.0, 700.0)] {
        let mut app = app_with("x", width, height).with_config(config.clone());
        app.handle(Event::QuickOpenRequested);
        let plan = app.paint_plan();
        let overlay = plan.overlay.expect("painted");
        assert!(overlay.rect.x >= 0.0, "{width}x{height}");
        assert!(overlay.rect.width >= 0.0, "{width}x{height}");
        assert!(
            overlay.rect.x + overlay.rect.width <= plan.width + 0.01,
            "{width}x{height}"
        );
        assert!(overlay.rect.y >= 0.0, "{width}x{height}");
        if overlay.rect.height <= height {
            assert!(
                overlay.rect.y + overlay.rect.height <= height + 0.01,
                "{width}x{height}: {} + {}",
                overlay.rect.y,
                overlay.rect.height
            );
        }
        assert!(overlay.query_y >= overlay.rect.y, "{width}x{height}");
        assert!(
            overlay.footer_y + app.state().metrics().line_height()
                <= overlay.rect.y + overlay.rect.height + 0.01,
            "{width}x{height}"
        );
        for row in &overlay.rows {
            assert!(row.y >= overlay.rect.y, "{width}x{height}");
            assert!(
                row.y + row.height <= overlay.rect.y + overlay.rect.height + 0.01,
                "{width}x{height}"
            );
        }
    }
}

#[test]
fn the_selected_row_scrolls_into_the_window() {
    let dir = scratch_dir("window");
    let paths: Vec<PathBuf> = (0..20)
        .map(|index| file(&dir, &format!("row-{index:02}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let first = app.paint_plan().overlay.expect("painted");
    let capacity = first.rows.len();
    assert!(capacity < 20, "the list is windowed: {capacity}");
    assert_eq!(first.rows[0].label, "row-00.md");

    // Walking past the window scrolls it, the selection staying visible.
    for _ in 0..capacity + 2 {
        press(&mut app, Key::Down);
    }
    let plan = app.paint_plan();
    let overlay = plan.overlay.expect("painted");
    let selected = app.quick_open().unwrap().selected().unwrap();
    assert!(
        overlay.rows.iter().any(|row| row.selected),
        "the selected row {selected} is in the window"
    );
    assert_ne!(overlay.rows[0].label, "row-00.md", "the window scrolled");
    for row in &overlay.rows {
        assert!(row.y + row.height <= overlay.rect.y + overlay.rect.height + 0.01);
    }
}

// -- modal stacking -------------------------------------------------------

#[test]
fn modal_stacking_sheet_over_quick_open_over_find() {
    let dir = scratch_dir("stacking");
    let alpha = file(&dir, "a.md", "");
    let mut app = app_with_recents(&[alpha]);

    // Quick open takes focus from the find bar but leaves it open.
    press_with(&mut app, Key::Char('f'), Modifiers::CTRL);
    assert!(app.find().is_some());
    assert!(app.find_focused());
    app.handle(Event::QuickOpenRequested);
    assert!(app.find().is_some());
    assert!(!app.find_focused());
    assert!(app.quick_open().is_some());

    // The sheet opens above quick open and takes the keyboard.
    press_with(&mut app, Key::Char(','), Modifiers::CTRL);
    assert!(app.settings_open());
    assert!(app.quick_open().is_some());
    let plan = app.paint_plan();
    assert!(plan.overlay.is_some() && plan.sheet.is_some() && plan.find.is_some());

    // Ctrl+P under the sheet is swallowed: quick open stays as it was.
    let before = query(&app);
    press_with(&mut app, Key::Char('p'), Modifiers::CTRL);
    assert!(app.settings_open());
    assert_eq!(query(&app), before);
    // The dedicated overlay events wait behind the sheet too.
    app.handle(Event::OverlayCancel);
    assert!(app.quick_open().is_some());

    // Escape closes the sheet only; quick open resumes.
    press(&mut app, Key::Escape);
    assert!(!app.settings_open());
    assert!(app.quick_open().is_some());
    press(&mut app, Key::Char('a'));
    assert_eq!(query(&app), "a");

    // Escape closes quick open; the find bar is still open (unfocused).
    press(&mut app, Key::Escape);
    assert!(app.quick_open().is_none());
    assert!(app.find().is_some());
    assert!(!app.find_focused());
}

// -- seeded randomized invariants -----------------------------------------

/// One random event for the quick-open driver.
fn random_overlay_event(rng: &mut SplitMix64, open: bool, query_len: usize) -> Event {
    const CHARS: [char; 12] = ['d', 'o', 'c', '-', '/', '\\', '0', '1', 'A', 'é', ' ', 'm'];
    if !open {
        return match rng.below(4) {
            0 => Event::QuickOpenRequested,
            _ => Event::Key(KeyEvent::new(Key::Char('p')).with(Modifiers::CTRL)),
        };
    }
    match rng.below(24) {
        0 => Event::OverlayQueryChanged(random_query(rng)),
        1 | 2 => Event::OverlayMove(rng.below(9) as i32 - 4),
        3 => Event::OverlayCancel,
        4 => Event::OverlayAccept,
        5 => Event::Key(KeyEvent::new(Key::Up)),
        6 => Event::Key(KeyEvent::new(Key::Down)),
        7 => Event::Key(KeyEvent::new(Key::PageUp)),
        8 => Event::Key(KeyEvent::new(Key::PageDown)),
        9 => Event::Key(KeyEvent::new(Key::Home)),
        10 => Event::Key(KeyEvent::new(Key::End)),
        11 => Event::Key(KeyEvent::new(Key::Backspace)),
        12 if query_len < 30 => Event::Key(KeyEvent::new(Key::Char(CHARS[rng.below(CHARS.len())]))),
        13 => Event::Key(KeyEvent::new(Key::Char('p')).with(Modifiers::CTRL)),
        14 => Event::Key(KeyEvent::new(Key::Escape)),
        15 => Event::Key(KeyEvent::new(Key::Enter)),
        16 => Event::Text("do".into()),
        17 => Event::Text("\n".into()),
        18 => Event::Wheel(30.0),
        19 => Event::Mouse(MouseEvent {
            kind: MouseKind::Down,
            x: 5.0,
            y: 5.0,
            modifiers: Modifiers::NONE,
        }),
        20 => Event::Clipboard(Some("x".into())),
        21 => Event::FindOpen,
        22 => Event::Key(KeyEvent::new(Key::Backspace).with(Modifiers::CTRL)),
        _ => Event::Key(KeyEvent::new(Key::Char('s')).with(Modifiers::CTRL)),
    }
}

/// A random short query from the filter alphabet.
fn random_query(rng: &mut SplitMix64) -> String {
    const CHARS: [char; 9] = ['d', 'o', 'c', '-', '/', '\\', 'A', 'é', '1'];
    (0..rng.below(10))
        .map(|_| CHARS[rng.below(CHARS.len())])
        .collect()
}

/// Handle one event like the host: dispatch the effects that open a path back
/// into the app (accepting the discard prompt when a dirty document blocks),
/// and return every effect produced.
fn run_event(app: &mut App<MockMetrics>, event: Event) -> Vec<Effect> {
    let mut all = app.handle(event);
    let mut pending: Vec<Effect> = all.clone();
    while let Some(effect) = pending.pop() {
        match effect {
            Effect::OpenPath(path) => {
                let nested = app.handle(Event::OpenPath(Some(path.clone())));
                if nested
                    .iter()
                    .any(|effect| matches!(effect, Effect::ConfirmDiscard(_)))
                {
                    let confirmed = app.handle(Event::OpenDiscarding(path));
                    all.extend(nested);
                    pending.extend(confirmed.clone());
                    all.extend(confirmed);
                } else {
                    pending.extend(nested.clone());
                    all.extend(nested);
                }
            }
            Effect::Save { .. } => {
                let nested = app.handle(Event::Saved);
                pending.extend(nested.clone());
                all.extend(nested);
            }
            _ => {}
        }
    }
    all
}

#[test]
fn seeded_randomized_overlay_events_keep_the_paint_and_config_invariants() {
    let dir = scratch_dir("seeded");
    let paths: Vec<PathBuf> = (0..8)
        .map(|index| {
            file(
                &dir,
                &format!("doc-{index}.md"),
                &format!("document {index}"),
            )
        })
        .collect();
    let mut rng = SplitMix64::new(0x5EED_0031);
    for round in 0..10 {
        let mut app = app_with_recents(&paths);
        for step in 0..80 {
            let open = app.quick_open().is_some();
            let query_len = app
                .quick_open()
                .map_or(0, |overlay| overlay.query().chars().count());
            let event = random_overlay_event(&mut rng, open, query_len);
            let context = format!("round {round} step {step}: {event:?}");
            let document = app.text();
            let caret = app.state().caret();
            let recents_before = app.config().recent_files.clone();
            let stayed_open = open;

            let effects = run_event(&mut app, event);
            let overlay_after = app.quick_open().is_some();

            // Recents: never empty entries, never duplicates, never over the
            // cap; a change is always handed to the host to persist.
            let recents = &app.config().recent_files;
            assert!(recents.len() <= MAX_RECENT_FILES, "{context}");
            let mut keys = Vec::new();
            for recent in recents {
                assert!(!recent.is_empty(), "{context}");
                let key = recent_key(recent);
                assert!(!keys.contains(&key), "{context}: duplicate {recent}");
                keys.push(key);
            }
            if recents != &recents_before {
                assert!(saves(&effects), "{context}: a recents change is saved");
            }

            // A modal overlay never edits the document under itself.
            if stayed_open && overlay_after {
                assert_eq!(app.text(), document, "{context}");
                assert_eq!(app.state().caret(), caret, "{context}");
            }

            // The paint plan agrees with the overlay state and is well formed.
            let plan: PaintPlan = app.paint_plan();
            match (app.quick_open(), &plan.overlay) {
                (None, None) => {}
                (Some(overlay), Some(paint)) => {
                    assert_eq!(paint.filtered_count, overlay.len(), "{context}");
                    assert_eq!(paint.total_count, overlay.items().len(), "{context}");
                    assert_eq!(paint.query, overlay.query(), "{context}");
                    assert!(!paint.footer.is_empty(), "{context}");
                    assert!(
                        paint.rows.iter().filter(|row| row.selected).count() <= 1,
                        "{context}"
                    );
                    if overlay.is_empty() {
                        assert!(paint.rows.is_empty(), "{context}");
                        assert!(paint.empty_message.is_some(), "{context}");
                    } else {
                        assert_eq!(
                            paint.rows.iter().filter(|row| row.selected).count(),
                            1,
                            "{context}"
                        );
                        assert!(paint.empty_message.is_none(), "{context}");
                        let selected = overlay.selected_item().expect("a selected item");
                        let row = paint.rows.iter().find(|row| row.selected).unwrap();
                        assert_eq!(row.label, selected.label, "{context}");
                    }
                    assert!(paint.rect.x >= 0.0, "{context}");
                    assert!(
                        paint.rect.x + paint.rect.width <= plan.width + 0.01,
                        "{context}"
                    );
                    let mut last_y = paint.query_y;
                    for row in &paint.rows {
                        assert!(row.y > last_y, "{context}");
                        assert!(row.height > 0.0, "{context}");
                        last_y = row.y;
                    }
                    assert!(paint.footer_y > last_y, "{context}");
                }
                (overlay, paint) => {
                    panic!("{context}: overlay {overlay:?} disagrees with paint {paint:?}")
                }
            }
            for line in &plan.lines {
                let mut last_x = f32::NEG_INFINITY;
                for run in &line.runs {
                    assert!(run.x.is_finite() && run.x >= last_x, "{context}");
                    assert!(run.width.is_finite() && run.width >= 0.0, "{context}");
                    last_x = run.x;
                }
            }
        }
    }
}

#[test]
fn recent_files_keep_the_directory_when_started_with_a_relative_filename() {
    let mut app = app_with_recents(&[]);
    let relative = PathBuf::from("project").join("notes.md");
    app.open_text(relative.clone(), "body");
    let expected = std::env::current_dir().unwrap().join(&relative);
    assert_eq!(app.config().recent_files, [expected.to_string_lossy()]);
    app.handle(Event::Save);
    app.handle(Event::Saved);
    assert_eq!(app.config().recent_files, [expected.to_string_lossy()]);
}
