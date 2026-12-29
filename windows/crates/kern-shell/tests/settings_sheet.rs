//! The settings sheet: modal key routing, row navigation, value changes
//! applying through the settings path, the paint overlay and seeded
//! randomized invariants.
//!
//! Tests use isolated directories in the Cargo target tree.

mod common;

use common::{app_with, markdown_document};
use kern_core::rng::SplitMix64;
use kern_core::WidgetKind;
use kern_shell::{
    settings_sheet, App, CompositionEvent, Config, ConfigMetrics, Effect, Event, LoadedConfig,
    MouseEvent, MouseKind, Palette, ScrollBarEvent, SettingsRow, TabbedMetrics, ThemeChoice,
    MAX_FONT_SIZE, MAX_TAB_WIDTH, MIN_FONT_SIZE, MIN_TAB_WIDTH,
};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers, TextMetrics};

use common::scratch_dir;

/// One key press with no modifier.
fn press<M: ConfigMetrics>(app: &mut App<M>, key: Key) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key)))
}

/// One key press with modifiers.
fn press_with<M: ConfigMetrics>(app: &mut App<M>, key: Key, modifiers: Modifiers) -> Vec<Effect> {
    app.handle(Event::Key(KeyEvent::new(key).with(modifiers)))
}

/// Open the sheet with Ctrl+, and assert it opened.
fn open_sheet<M: ConfigMetrics>(app: &mut App<M>) {
    press_with(app, Key::Char(','), Modifiers::CTRL);
    assert!(app.settings_open(), "Ctrl+, opens the sheet");
}

/// The selected row.
fn selected<M: TextMetrics + Clone>(app: &App<M>) -> SettingsRow {
    app.settings_sheet().expect("the sheet is open").selected()
}

/// The settings the last `SaveConfig` effect carried.
fn saved_config(effects: &[Effect]) -> Option<&Config> {
    effects.iter().find_map(|effect| match effect {
        Effect::SaveConfig(config) => Some(config),
        _ => None,
    })
}

/// Whether an effect list asks to save.
fn saves(effects: &[Effect]) -> bool {
    saved_config(effects).is_some()
}

/// Whether an effect list warns the user.
fn warns(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::ShowWarning(_)))
}

// -- open, close, modality ------------------------------------------------

#[test]
fn ctrl_comma_opens_and_escape_closes_without_touching_the_document() {
    let mut app = app_with("alpha\nbeta", 400.0, 300.0);
    app.state_mut().set_caret(kern_view::Caret::before(3));
    let caret = app.state().caret();
    let document = app.text();

    let effects = press_with(&mut app, Key::Char(','), Modifiers::CTRL);
    assert!(app.settings_open());
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(selected(&app), SettingsRow::Theme);

    // Ctrl+, again closes what it opened.
    press_with(&mut app, Key::Char(','), Modifiers::CTRL);
    assert!(!app.settings_open());

    // Escape closes too.
    open_sheet(&mut app);
    press(&mut app, Key::Escape);
    assert!(!app.settings_open());

    // The dedicated events are the same path.
    app.handle(Event::SettingsOpen);
    assert!(app.settings_open());
    app.handle(Event::SettingsClose);
    assert!(!app.settings_open());

    assert_eq!(app.text(), document);
    assert_eq!(app.state().caret(), caret);
}

#[test]
fn the_sheet_is_modal_for_editor_input() {
    let mut app = app_with("hello world", 400.0, 300.0);
    app.state_mut().set_selection(kern_view::Selection::new(
        kern_view::Caret::before(0),
        kern_view::Caret::before(5),
    ));
    open_sheet(&mut app);
    let caret = app.state().caret();
    let selection = app.state().selection();
    let document = app.text();

    // Typed text, clipboard traffic, mouse and plain editor keys do nothing
    // to the document while the sheet is open.
    app.handle(Event::Text("xyz".into()));
    let effects = app.handle(Event::Paste);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::RequestClipboard)),
        "{effects:?}"
    );
    for effects in [app.handle(Event::Copy), app.handle(Event::Cut)] {
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::SetClipboard(_))),
            "{effects:?}"
        );
    }
    let effects = app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 8.0,
        y: 5.0,
        modifiers: Modifiers::NONE,
    }));
    assert!(
        effects.is_empty(),
        "a mouse press is swallowed: {effects:?}"
    );
    press(&mut app, Key::Char('x'));
    press(&mut app, Key::Backspace);
    press(&mut app, Key::Tab);
    press(&mut app, Key::Enter);
    press(&mut app, Key::Escape);

    assert!(!app.settings_open());
    assert_eq!(app.text(), document);
    assert_eq!(app.state().caret(), caret);
    assert_eq!(app.state().selection(), selection);
}

#[test]
fn document_shortcuts_still_work_while_the_sheet_is_open() {
    let dir = scratch_dir("shortcuts");
    let path = dir.join("sheet-save.md");
    std::fs::write(&path, "hello").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 400.0, 300.0).expect("open");
    open_sheet(&mut app);

    let effects = press_with(&mut app, Key::Char('s'), Modifiers::CTRL);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Save { .. })),
        "Ctrl+S saves through the sheet: {effects:?}"
    );
    assert!(app.settings_open(), "the sheet stays open");

    let effects = press_with(&mut app, Key::Char('s'), Modifiers::CTRL_SHIFT);
    assert!(effects.contains(&Effect::SaveAsDialog));
    let effects = press_with(&mut app, Key::Char('o'), Modifiers::CTRL);
    assert!(effects.contains(&Effect::OpenDialog));

    // Find is not reachable behind the sheet.
    press_with(&mut app, Key::Char('f'), Modifiers::CTRL);
    assert!(app.find().is_none());
}

#[test]
fn the_sheet_overlays_an_open_find_bar_and_closes_first() {
    let mut app = app_with("alpha beta", 400.0, 300.0);
    press_with(&mut app, Key::Char('f'), Modifiers::CTRL);
    assert!(app.find().is_some());
    open_sheet(&mut app);
    let plan = app.paint_plan();
    assert!(plan.find.is_some());
    assert!(plan.sheet.is_some());

    // Escape closes the sheet; the find bar keeps its focus.
    press(&mut app, Key::Escape);
    assert!(!app.settings_open());
    assert!(app.find().is_some());
    // A second Escape closes the find bar.
    press(&mut app, Key::Escape);
    assert!(app.find().is_none());
}

// -- navigation and values -----------------------------------------------

#[test]
fn escape_keeps_the_applied_change_and_captures_composition_clipboard_and_wheel() {
    let mut app = app_with("hello", 400.0, 300.0);
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Light,
        ..app.config().clone()
    }));
    open_sheet(&mut app);
    press(&mut app, Key::Right); // dark
    let effects = app.handle(Event::SettingsAdjust(1)); // high contrast
    assert!(!saves(&effects), "coalesced: {effects:?}");
    let theme = app.config().theme;
    assert_eq!(theme, ThemeChoice::HighContrast);

    // Captured input kinds leave the document and the view alone.
    for event in [
        Event::Composition(CompositionEvent::Start),
        Event::Composition(CompositionEvent::Update("ab".into())),
        Event::Composition(CompositionEvent::Cancel),
        Event::Clipboard(Some("pasted".into())),
        Event::Wheel(40.0),
    ] {
        let effects = app.handle(event);
        assert!(effects.is_empty(), "{effects:?}");
    }
    assert_eq!(app.state().scroll(), 0.0, "the wheel is captured");
    assert_eq!(app.text(), "hello");

    // Escape does not revert: the change stays applied and is shown again.
    press(&mut app, Key::Escape);
    assert!(!app.settings_open());
    assert_eq!(app.config().theme, theme);
    open_sheet(&mut app);
    let plan = app.paint_plan();
    assert_eq!(
        plan.sheet.expect("painted").rows[0].value,
        "High Contrast",
        "reopening shows the applied change"
    );
}

#[test]
fn a_composition_dropped_by_the_sheet_never_commits_later() {
    let mut app = app_with("hello", 400.0, 300.0);
    app.handle(Event::Composition(CompositionEvent::Start));
    open_sheet(&mut app);
    app.handle(Event::Composition(CompositionEvent::Update("ab".into())));
    press(&mut app, Key::Escape);
    // The IME delivers its result after the sheet closed: it was typed into
    // the modal and must be discarded.
    app.handle(Event::Composition(CompositionEvent::Commit("ab".into())));
    assert_eq!(app.text(), "hello");

    // A fresh composition after that is ordinary text input again.
    app.handle(Event::Composition(CompositionEvent::Start));
    app.handle(Event::Composition(CompositionEvent::Commit("ok".into())));
    assert_eq!(app.text(), "okhello");
}

#[test]
fn a_swallowed_scrollbar_drag_resyncs_the_thumb() {
    let text = (0..80)
        .map(|line| format!("line {line}\n"))
        .collect::<String>();
    let mut app = app_with(&text, 400.0, 100.0);
    open_sheet(&mut app);
    let effects = app.handle(Event::ScrollBar(ScrollBarEvent::Thumb(120.0)));
    assert_eq!(app.state().scroll(), 0.0, "the sheet is modal");
    let metrics = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::SetScrollInfo(metrics) => Some(*metrics),
            _ => None,
        })
        .expect("the moved thumb is put back");
    assert_eq!(metrics, app.scroll_metrics());
    assert_eq!(metrics.position, 0.0);
}

#[test]
fn only_metric_owned_settings_rebuild_metrics() {
    use std::cell::Cell;
    use std::rc::Rc;

    /// Metrics that count how often the settings path asks them to rebuild.
    #[derive(Debug, Clone)]
    struct CountingMetrics {
        base: MockMetrics,
        rebuilds: Rc<Cell<usize>>,
    }

    impl TextMetrics for CountingMetrics {
        fn advance(&self, ch: char) -> f32 {
            self.base.advance(ch)
        }

        fn widget_advance(&self, widget: &WidgetKind) -> f32 {
            self.base.widget_advance(widget)
        }

        fn line_height(&self) -> f32 {
            self.base.line_height()
        }

        fn ascent(&self) -> f32 {
            self.base.ascent()
        }
    }

    impl ConfigMetrics for CountingMetrics {
        fn with_config(&self, config: &Config) -> Option<Self> {
            self.rebuilds.set(self.rebuilds.get() + 1);
            Some(Self {
                base: self.base.with_config(config)?,
                rebuilds: Rc::clone(&self.rebuilds),
            })
        }
    }

    let rebuilds = Rc::new(Cell::new(0));
    let metrics = CountingMetrics {
        base: MockMetrics::monospace(),
        rebuilds: Rc::clone(&rebuilds),
    };
    let mut app = App::from_text(metrics, "hello", 400.0, 300.0);
    open_sheet(&mut app);

    // Theme: palette only.
    press(&mut app, Key::Right);
    assert_eq!(rebuilds.get(), 0, "a theme change must not rebuild metrics");
    // Readable width: layout-affecting (it re-wraps through the view) but
    // not metric-owned.
    app.handle(Event::SettingsMove(3));
    press(&mut app, Key::Right);
    assert_eq!(
        rebuilds.get(),
        0,
        "a readable-width change must not rebuild metrics"
    );
    // Font size: metric-owned.
    app.handle(Event::SettingsMove(-2));
    assert_eq!(selected(&app), SettingsRow::FontSize);
    press(&mut app, Key::Right);
    assert_eq!(rebuilds.get(), 1);
    // Tab width: metric-owned.
    app.handle(Event::SettingsMove(1));
    assert_eq!(selected(&app), SettingsRow::TabWidth);
    press(&mut app, Key::Right);
    assert_eq!(rebuilds.get(), 2);
    // A step at the bound is not a change and rebuilds nothing.
    for _ in 0..64 {
        press(&mut app, Key::Right);
    }
    let at_bound = rebuilds.get();
    press(&mut app, Key::Right);
    assert_eq!(rebuilds.get(), at_bound);
}

#[test]
fn rows_navigate_with_up_down_tab_and_wrap() {
    let mut app = app_with("x", 400.0, 300.0);
    open_sheet(&mut app);
    let mut order = vec![selected(&app)];
    press(&mut app, Key::Down);
    order.push(selected(&app));
    press(&mut app, Key::Tab);
    order.push(selected(&app));
    press(&mut app, Key::Tab);
    order.push(selected(&app));
    press(&mut app, Key::Tab);
    order.push(selected(&app));
    press(&mut app, Key::Tab);
    order.push(selected(&app));
    assert_eq!(
        order,
        [
            SettingsRow::Theme,
            SettingsRow::FontSize,
            SettingsRow::TabWidth,
            SettingsRow::ReadableWidth,
            SettingsRow::FontFamily,
            SettingsRow::Theme,
        ]
    );
    press(&mut app, Key::Up);
    assert_eq!(selected(&app), SettingsRow::FontFamily);
    press_with(&mut app, Key::Tab, Modifiers::SHIFT);
    assert_eq!(selected(&app), SettingsRow::ReadableWidth);

    // The dedicated event moves (and wraps) the same way.
    app.handle(Event::SettingsMove(2));
    assert_eq!(selected(&app), SettingsRow::Theme);
    app.handle(Event::SettingsMove(-1));
    assert_eq!(selected(&app), SettingsRow::FontFamily);
    app.handle(Event::SettingsMove(i32::MIN));
    assert!(SettingsRow::ALL.contains(&selected(&app)));
    app.handle(Event::SettingsMove(i32::MIN));
    assert!(SettingsRow::ALL.contains(&selected(&app)));
}

#[test]
fn the_theme_row_cycles_the_built_in_themes_and_saves_on_close() {
    let mut app = app_with("x", 400.0, 300.0);
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Light,
        ..app.config().clone()
    }));
    open_sheet(&mut app);
    assert_eq!(app.palette(), &Palette::LIGHT);

    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config().theme, ThemeChoice::Dark);
    assert_eq!(app.palette(), &Palette::DARK);
    assert!(!saves(&effects), "the save is coalesced: {effects:?}");
    assert!(
        effects.contains(&Effect::SetPalette(Palette::DARK)),
        "the host is told to rebuild its brushes: {effects:?}"
    );
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(app.paint_plan().palette, Palette::DARK);

    press(&mut app, Key::Right);
    assert_eq!(app.config().theme, ThemeChoice::HighContrast);
    assert_eq!(app.palette(), &Palette::HIGH_CONTRAST);
    press(&mut app, Key::Right);
    assert_eq!(app.config().theme, ThemeChoice::System, "Custom is skipped");

    // Left wraps backwards; '-' and '+' are the same steps.
    press(&mut app, Key::Left);
    assert_eq!(app.config().theme, ThemeChoice::HighContrast);
    press(&mut app, Key::Char('-'));
    assert_eq!(app.config().theme, ThemeChoice::Dark);
    press(&mut app, Key::Char('+'));

    let plan = app.paint_plan();
    let theme_row = &plan.sheet.as_ref().expect("sheet painted").rows[0];
    assert_eq!(theme_row.row, SettingsRow::Theme);
    assert_eq!(theme_row.value, "High Contrast");

    // Closing flushes exactly one save with the last applied config.
    let effects = app.handle(Event::SettingsClose);
    assert_eq!(saved_config(&effects), Some(app.config()));
    let effects = app.handle(Event::SettingsClose);
    assert!(
        !saves(&effects),
        "a second close saves nothing: {effects:?}"
    );
}

#[test]
fn a_stored_custom_theme_shows_and_paints_the_dark_fallback() {
    // A hand-edited config can hold Custom with no host palette installed.
    let mut app = app_with("x", 400.0, 300.0).with_config(Config {
        theme: ThemeChoice::Custom,
        ..Config::default()
    });
    assert_eq!(app.palette(), &Palette::DARK, "the defined fallback");
    open_sheet(&mut app);
    let plan = app.paint_plan();
    let theme_row = &plan.sheet.as_ref().expect("sheet painted").rows[0];
    assert_eq!(theme_row.row, SettingsRow::Theme);
    assert_eq!(theme_row.value, "Custom (not installed, using Dark)");
    // One adjustment leaves Custom for a built-in theme.
    press(&mut app, Key::Right);
    assert_eq!(app.config().theme, ThemeChoice::System);
    assert_eq!(app.palette(), &Palette::LIGHT);
}

#[test]
fn the_font_size_row_steps_through_the_metrics_and_clamps() {
    let mut app = app_with("hello", 400.0, 300.0);
    open_sheet(&mut app);
    press(&mut app, Key::Down);
    assert_eq!(selected(&app), SettingsRow::FontSize);
    let before = app.state().metrics().line_height();
    assert_eq!(before, MockMetrics::LINE_HEIGHT);

    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config().font_size, 17.0);
    assert_eq!(app.state().metrics().line_height(), 21.25);
    assert!(app.state().metrics().line_height() > before);
    assert!(
        !saves(&effects),
        "the save is coalesced until the sheet closes: {effects:?}"
    );

    // At the top bound a step changes nothing and emits nothing.
    for _ in 0..200 {
        press(&mut app, Key::Right);
    }
    assert_eq!(app.config().font_size, MAX_FONT_SIZE);
    let effects = press(&mut app, Key::Right);
    assert!(
        effects.is_empty(),
        "a bound step emits nothing: {effects:?}"
    );

    press(&mut app, Key::Left);
    assert_eq!(app.config().font_size, MAX_FONT_SIZE - 1.0);
    for _ in 0..300 {
        press(&mut app, Key::Left);
    }
    assert_eq!(app.config().font_size, MIN_FONT_SIZE);
    assert!(press(&mut app, Key::Left).is_empty());

    // One save at close, carrying the final value.
    let effects = app.handle(Event::SettingsClose);
    assert_eq!(
        saved_config(&effects).map(|config| config.font_size),
        Some(MIN_FONT_SIZE)
    );
}

#[test]
fn the_tab_width_row_steps_through_tabbed_metrics_and_clamps() {
    let metrics = TabbedMetrics::new(MockMetrics::monospace(), 4);
    let mut app = App::from_text(metrics, "\tx", 400.0, 300.0);
    open_sheet(&mut app);
    app.handle(Event::SettingsMove(2));
    assert_eq!(selected(&app), SettingsRow::TabWidth);
    let line_width = |app: &App<TabbedMetrics<MockMetrics>>| {
        app.state().layout().line(0).expect("one line").width
    };
    assert_eq!(line_width(&app), 40.0);

    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config().tab_width, 5);
    assert_eq!(app.state().metrics().tab_width(), 5);
    assert_eq!(line_width(&app), 48.0);
    assert!(
        !saves(&effects),
        "the save is coalesced until the sheet closes: {effects:?}"
    );

    for _ in 0..64 {
        press(&mut app, Key::Right);
    }
    assert_eq!(app.config().tab_width, MAX_TAB_WIDTH);
    assert!(press(&mut app, Key::Right).is_empty());
    for _ in 0..64 {
        press(&mut app, Key::Left);
    }
    assert_eq!(app.config().tab_width, MIN_TAB_WIDTH);
    assert!(press(&mut app, Key::Left).is_empty());

    // One save at close, carrying the final value.
    let effects = app.handle(Event::SettingsClose);
    assert_eq!(
        saved_config(&effects).map(|config| config.tab_width),
        Some(MIN_TAB_WIDTH)
    );
}

#[test]
fn the_readable_width_row_cycles_presets_and_off() {
    // Wide enough that every preset leaves a margin (400 would not).
    let mut app = app_with("x", 1000.0, 300.0);
    open_sheet(&mut app);
    app.handle(Event::SettingsMove(3));
    assert_eq!(selected(&app), SettingsRow::ReadableWidth);

    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config().readable_width, Some(640.0));
    assert_eq!(app.state().inset(), 180.0, "the sheet change re-lays out");
    for line in app.state().layout().lines() {
        assert_eq!(line.x, 180.0);
    }
    assert!(
        !saves(&effects),
        "the save is coalesced until the sheet closes: {effects:?}"
    );
    press(&mut app, Key::Right);
    assert_eq!(app.state().inset(), 100.0);
    press(&mut app, Key::Right);
    assert_eq!(app.config().readable_width, Some(1000.0));
    assert_eq!(app.state().inset(), 0.0);
    press(&mut app, Key::Right);
    assert_eq!(app.config().readable_width, None, "the cycle ends at off");
    let plan = app.paint_plan();
    let row = &plan.sheet.as_ref().expect("sheet painted").rows[3];
    assert_eq!(row.value, "Off");

    let effects = app.handle(Event::SettingsClose);
    assert_eq!(saved_config(&effects), Some(app.config()));
}

// -- apply failures and read-only ----------------------------------------

/// Metrics whose backend cannot rebuild itself for a new config.
#[derive(Debug, Clone)]
struct RefusingMetrics(MockMetrics);

impl TextMetrics for RefusingMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.0.advance(ch)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        self.0.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.0.line_height()
    }

    fn ascent(&self) -> f32 {
        self.0.ascent()
    }
}

impl ConfigMetrics for RefusingMetrics {
    fn with_config(&self, _config: &Config) -> Option<Self> {
        None
    }
}

#[test]
fn a_failed_apply_is_surfaced_and_never_saved() {
    let mut app = App::from_text(
        RefusingMetrics(MockMetrics::monospace()),
        "hello",
        400.0,
        300.0,
    );
    open_sheet(&mut app);
    // Font size is metric-owned: its rebuild can fail.
    press(&mut app, Key::Down);
    assert_eq!(selected(&app), SettingsRow::FontSize);
    let before = app.config().clone();
    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config(), &before, "nothing is committed");
    assert_eq!(
        app.palette(),
        &Palette::LIGHT,
        "the palette is not switched"
    );
    assert!(!saves(&effects), "an unapplied config is never saved");
    assert!(warns(&effects), "the failure is reported: {effects:?}");
    assert!(app.settings_open());
    let plan = app.paint_plan();
    assert_eq!(
        plan.sheet.expect("sheet painted").rows[1].value,
        "16 px",
        "the row still shows the applied value"
    );
}

#[test]
fn a_palette_only_change_does_not_rebuild_metrics() {
    // F-AR-001: a theme change is pure app state, so a metrics backend that
    // cannot rebuild must not block it (and a real one must not re-lay out).
    let mut app = App::from_text(
        RefusingMetrics(MockMetrics::monospace()),
        "hello",
        400.0,
        300.0,
    );
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Light,
        ..app.config().clone()
    }));
    open_sheet(&mut app);
    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config().theme, ThemeChoice::Dark, "applied");
    assert_eq!(app.palette(), &Palette::DARK, "palette switched");
    assert!(
        !warns(&effects),
        "no metrics rebuild, no failure: {effects:?}"
    );
    assert!(
        effects.contains(&Effect::SetPalette(Palette::DARK)),
        "{effects:?}"
    );
    // Readable width is not metric-owned either (the row is row 4): it
    // re-wraps through the view, so a backend that cannot rebuild metrics
    // must not block it.
    app.handle(Event::SettingsMove(3));
    assert_eq!(selected(&app), SettingsRow::ReadableWidth);
    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config().readable_width, Some(640.0));
    assert!(!warns(&effects), "{effects:?}");

    // The coalesced save still leaves on close.
    let effects = app.handle(Event::SettingsClose);
    assert!(saves(&effects), "{effects:?}");
}

#[test]
fn a_read_only_config_applies_in_memory_warns_once_and_syncs_the_palette() {
    let mut app = app_with("x", 400.0, 300.0).with_loaded_config(LoadedConfig {
        config: Config::default(),
        warnings: Vec::new(),
        read_only: true,
    });
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Light,
        ..app.config().clone()
    }));
    open_sheet(&mut app);
    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config().theme, ThemeChoice::Dark, "applied in memory");
    assert!(!saves(&effects), "a newer file is never written");
    assert!(warns(&effects), "the read-only file is explained");
    // The host rebuilds its retained brushes from this effect even though
    // nothing is written, and before the modal warning can pump messages.
    let palette_at = effects
        .iter()
        .position(|effect| matches!(effect, Effect::SetPalette(_)))
        .expect("the palette change reaches the host");
    let warning_at = effects
        .iter()
        .position(|effect| matches!(effect, Effect::ShowWarning(_)))
        .expect("warned");
    assert!(
        palette_at < warning_at,
        "brushes sync before the warning box: {effects:?}"
    );

    // A second change applies but does not show another modal warning.
    let effects = press(&mut app, Key::Right);
    assert_eq!(app.config().theme, ThemeChoice::HighContrast);
    assert!(!warns(&effects), "{effects:?}");

    // Reopening starts a new sheet session: the warning comes back.
    app.handle(Event::SettingsClose);
    open_sheet(&mut app);
    let plan = app.paint_plan();
    assert!(
        plan.sheet.expect("painted").footer.contains("Read-only"),
        "the read-only state stays visible between warnings"
    );
    let effects = press(&mut app, Key::Right);
    assert!(warns(&effects), "a new session warns again: {effects:?}");
}

// -- persistence and paint -----------------------------------------------

#[test]
fn sheet_changes_round_trip_through_the_config_file() {
    let dir = scratch_dir("round-trip");
    let path = dir.join("config.json");
    let mut app = app_with("x", 400.0, 300.0);
    open_sheet(&mut app);
    press(&mut app, Key::Right); // theme Kern Paper
    press(&mut app, Key::Down);
    press(&mut app, Key::Right); // font 17
    press(&mut app, Key::Down);
    press(&mut app, Key::Right); // tab 5
    press(&mut app, Key::Down);
    press(&mut app, Key::Right); // readable 640
    assert_eq!(app.config().theme, ThemeChoice::KernPaper);
    assert_eq!(app.config().font_size, 17.0);
    assert_eq!(app.config().tab_width, 5);
    assert_eq!(app.config().readable_width, Some(640.0));

    app.config().save(&path).expect("save");
    let loaded = Config::load(&path);
    assert_eq!(&loaded.config, app.config());
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert!(!loaded.read_only);
}

#[test]
fn the_sheet_paints_as_an_overlay_without_breaking_editor_tiling() {
    let mut app = app_with("alpha\nbeta\ngamma\ndelta", 400.0, 300.0);
    let before = app.paint_plan();
    assert!(before.sheet.is_none());

    open_sheet(&mut app);
    let plan = app.paint_plan();
    let sheet = plan.sheet.as_ref().expect("the sheet is in the plan");
    assert_eq!(sheet.rows.len(), SettingsRow::ALL.len());
    let labels: Vec<&str> = sheet.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Theme",
            "Font size",
            "Tab width",
            "Readable width",
            "Font family"
        ]
    );
    let values: Vec<&str> = sheet.rows.iter().map(|row| row.value.as_str()).collect();
    assert_eq!(
        values,
        ["System", "16 px", "4 columns", "Off", "System default"]
    );
    assert_eq!(sheet.rows.iter().filter(|row| row.selected).count(), 1);
    assert_eq!(sheet.rows.iter().position(|row| row.selected), Some(0));
    assert!(!sheet.footer.is_empty());

    // The panel sits inside the client area with the expected width, and its
    // rows stack inside it.
    assert_eq!(sheet.rect.x, 16.0);
    assert_eq!(sheet.rect.width, 368.0);
    assert!(sheet.rect.x + sheet.rect.width <= plan.width);
    let mut last_y = sheet.rect.y;
    for row in &sheet.rows {
        assert!(row.y > last_y, "rows stack top to bottom");
        assert!(row.height > 0.0);
        assert!(row.y + row.height <= sheet.rect.y + sheet.rect.height + 0.01);
        last_y = row.y;
    }

    // The editor underneath still tiles exactly as before the overlay.
    assert_eq!(plan.lines, before.lines);
    assert_eq!(plan.find, before.find);
    assert_eq!(plan.palette, before.palette);
    assert_eq!(plan.width, before.width);
    assert_eq!(plan.height, before.height);

    // Selecting another row moves the distinguished row, not the layout.
    press(&mut app, Key::Down);
    let plan = app.paint_plan();
    let sheet = plan.sheet.as_ref().expect("still painted");
    assert_eq!(sheet.rows.iter().position(|row| row.selected), Some(1));
    assert_eq!(plan.lines.len(), before.lines.len());
}

#[test]
fn narrow_windows_elide_sheet_text_to_the_panel() {
    // F-AR-003: no row or footer text may spill outside the panel, however
    // narrow the window is.
    for width in [40.0, 100.0, 200.0, 400.0, 900.0] {
        let mut app = app_with("x", width, 300.0);
        open_sheet(&mut app);
        let plan = app.paint_plan();
        let sheet = plan.sheet.expect("painted");
        let metrics = app.state().metrics();
        let content = (sheet.rect.width - 16.0).max(0.0);
        assert!(
            metrics.run_advance(&sheet.footer) <= content + 0.01,
            "width {width}: footer {:?}",
            sheet.footer
        );
        for row in &sheet.rows {
            assert!(
                metrics.run_advance(&row.label) + metrics.run_advance(&row.value) <= content + 0.01,
                "width {width}: {row:?}"
            );
            assert!(row.y.is_finite() && row.height > 0.0, "width {width}");
        }
    }
}

#[test]
fn the_sheet_does_not_shift_when_the_find_strip_opens() {
    let mut plain = app_with("alpha beta", 400.0, 300.0);
    open_sheet(&mut plain);
    let without = plain.paint_plan().sheet.expect("painted").rect;

    let mut with_find = app_with("alpha beta", 400.0, 300.0);
    press_with(&mut with_find, Key::Char('f'), Modifiers::CTRL);
    open_sheet(&mut with_find);
    let plan = with_find.paint_plan();
    let with = plan.sheet.expect("painted").rect;
    assert!(plan.find.is_some());
    // The panel centers in the client area, strip included: opening the find
    // strip does not move it.
    assert_eq!(with, without);
}

// -- seeded randomized invariants -----------------------------------------

/// The rows in sheet order, written out literally (not `SettingsRow::ALL`,
/// which is part of the code under test through `SettingsRow::next`).
const MODEL_FONTS: [&str; 6] = [
    "System default",
    "Georgia",
    "Cambria",
    "Calibri",
    "Consolas",
    "Malgun Gothic",
];
const MODEL_ROWS: [SettingsRow; 5] = [
    SettingsRow::Theme,
    SettingsRow::FontSize,
    SettingsRow::TabWidth,
    SettingsRow::ReadableWidth,
    SettingsRow::FontFamily,
];

/// The built-in theme cycle, written out literally.
const MODEL_THEMES: [ThemeChoice; 33] = ThemeChoice::BUILT_INS;

/// The readable-width presets, written out literally.
const MODEL_READABLE: [Option<f32>; 4] = [None, Some(640.0), Some(800.0), Some(1000.0)];

/// An independent reference model of the sheet: the selection, every setting
/// value and whether an unsaved change is pending, stepped from the documented
/// key map with literal bounds and preset tables.
struct SheetModel {
    open: bool,
    selected: usize,
    theme: usize,
    font_size: f32,
    tab_width: usize,
    readable: usize,
    family: usize,
    /// A change was applied and is waiting for the sheet to close.
    pending: bool,
}

impl SheetModel {
    fn new() -> Self {
        let config = Config::default();
        Self {
            open: false,
            selected: 0,
            theme: MODEL_THEMES
                .iter()
                .position(|theme| *theme == config.theme)
                .expect("the default theme is in the model"),
            font_size: config.font_size,
            tab_width: config.tab_width,
            family: 0,
            readable: MODEL_READABLE
                .iter()
                .position(|width| *width == config.readable_width)
                .expect("off is in the model"),
            pending: false,
        }
    }

    /// The config the app must hold after the model's events.
    fn config(&self) -> Config {
        Config {
            theme: MODEL_THEMES[self.theme],
            font_family: MODEL_FONTS[self.family].to_owned(),
            font_size: self.font_size,
            tab_width: self.tab_width,
            readable_width: MODEL_READABLE[self.readable],
            ..Config::default()
        }
    }

    /// The values the five painted rows must show, written independently of
    /// the sheet's formatting code.
    fn values(&self) -> [String; 5] {
        [
            MODEL_THEMES[self.theme].label().to_string(),
            format!("{} px", self.font_size),
            format!(
                "{} column{}",
                self.tab_width,
                if self.tab_width == 1 { "" } else { "s" }
            ),
            match MODEL_READABLE[self.readable] {
                None => "Off".to_string(),
                Some(width) => format!("{width} px"),
            },
            MODEL_FONTS[self.family].to_owned(),
        ]
    }

    /// Step the selected value by `delta`, recording that a save is due.
    fn adjust(&mut self, delta: i32) {
        let before = (
            self.theme,
            self.font_size,
            self.tab_width,
            self.readable,
            self.family,
        );
        let len = |values: usize| values as i64;
        match MODEL_ROWS[self.selected] {
            SettingsRow::Theme => {
                self.theme = (self.theme as i64 + i64::from(delta))
                    .rem_euclid(len(MODEL_THEMES.len())) as usize;
            }
            SettingsRow::FontSize => {
                self.font_size = (self.font_size + delta as f32).clamp(6.0, 96.0);
            }
            SettingsRow::TabWidth => {
                self.tab_width = (self.tab_width as i64 + i64::from(delta)).clamp(1, 32) as usize;
            }
            SettingsRow::FontFamily => {
                self.family = (self.family as i64 + i64::from(delta))
                    .rem_euclid(len(MODEL_FONTS.len())) as usize;
            }
            SettingsRow::ReadableWidth => {
                self.readable = (self.readable as i64 + i64::from(delta))
                    .rem_euclid(len(MODEL_READABLE.len())) as usize;
            }
        }
        if (
            self.theme,
            self.font_size,
            self.tab_width,
            self.readable,
            self.family,
        ) != before
        {
            self.pending = true;
        }
    }

    /// Apply one event; returns whether it flushes the pending save.
    fn apply(&mut self, event: &Event) -> bool {
        let was_pending = self.pending;
        let mut closed = false;
        match event {
            Event::SettingsOpen => {
                if !self.open {
                    self.open = true;
                    self.selected = 0;
                }
            }
            Event::SettingsClose => {
                closed = self.open;
                self.open = false;
            }
            Event::SettingsMove(delta) => {
                if self.open {
                    self.selected =
                        (self.selected as i64 + i64::from(*delta)).rem_euclid(5) as usize;
                }
            }
            Event::SettingsAdjust(delta) => {
                if self.open {
                    self.adjust(*delta);
                }
            }
            Event::SettingsActivate => {
                if self.open {
                    self.adjust(1);
                }
            }
            Event::Key(key) => {
                let toggle = key.modifiers.ctrl && key.key == Key::Char(',');
                if self.open {
                    if key.key == Key::Escape || toggle {
                        closed = true;
                        self.open = false;
                    } else if !(key.modifiers.ctrl || key.modifiers.alt) {
                        match key.key {
                            Key::Up => self.selected = (self.selected + 4) % 5,
                            Key::Down => self.selected = (self.selected + 1) % 5,
                            Key::Tab if key.modifiers.shift => {
                                self.selected = (self.selected + 4) % 5
                            }
                            Key::Tab => self.selected = (self.selected + 1) % 5,
                            Key::Left | Key::Char('-') => self.adjust(-1),
                            Key::Right | Key::Char('+') | Key::Char('=') => self.adjust(1),
                            Key::Enter => self.adjust(1),
                            _ => {}
                        }
                    }
                } else if toggle {
                    self.open = true;
                    self.selected = 0;
                }
            }
            _ => {}
        }
        if closed {
            self.pending = false;
        }
        closed && was_pending
    }
}

/// One random sheet-driving event: while closed only events that open it,
/// while open the full sheet key map plus captured editor input (text,
/// clipboard, composition, mouse) that must not reach the document.
fn random_sheet_event(rng: &mut SplitMix64, open: bool) -> Event {
    if !open {
        return match rng.below(3) {
            0 => Event::SettingsOpen,
            _ => Event::Key(KeyEvent::new(Key::Char(',')).with(Modifiers::CTRL)),
        };
    }
    match rng.below(20) {
        0 => Event::SettingsClose,
        1 => Event::SettingsMove(rng.below(5) as i32 - 2),
        2 => Event::SettingsAdjust(rng.below(5) as i32 - 2),
        3 => Event::SettingsActivate,
        4 => Event::Key(KeyEvent::new(Key::Up)),
        5 => Event::Key(KeyEvent::new(Key::Down)),
        6 => Event::Key(KeyEvent::new(Key::Tab)),
        7 => Event::Key(KeyEvent::new(Key::Tab).with(Modifiers::SHIFT)),
        8 => Event::Key(KeyEvent::new(Key::Left)),
        9 => Event::Key(KeyEvent::new(Key::Right)),
        10 => Event::Key(KeyEvent::new(Key::Enter)),
        11 => Event::Key(KeyEvent::new(Key::Char(if rng.below(2) == 0 {
            '-'
        } else {
            '+'
        }))),
        12 => Event::Key(KeyEvent::new(Key::Escape)),
        13 => Event::Text("typed".into()),
        14 => Event::Clipboard(Some("pasted".into())),
        15 => Event::Paste,
        16 => Event::Composition(CompositionEvent::Update("zz".into())),
        17 => Event::Key(KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL)),
        18 => Event::Key(KeyEvent::new(Key::Char('f')).with(Modifiers::CTRL)),
        _ => Event::Mouse(MouseEvent {
            kind: MouseKind::Down,
            x: 4.0,
            y: 4.0,
            modifiers: Modifiers::NONE,
        }),
    }
}

/// System uses the platform-independent fallback in the model. Named
/// preset colors are checked against the Mac source by gen-themes.py.
fn expected_palette(theme: ThemeChoice) -> Palette {
    match theme {
        ThemeChoice::Light => Palette::LIGHT,
        ThemeChoice::Dark => Palette::DARK,
        ThemeChoice::HighContrast => Palette::HIGH_CONTRAST,
        ThemeChoice::Custom => Palette::DARK,
        ThemeChoice::System => Palette::LIGHT,
        preset => Palette::for_choice(preset),
    }
}

#[test]
fn seeded_sheet_events_keep_the_config_app_and_paint_invariants() {
    let mut rng = SplitMix64::new(0x5EED_0028);
    let dir = scratch_dir("seeded");
    for round in 0..20 {
        let mut app = app_with(&markdown_document(&mut rng), 360.0, 240.0);
        let document = app.text();
        let caret = app.state().caret();
        let selection = app.state().selection();
        let mut model = SheetModel::new();
        for step in 0..50 {
            let event = random_sheet_event(&mut rng, model.open);
            let context = format!("round {round} step {step}: {event:?}");
            let before = app.config().clone();
            let before_palette = *app.palette();
            let effects = app.handle(event.clone());
            let flushed = model.apply(&event);

            // The sheet's state and every value follow the reference model.
            assert_eq!(app.settings_open(), model.open, "{context}");
            if let Some(sheet) = app.settings_sheet() {
                assert_eq!(sheet.selected(), MODEL_ROWS[model.selected], "{context}");
            }
            assert_eq!(app.config(), &model.config(), "{context}");
            assert_eq!(
                *app.palette(),
                expected_palette(app.config().theme),
                "{context}"
            );
            assert_eq!(
                app.state().metrics().line_height(),
                app.config().font_size * 1.25,
                "{context}"
            );

            // A save is coalesced: it leaves only when the sheet closes, and
            // it carries the applied config.
            if flushed {
                assert_eq!(
                    saved_config(&effects),
                    Some(app.config()),
                    "{context}: {effects:?}"
                );
            } else {
                assert!(!saves(&effects), "{context}: {effects:?}");
            }
            // A palette change always tells the host to rebuild its brushes,
            // saved or not.
            let palette_changed = *app.palette() != before_palette;
            assert_eq!(
                effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::SetPalette(_))),
                palette_changed,
                "{context}: {effects:?}"
            );
            // No warnings: the sheet's steps stay inside the accepted ranges.
            assert!(!warns(&effects), "{context}: {effects:?}");
            if app.config() != &before {
                assert!(effects.contains(&Effect::Repaint), "{context}");
            }

            // Captured input never reaches the document, the caret or the
            // selection.
            assert_eq!(app.text(), document, "{context}");
            assert_eq!(app.state().caret(), caret, "{context}");
            assert_eq!(app.state().selection(), selection, "{context}");

            // The paint plan agrees with the state and stays well formed.
            let plan = app.paint_plan();
            assert_eq!(plan.width, app.state().width(), "{context}");
            assert_eq!(plan.height, app.state().viewport_height(), "{context}");
            match (&plan.sheet, app.settings_sheet()) {
                (None, None) => {}
                (Some(paint), Some(sheet)) => {
                    assert_eq!(paint.rows.len(), MODEL_ROWS.len(), "{context}");
                    assert_eq!(
                        paint.rows.iter().filter(|row| row.selected).count(),
                        1,
                        "{context}"
                    );
                    let selected = paint.rows.iter().find(|row| row.selected).unwrap();
                    assert_eq!(selected.row, sheet.selected(), "{context}");
                    for (row, expected) in paint.rows.iter().zip(model.values()) {
                        assert_eq!(row.value, expected, "{context}");
                    }
                    assert!(paint.rect.x.is_finite() && paint.rect.y.is_finite());
                    assert!(paint.rect.width >= 0.0 && paint.rect.height >= 0.0);
                    assert!(
                        paint.rect.x + paint.rect.width <= plan.width + 0.01,
                        "{context}"
                    );
                    let metrics = app.state().metrics();
                    let content = (paint.rect.width - 16.0).max(0.0);
                    assert!(
                        metrics.run_advance(&paint.footer) <= content + 0.01,
                        "{context}"
                    );
                    for row in &paint.rows {
                        assert!(row.y.is_finite() && row.height > 0.0, "{context}");
                        assert!(
                            metrics.run_advance(&row.label) + metrics.run_advance(&row.value)
                                <= content + 0.01,
                            "{context}"
                        );
                    }
                    let mut last_y = f32::NEG_INFINITY;
                    for row in &paint.rows {
                        assert!(row.y > last_y, "{context}");
                        last_y = row.y;
                    }
                }
                (paint, state) => {
                    panic!("{context}: sheet plan {paint:?} disagrees with state {state:?}")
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
        assert_eq!(app.text(), document, "sheet events never edit the document");

        // The final config saves and loads back exactly.
        let path = dir.join(format!("round-{round}.json"));
        app.config()
            .save(&path)
            .unwrap_or_else(|error| panic!("round {round}: save: {error}"));
        let loaded = Config::load(&path);
        assert_eq!(&loaded.config, app.config(), "round {round}");
        assert!(
            loaded.warnings.is_empty(),
            "round {round}: {:?}",
            loaded.warnings
        );
    }
}

#[test]
fn sheet_value_helpers_match_the_painted_rows() {
    // The paint plan and the pure formatting agree for every row.
    let mut app = app_with("x", 400.0, 300.0);
    open_sheet(&mut app);
    let plan = app.paint_plan();
    let custom_installed = app.custom_palette().is_some();
    for row in &plan.sheet.as_ref().expect("sheet painted").rows {
        assert_eq!(
            row.value,
            settings_sheet::value(app.config(), row.row, custom_installed)
        );
    }
}

#[test]
fn settings_buttons_share_paint_geometry_cancel_drags_and_never_type() {
    let mut app = app_with("untouched", 640., 475.);
    open_sheet(&mut app);
    let sheet = app.paint_plan().sheet.unwrap();
    let row = &sheet.rows[1];
    let next = row.next;
    let previous = row.previous;
    let pointer = |kind, control: kern_view::Rect| {
        Event::Mouse(MouseEvent {
            kind,
            x: control.x + control.width * 0.5,
            y: control.y + control.height * 0.5,
            modifiers: Modifiers::NONE,
        })
    };
    app.handle(pointer(MouseKind::Down, next));
    app.handle(pointer(MouseKind::Up, previous));
    assert_eq!(app.config().font_size, 16.);
    app.handle(pointer(MouseKind::Down, next));
    app.handle(Event::Focus(false));
    app.handle(pointer(MouseKind::Up, next));
    assert_eq!(app.config().font_size, 16.);
    app.handle(Event::Focus(true));
    for (control, size) in [(next, 17.), (previous, 16.)] {
        app.handle(pointer(MouseKind::Down, control));
        let effects = app.handle(pointer(MouseKind::Up, control));
        assert!(effects.contains(&Effect::Repaint));
        assert!(!saves(&effects));
        assert_eq!(selected(&app), SettingsRow::FontSize);
        assert_eq!(app.config().font_size, size);
    }
    let family = sheet.rows.last().unwrap();
    app.handle(pointer(MouseKind::Down, family.next));
    app.handle(pointer(MouseKind::Up, family.next));
    assert_eq!(app.config().font_family, "Georgia");
    let mut name = family.next;
    name.x -= 56.;
    app.handle(pointer(MouseKind::Down, name));
    assert!(app
        .handle(pointer(MouseKind::Up, name))
        .contains(&Effect::ChooseFont));
    assert!(
        press_with(&mut app, Key::Char('f'), Modifiers::CTRL_SHIFT).contains(&Effect::ChooseFont)
    );
    app.handle(pointer(MouseKind::Down, sheet.done));
    let effects = app.handle(pointer(MouseKind::Up, sheet.done));
    assert!(saves(&effects));
    assert!(!app.settings_open());
    assert_eq!(app.text(), "untouched");
    assert!(!app.is_dirty());
}

#[test]
fn zoom_clamps_and_resets_without_document_changes_or_altgr_interception() {
    let mut app = app_with("Zoom me", 500., 340.);
    for (key, steps, expected) in [
        ('=', 1, 17.),
        ('+', 100, MAX_FONT_SIZE),
        ('-', 100, MIN_FONT_SIZE),
        ('0', 1, 16.),
    ] {
        for _ in 0..steps {
            press_with(&mut app, Key::Char(key), Modifiers::CTRL);
        }
        assert_eq!(app.config().font_size, expected);
        app.state().assert_invariants();
    }
    assert_eq!(app.text(), "Zoom me");
    assert!(!app.is_dirty());
    // AltGr is text input. The keymap must leave these characters in
    // the document without treating them as Ctrl shortcuts.
    for key in ['+', '=', '0', '-', 'f'] {
        press_with(
            &mut app,
            Key::Char(key),
            Modifiers {
                ctrl: true,
                alt: true,
                shift: false,
            },
        );
        assert_eq!(app.config().font_size, 16.);
    }
    assert_eq!(app.text(), "+=0-fZoom me");
    assert!(app.is_dirty());
}

#[test]
fn font_names_round_trip_and_fit_the_native_dialog_buffer() {
    let path = scratch_dir("faces").join("preferences.json");
    for face in ["Segoe UI", "맑은 고딕", "Georgia", "Source Serif 4"] {
        let config = Config {
            font_family: face.into(),
            ..Config::default()
        };
        config.save(&path).unwrap();
        let loaded = Config::load(&path);
        assert_eq!(loaded.config, config);
        assert!(loaded.warnings.is_empty());
    }
    for face in [
        "",
        "@vertical",
        "bad\\name\0ignored",
        "one\ntwo",
        &"🖋".repeat(16),
    ] {
        let (config, warnings) = Config {
            font_family: face.into(),
            font_size: 24.,
            ..Config::default()
        }
        .normalized();
        assert_eq!(config.font_family, "System default");
        assert_eq!(config.font_size, 24.);
        assert_eq!(warnings.len(), 1);
    }
}
