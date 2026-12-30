//! List behavior exercised through the rendered editor, including caret,
//! undo and redo, as in the native Mac list input and indentation tests.
use kern_shell::{App, Event, TabbedMetrics};
use kern_view::{Caret, Command, Key, KeyEvent, MockMetrics, Modifiers, Selection};

type Editor = App<TabbedMetrics<MockMetrics>>;

fn editor(text: &str) -> Editor {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        text,
        550.,
        260.,
    )
    .with_desktop()
}

fn select(app: &mut Editor, a: usize, b: usize) {
    app.state_mut()
        .set_selection_ends(Caret::before(a), Caret::before(b));
}

fn press(app: &mut Editor, key: Key, mods: Modifiers) {
    app.handle(Event::Key(KeyEvent::new(key).with(mods)));
    app.state().assert_invariants();
}

fn check_history(app: &mut Editor, before: &str, selection: Selection) {
    let text = app.text();
    let after = app.state().selection();
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), before, "undo after {text:?}");
    assert_eq!(
        app.state().selection(),
        selection,
        "undo position in {before:?}"
    );
    app.state_mut().apply(Command::Redo);
    assert_eq!(app.text(), text, "redo from {before:?}");
    assert_eq!(app.state().selection(), after);
    app.state().assert_invariants();
}

#[test]
fn list_tab_uses_a_list_step_and_top_level_shift_tab_removes_the_whole_marker() {
    for (marker, step) in [
        ("- ", 2),
        ("+ ", 2),
        ("* [x] ", 2),
        ("- [] ", 2),
        ("1. ", 3),
        ("7) ", 3),
        ("1. [ ] ", 2),
    ] {
        let raw = format!("{marker}**한글**\n");
        let mut app = editor(&raw);
        let at = raw.find('한').unwrap();
        select(&mut app, at, at);
        let before = app.state().selection();
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), format!("{}{raw}", " ".repeat(step)), "{raw:?}");
        assert_eq!(app.state().caret().offset, at + step);
        check_history(&mut app, &raw, before);
        press(&mut app, Key::Tab, Modifiers::SHIFT);
        assert_eq!(app.text(), raw);
        assert_eq!(app.state().caret().offset, at);
        press(&mut app, Key::Tab, Modifiers::SHIFT);
        assert_eq!(app.text(), "**한글**\n");
        assert_eq!(app.state().caret().offset, 2);
        check_history(&mut app, &raw, before);
    }
}

#[test]
fn backspace_at_the_visible_start_lifts_one_level_then_removes_the_prefix() {
    for (input, expected) in [
        ("- [x] **한글**", "**한글**"),
        ("1. [ ] [한글](path)", "[한글](path)"),
        ("- parent\n  - [x] **한글**", "- parent\n- [x] **한글**"),
        ("10. parent\n\t+ 한글", "10. parent\n+ 한글"),
        (
            "1. parent\n   - child\n     1. 한글",
            "1. parent\n   - child\n   1. 한글",
        ),
        ("> 2. parent\n>    * [ ] 한글", "> 2. parent\n> * [ ] 한글"),
        ("> - [x] 한글", "> 한글"),
        ("  - 한글", "- 한글"),
        ("- - 한글", "- 한글"),
    ] {
        let mut app = editor(input);
        let at = input.find('한').unwrap();
        select(&mut app, at, at);
        let before = app.state().selection();
        press(&mut app, Key::Backspace, Modifiers::NONE);
        assert_eq!(app.text(), expected, "Backspace in {input:?}");
        assert_eq!(
            app.state().caret().offset,
            expected.find('한').unwrap(),
            "{input:?}"
        );
        check_history(&mut app, input, before);
        app.handle(Event::Text("Z".into()));
        assert_eq!(app.text(), expected.replace('한', "Z한"), "{input:?}");
    }
    let mut app = editor("- [x] abc");
    select(&mut app, 8, 8);
    press(&mut app, Key::Backspace, Modifiers::NONE);
    assert_eq!(app.text(), "- [x] ac");
}

#[test]
fn parent_marker_width_wins_over_the_child_syntax() {
    for (parent, step) in [
        ("10. Parent", 4),
        ("1. Parent", 3),
        ("- [x] Parent", 2),
        ("-\tParent", 4),
        ("-    Parent", 5),
    ] {
        for marker in ["- ", "- [ ] ", "1. ", "1. [x] "] {
            let raw = format!("{parent}\n{marker}child");
            let mut app = editor(&raw);
            let at = raw.find("child").unwrap();
            select(&mut app, at, at);
            press(&mut app, Key::Tab, Modifiers::NONE);
            assert_eq!(
                app.text(),
                format!("{parent}\n{}{marker}child", " ".repeat(step)),
                "{raw:?}"
            );
            assert_eq!(
                app.state()
                    .index()
                    .blocks()
                    .last()
                    .unwrap()
                    .container_path()
                    .len(),
                2,
                "{raw:?}"
            );
            press(&mut app, Key::Tab, Modifiers::SHIFT);
            assert_eq!(app.text(), raw);
        }
    }
}

#[test]
fn invalid_nesting_keeps_the_list_and_shows_a_short_lived_notice() {
    for raw in [
        "  - item",
        "   1. item",
        "- parent\n     - item",
        ">    - item",
    ] {
        let mut app = editor(raw);
        select(&mut app, raw.len(), raw.len());
        let orig = app.state().selection();
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), raw);
        assert_eq!(app.state().selection(), orig);
        assert!(!app.state().can_undo());
        assert!(!app.is_dirty());
        let message = app.status_info().message.expect("indent message");
        assert!(
            message.contains("list") && message.contains("code"),
            "{message:?}"
        );
        for _ in 0..4 {
            app.handle(Event::FileTick);
        }
        assert!(app.status_info().message.is_none());
    }
}

#[test]
fn tab_applies_to_a_selection_in_both_directions_without_touching_the_last_boundary() {
    let input = "10. Parent\n- first\n- [x] **다음**\n- last";
    let expected = "10. Parent\n    - first\n    - [x] **다음**\n- last";
    for backwards in [false, true] {
        let mut app = editor(input);
        let a = input.find("first").unwrap();
        let b = input.find("- last").unwrap();
        if backwards {
            app.state_mut()
                .set_selection_ends(Caret::after(b), Caret::before(a))
        } else {
            select(&mut app, a, b)
        }
        let selection = app.state().selection();
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), expected);
        assert_eq!(app.state().selection().range(), a + 4..b + 8);
        check_history(&mut app, input, selection);
        press(&mut app, Key::Tab, Modifiers::SHIFT);
        assert_eq!(app.text(), input);
        assert_eq!(app.state().selection(), selection);
    }
}

#[test]
fn a_bad_item_cancels_the_whole_edit_and_source_mode_remains_literal() {
    for raw in [
        "- one\n\nplain\n\n  - item",
        "1. parent\n-\t child",
        "-    - child",
        "-    -",
    ] {
        let mut app = editor(raw);
        if raw.starts_with("1.") {
            select(&mut app, raw.len(), raw.len());
        } else {
            app.state_mut().apply(Command::SelectAll);
        }
        let before = app.state().selection();
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), raw, "{raw:?}");
        assert_eq!(app.state().selection(), before);
        assert!(!app.is_dirty());
        assert!(!app.state().can_undo());
        assert!(app.status_info().message.unwrap().contains("code"));
        app.state_mut().set_source_mode(true);
        select(&mut app, raw.len(), raw.len());
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert!(app.is_dirty());
        assert!(app.status_info().message.is_none());
        assert!(app.text().len() > raw.len());
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), raw);
    }
}

#[test]
fn selected_descendants_follow_their_parent_and_keep_their_relative_depths() {
    for (raw, expected) in [
        (
            "10. parent\n- first\n  - child\n  - child2\n- next",
            "10. parent\n    - first\n      - child\n      - child2\n    - next",
        ),
        (
            "1. parent\n- first\n  1. child\n     - grandchild\n- next",
            "1. parent\n   - first\n     1. child\n        - grandchild\n   - next",
        ),
        (
            "> - parent\n> - first\n>   1. child\n>      + grandchild\n> - next",
            "> - parent\n>   - first\n>     1. child\n>        + grandchild\n>   - next",
        ),
        (
            "10. parent\n- first\r\n  - child\r\n- next\r\n",
            "10. parent\n    - first\r\n      - child\r\n    - next\r\n",
        ),
    ] {
        let mut app = editor(raw);
        select(&mut app, raw.find("first").unwrap(), raw.len());
        let before = app.state().selection();
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), expected, "{raw:?}");
        check_history(&mut app, raw, before);
        press(&mut app, Key::Tab, Modifiers::SHIFT);
        assert_eq!(app.text(), raw, "{expected:?}");
    }
}

#[test]
fn literal_ordered_checkbox_is_part_of_the_body_when_ordered_tasks_are_disabled() {
    let mut app = editor("1. [x] 한글");
    let mut config = app.config().clone();
    config.ordered_tasks = false;
    app.handle(Event::SettingsChanged(config));
    select(&mut app, 3, 3);
    press(&mut app, Key::Backspace, Modifiers::NONE);
    assert_eq!(app.text(), "[x] 한글");
}

#[test]
fn shortcuts_switch_the_current_marker_without_adding_a_sublist() {
    for (before, typed, expected) in [
        ("1. alpha", "- ", "- alpha"),
        ("plain\n[] alpha", "1. ", "plain\n1. alpha"),
        (">   [x] alpha", "1. ", ">   1. alpha"),
        ("1. one\n2. alpha\n", "- ", "1. one\n- alpha\n"),
        ("10. alpha", "* ", "* alpha"),
        ("10. [ ] alpha", "+ [x] ", "+ [x] alpha"),
        (
            "1. parent\n   1. alpha\n",
            "- [ ] ",
            "1. parent\n   - [ ] alpha\n",
        ),
        (
            "- parent\n  - alpha\n",
            "1. [x] ",
            "- parent\n  1. [x] alpha\n",
        ),
        ("> - [x] alpha", "1. ", "> 1. alpha"),
        (
            "1. parent\n   1. [x] alpha\n",
            "- [ ] ",
            "1. parent\n   - [ ] alpha\n",
        ),
        ("1. **alpha**", "- ", "- **alpha**"),
        ("1. ", "- ", "- "),
        ("- ", "1. ", "1. "),
    ] {
        for split in [false, true] {
            let mut app = editor(before);
            let at = before.find("alpha").unwrap_or(before.len());
            select(&mut app, at, at);
            let selection = app.state().selection();
            if split {
                for c in typed.chars() {
                    app.handle(Event::Text(c.into()));
                }
            } else {
                app.handle(Event::Text(typed.into()));
            }
            assert_eq!(app.text(), expected, "{before:?} {typed:?} split={split}");
            assert_eq!(
                app.state().caret().offset,
                expected.find("alpha").unwrap_or(expected.len()),
                "{expected:?}"
            );
            if !split {
                check_history(&mut app, before, selection);
            }
            app.handle(Event::Text("한".into()));
            assert!(
                app.text().contains("한alpha") || app.text().ends_with('한'),
                "{:?}",
                app.text()
            );
        }
    }
}

#[test]
fn shortcuts_leave_source_paste_and_text_inside_a_list_body_alone() {
    let before = "1. alpha";
    for source in [false, true] {
        let mut app = editor(before);
        app.state_mut().set_source_mode(source);
        select(&mut app, 3, 3);
        if source {
            app.handle(Event::Text("- ".into()));
        } else {
            app.state_mut().apply(Command::InsertPaste("- ".into()));
        }
        assert_eq!(app.text(), "1. - alpha");
    }
    let mut app = editor(before);
    select(&mut app, 5, 5);
    app.handle(Event::Text("- ".into()));
    assert_eq!(app.text(), "1. al- pha");
}

#[test]
fn keyboard_home_then_backspace_reaches_the_list_body_without_joining_rows() {
    for (before, expected) in [
        ("10. parent\n    - [x] child", "10. parent\n- [x] child"),
        ("- outer\n  - child", "- outer\n- child"),
        ("- [x] child", "child"),
        ("> - [x] child", "> child"),
        ("> 1. parent\n>    - child", "> 1. parent\n> - child"),
        ("  - child", "- child"),
    ] {
        let mut app = editor(before);
        select(&mut app, before.len(), before.len());
        press(&mut app, Key::Home, Modifiers::NONE);
        let selection = app.state().selection();
        press(&mut app, Key::Backspace, Modifiers::NONE);
        assert_eq!(app.text(), expected, "{before:?}, Home={selection:?}");
        check_history(&mut app, before, selection);
        app.handle(Event::Text("Z".into()));
        assert_eq!(
            app.text(),
            expected.replace("child", "Zchild"),
            "{before:?}"
        );
    }
}

#[test]
fn keyboard_enter_splits_styled_items_and_resets_task_state() {
    for (before, expected) in [
        ("- [x] **one한글**", "- [x] **one**\n- [ ] **한글**"),
        ("1. ~~one한글~~", "1. ~~one~~\n2. ~~한글~~"),
        ("- [one한글](dest)", "- [one](dest)\n- [한글](dest)"),
        (
            "> - [x] ***one한글***",
            "> - [x] ***one***\n> - [ ] ***한글***",
        ),
        ("> **one한글**", "> **one**\n> **한글**"),
    ] {
        let mut app = editor(before);
        let at = before.find('한').unwrap();
        select(&mut app, at, at);
        let selection = app.state().selection();
        press(&mut app, Key::Enter, Modifiers::NONE);
        assert_eq!(app.text(), expected, "{before:?}");
        assert_eq!(app.state().caret().offset, expected.find('한').unwrap());
        check_history(&mut app, before, selection);
        app.handle(Event::Text("Z".into()));
        assert_eq!(app.text(), expected.replace('한', "Z한"));
    }
}

#[test]
fn space_toggles_actual_checkboxes_at_the_marker_or_the_body_start() {
    for (raw, expected) in [
        ("- [ ] child", "- [x] child"),
        ("1. [x] child", "1. [ ] child"),
        ("## [ ] child", "## [x] child"),
        ("> - [ ] child", "> - [x] child"),
        ("[] child", "[x] child"),
        ("- first\n  - [ ] child", "- first\n  - [x] child"),
    ] {
        for position in [raw.find('[').unwrap(), raw.find("child").unwrap()] {
            let mut app = editor(raw);
            select(&mut app, position, position);
            let selection = app.state().selection();
            app.handle(Event::Text(" ".into()));
            assert_eq!(app.text(), expected, "{raw:?}, {selection:?}");
            check_history(&mut app, raw, selection);
        }
        let mut app = editor(raw);
        select(&mut app, raw.len(), raw.len());
        press(&mut app, Key::Home, Modifiers::NONE);
        app.handle(Event::Text(" ".into()));
        assert_eq!(app.text(), expected, "Home + Space on {raw:?}");
        app.handle(Event::Text(" ".into()));
        assert_eq!(app.text(), raw.replace("[]", "[ ]"), "{raw:?}");
    }
}

#[test]
fn completing_the_marker_or_typing_elsewhere_keeps_space_as_text() {
    for raw in [
        "- [ ] child",
        "- [x] child",
        "1. [x] child",
        "[] child",
        "## [x] child",
        "> * [ ] child",
    ] {
        let mut app = editor("");
        for c in raw.chars() {
            app.handle(Event::Text(c.into()));
        }
        assert_eq!(app.text(), raw);
        let at = raw.find("child").unwrap() + 1;
        select(&mut app, at, at);
        app.handle(Event::Text(" ".into()));
        assert_eq!(app.text(), raw.replace("child", "c hild"));
    }
    for (source, reveal) in [(true, false), (false, true)] {
        let mut app = editor("- [x] task");
        app.state_mut().set_source_mode(source);
        app.state_mut().set_reveal_syntax(reveal);
        select(&mut app, 6, 6);
        app.handle(Event::Text(" ".into()));
        assert_eq!(app.text(), "- [x]  task");
    }
}

#[test]
fn rendered_standalone_tasks_on_continuation_lines_indent_and_lift_together() {
    for (original, nested) in [
        ("[] body", "  [] body"),
        ("[x] body", "  [x] body"),
        ("> [] body", ">   [] body"),
        (
            "plain\n[ ] body\n[x] body\nplain",
            "plain\n  [ ] body\n  [x] body\nplain",
        ),
        (
            "- first\n  [ ] body\n  [] body",
            "- first\n    [ ] body\n    [] body",
        ),
    ] {
        let mut app = editor(original);
        let a = original.find("body").unwrap();
        let b = original.rfind("body").unwrap();
        select(&mut app, a, b);
        let before = app.state().selection();
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), nested, "{original:?}");
        check_history(&mut app, original, before);
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), nested, "{nested:?}");
        assert!(app.status_info().message.unwrap().contains("code"));
        press(&mut app, Key::Tab, Modifiers::SHIFT);
        assert_eq!(app.text(), original, "{nested:?}");
    }
    for (original, after) in [
        ("  [x] body", "[x] body"),
        ("  [] body", "[] body"),
        (">   [ ] body", "> [ ] body"),
        ("plain\n  [ ] body", "plain\n[ ] body"),
        ("[] body", "body"),
    ] {
        let mut app = editor(original);
        select(&mut app, original.len(), original.len());
        press(&mut app, Key::Home, Modifiers::NONE);
        press(&mut app, Key::Backspace, Modifiers::NONE);
        assert_eq!(app.text(), after, "{original:?}");
        app.handle(Event::Text("Z".into()));
        assert_eq!(app.text(), after.replace("body", "Zbody"));
    }
}

#[test]
fn standalone_boxes_do_not_consume_references_or_inline_code_that_look_like_tasks() {
    let raw = "[] task\n\n[x] body\n\n[x]: dest\n\n`first\n[x] code`";
    let mut app = editor(raw);
    app.state_mut().apply(Command::SelectAll);
    press(&mut app, Key::Tab, Modifiers::NONE);
    assert_eq!(app.text(), format!("  {raw}"));
    press(&mut app, Key::Tab, Modifiers::SHIFT);
    assert_eq!(app.text(), raw);
    press(&mut app, Key::Tab, Modifiers::SHIFT);
    assert_eq!(app.text(), &raw[3..]);
}

#[test]
fn generated_parent_and_padding_matrix_never_turns_a_list_into_code() {
    use kern_core::{BlockKind, ContainerKind};
    let mut moved = 0;
    let mut refused = 0;
    for quote in ["", "> ", "> > "] {
        for left in ["", " ", "   "] {
            for p in ["- ", "+  ", "*\t", "7) ", "10. ", "123456789.    "] {
                for child in [
                    "- ", "+ [x] ", "1. [ ] ", "1) ", "22) ", "2. [x] ", "-\t ", "*\t",
                ] {
                    let raw = format!("{quote}{left}{p}parent\n{quote}{child}한글");
                    let mut app = editor(&raw);
                    let last = app.state().index().blocks().last().unwrap();
                    let depth = last.container_path().len();
                    if last.semantic_leaf() != BlockKind::Paragraph
                        || !matches!(
                            last.container_path().last().map(|c| c.kind),
                            Some(ContainerKind::List { .. })
                        )
                    {
                        continue;
                    }
                    let at = raw.find('한').unwrap();
                    select(&mut app, at, at);
                    let before = app.state().selection();
                    press(&mut app, Key::Tab, Modifiers::NONE);
                    if !app.is_dirty() {
                        assert_eq!(app.text(), raw);
                        assert!(app.status_info().message.is_some(), "{raw:?}");
                        refused += 1;
                        continue;
                    }
                    let after = app.text();
                    let fresh = editor(&after);
                    let item = fresh.state().index().blocks().last().unwrap();
                    assert_eq!(
                        item.semantic_leaf(),
                        BlockKind::Paragraph,
                        "{raw:?} -> {after:?}"
                    );
                    assert_eq!(
                        item.container_path().len(),
                        depth + 1,
                        "{raw:?} -> {after:?}"
                    );
                    assert_eq!(app.state().caret().offset, after.find('한').unwrap());
                    let child = match child {
                        "22) " => "1) ",
                        "2. [x] " => "1. [x] ",
                        other => other,
                    };
                    assert!(after.ends_with(&format!("{child}한글")));
                    check_history(&mut app, &raw, before);
                    moved += 1;
                }
            }
        }
    }
    assert!(
        moved > 350 && refused > 0,
        "{moved} moved, {refused} blocked"
    );
}

#[test]
fn spaces_at_a_split_stay_outside_emphasis_syntax() {
    for (before, place, after) in [
        ("- **one two**", " two", "- **one**\n-  **two**"),
        ("- **one two**", "two", "- **one** \n- **two**"),
        (
            "> 1. [x] _one two_",
            "two",
            "> 1. [x] _one_ \n> 2. [ ] _two_",
        ),
        ("## _one two_", " two", "## _one_\n\n _two_"),
        (
            "a **_one two_** test",
            "two",
            "a **_one_** \n\n**_two_** test",
        ),
    ] {
        let mut app = editor(before);
        let at = before.find(place).unwrap();
        select(&mut app, at, at);
        let before_selection = app.state().selection();
        press(&mut app, Key::Enter, Modifiers::NONE);
        assert_eq!(app.text(), after, "{before:?}, at {place:?}");
        check_history(&mut app, before, before_selection);
        app.handle(Event::Text("한".into()));
        assert_eq!(app.text(), after.replace("two", "한two"));
    }
}

#[test]
fn only_the_start_of_a_new_numbered_sublist_resets_to_one() {
    for (before, expected) in [
        ("1. parent\n2. child", "1. parent\n   1. child"),
        ("- parent\n12) child", "- parent\n  1) child"),
        ("10. parent\n11. [x] child", "10. parent\n    1. [x] child"),
        (
            "1. parent\n   1. first\n42. child",
            "1. parent\n   1. first\n   42. child",
        ),
        (
            "- parent\n  1. inner\n  2. child",
            "- parent\n  1. inner\n     1. child",
        ),
        (
            "1. parent\n2. child\n3. second",
            "1. parent\n   1. child\n   3. second",
        ),
        (
            "> 10. parent\n> 11. child\n>     1. grandchild",
            "> 10. parent\n>     1. child\n>        1. grandchild",
        ),
        ("12. child", "   12. child"),
    ] {
        let mut app = editor(before);
        let a = before.find("child").unwrap();
        select(&mut app, a, before.len());
        let original = app.state().selection();
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), expected, "{before:?}");
        assert_eq!(
            app.state().selection().range(),
            expected.find("child").unwrap()..expected.len()
        );
        check_history(&mut app, before, original);
        app.state_mut().set_source_mode(true);
        assert_eq!(app.text(), expected);
        app.state_mut().set_source_mode(false);
        assert_eq!(app.text(), expected);
    }
}

#[test]
fn enter_tab_keeps_a_new_empty_sublist_editable_until_the_body_arrives() {
    for (before, empty) in [
        ("- parent", "- parent\n  - "),
        ("+ parent", "+ parent\n  + "),
        ("* parent", "* parent\n  * "),
        ("1. parent", "1. parent\n   1. "),
        ("10) parent", "10) parent\n    1) "),
        ("> 10. parent", "> 10. parent\n>     1. "),
        ("- outer\n  - parent", "- outer\n  - parent\n    - "),
    ] {
        let mut app = editor(before);
        select(&mut app, before.len(), before.len());
        let parent_depth = app
            .state()
            .index()
            .blocks()
            .last()
            .unwrap()
            .container_path()
            .len();
        press(&mut app, Key::Enter, Modifiers::NONE);
        let current = app.text();
        let original = app.state().selection();
        press(&mut app, Key::Tab, Modifiers::NONE);
        assert_eq!(app.text(), empty, "{before:?}");
        assert_eq!(app.state().caret().offset, empty.len());
        check_history(&mut app, &current, original);
        app.state_mut().set_source_mode(true);
        assert_eq!(app.text(), empty);
        app.state_mut().set_source_mode(false);
        for check in [&app, &editor(empty)] {
            let blocks = check.state().index().blocks();
            let child = blocks.last().unwrap();
            assert_eq!(child.container_path().len(), parent_depth + 1, "{empty:?}");
            assert_eq!(child.semantic_leaf(), kern_core::BlockKind::Paragraph);
            assert_eq!(
                blocks[blocks.len() - 2].semantic_leaf(),
                kern_core::BlockKind::Paragraph
            );
        }
        app.handle(Event::Text("child".into()));
        assert_eq!(app.text(), format!("{empty}child"));
        assert_eq!(
            app.state()
                .index()
                .blocks()
                .last()
                .unwrap()
                .container_path()
                .len(),
            parent_depth + 1
        );
        press(&mut app, Key::Home, Modifiers::NONE);
        press(&mut app, Key::Backspace, Modifiers::NONE);
        assert_eq!(
            app.state()
                .index()
                .blocks()
                .last()
                .unwrap()
                .container_path()
                .len(),
            parent_depth
        );
    }
    // The strict Markdown index and ordinary Setext headings are unaffected.
    let md = "- parent\n  - ";
    assert_eq!(
        kern_core::BlockIndex::new(md).blocks()[0].semantic_leaf(),
        kern_core::BlockKind::SetextHeading(2)
    );
    for md in ["Heading\n- ", "- parent\n  -", "- parent\n  --- "] {
        let app = editor(md);
        assert_eq!(
            app.state().index().blocks()[0].semantic_leaf(),
            kern_core::BlockKind::SetextHeading(2),
            "{md:?}"
        );
    }
}
