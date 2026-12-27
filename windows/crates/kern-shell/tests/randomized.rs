//! Seeded random event sequences.
//!
//! Complementary random replays:
//!
//! - a **reference-model** sequence over plain text and horizontal/edit keys,
//!   where a naive `Vec<char>` editor must agree with the app after every
//!   event (text and caret). Its alphabet is Markdown-inert: hidden Markdown
//!   markers are not single caret stops, and that class is the soup's job;
//! - an **event soup** over every event kind (Markdown, wide chars, resize,
//!   wheel, undo/redo, save) where the document is replayed from the app's own
//!   primitive edit trace and the invariants plus the paint plan are checked
//!   after every event;
//! - edits and history replay across rendered and literal source views,
//!   including selections spanning objects and paragraph gaps.

mod common;

use common::{app_with, markdown_document, plain_document, scratch};
use kern_core::rng::SplitMix64;
use kern_shell::{
    App, CompositionEvent, ConfirmChoice, Effect, Event, MouseEvent, MouseKind, ScrollBarEvent,
    ShellAction,
};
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

#[test]
fn mixed_view_edits_and_history_preserve_markdown() {
    use kern_shell::TabbedMetrics;
    use kern_view::Caret;

    let mut rng = SplitMix64::new(0x4B45_524E_0110);
    let toggle = Event::Key(KeyEvent::new(Key::Char('m')).with(Modifiers::CTRL_SHIFT));
    let undo = Event::Key(KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL));
    let redo = Event::Key(KeyEvent::new(Key::Char('y')).with(Modifiers::CTRL));
    let fragments = [
        "![image](file.png)",
        "$x^2$",
        "한글🙂",
        " **bold** ",
        "\n\n\n\n",
        "- [x] item\n",
        "~~~mermaid\nflowchart LR\nA-->B\n~~~\n",
        "[ref]: /url\n",
        "## [ ] 제목\n",
    ];
    for seed in 0..16 {
        let initial = markdown_document(&mut rng).replace("\r\n", "\n");
        let metrics = TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout();
        let mut app = App::from_text(metrics, &initial, 235.0, 112.0);
        if seed >= 8 {
            app.handle(Event::Key(
                KeyEvent::new(Key::Char('r')).with(Modifiers::CTRL_SHIFT),
            ));
        }
        let mut model = initial.clone();
        for step in 0..160 {
            let old = app.state().index().revision();
            let source = app.state().index().is_source();
            if rng.below(5) == 0 {
                let buffer = app.state().index().text_buffer();
                let a = buffer.char_to_byte(rng.below(buffer.len_chars() + 1));
                let b = if rng.below(2) == 0 {
                    a
                } else {
                    buffer.char_to_byte(rng.below(buffer.len_chars() + 1))
                };
                app.state_mut()
                    .set_selection_ends(Caret::after(a), Caret::before(b));
            }
            let event = match rng.below(18) {
                0..=2 => toggle.clone(),
                3..=4 => undo.clone(),
                5 => redo.clone(),
                6 => Event::Key(KeyEvent::new(Key::Enter)),
                7 => Event::Key(KeyEvent::new(Key::Backspace)),
                8 => Event::Key(KeyEvent::new(Key::Delete)),
                9 => Event::Key(KeyEvent::new(Key::Char('b')).with(Modifiers::CTRL)),
                10 => Event::Key(KeyEvent::new(Key::Tab)),
                11 => Event::Key(KeyEvent::new(Key::Tab).with(Modifiers::SHIFT)),
                12 => Event::Key(KeyEvent::new(Key::Left).with(Modifiers::SHIFT)),
                13 => Event::Key(KeyEvent::new(Key::Down)),
                _ => Event::Text(fragments[rng.below(fragments.len())].into()),
            };
            let context = format!("seed {seed} step {step}, source={source} {event:?}");
            let switching = event == toggle;
            app.handle(event);
            assert_eq!(
                app.state().index().is_source(),
                source ^ switching,
                "{context}"
            );
            if old != app.state().index().revision() {
                assert!(!switching, "{context}");
                replay(&mut model, app.state().last_edits(), &context);
            }
            assert_eq!(app.text(), model, "{context}");
            assert_eq!(app.is_dirty(), model != initial, "{context}");
            let errors = app.state().invariant_violations();
            assert!(errors.is_empty(), "{context}: {errors:?} in {model:?}");
            let plan = app.paint_plan();
            assert!(
                plan.lines
                    .iter()
                    .filter(|line| line.caret.is_some())
                    .count()
                    <= 1,
                "{context}"
            );
        }
        let mut undone = 0;
        while app.state().can_undo() {
            if rng.below(3) == 0 {
                app.handle(toggle.clone());
            }
            app.handle(undo.clone());
            let errors = app.state().invariant_violations();
            assert!(
                errors.is_empty(),
                "undo {undone} seed {seed} source={} {errors:?} {:?}",
                app.state().index().is_source(),
                app.text()
            );
            undone += 1;
        }
        assert_eq!(app.text(), initial, "seed {seed} undo");
        assert!(!app.is_dirty());
        // If the generated program ended on Undo, a previous redo entry
        // may sit below the ones we just created. Stop at the model state.
        for _ in 0..undone {
            assert!(app.state().can_redo(), "seed {seed} ended redo early");
            if rng.below(3) == 0 {
                app.handle(toggle.clone());
            }
            app.handle(redo.clone());
            let errors = app.state().invariant_violations();
            assert!(
                errors.is_empty(),
                "redo seed {seed} source={} {errors:?} {:?}",
                app.state().index().is_source(),
                app.text()
            );
        }
        assert_eq!(app.text(), model, "seed {seed} redo");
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

/// One random mouse event.
fn random_mouse(rng: &mut SplitMix64) -> Event {
    let kind = match rng.below(5) {
        0 => MouseKind::Down,
        1 => MouseKind::Drag,
        2 => MouseKind::Up,
        3 => MouseKind::DoubleClick,
        _ => MouseKind::TripleClick,
    };
    Event::Mouse(MouseEvent {
        kind,
        x: rng.below(320) as f32,
        y: rng.below(200) as f32,
        modifiers: Modifiers {
            shift: rng.below(3) == 0,
            ..Modifiers::NONE
        },
    })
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
    match rng.below(42) {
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
            key: Key::Char(['a', 'z', 'y', 's', 'c', 'x', 'v'][rng.below(7)]),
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
            0 => ConfirmChoice::Save,
            1 => ConfirmChoice::Discard,
            _ => ConfirmChoice::Cancel,
        }),
        29..=31 => random_mouse(rng),
        32 => Event::Clipboard(Some(
            match rng.below(3) {
                0 => "pasted",
                1 => "line one\r\nline two",
                _ => "é中🙂",
            }
            .to_string(),
        )),
        33 => Event::Clipboard(None),
        34 => Event::Focus(rng.below(2) == 0),
        35 => Event::ScrollBar(match rng.below(7) {
            0 => ScrollBarEvent::LineUp,
            1 => ScrollBarEvent::LineDown,
            2 => ScrollBarEvent::PageUp,
            3 => ScrollBarEvent::PageDown,
            4 => ScrollBarEvent::Thumb(rng.below(400) as f32),
            5 => ScrollBarEvent::Top,
            _ => ScrollBarEvent::Bottom,
        }),
        36 => match rng.below(3) {
            0 => Event::Copy,
            1 => Event::Cut,
            _ => Event::Paste,
        },
        37 => Event::Composition(CompositionEvent::Start),
        38 => Event::Composition(CompositionEvent::Update("にほ".to_string())),
        39 => Event::Composition(CompositionEvent::Commit("か".to_string())),
        40 => Event::Composition(CompositionEvent::Cancel),
        41 => Event::DpiChanged([96, 120, 144, 192][rng.below(4)]),
        // Exhaustiveness fallback for `usize`; `below(42)` covers 0..=41.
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
            let had_selection = !app.state().selection().is_collapsed();
            let effects = app.handle(event.clone());
            for effect in effects {
                if let Effect::CutToClipboard { target, .. } = effect {
                    app.handle(Event::CutCopied(target));
                }
            }
            // `last_edits` describes the last *command*: only replay it when
            // this event actually ran one (an unbound key leaves the previous
            // command's trace in place).
            let ran_command = match &event {
                Event::Key(key) => {
                    kern_view::keymap(*key).is_some()
                        || (kern_shell::shell_shortcut(*key) == Some(ShellAction::Cut)
                            && had_selection)
                }
                Event::Text(_) => true,
                // Every composition arm runs exactly one view command - even
                // Cancel while the find bar is focused - and `apply` clears
                // `last_edits`, so the trace is fresh (pinned by the
                // find-focused cancel test in kern-shell's composition suite).
                Event::Composition(_) => true,
                Event::Clipboard(Some(_)) => true,
                Event::Cut => had_selection,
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

/// A naive editor model: a char list with an anchor and a head index.
///
/// It re-derives selection behavior from first principles (clamp, drain,
/// splice) instead of calling the view, so agreement after every event is
/// evidence, not a tautology.
struct SelectionModel {
    text: Vec<char>,
    anchor: usize,
    head: usize,
    dragging: bool,
}

impl SelectionModel {
    fn new(text: &str) -> Self {
        Self {
            text: text.chars().collect(),
            anchor: 0,
            head: 0,
            dragging: false,
        }
    }

    fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn collapse(&mut self, at: usize) {
        self.anchor = at;
        self.head = at;
    }

    fn delete_selection(&mut self) {
        let range = self.range();
        self.text.drain(range.clone());
        self.collapse(range.start);
    }

    fn insert(&mut self, text: &str) {
        let range = self.range();
        let inserted: Vec<char> = text.chars().collect();
        let count = inserted.len();
        self.text.splice(range.clone(), inserted);
        self.collapse(range.start + count);
    }

    fn apply(&mut self, event: &Event, clipboard: &mut String) {
        match event {
            Event::Text(text) => self.insert(text),
            Event::Key(key) => match (key.key, key.modifiers.shift) {
                (Key::Left, true) => self.head = self.head.saturating_sub(1),
                (Key::Right, true) => self.head = (self.head + 1).min(self.text.len()),
                (Key::Left, false) => {
                    if self.anchor != self.head {
                        let start = self.range().start;
                        self.collapse(start);
                    } else {
                        self.head = self.head.saturating_sub(1);
                        self.anchor = self.head;
                    }
                }
                (Key::Right, false) => {
                    if self.anchor != self.head {
                        let end = self.range().end;
                        self.collapse(end);
                    } else {
                        self.head = (self.head + 1).min(self.text.len());
                        self.anchor = self.head;
                    }
                }
                (Key::Home, false) => {
                    let target = if self.anchor != self.head {
                        self.range().start
                    } else {
                        0
                    };
                    self.collapse(target);
                }
                (Key::End, false) => {
                    let target = if self.anchor != self.head {
                        self.range().end
                    } else {
                        self.text.len()
                    };
                    self.collapse(target);
                }
                (Key::Backspace, _) => {
                    if self.anchor != self.head {
                        self.delete_selection();
                    } else if self.head > 0 {
                        self.text.remove(self.head - 1);
                        self.collapse(self.head - 1);
                    }
                }
                (Key::Delete, _) => {
                    if self.anchor != self.head {
                        self.delete_selection();
                    } else if self.head < self.text.len() {
                        self.text.remove(self.head);
                    }
                }
                _ => panic!("the model sequence never generates {key:?}"),
            },
            Event::Copy => {
                let range = self.range();
                if !range.is_empty() {
                    *clipboard = self.text[range].iter().collect();
                }
            }
            Event::Cut => {
                let range = self.range();
                if !range.is_empty() {
                    *clipboard = self.text[range].iter().collect();
                    self.delete_selection();
                }
            }
            Event::Clipboard(Some(text)) => self.insert(text),
            Event::Clipboard(None) => {}
            Event::Mouse(mouse) => {
                let column = ((mouse.x / MockMetrics::MONOSPACE_ADVANCE).round() as usize)
                    .min(self.text.len());
                match mouse.kind {
                    MouseKind::Down => {
                        if !mouse.modifiers.shift {
                            self.collapse(column);
                        }
                        self.head = column;
                        self.dragging = true;
                    }
                    MouseKind::Drag => {
                        if self.dragging {
                            self.head = column;
                        }
                    }
                    MouseKind::Up => self.dragging = false,
                    MouseKind::DoubleClick | MouseKind::TripleClick | MouseKind::Context => {}
                }
            }
            _ => panic!("the model sequence never generates {event:?}"),
        }
    }
}

#[test]
fn seeded_selection_reference_model() {
    let mut rng = SplitMix64::new(0x5E1EC7);
    // Markdown-inert characters only: no marker can pair into emphasis or
    // start a list, so every Left/Right stays exactly one caret stop.
    const ALPHABET: &[char] = &['a', 'b', 'c', 'x', 'y', 'z', '1', '2'];
    let limit = 120;
    for round in 0..3u64 {
        let document: String = (0..(5 + rng.below(10)))
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        // Wide enough that the line never wraps: a click x is exactly a
        // character column.
        let mut app = app_with(&document, 2000.0, 120.0);
        let mut model = SelectionModel::new(&document);
        let mut clipboard = String::new();
        // What the host would hold, replayed from the app's clipboard effects.
        let mut app_clipboard = String::new();
        for step in 0..300 {
            // While a mouse button is down the app keeps the press anchor
            // across edits while the model re-anchors on every edit: the
            // sequence only drags or releases until the press ends.
            if model.dragging {
                let event = Event::Mouse(MouseEvent {
                    kind: if rng.below(3) == 0 {
                        MouseKind::Up
                    } else {
                        MouseKind::Drag
                    },
                    x: rng.below(model.text.len() + 1) as f32 * MockMetrics::MONOSPACE_ADVANCE,
                    y: 5.0,
                    modifiers: Modifiers::NONE,
                });
                model.apply(&event, &mut clipboard);
                app.handle(event.clone());
                continue;
            }
            let event = match rng.below(16) {
                0..=3 if model.text.len() < limit => {
                    let length = 1 + rng.below(3);
                    Event::Text(
                        (0..length)
                            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
                            .collect(),
                    )
                }
                0..=3 => Event::Key(KeyEvent::new(Key::Backspace)),
                4 => Event::Key(KeyEvent::new(Key::Left)),
                5 => Event::Key(KeyEvent::new(Key::Right)),
                6 => Event::Key(KeyEvent::new(Key::Left).with(Modifiers::SHIFT)),
                7 => Event::Key(KeyEvent::new(Key::Right).with(Modifiers::SHIFT)),
                8 => Event::Key(KeyEvent::new(Key::Home)),
                9 => Event::Key(KeyEvent::new(Key::End)),
                10 => Event::Key(KeyEvent::new(Key::Backspace)),
                11 => Event::Key(KeyEvent::new(Key::Delete)),
                12 => {
                    if rng.below(2) == 0 {
                        Event::Copy
                    } else {
                        Event::Cut
                    }
                }
                13 => Event::Clipboard(if clipboard.is_empty() {
                    None
                } else {
                    Some(clipboard.clone())
                }),
                14 => Event::Mouse(MouseEvent {
                    kind: MouseKind::Down,
                    x: rng.below(model.text.len() + 1) as f32 * MockMetrics::MONOSPACE_ADVANCE,
                    y: 5.0,
                    modifiers: if rng.below(3) == 0 {
                        Modifiers::SHIFT
                    } else {
                        Modifiers::NONE
                    },
                }),
                _ => Event::Mouse(MouseEvent {
                    kind: if rng.below(2) == 0 {
                        MouseKind::Drag
                    } else {
                        MouseKind::Up
                    },
                    x: rng.below(model.text.len() + 1) as f32 * MockMetrics::MONOSPACE_ADVANCE,
                    y: 5.0,
                    modifiers: Modifiers::NONE,
                }),
            };
            model.apply(&event, &mut clipboard);
            let effects = app.handle(event.clone());
            for effect in effects {
                match effect {
                    Effect::SetClipboard(text) => app_clipboard = text,
                    Effect::CutToClipboard { text, target } => {
                        app_clipboard = text;
                        app.handle(Event::CutCopied(target));
                    }
                    _ => {}
                }
            }
            assert_eq!(
                app_clipboard, clipboard,
                "round {round} step {step} after {event:?}: clipboard"
            );
            let expected: String = model.text.iter().collect();
            assert_eq!(
                app.text(),
                expected,
                "round {round} step {step} after {event:?}: text"
            );
            assert_eq!(
                app.state().selection().range(),
                model.range(),
                "round {round} step {step} after {event:?}: selection (document {:?})",
                model.text.iter().collect::<String>()
            );
            assert_eq!(
                app.state().caret().offset,
                model.head,
                "round {round} step {step} after {event:?}: caret"
            );
        }
    }
}
