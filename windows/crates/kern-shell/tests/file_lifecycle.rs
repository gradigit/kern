//! File lifecycle: dialog round trips, save-point dirty tracking, the close
//! prompt and the atomic write.
//!
//! The host (dialog, message box, disk write) is absent here on purpose: the
//! app is a state machine, so each test drives it with the event a host would
//! send and asserts the effects it would execute.

mod common;

use common::{app, app_with, key, key_with, scratch, type_text};
use kern_shell::{shell_shortcut, App, Config, ConfirmChoice, Discard, Effect, Event, ShellAction};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent::new(key).with(Modifiers::CTRL)
}

fn ctrl_shift(key: Key) -> KeyEvent {
    KeyEvent::new(key).with(Modifiers::CTRL_SHIFT)
}

/// An app over a real file at `name` with `text`, for save round trips.
fn opened(name: &str, text: &str) -> (App<MockMetrics>, std::path::PathBuf) {
    let path = scratch(name);
    std::fs::write(&path, text).expect("write fixture");
    let app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open fixture");
    (app, path)
}

// -- shortcuts ------------------------------------------------------------

#[test]
fn shell_shortcuts_are_decided_in_one_place() {
    assert_eq!(
        shell_shortcut(ctrl(Key::Char('s'))),
        Some(ShellAction::Save)
    );
    assert_eq!(
        shell_shortcut(ctrl_shift(Key::Char('s'))),
        Some(ShellAction::SaveAs)
    );
    assert_eq!(
        shell_shortcut(ctrl(Key::Char('o'))),
        Some(ShellAction::Open)
    );
    // A plain key, Alt chords and unrelated Ctrl chords belong to the view.
    assert_eq!(shell_shortcut(KeyEvent::new(Key::Char('s'))), None);
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('s')).with(Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::NONE
        })),
        None
    );
    assert_eq!(shell_shortcut(ctrl(Key::Char('z'))), None);
}

// -- open dialog ----------------------------------------------------------

#[test]
fn ctrl_o_opens_the_dialog_and_the_returned_path_is_opened() {
    let (mut app, first) = opened("open-first.md", "first");
    let second = scratch("open-second.md");
    std::fs::write(&second, "second").expect("write fixture");

    assert_eq!(
        key_with(&mut app, Key::Char('o'), Modifiers::CTRL),
        vec![Effect::OpenDialog]
    );
    let effects = app.handle(Event::OpenPath(Some(second.clone())));
    assert!(effects.contains(&Effect::Repaint), "opening repaints");
    assert!(
        effects.contains(&Effect::SetTitle("open-second.md - Kern".into())),
        "opening retitles: {effects:?}"
    );
    assert_eq!(app.path(), Some(second.as_path()));
    assert_eq!(app.text(), "second");
    assert!(!app.is_dirty());

    // Cancelling changes nothing.
    assert_eq!(
        key_with(&mut app, Key::Char('o'), Modifiers::CTRL),
        vec![Effect::OpenDialog]
    );
    assert!(app.handle(Event::OpenPath(None)).is_empty());
    assert_eq!(app.path(), Some(second.as_path()));
    assert_eq!(app.text(), "second");
    // The first file was never touched.
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "first");
}

#[test]
fn opening_a_dirty_document_from_the_dialog_confirms_first() {
    let mut app = app_with("dirty", 320.0, 120.0);
    type_text(&mut app, "!");
    let path = scratch("open-dialog-dirty.md");
    std::fs::write(&path, "other").expect("write fixture");

    app.handle(Event::OpenRequested);
    assert_eq!(
        app.handle(Event::OpenPath(Some(path.clone()))),
        vec![Effect::ConfirmDiscard(Discard::Open(path.clone()))],
        "the returned path goes through the same dirty guard"
    );
    assert_eq!(
        app.text(),
        "!dirty",
        "nothing is discarded before the answer"
    );
    app.handle(Event::OpenDiscarding(path.clone()));
    assert_eq!(app.text(), "other");
    assert_eq!(app.path(), Some(path.as_path()));
}

// -- save as --------------------------------------------------------------

#[test]
fn ctrl_shift_s_opens_save_as_and_the_returned_path_becomes_the_document_path() {
    let mut app = app_with("draft", 320.0, 120.0);
    type_text(&mut app, "x");
    assert!(app.is_dirty());
    let path = scratch("save-as-target.md");

    assert_eq!(
        key_with(&mut app, Key::Char('s'), Modifiers::CTRL_SHIFT),
        vec![Effect::SaveAsDialog]
    );
    assert_eq!(app.path(), None, "no path until the dialog returns one");

    let effects = app.handle(Event::SaveAsPath(Some(path.clone())));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Save { path: saved, .. } if saved == &path)),
        "the returned path is saved: {effects:?}"
    );
    assert_eq!(
        app.path(),
        None,
        "the path changes only once the write is confirmed"
    );
    assert!(app.is_dirty(), "the save is not confirmed yet");

    app.handle(Event::Saved);
    assert!(!app.is_dirty());
    assert_eq!(app.path(), Some(path.as_path()));
    assert_eq!(app.title(), "save-as-target.md - Kern");
}

#[test]
fn cancelling_save_as_keeps_the_current_path() {
    let (mut app, path) = opened("save-as-cancel.md", "abc");
    assert_eq!(
        app.handle(Event::SaveAsRequested),
        vec![Effect::SaveAsDialog]
    );
    assert!(app.handle(Event::SaveAsPath(None)).is_empty());
    assert_eq!(app.path(), Some(path.as_path()));
    assert!(!app.is_dirty());
}

#[test]
fn save_without_a_path_asks_for_one() {
    let mut app = app(320.0, 120.0);
    assert_eq!(
        key_with(&mut app, Key::Char('s'), Modifiers::CTRL),
        vec![Effect::SaveAsDialog]
    );
    assert_eq!(app.path(), None);
}

// -- save point -----------------------------------------------------------

#[test]
fn dirty_is_exactly_the_difference_from_the_saved_text() {
    let (mut app, _path) = opened("save-point-exact.md", "abc");
    assert!(!app.is_dirty());

    type_text(&mut app, "x");
    assert!(app.is_dirty(), "an edit moves away from the save point");
    key(&mut app, Key::Backspace);
    assert!(
        !app.is_dirty(),
        "deleting the edit restores the saved text exactly"
    );

    type_text(&mut app, "x");
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert!(!app.is_dirty(), "undo back to the saved text is clean");
    app.handle(Event::Key(ctrl(Key::Char('y'))));
    assert!(app.is_dirty(), "redo away from the save point is dirty");
}

#[test]
fn a_confirmed_save_moves_the_save_point() {
    let (mut app, path) = opened("save-point-move.md", "abc");
    type_text(&mut app, "x");

    assert_eq!(
        key_with(&mut app, Key::Char('s'), Modifiers::CTRL),
        vec![Effect::Save {
            path: path.clone(),
            contents: b"xabc".to_vec(),
        }]
    );
    assert!(app.is_dirty(), "the save request claims nothing");
    app.handle(Event::Saved);
    assert!(!app.is_dirty());

    // The save point moved to "xabc": undo leaves it, redo returns.
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert!(app.is_dirty());
    app.handle(Event::Key(ctrl(Key::Char('y'))));
    assert!(!app.is_dirty());
}

#[test]
fn an_edit_during_a_pending_save_stays_dirty() {
    let (mut app, _path) = opened("save-point-pending.md", "abc");
    type_text(&mut app, "x");
    key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    // The host has not confirmed yet: type another character.
    type_text(&mut app, "y");
    app.handle(Event::Saved);
    assert!(
        app.is_dirty(),
        "the save point is the text the host wrote, not the text now"
    );
}

#[test]
fn a_failed_save_keeps_the_save_point_and_reports_once() {
    let (mut app, _path) = opened("save-point-failure.md", "abc");
    type_text(&mut app, "x");
    key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    let effects = app.handle(Event::SaveFailed("disk full".into()));
    assert!(effects
        .iter()
        .any(|effect| matches!(effect, Effect::ShowError(_))));
    assert!(app.is_dirty());
    assert_eq!(app.error(), Some("disk full"));
    // A stale confirmation for the failed write does nothing.
    assert!(app.handle(Event::Saved).is_empty());
    assert!(app.is_dirty());
}

// -- close prompt ---------------------------------------------------------

#[test]
fn a_clean_document_closes_immediately() {
    let mut app = app_with("clean", 320.0, 120.0);
    assert_eq!(app.handle(Event::Close), vec![Effect::Close]);
}

#[test]
fn a_dirty_document_asks_before_closing() {
    let mut app = app_with("dirty", 320.0, 120.0);
    type_text(&mut app, "!");
    assert_eq!(app.handle(Event::Close), vec![Effect::ConfirmClose]);
    // Cancel keeps the app and the work.
    assert!(app
        .handle(Event::CloseConfirmed(ConfirmChoice::Cancel))
        .is_empty());
    assert_eq!(app.text(), "!dirty");
    // Discard closes.
    assert_eq!(
        app.handle(Event::CloseConfirmed(ConfirmChoice::Discard)),
        vec![Effect::Close]
    );
}

#[test]
fn closing_can_save_first_and_closes_only_after_the_confirmation() {
    let (mut app, path) = opened("close-save.md", "abc");
    type_text(&mut app, "x");

    assert_eq!(app.handle(Event::Close), vec![Effect::ConfirmClose]);
    assert_eq!(
        app.handle(Event::CloseConfirmed(ConfirmChoice::Save)),
        vec![Effect::Save {
            path: path.clone(),
            contents: b"xabc".to_vec(),
        }]
    );
    assert_eq!(
        app.handle(Event::Saved),
        vec![
            Effect::SetTitle("close-save.md - Kern".into()),
            Effect::Repaint,
            Effect::Close
        ],
        "the window closes after the save is confirmed"
    );
    assert!(
        app.handle(Event::Saved).is_empty(),
        "nothing is left pending"
    );
    assert!(!app.is_dirty());
}

#[test]
fn closing_an_untitled_document_with_save_asks_for_a_path() {
    let mut app = app_with("draft", 320.0, 120.0);
    type_text(&mut app, "!");
    app.handle(Event::Close);
    assert_eq!(
        app.handle(Event::CloseConfirmed(ConfirmChoice::Save)),
        vec![Effect::SaveAsDialog]
    );
    // Cancelling the dialog abandons the close: the app stays.
    assert!(app.handle(Event::SaveAsPath(None)).is_empty());
    assert!(app.handle(Event::Saved).is_empty(), "no save was pending");
    assert!(app.is_dirty());

    // Choosing a path saves and then closes on confirmation.
    let path = scratch("close-save-as.md");
    app.handle(Event::Close);
    app.handle(Event::CloseConfirmed(ConfirmChoice::Save));
    let effects = app.handle(Event::SaveAsPath(Some(path.clone())));
    assert!(effects
        .iter()
        .any(|effect| matches!(effect, Effect::Save { path: saved, .. } if saved == &path)));
    assert_eq!(
        app.handle(Event::Saved),
        vec![
            Effect::SetTitle("close-save-as.md - Kern".into()),
            Effect::Repaint,
            // The saved path joins the recent files, persisted immediately.
            Effect::SaveConfig(Config {
                recent_files: vec![path.to_string_lossy().into_owned()],
                ..Config::default()
            }),
            Effect::Close
        ]
    );
    assert_eq!(app.path(), Some(path.as_path()));
}

#[test]
fn a_failed_save_during_close_keeps_the_window_open() {
    let (mut app, _path) = opened("close-save-failure.md", "abc");
    type_text(&mut app, "x");
    app.handle(Event::Close);
    app.handle(Event::CloseConfirmed(ConfirmChoice::Save));
    let effects = app.handle(Event::SaveFailed("read-only".into()));
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Close)),
        "a failed save must not close the window: {effects:?}"
    );
    assert!(app.is_dirty());

    // A manual retry saves but does not close: the user decides again.
    app.handle(Event::Key(ctrl(Key::Char('s'))));
    let effects = app.handle(Event::Saved);
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Close)),
        "a retry does not inherit the abandoned close: {effects:?}"
    );
    assert!(!app.is_dirty());
    // Now a clean close is immediate.
    assert_eq!(app.handle(Event::Close), vec![Effect::Close]);
}

#[test]
fn quit_is_the_confirmed_close() {
    let mut app = app_with("anything", 320.0, 120.0);
    assert_eq!(app.handle(Event::Quit), vec![Effect::Close]);
}

// -- regressions from the KU-win-018 reviews -------------------------------

/// F-TR-001 / F-AR-007: a close approved for save is not performed when edits
/// arrived while the write was in flight - the app asks again instead.
#[test]
fn a_close_approved_for_save_rechecks_dirty() {
    let (mut app, _path) = opened("close-during-write.md", "abc");
    type_text(&mut app, "x");
    key_with(&mut app, Key::Char('s'), Modifiers::CTRL); // write in flight
    type_text(&mut app, "y");
    app.handle(Event::Close);
    app.handle(Event::CloseConfirmed(ConfirmChoice::Save));
    let effects = app.handle(Event::Saved);
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Close)),
        "a later edit must not be closed over: {effects:?}"
    );
    assert!(
        effects.contains(&Effect::ConfirmClose),
        "ask again: {effects:?}"
    );
    assert!(app.is_dirty());
    assert_eq!(app.text(), "xyabc");
}

/// F-TR-002 / F-AR-008 / F-RR-002: a Save As chosen while a write is in flight
/// is queued; the document keeps its path until the new write is confirmed.
#[test]
fn save_as_during_a_pending_save_waits_for_the_write() {
    let (mut app, first) = opened("queued-first.md", "abc");
    type_text(&mut app, "x");
    key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    let second = scratch("queued-second.md");

    app.handle(Event::SaveAsRequested);
    let effects = app.handle(Event::SaveAsPath(Some(second.clone())));
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Save { .. })),
        "no second write before the first confirms: {effects:?}"
    );
    assert_eq!(app.path(), Some(first.as_path()));

    // The first write confirms: the queued path is written now.
    let effects = app.handle(Event::Saved);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Save { path: saved, .. } if saved == &second)),
        "the queued Save As writes after the first: {effects:?}"
    );
    assert_eq!(app.path(), Some(first.as_path()), "still the written file");
    assert!(!app.is_dirty());

    // The second write confirms: the document moves.
    app.handle(Event::Saved);
    assert_eq!(app.path(), Some(second.as_path()));
    assert!(!app.is_dirty());
}

/// F-TR-002 failure half: when the first write fails, the queued Save As is
/// dropped and the path stays on the file that was actually written.
#[test]
fn a_failed_write_drops_the_queued_save_as() {
    let (mut app, first) = opened("queued-fail-first.md", "abc");
    type_text(&mut app, "x");
    key_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    app.handle(Event::SaveAsRequested);
    app.handle(Event::SaveAsPath(Some(scratch("queued-fail-second.md"))));

    let effects = app.handle(Event::SaveFailed("locked".into()));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ShowError(_))),
        "the failure is reported: {effects:?}"
    );
    assert_eq!(app.path(), Some(first.as_path()));
    assert!(app.is_dirty(), "the document was not saved anywhere new");
}

/// F-AR-011: the last answer wins - Cancel of a second prompt cancels the
/// close an earlier prompt started.
#[test]
fn a_second_close_prompts_cancel_wins() {
    let (mut app, _path) = opened("double-prompt.md", "abc");
    type_text(&mut app, "x");
    app.handle(Event::Close);
    app.handle(Event::Close);
    app.handle(Event::CloseConfirmed(ConfirmChoice::Save));
    app.handle(Event::CloseConfirmed(ConfirmChoice::Cancel));
    let effects = app.handle(Event::Saved);
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Close)),
        "the cancel wins over the pending close: {effects:?}"
    );
    assert!(!app.is_dirty());
}

#[test]
fn external_changes_are_compared_with_saved_bytes_even_when_dirty() {
    for (i, bytes) in [
        b"plain\n".as_slice(),
        b"a\r\nb\n",
        b"\xff\xfeA\x00",
        b"\xef\xbb\xbftext",
        b"caf\xe9",
    ]
    .into_iter()
    .enumerate()
    {
        let path = scratch(&format!("disk-conflict-{i}.md"));
        std::fs::write(&path, bytes).unwrap();
        let mut editor = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).unwrap();
        type_text(&mut editor, "x");
        assert!(!editor.save_conflicts_with(&path).unwrap());
        let mut other = bytes.to_vec();
        *other.last_mut().unwrap() ^= 1;
        std::fs::write(&path, other).unwrap();
        assert!(editor.save_conflicts_with(&path).unwrap());
        assert!(!editor
            .save_conflicts_with(&path.with_extension("copy"))
            .unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(editor.save_conflicts_with(&path).unwrap());
    }
}

#[test]
fn conflict_check_streams_across_rope_and_file_boundaries() {
    let path = scratch("many-chunks.md");
    let original = "é 한글 🙂\n".repeat(2800);
    std::fs::write(&path, &original).unwrap();
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).unwrap();
    type_text(&mut app, "new text");
    assert!(!app.save_conflicts_with(&path).unwrap());
    let mut changed = original.into_bytes();
    let index = changed.len() - 1;
    changed[index] = b'!';
    std::fs::write(&path, changed).unwrap();
    assert!(app.save_conflicts_with(&path).unwrap());
    std::fs::write(&path, "short").unwrap();
    assert!(app.save_conflicts_with(&path).unwrap());
}

#[test]
fn declining_a_conflicting_save_abandons_close_and_allows_save_as() {
    let (mut app, path) = opened("conflict.md", "start");
    type_text(&mut app, "x");
    std::fs::write(&path, "other").unwrap();
    app.handle(Event::Close);
    app.handle(Event::CloseConfirmed(ConfirmChoice::Save));
    assert!(app.save_conflicts_with(&path).unwrap());
    assert!(app.handle(Event::SaveCancelled).is_empty());
    assert!(app.is_dirty());
    assert_eq!(app.text(), "xstart");
    let copy = scratch("conflict-copy.md");
    let effects = app.handle(Event::SaveAsPath(Some(copy.clone())));
    assert!(effects
        .iter()
        .any(|effect| matches!(effect, Effect::Save { .. })));
    std::fs::write(&copy, app.text()).unwrap();
    assert!(!app.handle(Event::Saved).contains(&Effect::Close));
    assert!(!app.is_dirty());
    assert!(!app.save_conflicts_with(&copy).unwrap());
    assert_eq!(std::fs::read(path).unwrap(), b"other");
}

#[test]
fn export_snapshot_is_independent_of_ongoing_typing_and_save() {
    let original = "Start\n\n*   one\n\n9. two\n9. three\n\n## [X] Next\n";
    let (mut app, path) = opened("source.md", original);
    let mut settings = app.config().clone();
    settings.gfm_extension_export_strategy = kern_shell::ExtensionExport::Lint;
    app.handle(Event::SettingsChanged(settings));
    type_text(&mut app, "!\n\n");
    let caret = app.state().caret();
    assert!(app.is_dirty());
    assert_eq!(
        app.handle(Event::ExportRequested),
        vec![Effect::ExportDialog]
    );
    let export = app.markdown_export();
    assert_eq!(
        export.suggested_path(),
        path.with_file_name("source - Export.md")
    );
    assert_eq!(app.state().caret(), caret);
    let dest = scratch("separate copy.md");
    let worker = std::thread::spawn(move || {
        export.write(&dest, &[]).unwrap();
        std::fs::read_to_string(dest).unwrap()
    });
    type_text(&mut app, "abc");
    assert_eq!(
        worker.join().unwrap(),
        "!\n\nStart\n\n- one\n\n9. two\n10. three\n\n- [x] Next\n"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert_eq!(app.path(), Some(path.as_path()));
    assert!(app.is_dirty());
    assert!(app.state().can_undo());
    let expected = format!("!\n\nabc{original}");
    assert_eq!(app.text(), expected);
    assert_eq!(
        app.handle(Event::Save),
        vec![Effect::Save {
            path,
            contents: expected.into_bytes()
        }]
    );
}

#[test]
fn export_protects_the_original_and_other_open_documents() {
    let (app, path) = opened("protected.md", "## [x] Original");
    let (other, second) = opened("other-open.md", "other");
    let mut request = app.markdown_export();
    request.set_style(kern_shell::ExportStyle::Portable);
    assert_ne!(app.config().export_options().style, request.style());
    for target in [
        path.clone(),
        path.parent().unwrap().join(".").join("protected.md"),
        second.clone(),
    ] {
        assert!(request
            .write(&target, std::slice::from_ref(&second))
            .is_err());
    }
    #[cfg(unix)]
    {
        let alias = scratch("aliased.md");
        std::os::unix::fs::symlink(&path, &alias).unwrap();
        assert!(request.write(&alias, &[]).is_err());
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), app.text());
    assert_eq!(std::fs::read_to_string(second).unwrap(), other.text());
}

#[test]
fn every_export_view_retains_utf16_crlf_and_reloads_its_defaults() {
    let path = scratch("wide-export.md");
    let bytes = |s: &str| {
        [0xfeff]
            .into_iter()
            .chain(s.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    std::fs::write(&path, bytes("## [x] Café\r\n\r\n9. a\r\n5. b\r\n")).unwrap();
    let mut app = App::open(MockMetrics::monospace(), &path, 320., 120.).unwrap();
    let config = Config {
        gfm_extension_export_strategy: kern_shell::ExtensionExport::Portable,
        ordered_list_numbering: kern_shell::OrderedNumbering::PreserveTyped,
        ..Default::default()
    };
    let settings = scratch("export.json");
    config.save(&settings).unwrap();
    let restored = Config::load(&settings);
    assert_eq!(restored.config, config);
    for (source, reveal) in [(false, false), (false, true), (true, false)] {
        app.handle(Event::SettingsChanged(Config {
            source_mode: source,
            reveal_syntax: reveal,
            ..restored.config.clone()
        }));
        assert_eq!(
            app.markdown_export().bytes(),
            bytes("## ☑ Café\r\n\r\n9. a\r\n5. b\r\n")
        );
        assert!(!app.is_dirty());
    }
}
