//! Link interaction: the Ctrl+click policy, the URL policy table and the
//! status message a refused link leaves behind.

mod common;

use common::{app_with, scratch};
use kern_shell::{
    link_click_opens, link_policy, link_scheme, link_scheme_allowed, open_url_for, App, Effect,
    Event, LinkPolicy, MouseEvent, MouseKind, ALLOWED_LINK_SCHEMES,
};
use kern_view::{Caret, LinkInfo, MockMetrics, Modifiers};

/// Send one link click at `offset`.
fn click(app: &mut App<MockMetrics>, offset: usize, modifiers: Modifiers) -> Vec<Effect> {
    app.handle(Event::LinkClick { offset, modifiers })
}

/// One mouse press at a client point.
fn mouse(app: &mut App<MockMetrics>, x: f32, y: f32, modifiers: Modifiers) -> Vec<Effect> {
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x,
        y,
        modifiers,
    }))
}

/// The status line's message item, if one is shown.
fn status_message(app: &App<MockMetrics>) -> Option<String> {
    app.paint_plan()
        .status
        .expect("status line")
        .items
        .into_iter()
        .find_map(|(label, value)| (label == "message").then_some(value))
}

/// The link at `offset`, which the test knows exists.
fn link_at(app: &App<MockMetrics>, offset: usize) -> LinkInfo {
    app.state().link_at(offset).expect("a link at the offset")
}

#[test]
fn ctrl_click_opens_an_allowed_link_without_moving_the_caret() {
    let mut app = app_with("see [docs](https://example.com/x) now", 400.0, 200.0);
    let offset = app.text().find("docs").expect("label");
    let effects = click(&mut app, offset, Modifiers::CTRL);
    assert_eq!(
        effects,
        vec![Effect::OpenUrl("https://example.com/x".to_string())]
    );
    assert_eq!(app.state().caret().offset, 0, "opening is not a caret move");
    assert_eq!(status_message(&app), None);
}

#[test]
fn a_plain_click_places_the_caret_and_a_plain_link_click_does_nothing() {
    let mut app = app_with("see [docs](https://example.com/x) now", 400.0, 200.0);
    let offset = app.text().find("docs").expect("label");
    // A LinkClick without the modifier is not the link gesture: the caller
    // that wants caret placement sends the mouse event.
    assert!(click(&mut app, offset, Modifiers::NONE).is_empty());
    assert_eq!(app.state().caret().offset, 0);

    let effects = mouse(&mut app, 40.0, 5.0, Modifiers::NONE);
    assert!(effects.contains(&Effect::Repaint));
    assert_ne!(app.state().caret().offset, 0, "the click placed the caret");
}

#[test]
fn ctrl_click_off_a_link_does_nothing() {
    let mut app = app_with("[docs](https://example.com) plain", 400.0, 200.0);
    let offset = app.text().find("plain").expect("plain text");
    let effects = click(&mut app, offset, Modifiers::CTRL);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(status_message(&app), None);
    // An undefined reference has no link either, so it opens nothing.
    let mut app = app_with("[x][missing]", 400.0, 200.0);
    assert!(click(&mut app, 1, Modifiers::CTRL).is_empty());
}

#[test]
fn ctrl_click_through_the_mouse_opens_the_link_under_the_pointer() {
    let mut app = app_with("see [docs](https://example.com/x) now", 400.0, 200.0);
    // Find the pixel x of the label with a plain click first, then require
    // that point to be on a link and open it with Ctrl.
    mouse(&mut app, 45.0, 5.0, Modifiers::NONE);
    let caret = app.state().caret().offset;
    assert!(
        app.state().link_at(caret).is_some(),
        "the probe point landed on the link (caret {caret})"
    );
    let effects = mouse(&mut app, 45.0, 5.0, Modifiers::CTRL);
    assert!(
        effects.contains(&Effect::OpenUrl("https://example.com/x".to_string())),
        "{effects:?}"
    );
    assert_eq!(
        app.state().caret().offset,
        caret,
        "Ctrl+click kept the caret"
    );
}

#[test]
fn ctrl_click_in_blank_space_opens_nothing() {
    // The layout clamps an off-text y to the nearest line: without the
    // line-box and x-bounds check this would open the link from a gap.
    let text = "para\n\n[link](https://x.example)\n";
    let mut app = app_with(text, 400.0, 200.0);
    let plan = app.paint_plan();
    let link_line = plan
        .lines
        .iter()
        .find(|line| line.runs.iter().any(|run| run.text.contains("link")))
        .expect("the link line");
    let first = &plan.lines[0];
    let gap_y = (first.y + first.height + link_line.y) / 2.0;
    if gap_y > first.y + first.height && gap_y < link_line.y {
        let effects = mouse(&mut app, 2.0, gap_y, Modifiers::CTRL);
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::OpenUrl(_))),
            "a gap click opens nothing: {effects:?}"
        );
    }
    // Below all text but inside the editor viewport.
    let last = plan.lines.last().expect("a line");
    let below = last.y + last.height + 4.0;
    if below < plan.height {
        let effects = mouse(&mut app, 2.0, below, Modifiers::CTRL);
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::OpenUrl(_))),
            "a click below the text opens nothing: {effects:?}"
        );
    }
    // The link itself still opens at its own line.
    let x = link_line
        .runs
        .iter()
        .find(|run| run.text.contains("link"))
        .expect("a link run")
        .x
        + 2.0;
    let effects = mouse(
        &mut app,
        x,
        link_line.y + link_line.height / 2.0,
        Modifiers::CTRL,
    );
    assert!(
        effects.contains(&Effect::OpenUrl("https://x.example".to_string())),
        "{effects:?}"
    );
}

#[test]
fn an_image_widget_is_clickable_over_its_whole_span() {
    // The mock widget advance is 24 px: both halves must target the image.
    let text = "![alt](https://img.example/pic.png)\n";
    let mut app = app_with(text, 400.0, 200.0);
    for x in [2.0, 12.0, 22.0] {
        let effects = mouse(&mut app, x, 5.0, Modifiers::CTRL);
        assert!(
            effects.contains(&Effect::OpenUrl("https://img.example/pic.png".to_string())),
            "x={x}: {effects:?}"
        );
    }
    // A nested image targets the image, not the enclosing link.
    let text = "[![alt](https://img.example/pic.png)](https://outer.example)\n";
    let mut app = app_with(text, 400.0, 200.0);
    let end = app.state().byte_len();
    app.state_mut().set_caret(Caret::after(end));
    for x in [2.0, 12.0, 22.0] {
        let effects = mouse(&mut app, x, 5.0, Modifiers::CTRL);
        assert!(
            effects.contains(&Effect::OpenUrl("https://img.example/pic.png".to_string())),
            "nested x={x}: {effects:?}"
        );
    }
}

#[test]
fn the_status_row_owns_its_clicks() {
    // The link sits on the last line: a clamped status-row click would hit it.
    let text = "first line\n[link](https://x.example)\n";
    let mut app = app_with(text, 400.0, 200.0);
    let status_y = app.paint_plan().status.expect("status line").rect.y;
    let caret = app.state().caret();
    let effects = mouse(&mut app, 2.0, status_y + 2.0, Modifiers::NONE);
    assert!(
        effects.is_empty(),
        "a status click does nothing: {effects:?}"
    );
    assert_eq!(app.state().caret(), caret, "the caret did not move");
    let effects = mouse(&mut app, 2.0, status_y + 2.0, Modifiers::CTRL);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(_))),
        "a status-row Ctrl+click opens nothing: {effects:?}"
    );
    assert_eq!(app.state().caret(), caret);
}

#[test]
fn a_status_row_click_does_not_focus_the_find_bar() {
    let mut app = app_with("alpha\n", 400.0, 200.0);
    app.handle(Event::FindOpen);
    // A click in the editor drops the find bar's focus.
    mouse(&mut app, 2.0, 2.0, Modifiers::NONE);
    assert!(!app.find_focused());
    let plan = app.paint_plan();
    let find = plan.find.expect("find strip");
    let status = plan.status.expect("status line");
    assert!(status.rect.y >= find.y + find.height);
    let effects = mouse(&mut app, 2.0, status.rect.y + 2.0, Modifiers::NONE);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(!app.find_focused(), "the status row is not a find field");
    // A click inside the find strip still focuses it.
    let effects = mouse(&mut app, 2.0, find.y + 2.0, Modifiers::NONE);
    assert!(effects.contains(&Effect::Repaint));
    assert!(app.find_focused());
}

#[test]
fn the_settings_sheet_captures_link_clicks() {
    let mut app = app_with("[x](https://x.example)\n", 400.0, 200.0);
    app.handle(Event::SettingsOpen);
    let effects = click(&mut app, 1, Modifiers::CTRL);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(_))),
        "{effects:?}"
    );
}

#[test]
fn schemes_are_allowlisted_case_insensitively() {
    for url in [
        "http://example.com",
        "https://example.com",
        "https://example.com/path?q=1#frag",
        "mailto:user@example.com",
        "mailto:user@example.com?subject=hi",
        "HTTPS://EXAMPLE.COM",
        "MailTo:user@example.com",
        "  https://example.com  ",
    ] {
        assert!(link_scheme_allowed(url), "{url}");
    }
    for url in [
        "file:///C:/Windows/System32/calc.exe",
        "FILE://server/share/doc.md",
        "javascript:alert(1)",
        "data:text/html,hi",
        "ftp://example.com",
        "www.example.com",
        "docs/readme.md",
        "",
        "1http://example.com",
        " http ://example.com",
        // Degenerate shapes the scheme alone would accept.
        "http:",
        "http://",
        "http:/example.com",
        "http:example.com",
        "http:\\example.com",
        "http:///path",
        "https://",
        "mailto:",
        "mailto:?subject=x",
        // Characters Win32 cannot take unambiguously.
        "http://example.com\u{0}file:///c:/x",
        "http://example.com \"quoted\"",
        "http://exa\tmple.com",
    ] {
        assert!(!link_scheme_allowed(url), "{url:?}");
    }
    assert_eq!(link_scheme("https://x"), Some("https"));
    assert_eq!(link_scheme("mailto:a@b"), Some("mailto"));
    assert_eq!(link_scheme("file:///c:/x"), Some("file"));
    assert_eq!(link_scheme("no/scheme:here"), None);
    assert_eq!(link_scheme("no-colon"), None);
    assert_eq!(ALLOWED_LINK_SCHEMES, ["http", "https", "mailto"]);
}

#[test]
fn the_policy_table_names_each_refusal() {
    assert_eq!(link_policy("https://x.example/a"), LinkPolicy::Allowed);
    assert_eq!(link_policy("mailto:a@b.c"), LinkPolicy::Allowed);
    assert_eq!(link_policy("notes.md"), LinkPolicy::NoScheme);
    assert_eq!(link_policy(""), LinkPolicy::NoScheme);
    assert_eq!(link_policy("file:///x"), LinkPolicy::UnsupportedScheme);
    assert_eq!(
        link_policy("javascript:alert(1)"),
        LinkPolicy::UnsupportedScheme
    );
    assert_eq!(link_policy("http:"), LinkPolicy::MissingHost);
    assert_eq!(link_policy("http://"), LinkPolicy::MissingHost);
    assert_eq!(link_policy("http:example.com"), LinkPolicy::MissingHost);
    assert_eq!(link_policy("mailto:"), LinkPolicy::InvalidAddress);
    assert_eq!(link_policy("mailto:?subject=x"), LinkPolicy::InvalidAddress);
    assert_eq!(
        link_policy("http://example.com\u{0}"),
        LinkPolicy::InvalidCharacters
    );
    assert_eq!(
        link_policy("http:\\example.com"),
        LinkPolicy::InvalidCharacters
    );
}

#[test]
fn the_link_gesture_is_plain_ctrl() {
    assert!(link_click_opens(Modifiers::CTRL));
    assert!(!link_click_opens(Modifiers::NONE));
    assert!(!link_click_opens(Modifiers::SHIFT));
    // Ctrl+Shift+click still extends the selection; Ctrl+Alt is AltGr.
    assert!(!link_click_opens(Modifiers::CTRL_SHIFT));
    assert!(!link_click_opens(Modifiers::ALT_GR));
}

#[test]
fn a_refused_scheme_reports_a_status_message_instead_of_opening() {
    for (target, needle) in [
        ("file:///C:/Windows/System32/calc.exe", "file"),
        ("javascript:alert(1)", "javascript"),
        ("notes.md", "no scheme"),
        ("http:", "missing host"),
        ("mailto:", "invalid mail address"),
    ] {
        let text = format!("[x]({target})\n");
        let mut app = app_with(&text, 400.0, 200.0);
        let offset = text.find('x').expect("label");
        let effects = click(&mut app, offset, Modifiers::CTRL);
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::OpenUrl(_))),
            "{target}: {effects:?}"
        );
        assert!(effects.contains(&Effect::Repaint), "{target}: {effects:?}");
        let message = status_message(&app).unwrap_or_else(|| panic!("{target}: no message"));
        assert!(
            message.contains(needle),
            "{target}: message {message:?} names the reason"
        );
    }
}

#[test]
fn a_later_allowed_click_clears_the_refusal_message() {
    let mut app = app_with(
        "[bad](file:///x) then [good](https://example.com)\n",
        400.0,
        200.0,
    );
    let bad = app.text().find("bad").expect("bad label");
    let effects = click(&mut app, bad, Modifiers::CTRL);
    assert!(effects.contains(&Effect::Repaint));
    assert!(status_message(&app).is_some());
    let good = app.text().find("good").expect("good label");
    let effects = click(&mut app, good, Modifiers::CTRL);
    assert!(
        effects.contains(&Effect::OpenUrl("https://example.com".to_string())),
        "{effects:?}"
    );
    assert_eq!(status_message(&app), None, "the stale message is gone");
}

#[test]
fn a_document_edit_clears_the_refusal_message() {
    let mut app = app_with("[bad](file:///x)\n", 400.0, 200.0);
    let bad = app.text().find("bad").expect("bad label");
    click(&mut app, bad, Modifiers::CTRL);
    assert!(status_message(&app).is_some());
    app.handle(Event::Text("typed".to_string()));
    assert_eq!(status_message(&app), None);
}

#[test]
fn opening_a_document_clears_the_refusal_message() {
    let path = scratch("link-open-clears.md");
    std::fs::write(&path, "another document").expect("write fixture");
    let mut app = app_with("[bad](file:///x)\n", 400.0, 200.0);
    let bad = app.text().find("bad").expect("bad label");
    click(&mut app, bad, Modifiers::CTRL);
    assert!(status_message(&app).is_some());
    app.handle(Event::Open(path));
    assert_eq!(status_message(&app), None);
}

#[test]
fn only_an_email_autolink_becomes_mailto() {
    // <user@example.com>: the label is the address itself.
    let app = app_with("<user@example.com>\n", 400.0, 200.0);
    assert_eq!(open_url_for(&link_at(&app, 2)), "mailto:user@example.com");

    // A relative destination that merely contains '@' is not an address:
    // its label differs from the destination.
    for text in ["[icon](logo@2x.png)\n", "[x](notes@home.md)\n"] {
        let app = app_with(text, 400.0, 200.0);
        let link = link_at(&app, text.find('[').expect("bracket") + 2);
        let url = open_url_for(&link);
        assert!(
            !url.starts_with("mailto:"),
            "{text:?} must not become a mail: {url:?}"
        );
        assert!(!link_scheme_allowed(&url), "{text:?}: {url:?}");
    }

    // A destination with a scheme is kept exactly.
    let app = app_with("[x](https://x)\n", 400.0, 200.0);
    assert_eq!(open_url_for(&link_at(&app, 1)), "https://x");
}

#[test]
fn a_bare_email_autolink_opens_as_mailto() {
    let mut app = app_with("<user@example.com>\n", 400.0, 200.0);
    let effects = click(&mut app, 2, Modifiers::CTRL);
    assert!(
        effects.contains(&Effect::OpenUrl("mailto:user@example.com".to_string())),
        "{effects:?}"
    );
}

#[test]
fn a_confirmed_save_repaints_the_status_row() {
    let path = scratch("save-repaint.md");
    std::fs::write(&path, "abc").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 400.0, 200.0).expect("open");
    app.handle(Event::Text("x".into()));
    assert!(app.status_info().dirty);
    app.handle(Event::Save);
    let effects = app.handle(Event::Saved);
    assert!(
        effects.contains(&Effect::Repaint),
        "the status row follows the save: {effects:?}"
    );
    assert!(!app.status_info().dirty);
}

#[test]
fn reference_and_autolink_targets_open() {
    let text = "[ref][r] and <https://auto.example>\n\n[r]: https://ref.example\n";
    let mut app = app_with(text, 400.0, 200.0);
    let ref_offset = text.find("ref").expect("reference label");
    let effects = click(&mut app, ref_offset, Modifiers::CTRL);
    assert!(effects.contains(&Effect::OpenUrl("https://ref.example".to_string())));

    let auto_offset = text.find("https://auto").expect("autolink");
    let effects = click(&mut app, auto_offset, Modifiers::CTRL);
    assert!(effects.contains(&Effect::OpenUrl("https://auto.example".to_string())));
}

#[test]
fn all_stress_fixture_contents_links_jump_to_the_heading_and_never_launch_a_program() {
    let text = include_str!("../../../../test-fixtures/stress-test.md");
    let mut app = app_with(text, 560.0, 120.0);
    let mut count = 0;
    for (offset, _) in text.match_indices("](#") {
        let before = app.state().caret();
        let effects = click(&mut app, offset - 1, Modifiers::CTRL);
        assert!(effects.contains(&Effect::Repaint), "link at {offset}");
        assert!(!effects.iter().any(|e| matches!(e, Effect::OpenUrl(_))));
        assert_ne!(
            app.state().caret(),
            before,
            "link at {offset} {:?}",
            status_message(&app)
        );
        assert!(app.state().caret().offset > offset);
        assert!(status_message(&app).is_none());
        let rect = app.state().caret_rect().unwrap();
        assert!(rect.y >= app.state().scroll());
        assert!(rect.bottom() <= app.state().scroll() + app.state().viewport_height());
        count += 1;
    }
    assert_eq!(count, 15);
    assert!(!app.is_dirty());
    assert_eq!(app.text(), text);
}

#[test]
fn fragments_resolve_unicode_inline_styles_and_duplicate_names_after_edits() {
    for (slug, expected) in [
        ("%ED%95%9C%EA%B8%80%20plan", "한글"),
        ("section", "Section!"),
        ("section-1", "Section-1"),
        ("section-2", "Section?"),
        ("named_title", "Named_title"),
    ] {
        let text = format!("[jump](#{slug})\n\n## [ ] **한글** Plan\n\n# Section!\n\n## Section-1\n\n> ## Section?\n\nNamed_title\n===\n");
        let mut app = app_with(&text, 400.0, 100.0);
        app.handle(Event::Text("前言\n\n".into()));
        let effects = click(&mut app, "前言\n\n[j".len(), Modifiers::CTRL);
        assert!(!effects.iter().any(|e| matches!(e, Effect::OpenUrl(_))));
        assert_eq!(
            app.state().caret().offset,
            app.text().rfind(expected).unwrap(),
            "{slug}"
        );
        assert!(app.is_dirty());
    }
}

#[test]
fn mac_heading_ids_take_precedence_over_older_windows_aliases() {
    for (fragment, expected) in [
        ("teamnotes-plan", "Team_Notes"),
        ("team_notes--plan", "Team_Notes"),
        ("teamnotes-plan-1", "TeamNotes"),
        ("teamnotes---plan", "TeamNotes"),
        ("beta", "B_eta"),
        ("beta-1", "Beta!"),
        // The first Mac id wins even when two heading bases can make it.
        ("beta-2", "Beta?"),
        ("beta-3", "Beta-3"),
        // The old and new spellings both resolve this heading.
        ("x--y", "X--Y"),
        ("x-y", "X--Y"),
        ("café", "Cafe\u{301}"),
        ("Cafe%CC%81", "Cafe\u{301}"),
        ("हिन्दी", "हिन्दी"),
        ("끝-계획", "---끝"),
    ] {
        let text = format!(
            "[jump](#{fragment})\n\n# Team_Notes — Plan\n\n## TeamNotes---Plan\n\n# B_eta\n\n# Beta!\n\n# Beta?\n\n# Beta-3\n\n# X--Y\n\nSetext **Cafe\u{301}**\n===========\n\n# [Cafe\u{301}][id]\n\n# हिन्दी\n\n> # ---끝\u{a0}---계획--\n\n[id]: /home\n"
        );
        let mut app = app_with(&text, 520., 120.);
        let effects = click(&mut app, 2, Modifiers::CTRL);
        assert!(!effects.iter().any(|e| matches!(e, Effect::OpenUrl(_))));
        assert_eq!(
            app.state().caret().offset,
            text.rfind(expected).unwrap(),
            "{fragment}"
        );
        assert_eq!(app.text(), text);
        assert!(!app.is_dirty());
    }
}

#[test]
fn a_later_mac_heading_beats_a_generated_legacy_alias() {
    // Skip the literal Windows collision "A-1" when assigning the second
    // legacy "A", so its alias is "a-2". The final Mac match must still win.
    let text = "[jump](#a-2)\n\n# A\n\n## A-1\n\n> # A!\n\n### A-2";
    let mut app = app_with(text, 410., 125.);
    click(&mut app, 2, Modifiers::CTRL);
    assert_eq!(app.state().caret().offset, text.rfind("A-2").unwrap());
    assert!(!app.is_dirty());
}

#[test]
fn a_stale_fragment_does_not_move_the_caret_and_a_top_link_clears_the_error() {
    let text = "[gone](#does-not-exist) [top](#)\n\n# Heading";
    let mut app = app_with(text, 400.0, 100.0);
    app.state_mut().set_caret(Caret::after(text.len()));
    click(&mut app, 2, Modifiers::CTRL);
    assert_eq!(app.state().caret().offset, text.len());
    assert!(status_message(&app).unwrap().contains("Heading not found"));
    click(&mut app, text.find("top").unwrap(), Modifiers::CTRL);
    assert_eq!(app.state().caret().offset, 0);
    assert!(status_message(&app).is_none());
}
