use super::*;
use crate::{App, Event, TabbedMetrics};
use kern_view::{Caret, Command, MockMetrics};

type TestApp = App<TabbedMetrics<MockMetrics>>;
fn editor(raw: &str) -> TestApp {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        raw,
        580.,
        380.,
    )
    .with_desktop()
}

fn problem(app: &TestApp, word: &str) -> Issue {
    let req = app.spelling_request().unwrap();
    let start = req.text.find(word).unwrap();
    let hit = req.issue(start..start + word.len(), vec!["spelling".to_owned()]);
    hit.unwrap()
}

#[test]
fn projection_covers_prose_and_excludes_code_objects_and_hidden_destinations() {
    let raw="# Hello\n\n😀 café **speling** [label](sourrce.md) \x60coode\x60 $maths$ ![immage](photo.jpg)\n\n~~~rust\nlet varr = 3;\n~~~\n\n    identt\n\n| Name | Time |\n|---|---|\n| stattion<br>platform | two |";
    let mut app = editor(raw);
    let req = app.spelling_request().unwrap();
    for keep in ["Hello", "café", "speling", "label", "stattion", "platform"] {
        assert!(req.text.contains(keep), "{keep} absent from {:?}", req.text);
    }
    for exclude in [
        "**", "sourrce", "coode", "maths", "immage", "photo", "varr", "identt", "<br>", "|",
    ] {
        assert!(!req.text.contains(exclude), "{exclude} in {:?}", req.text);
    }
    let issue = problem(&app, "speling");
    assert_eq!(&raw[issue.source.clone()], "speling");
    assert!(req.issue(0..req.text.len(), vec![]).is_none());
    app.state_mut()
        .set_caret(Caret::before(raw.find("varr").unwrap()));
    assert!(app.spelling_request().is_none());
    app.state_mut()
        .set_caret(Caret::before(raw.find("label").unwrap()));
    assert!(app.spelling_request().is_some());
    app.state_mut().set_source_mode(true);
    assert!(app.spelling_request().is_none());
}

#[test]
fn suggestions_apply_only_after_an_explicit_choice_and_keep_one_history_step() {
    let raw = "😀 **speling** and [more](destination)";
    let mut app = editor(raw);
    let issue = problem(&app, "speling");
    let selection = app.state().selection();
    let plan = app.paint_plan_with_spelling(std::slice::from_ref(&issue));
    let spans: Vec<_> = plan.lines.iter().flat_map(|line| &line.spelling).collect();
    assert_eq!(spans.len(), 1);
    assert!(spans[0].width > 0.);
    assert_eq!(app.text(), raw);
    assert!(!app.state().can_undo());
    let pick = app.correction(&issue, 0).unwrap();
    app.handle(Event::CorrectSpelling(pick));
    assert_eq!(app.text(), raw.replace("speling", "spelling"));
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), raw);
    assert_eq!(app.state().selection(), selection);
    app.state_mut().apply(Command::Redo);
    assert_eq!(app.text(), raw.replace("speling", "spelling"));
}

#[test]
fn editing_or_changing_spelling_while_a_menu_is_tracking_invalidates_the_choice() {
    let mut app = editor("speling");
    let issue = problem(&app, "speling");
    let pick = app.correction(&issue, 0).unwrap();
    app.handle(Event::Text("x".into()));
    app.handle(Event::CorrectSpelling(pick));
    assert_eq!(app.text(), "xspeling");
    app.state_mut().apply(Command::Undo);
    let pick = app.correction(&problem(&app, "speling"), 0).unwrap();
    let mut config = app.config().clone();
    config.spellcheck = false;
    app.handle(Event::SettingsChanged(config));
    assert!(app.spelling_request().is_none());
    app.handle(Event::CorrectSpelling(pick));
    assert_eq!(app.text(), "speling");
}

#[test]
fn a_large_document_sends_only_visible_text_and_does_not_cut_wrapped_words() {
    let raw = format!("{}endword", "word longword ".repeat(12000));
    let mut app = editor(&raw);
    for _ in 0..2 {
        let part = app.spelling_request().unwrap();
        assert!(part.text.len() < 5000);
        assert!(
            part.text
                .split_whitespace()
                .all(|word| matches!(word, "word" | "longword" | "endword")),
            "{:?}",
            part.text
        );
        app.state_mut().set_caret(Caret::before(raw.len()));
        app.state_mut().scroll_to(1e9);
    }
    assert!(app.spelling_request().unwrap().text.ends_with("endword"));
}

#[test]
fn revealing_syntax_never_sends_filenames_or_code_to_the_spelling_provider() {
    let raw =
        "First\n\nabc [label](sourrce.md) \x60coode\x60 **speling** ![immage](photo.jpg) $matth$";
    let mut app = editor(raw);
    app.state_mut().set_reveal_syntax(true);
    for target in ["label", "coode", "speling", "immage", "matth"] {
        app.state_mut()
            .set_caret(Caret::before(raw.find(target).unwrap()));
        let req = app.spelling_request().unwrap();
        assert!(
            req.text.contains("label") && req.text.contains("speling"),
            "{:?}",
            req.text
        );
        for exclude in ["**", "sourrce", "coode", "immage", "jpg", "matth"] {
            assert!(
                !req.text.contains(exclude),
                "{target} {exclude}: {:?}",
                req.text
            );
        }
        assert_eq!(&raw[problem(&app, "speling").source], "speling");
    }
}

#[test]
fn mixed_styling_does_not_check_fragments_as_standalone_words() {
    let raw = "Here is a bo**ok**mark and speli**ng**. **one** *two*";
    let app = editor(raw);
    let request = app.spelling_request().unwrap();
    assert!(request.text.contains("bookmark"), "{:?}", request.text);
    assert!(request.text.contains("one two"), "{:?}", request.text);
    let at = request.text.find("speling").expect("check the whole word");
    assert!(
        request.issue(at..at + 7, vec!["spelling".into()]).is_none(),
        "no single replacement across hidden delimiters"
    );
}

#[test]
fn embedded_nuls_and_multiline_tables_keep_local_geometry() {
    let raw = "before\0speling\n\n| A | B |\n| --- | --- |\n| plain<br>mispeling | stable |";
    let app = editor(raw);
    let req = app.spelling_request().unwrap();
    assert!(!req.text.contains('\0'));
    for word in ["speling", "mispeling"] {
        let issue = problem(&app, word);
        assert_eq!(&raw[issue.source.clone()], word);
        let plan = app.paint_plan_with_spelling(&[issue]);
        let lines = plan
            .lines
            .iter()
            .filter(|line| !line.spelling.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), 1, "{word}");
        assert!(
            lines[0].runs.iter().any(|r| r.text.contains(word)),
            "{word}: {:?}",
            lines[0]
        );
    }
}

#[test]
fn composition_and_replacing_a_document_invalidate_stale_corrections() {
    use crate::CompositionEvent;
    let mut app = editor("one speling");
    let choice = app.correction(&problem(&app, "speling"), 0).unwrap();
    app.handle(Event::Composition(CompositionEvent::Start));
    app.handle(Event::Composition(CompositionEvent::Update("한".into())));
    assert!(app.spelling_request().is_none());
    app.handle(Event::CorrectSpelling(choice.clone()));
    assert_eq!(app.text(), "one speling");
    app.handle(Event::Composition(CompositionEvent::Cancel));
    assert!(app.spelling_request().is_some());
    app.advance_generation();
    app.handle(Event::CorrectSpelling(choice));
    assert_eq!(app.text(), "one speling");
}

#[test]
fn clicks_on_glyphs_resolve_the_word_but_spaces_and_margins_do_not() {
    for raw in [
        "**speling** more",
        "😀 speling",
        "| A | B |\n| --- | --- |\n| speling | text |",
    ] {
        let app = editor(raw);
        let word = problem(&app, "speling");
        let plan = app.paint_plan_with_spelling(std::slice::from_ref(&word));
        let line = plan.lines.iter().find(|l| !l.spelling.is_empty()).unwrap();
        let span = line.spelling[0];
        let mid = line.y + 0.5 * line.height;
        let issues = std::slice::from_ref(&word);
        for pos in [
            span.x + 0.1,
            span.x + 0.5 * span.width,
            span.x + span.width - 0.1,
        ] {
            assert_eq!(
                app.spelling_target(issues, Some((pos, mid))),
                Some(&word),
                "{raw} {pos}"
            );
        }
        for p in [
            (span.x - 0.5, mid),
            (span.x + span.width + 0.5, mid),
            (span.x, mid + 100.),
            (550., mid),
        ] {
            assert!(
                app.spelling_target(issues, Some(p)).is_none(),
                "{raw} {p:?}"
            );
        }
    }
}

#[test]
fn unchanged_paragraph_keeps_diagnostics_through_edits_but_rebuilt_text_retires_them() {
    let mut app = editor("First paragraph\n\nLast **speling** here.");
    let first = app.spelling_key().unwrap();
    let mut issues = vec![problem(&app, "speling")];
    let pos = issues[0].source.start;
    app.state_mut().set_caret(Caret::before(2));
    app.state_mut().apply(Command::InsertPaste("🧭".into()));
    let second = app.spelling_key().unwrap();
    app.retain_spelling(&first, &second, &mut issues);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].source.start, pos + 4);
    assert_eq!(&app.text()[issues[0].source.clone()], "speling");
    app.state_mut().set_caret(Caret::before(pos + 7));
    app.state_mut().apply(Command::InsertPaste("l".into()));
    app.retain_spelling(&second, &app.spelling_key().unwrap(), &mut issues);
    assert!(issues.is_empty());
}

#[test]
fn a_dictionary_delete_is_only_a_choice_and_preserves_the_surrounding_text() {
    let raw = "The the word and **text**.";
    let mut app = editor(raw);
    let req = app.spelling_request().unwrap();
    let at = req.text.find("the").unwrap();
    let deletion = req.issue(at..at + 3, vec![String::new()]).unwrap();
    let pick = app.correction(&deletion, 0).unwrap();
    assert_eq!(app.text(), raw);
    assert!(app.correction(&deletion, 1).is_none());
    app.handle(Event::CorrectSpelling(pick));
    assert_eq!(app.text(), "The  word and **text**.");
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), raw);
}

#[test]
fn each_bidi_word_has_a_hit_over_its_own_painted_span() {
    let app = editor("עברית speling שלום");
    let mut issues = ["עברית", "speling", "שלום"].map(|word| problem(&app, word));
    issues.sort_by_key(|i| i.source.start);
    for word in &issues {
        let plan = app.paint_plan_with_spelling(std::slice::from_ref(word));
        let line = plan.lines.iter().find(|l| !l.spelling.is_empty()).unwrap();
        for s in &line.spelling {
            assert_eq!(
                app.spelling_target(
                    &issues,
                    Some((s.x + s.width * 0.5, line.y + line.height * 0.5))
                ),
                Some(word)
            );
        }
        assert_eq!(line.spelling.len(), 1);
    }
}

#[test]
fn prose_checking_resumes_on_the_empty_paragraph_after_code() {
    let raw = "~~~\ncode\n~~~\n\nspeling";
    let mut app = editor(raw);
    app.state_mut()
        .set_caret(Caret::before(raw.find("\n\n").unwrap() + 1));
    assert_eq!(problem(&app, "speling").word, "speling");
}
