//! Run through the same shortcuts and completion events as the Win32 dialogs.
use kern_shell::{App, Effect, Event, LinkChange, LinkDraft};
use kern_view::{Caret, Command, Key, KeyEvent, MockMetrics, Modifiers};

type Editor = App<MockMetrics>;

fn editor(text: &str, start: usize, end: usize) -> Editor {
    let mut app = App::from_text(MockMetrics::monospace(), text, 640., 360.);
    app.state_mut()
        .set_selection_ends(Caret::before(start), Caret::before(end));
    app
}

fn shortcut(image: bool) -> Event {
    let (key, mods) = if image {
        ('i', Modifiers::CTRL_SHIFT)
    } else {
        ('k', Modifiers::CTRL)
    };
    Event::Key(KeyEvent::new(Key::Char(key)).with(mods))
}

fn draft(app: &mut Editor, image: bool) -> Box<LinkDraft> {
    let effects = app.handle(shortcut(image));
    for effect in &effects {
        if let Effect::EditLink(draft) = effect {
            return draft.clone();
        }
    }
    panic!("no link editor {effects:?}");
}

fn change(label: &str, address: &str) -> LinkChange {
    LinkChange::Set {
        label: label.into(),
        address: address.into(),
    }
}

fn submit(app: &mut Editor, draft: Box<LinkDraft>, change: LinkChange) {
    let effects = app.handle(Event::LinkEdited(draft, change));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::ShowWarning(_))),
        "{effects:?}"
    );
    app.state().assert_invariants();
}

#[test]
fn insert_undo_and_redo_preserve_utf8_selection_and_heading_prefix() {
    let text = "# 소개";
    let mut app = editor(text, text.len(), 2);
    let selection = app.state().selection();
    let d = draft(&mut app, false);
    assert_eq!(d.label(), "소개");
    assert!(!d.image() && !d.existing());
    submit(
        &mut app,
        d,
        change("소개", "https://example.org/소개?q=x&b=y"),
    );
    let linked = "# [소개](https://example.org/소개?q=x&b=y)";
    assert_eq!(app.text(), linked);
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.state().selection(), selection);
    assert_eq!(app.text(), text);
    app.state_mut().apply(Command::Redo);
    assert_eq!(app.text(), linked);
}

#[test]
fn edit_and_unlink_preserve_the_original_formatted_label_and_title() {
    for (body, label) in [
        ("**Kern**", "Kern"),
        ("`]`", "]"),
        (r"one\]two", "one]two"),
        ("[strange]", "[strange]"),
    ] {
        let source = format!("[{body}](old \"Title\") after");
        let mut app = editor(&source, 1, 1);
        let d = draft(&mut app, false);
        assert_eq!((d.label(), d.address()), (label, "old"), "{body}");
        submit(&mut app, d, change(label, "new place"));
        assert_eq!(app.text(), format!("[{body}](<new place> \"Title\") after"));
        app.state_mut().set_caret(Caret::before(1));
        let d = draft(&mut app, false);
        submit(&mut app, d, LinkChange::Remove);
        assert_eq!(app.text(), format!("{body} after"));
    }
}

#[test]
fn collapsed_reference_dialog_replaces_the_suffix_and_undo_restores_it() {
    for prefix in ["", "!"] {
        let original = format!("{prefix}[Photo][] and [Photo]\n\n[Photo]: old.png");
        let mut app = editor(&original, 0, 0);
        let d = draft(&mut app, false);
        assert!(d.existing());
        assert_eq!(d.image(), !prefix.is_empty());
        submit(&mut app, d, change("New", "new.png"));
        assert_eq!(
            app.text(),
            format!("{prefix}[New](new.png) and [Photo]\n\n[Photo]: old.png")
        );
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), original);
    }
}

#[test]
fn reference_edit_detaches_one_occurrence_and_unchanged_ok_preserves_spelling() {
    let original = "[One][id] and [Two][id]\n\n[id]: path \"Shared\"";
    let mut app = editor(original, 2, 2);
    let d = draft(&mut app, false);
    assert!(d.existing());
    assert_eq!(d.address(), "path");
    let revision = app.state().index().revision();
    submit(&mut app, d.clone(), change("One", "path"));
    assert_eq!(app.state().index().revision(), revision);
    assert_eq!(app.text(), original);
    submit(&mut app, d, change("Changed", "local"));
    assert_eq!(
        app.text(),
        "[Changed](local \"Shared\") and [Two][id]\n\n[id]: path \"Shared\""
    );
}

#[test]
fn image_description_and_literal_path_survive_round_trip() {
    let mut app = editor("View ", 5, 5);
    let d = draft(&mut app, true);
    assert!(d.image() && !d.existing());
    submit(
        &mut app,
        d,
        change("서울 [가을]", "photos/Kern (100%25).png"),
    );
    assert_eq!(
        app.text(),
        r"View ![서울 \[가을\]](<photos/Kern (100%25).png>)"
    );
    app.state_mut().set_caret(Caret::before(5));
    let d = draft(&mut app, false);
    assert!(d.image() && d.existing());
    assert_eq!(d.label(), "서울 [가을]");
    submit(&mut app, d, change("", "other.png"));
    assert_eq!(app.text(), "View ![](other.png)");
}

#[test]
fn link_rejects_a_stale_reply_and_cancel_has_no_effect() {
    let mut app = editor("Label extra", 0, 5);
    let d = draft(&mut app, false);
    assert_eq!(app.text(), "Label extra");
    assert!(!app.is_dirty());
    app.state_mut().set_caret(Caret::before(1));
    let save = change("Label", "a");
    let events = app.handle(Event::LinkEdited(d.clone(), save.clone()));
    assert!(events.iter().any(|e| matches!(e, Effect::ShowWarning(_))));
    assert_eq!(app.text(), "Label extra");
    app.state_mut().apply(Command::Insert("x".into()));
    app.state_mut()
        .set_selection_ends(Caret::before(0), Caret::before(5));
    let events = app.handle(Event::LinkEdited(d, save));
    assert!(events.iter().any(|e| matches!(e, Effect::ShowWarning(_))));
    assert_eq!(app.text(), "Lxabel extra");
}

#[test]
fn selected_url_autofills_and_empty_label_defaults_to_address() {
    let url = "https://example.org";
    let mut app = editor(url, 0, url.len());
    let d = draft(&mut app, false);
    assert_eq!(d.address(), url);
    submit(&mut app, d, change("", url));
    assert_eq!(app.text(), format!("[{url}]({url})"));
    let mut app = editor("<one@example.org>", 3, 3);
    let d = draft(&mut app, false);
    assert_eq!(d.address(), "mailto:one@example.org");
    submit(&mut app, d, LinkChange::Remove);
    assert_eq!(app.text(), "one@example.org");
}

#[test]
fn invalid_input_cannot_split_the_document_or_erase_text() {
    let mut app = editor("one\ntwo", 0, 7);
    assert!(app
        .handle(shortcut(false))
        .iter()
        .any(|e| matches!(e, Effect::ShowWarning(_))));
    app.state_mut().set_caret(Caret::before(1));
    for address in ["", "  ", "a\0b", "a\nb"] {
        let d = draft(&mut app, false);
        let effects = app.handle(Event::LinkEdited(d, change("label", address)));
        assert!(effects.iter().any(|e| matches!(e, Effect::ShowWarning(_))));
        assert_eq!(app.text(), "one\ntwo");
    }
}

#[test]
fn link_and_image_dialogs_keep_long_fields_and_surrogate_pairs_intact() {
    let label = format!("{}🎨끝", "a".repeat(31_999));
    let address = format!("{}📂/notes.md", "b".repeat(32_766));
    for image in [false, true] {
        let mut app = editor(&label, 0, label.len());
        let d = draft(&mut app, image);
        assert_eq!(d.label(), label);
        submit(&mut app, d, change(&label, &address));
        let prefix = if image { "!" } else { "" };
        let expected = format!("{prefix}[{label}]({address})");
        assert_eq!(app.text(), expected);
        app.state_mut().set_caret(Caret::before(2));
        let reopened = draft(&mut app, image);
        assert!(reopened.existing());
        assert_eq!(reopened.label(), label);
        assert_eq!(reopened.address(), address);
        submit(&mut app, reopened, change("Edited", &address));
        assert_eq!(app.text(), format!("{prefix}[Edited]({address})"));
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), expected);
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), label);
    }
}

#[test]
fn selecting_a_large_multiline_document_reports_the_single_line_rule() {
    let source = "Short\n".repeat(22_000);
    let mut app = editor(&source, 0, source.len());
    let effects = app.handle(shortcut(false));
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::ShowWarning(message) if message.contains("one line"))
    ));
    assert!(effects
        .iter()
        .all(|effect| !matches!(effect, Effect::EditLink(_))));
    assert_eq!(app.text(), source);
}
