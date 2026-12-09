//! Seeded random event sequences.
//!
//! Two sequences, for the two things a random replay can prove:
//!
//! - a **reference-model** sequence over plain text and horizontal/edit keys,
//!   where a naive `Vec<char>` editor must agree with the app after every
//!   event (text and caret). Its alphabet is Markdown-inert: hidden Markdown
//!   markers are not single caret stops, and that class is the soup's job;
//! - an **event soup** over every event kind (Markdown, wide chars, resize,
//!   wheel, undo/redo, save) where the document is replayed from the app's own
//!   primitive edit trace and the invariants plus the paint plan are checked
//!   after every event.

mod common;

use common::{app_with, markdown_document, plain_document, scratch};
use kern_core::rng::SplitMix64;
use kern_shell::{App, CloseChoice, Event};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};

/// Replay the primitive edits of one event onto the reference model.
///
/// Edit ranges are char offsets (the block index's addressing); the model is a
/// `String`, so they are converted through the model itself.
fn replay(model: &mut String, edits: &[kern_view::AppliedEdit], context: &str) {
    for edit in edits {
        let to_byte = |char_offset: usize| {
            model
                .char_indices()
                .map(|(byte, _)| byte)
                .chain(std::iter::once(model.len()))
                .nth(char_offset)
                .unwrap_or_else(|| {
                    panic!(
                        "{context}: char offset {char_offset} is past the model end {}",
                        model.len()
                    )
                })
        };
        let range = to_byte(edit.range.start)..to_byte(edit.range.end);
        assert_eq!(
            &model[range.clone()],
            edit.removed.as_str(),
            "{context}: the model disagrees about the removed text at {:?}",
            edit.range
        );
        model.replace_range(range, &edit.inserted);
    }
}

/// Assert the paint plan agrees with the viewport and never paints outside it.
fn assert_plan(app: &App<MockMetrics>, context: &str) {
    let plan = app.paint_plan();
    let viewport = app.state().viewport();
    // An empty document has no viewport line but still paints one caret line
    // (an editor always shows where typing will go).
    let empty_document_line = app.state().layout().line_count() == 0 && plan.height > 0.0;
    let expected_lines = if empty_document_line {
        1
    } else {
        viewport.lines.len()
    };
    assert_eq!(
        plan.lines.len(),
        expected_lines,
        "{context}: one paint per visible line"
    );
    assert_eq!(plan.width, app.state().width(), "{context}: plan width");
    assert_eq!(plan.height, viewport.height, "{context}: plan height");
    let mut previous = None;
    for (paint, index) in plan.lines.iter().zip(viewport.lines.clone()) {
        assert_eq!(paint.line, index, "{context}: lines in viewport order");
        if let Some(previous) = previous {
            assert!(paint.line > previous, "{context}: lines strictly increase");
        }
        previous = Some(paint.line);
        assert!(
            paint.y < plan.height,
            "{context}: line {index} starts at {} below {}",
            paint.y,
            plan.height
        );
        assert!(
            paint.y + paint.height > 0.0,
            "{context}: line {index} ends above the top"
        );
        let mut x = f32::NEG_INFINITY;
        for run in &paint.runs {
            assert!(run.x >= x, "{context}: runs ordered on line {index}");
            x = run.x;
        }
        let line = app
            .state()
            .layout()
            .line(index)
            .expect("a viewport line exists");
        let width: f32 = paint.runs.iter().map(|run| run.width).sum();
        assert!(
            (width - line.width).abs() < 0.01,
            "{context}: line {index} runs tile its width ({width} vs {}): {:?}",
            line.width,
            paint.runs
        );
    }
    let caret_lines = plan
        .lines
        .iter()
        .filter(|line| line.caret.is_some())
        .count();
    assert!(caret_lines <= 1, "{context}: at most one caret line");
    if let Some(caret) = plan.caret() {
        assert_eq!(caret_lines, 1, "{context}: the caret has exactly one line");
        assert!(
            caret.y + caret.height > 0.0 && caret.y < plan.height,
            "{context}: caret {caret:?} intersects the viewport"
        );
        assert!(caret.x >= 0.0, "{context}: caret x non-negative");
    }
}

#[test]
fn seeded_reference_model_sequence() {
    let mut rng = SplitMix64::new(0x5EED_0017);
    // Markdown-inert characters only: an inserted `_` or `*` could pair into
    // emphasis, whose hidden markers are not single caret stops and would
    // break the char model (that class is the event soup's job).
    const INSERTABLE: &[char] = &[
        'a', 'b', 'c', ' ', 'x', 'y', 'z', '0', '1', '2', '.', ',', '!', '?', 'é', '中', '🙂',
    ];
    for round in 0..4u64 {
        // A single source line: with no hidden line break, every Left/Right is
        // exactly one caret stop and the naive char model is exact. (Soft
        // wraps do not split chars, so wrapping still gets exercised.)
        let document = plain_document(&mut rng).replace('\n', " ");
        let mut app = app_with(&document, 200.0, 80.0);
        // The naive editor: a char list and a caret char index.
        let mut model: Vec<char> = document.chars().collect();
        let mut caret = 0usize;
        for step in 0..300 {
            let description;
            match rng.below(10) {
                0..=3 => {
                    let ch = INSERTABLE[rng.below(INSERTABLE.len())];
                    description = format!("insert {ch:?}");
                    app.handle(Event::Text(ch.to_string()));
                    model.insert(caret, ch);
                    caret += 1;
                }
                4..=5 => {
                    description = "backspace".to_string();
                    app.handle(Event::Key(KeyEvent::new(Key::Backspace)));
                    if caret > 0 {
                        model.remove(caret - 1);
                        caret -= 1;
                    }
                }
                6 => {
                    description = "delete".to_string();
                    app.handle(Event::Key(KeyEvent::new(Key::Delete)));
                    if caret < model.len() {
                        model.remove(caret);
                    }
                }
                7..=8 => {
                    description = "left".to_string();
                    app.handle(Event::Key(KeyEvent::new(Key::Left)));
                    caret = caret.saturating_sub(1);
                }
                _ => {
                    description = "right".to_string();
                    app.handle(Event::Key(KeyEvent::new(Key::Right)));
                    caret = (caret + 1).min(model.len());
                }
            }
            let expected: String = model.iter().collect();
            assert_eq!(
                app.text(),
                expected,
                "round {round} step {step} ({description}): text"
            );
            // The app reports a byte offset; the model counts chars.
            let expected_byte: usize = model[..caret].iter().map(|ch| ch.len_utf8()).sum();
            assert_eq!(
                app.state().caret().offset,
                expected_byte,
                "round {round} step {step} ({description}): caret\ndocument: {document:?}"
            );
        }
    }
}

/// One random event from the full menu.
fn random_event(rng: &mut SplitMix64, save_path: &std::path::Path) -> Event {
    const KEYS: &[Key] = &[
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
        Key::Backspace,
        Key::Delete,
        Key::Enter,
        Key::Tab,
        Key::Escape,
    ];
    const CHARS: &[char] = &[
        'a', 'b', ' ', '\n', '*', '_', '`', '[', ']', '(', ')', '#', '-', '|', 'é', '中', '🙂',
    ];
    let modifiers = Modifiers {
        shift: rng.below(4) == 0,
        ctrl: rng.below(5) == 0,
        alt: rng.below(6) == 0,
    };
    // One more than the highest arm: `below` is exclusive.
    match rng.below(29) {
        0..=7 => {
            let mut text = String::new();
            for _ in 0..(1 + rng.below(3)) {
                text.push(CHARS[rng.below(CHARS.len())]);
            }
            Event::Text(text)
        }
        8..=14 => Event::Key(KeyEvent {
            key: KEYS[rng.below(KEYS.len())],
            modifiers,
        }),
        15 => Event::Key(KeyEvent {
            key: Key::Char(['a', 'z', 'y', 's'][rng.below(4)]),
            modifiers,
        }),
        16 => Event::Resize {
            width: 40.0 + rng.below(400) as f32,
            height: 40.0 + rng.below(300) as f32,
        },
        17 => Event::Wheel(rng.below(200) as f32 - 100.0),
        18..=19 => Event::Save,
        20 => Event::Saved,
        21 => Event::SaveFailed("simulated failure".into()),
        22 => Event::Quit,
        23 => Event::OpenRequested,
        24 => Event::OpenPath(None),
        25 => Event::SaveAsRequested,
        26 => Event::SaveAsPath(if rng.below(2) == 0 {
            Some(save_path.to_path_buf())
        } else {
            None
        }),
        27 => Event::Close,
        28 => Event::CloseConfirmed(match rng.below(3) {
            0 => CloseChoice::Save,
            1 => CloseChoice::Discard,
            _ => CloseChoice::Cancel,
        }),
        // Exhaustiveness fallback for `usize`; `below(29)` covers 0..=28.
        _ => Event::Key(KeyEvent {
            key: Key::Char('z'),
            modifiers: Modifiers::CTRL,
        }),
    }
}

#[test]
fn seeded_event_soup_keeps_invariants_and_paint_plan() {
    let mut rng = SplitMix64::new(0x50AB_0017);
    let save_path = scratch("event-soup-save.md");
    for seed in 0..3u64 {
        let document = markdown_document(&mut rng);
        let mut app = app_with(&document, 240.0, 120.0);
        let mut model = app.text();
        for step in 0..200 {
            let event = random_event(&mut rng, &save_path);
            app.handle(event.clone());
            // `last_edits` describes the last *command*: only replay it when
            // this event actually ran one (an unbound key leaves the previous
            // command's trace in place).
            let ran_command = match &event {
                Event::Key(key) => kern_view::keymap(*key).is_some(),
                Event::Text(_) => true,
                _ => false,
            };
            if ran_command {
                replay(
                    &mut model,
                    app.state().last_edits(),
                    &format!("seed {seed} step {step} {event:?}"),
                );
            }
            assert_eq!(model, app.text(), "seed {seed} step {step} after {event:?}");
            let violations = app.state().invariant_violations();
            assert!(
                violations.is_empty(),
                "seed {seed} step {step} after {event:?}: {violations:?}"
            );
            assert_plan(&app, &format!("seed {seed} step {step}"));
        }
        // Undo everything: the model replays the app's own trace, so the text
        // must agree at every step and end at the original document.
        while app.state().can_undo() {
            app.handle(Event::Key(KeyEvent {
                key: Key::Char('z'),
                modifiers: Modifiers::CTRL,
            }));
            replay(&mut model, app.state().last_edits(), "undo replay");
            assert_eq!(model, app.text(), "seed {seed}: undo model");
        }
        assert_eq!(app.text(), document, "seed {seed}: undo restores the start");
    }
}
