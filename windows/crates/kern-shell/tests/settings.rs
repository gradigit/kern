//! Settings and theme tests: config persistence, palette resolution and the
//! metrics seam.
//!
//! Tests use isolated directories in the Cargo target tree.

mod common;

#[cfg(unix)]
use std::path::Path;

use common::{app_with, key_with, markdown_document};
use kern_core::rng::SplitMix64;
use kern_core::WidgetKind;
use kern_shell::{
    App, Color, Config, ConfigMetrics, ConfigWarning, CustomTheme, Effect, Event, Palette, Role,
    Style, TabbedMetrics, ThemeChoice, CONFIG_VERSION, MAX_FONT_SIZE, MAX_TAB_WIDTH, MIN_FONT_SIZE,
    MIN_TAB_WIDTH,
};
use kern_view::{Caret, Composition, Key, MockMetrics, Modifiers, Selection, TextMetrics};

use common::scratch_dir;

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

// -- persistence -----------------------------------------------------------

#[test]
fn save_creates_the_parent_and_load_round_trips() {
    let dir = scratch_dir("round-trip");
    let path = dir.join("nested").join("config.json");
    let config = Config {
        theme: ThemeChoice::Dark,
        font_size: 18.0,
        tab_width: 2,
        readable_width: Some(640.0),
        ..Config::default()
    };
    config
        .save(&path)
        .expect("save creates the parent directory");

    let loaded = Config::load(&path);
    assert_eq!(loaded.config, config);
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert!(!loaded.read_only);

    // The write is atomic: the temp file is installed away.
    let leftovers: Vec<String> = std::fs::read_dir(path.parent().unwrap())
        .expect("read the config directory")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".kern-save-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn a_missing_file_is_the_defaults_and_creates_nothing() {
    let dir = scratch_dir("missing");
    let path = dir.join("config.json");
    let loaded = Config::load(&path);
    assert_eq!(loaded, kern_shell::LoadedConfig::default());
    assert!(!path.exists(), "loading never writes");
}

#[test]
fn a_malformed_file_falls_back_to_defaults_with_a_warning() {
    let dir = scratch_dir("malformed");
    let path = dir.join("config.json");
    for bad in ["{ this is not json", "", "[1, 2, 3]"] {
        std::fs::write(&path, bad).expect("write fixture");
        let loaded = Config::load(&path);
        assert_eq!(loaded.config, Config::default(), "{bad:?}");
        assert!(!loaded.read_only);
        match loaded.warnings.as_slice() {
            [ConfigWarning::Parse {
                path: warned,
                error,
            }] => {
                assert_eq!(warned, &path);
                assert!(!error.is_empty());
            }
            other => panic!("expected one parse warning for {bad:?}, got {other:?}"),
        }
    }
}

#[test]
fn duplicate_settings_are_rejected() {
    let dir = scratch_dir("duplicate");
    let path = dir.join("config.json");
    std::fs::write(&path, r#"{"font_size": 12.0, "font_size": 20.0}"#).expect("write fixture");
    let loaded = Config::load(&path);
    assert_eq!(loaded.config, Config::default());
    match loaded.warnings.as_slice() {
        [ConfigWarning::Parse { error, .. }] => {
            assert!(error.contains("duplicate field `font_size`"), "{error}")
        }
        other => panic!("expected one parse warning, got {other:?}"),
    }
}

#[test]
fn a_utf8_bom_is_tolerated_and_utf16_is_explained() {
    let dir = scratch_dir("bom");
    let path = dir.join("config.json");
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(br#"{"theme":"dark","font_size":20.0}"#);
    std::fs::write(&path, bytes).expect("write fixture");
    let loaded = Config::load(&path);
    assert_eq!(
        loaded.config.theme,
        ThemeChoice::Dark,
        "{:?}",
        loaded.warnings
    );
    assert_eq!(loaded.config.font_size, 20.0);
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);

    std::fs::write(&path, [0xFF, 0xFE, b'{', 0, b'}', 0]).expect("write fixture");
    let loaded = Config::load(&path);
    assert_eq!(loaded.config, Config::default());
    match loaded.warnings.as_slice() {
        [ConfigWarning::Parse { error, .. }] => {
            assert!(error.contains("UTF-16"), "{error}")
        }
        other => panic!("expected one parse warning, got {other:?}"),
    }
}

#[test]
fn one_bad_field_in_a_file_keeps_the_others() {
    let dir = scratch_dir("field-fallback");
    let path = dir.join("config.json");
    std::fs::write(
        &path,
        r#"{"theme":"solarized","font_size":20.0,"tab_width":8}"#,
    )
    .expect("write fixture");
    let loaded = Config::load(&path);
    assert_eq!(
        loaded.config.theme,
        ThemeChoice::System,
        "the bad enum falls back"
    );
    assert_eq!(loaded.config.font_size, 20.0, "the good fields survive");
    assert_eq!(loaded.config.tab_width, 8);
    match loaded.warnings.as_slice() {
        [ConfigWarning::Field { field: "theme", .. }] => {}
        other => panic!("expected one field warning, got {other:?}"),
    }
}

#[test]
fn an_unreadable_path_is_the_defaults_with_a_read_warning() {
    let dir = scratch_dir("directory");
    // A directory cannot be read as a file.
    let loaded = Config::load(&dir);
    assert_eq!(loaded.config, Config::default());
    assert!(matches!(
        loaded.warnings.as_slice(),
        [ConfigWarning::Read { .. }]
    ));
}

#[test]
fn a_file_with_unknown_fields_and_a_newer_version_loads_known_fields() {
    let dir = scratch_dir("newer");
    let path = dir.join("config.json");
    std::fs::write(
        &path,
        r#"{"version": 99, "theme": "high-contrast", "font_size": 20.0,
            "future": {"nested": true}}"#,
    )
    .expect("write fixture");
    let loaded = Config::load(&path);
    assert_eq!(loaded.config.theme, ThemeChoice::HighContrast);
    assert_eq!(loaded.config.font_size, 20.0);
    assert_eq!(loaded.config.tab_width, Config::default().tab_width);
    assert!(loaded.read_only, "a newer document is read-only");
    assert!(matches!(
        loaded.warnings.as_slice(),
        [ConfigWarning::NewerVersion { found: 99, .. }]
    ));
}

#[test]
fn a_newer_config_is_never_saved_over() {
    let dir = scratch_dir("newer-read-only");
    let path = dir.join("config.json");
    let original = r#"{"version":99,"theme":"dark","future":true}"#;
    std::fs::write(&path, original).expect("write fixture");
    let loaded = Config::load(&path);
    assert!(loaded.read_only);

    // The API refuses too: a v99 document is not this build's to write.
    let error = loaded.config.save(&path).expect_err("read-only");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    // The app applies a change in memory but does not save it.
    let mut app = app_with("hello", 400.0, 160.0).with_loaded_config(loaded);
    assert!(app.config_read_only());
    let effects = app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Dark,
        font_size: 24.0,
        ..Config::default()
    }));
    assert!(!saves(&effects), "{effects:?}");
    assert!(warns(&effects), "read-only is explained: {effects:?}");
    assert_eq!(app.config().font_size, 24.0, "applied in memory");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn save_normalizes_so_the_file_always_loads() {
    let dir = scratch_dir("normalize-save");
    let path = dir.join("config.json");
    let config = Config {
        font_size: f32::NAN,
        tab_width: 0,
        readable_width: Some(f32::INFINITY),
        ..Config::default()
    };
    config.save(&path).expect("the save normalizes first");
    let loaded = Config::load(&path);
    let (expected, _) = config.normalized();
    assert_eq!(loaded.config, expected);
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
}

#[test]
fn an_out_of_range_file_is_clamped_with_warnings() {
    let dir = scratch_dir("clamped");
    let path = dir.join("config.json");
    std::fs::write(
        &path,
        r#"{"font_size": 1000.0, "tab_width": 0, "readable_width": -1.0}"#,
    )
    .expect("write fixture");
    let loaded = Config::load(&path);
    assert_eq!(loaded.config.font_size, MAX_FONT_SIZE);
    assert_eq!(loaded.config.tab_width, MIN_TAB_WIDTH);
    assert_eq!(loaded.config.readable_width, None);
    assert_eq!(loaded.warnings.len(), 3, "{:?}", loaded.warnings);
}

/// A save to a read-only directory must fail before touching the target.
/// Root ignores the mode, so the test probes first and skips when the
/// permissions cannot stop it.
#[cfg(unix)]
#[test]
fn a_failed_save_leaves_the_old_file_intact() {
    use std::os::unix::fs::PermissionsExt;

    let dir = scratch_dir("failed-save");
    let path = dir.join("config.json");
    let old = Config::default();
    old.save(&path).expect("save the old config");
    let old_json = std::fs::read_to_string(&path).expect("read the old config");

    let restore = |dir: &Path| {
        let mut permissions = std::fs::metadata(dir).unwrap().permissions();
        permissions.set_mode(0o700);
        std::fs::set_permissions(dir, permissions).expect("restore the directory");
    };

    let mut permissions = std::fs::metadata(&dir).unwrap().permissions();
    permissions.set_mode(0o500);
    std::fs::set_permissions(&dir, permissions).expect("make the directory read-only");
    if std::fs::write(dir.join("probe"), b"writable").is_ok() {
        // Root (or a permissive mount) can still write: the permission
        // failure cannot be provoked here, so skip instead of asserting a lie.
        restore(&dir);
        eprintln!("skipping a_failed_save_leaves_the_old_file_intact: directory still writable");
        return;
    }

    let result = Config {
        theme: ThemeChoice::Dark,
        ..Config::default()
    }
    .save(&path);

    restore(&dir);

    assert!(result.is_err(), "the save must fail");
    assert_eq!(
        std::fs::read_to_string(&path).expect("the old file is untouched"),
        old_json
    );
}

// -- palettes and paint ----------------------------------------------------

#[test]
fn the_paint_plan_resolves_every_color_from_its_palette() {
    let mut app = app_with(
        "# title\n\nalpha `code` [link](https://x.test)",
        400.0,
        200.0,
    );
    app.state_mut().set_reveal_syntax(true);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(0), Caret::before(4)));
    let plan = app.paint_plan();
    assert_eq!(plan.palette, Palette::LIGHT);
    assert_eq!(plan.palette.background, Palette::LIGHT.background);
    assert_eq!(plan.palette.caret, Palette::LIGHT.caret);
    assert_eq!(plan.palette.selection, Palette::LIGHT.selection);
    assert!(plan.caret().is_some());

    let mut seen = std::collections::HashSet::new();
    for line in &plan.lines {
        for run in &line.runs {
            seen.insert(run.style.role());
            assert_eq!(
                plan.style_color(run.style),
                plan.palette.color(run.style.role())
            );
        }
    }
    // The document exercises plain text, a marker, a code span and a link.
    for role in [Role::Text, Role::Marker, Role::Code, Role::Link] {
        assert!(seen.contains(&role), "missing {role:?} in {seen:?}");
    }
    assert_eq!(plan.style_color(Style::PLAIN), Palette::LIGHT.text);

    // Find hits resolve through the same palette.
    key_with(&mut app, Key::Char('f'), Modifiers::CTRL);
    app.handle(Event::Text("alpha".into()));
    let plan = app.paint_plan();
    let hits: Vec<_> = plan
        .lines
        .iter()
        .flat_map(|line| line.hits.iter())
        .collect();
    assert!(!hits.is_empty(), "the query matches");
    for hit in hits {
        let expected = if hit.active {
            plan.palette.find_active
        } else {
            plan.palette.find_hit
        };
        assert_eq!(plan.hit_color(hit.active), expected);
    }
    assert_eq!(plan.hit_color(false), Palette::LIGHT.find_hit);
}

#[test]
fn a_settings_change_switches_the_palette_and_requests_a_save() {
    let mut app = app_with("hello", 400.0, 120.0);
    let dark = Config {
        theme: ThemeChoice::Dark,
        ..Config::default()
    };
    let effects = app.handle(Event::SettingsChanged(dark.clone()));
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(saved_config(&effects), Some(&dark));
    assert_eq!(app.config(), &dark);
    assert_eq!(app.palette(), &Palette::DARK);
    let plan = app.paint_plan();
    assert_eq!(plan.palette, Palette::DARK);
    assert_ne!(plan.palette.background, Palette::LIGHT.background);
    assert_eq!(
        plan.style_color(Style::PLAIN),
        Palette::DARK.text,
        "text follows the theme"
    );

    // High contrast is a third, distinct set.
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::HighContrast,
        ..Config::default()
    }));
    assert_eq!(app.palette(), &Palette::HIGH_CONTRAST);
    assert_ne!(app.paint_plan().palette, plan.palette);
}

#[test]
fn identical_settings_change_nothing_and_save_nothing() {
    let mut app = app_with("hello", 400.0, 120.0);
    let effects = app.handle(Event::SettingsChanged(Config::default()));
    assert!(effects.is_empty(), "a no-op settings change: {effects:?}");
    let effects = app.handle(Event::SettingsChanged(Config {
        font_size: 32.0,
        ..Config::default()
    }));
    assert!(saves(&effects));
    let effects = app.handle(Event::SettingsChanged(Config {
        font_size: 32.0,
        ..Config::default()
    }));
    assert!(effects.is_empty(), "the same settings again: {effects:?}");
}

#[test]
fn settings_warnings_are_surfaced() {
    let mut app = app_with("hello", 400.0, 120.0);
    let effects = app.handle(Event::SettingsChanged(Config {
        font_size: 1000.0,
        tab_width: 0,
        ..Config::default()
    }));
    assert_eq!(app.config().font_size, MAX_FONT_SIZE);
    assert_eq!(app.config().tab_width, MIN_TAB_WIDTH);
    let warning = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::ShowWarning(message) => Some(message.clone()),
            _ => None,
        })
        .expect("the clamps are reported");
    assert!(warning.contains("font size"), "{warning}");
    assert!(warning.contains("tab width"), "{warning}");
}

#[test]
fn a_custom_palette_survives_the_custom_choice_and_not_a_built_in_one() {
    let mut app = app_with("hello", 400.0, 120.0);
    // No installed palette: Custom is defined, not a silent leftover theme.
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Custom,
        ..Config::default()
    }));
    assert_eq!(
        app.palette(),
        &Palette::DARK,
        "Custom without an installed palette falls back to Dark"
    );
    assert_eq!(app.paint_plan().palette, Palette::DARK);

    let custom = Palette {
        background: Color::rgb(1, 2, 3),
        text: Color::rgb(250, 250, 250),
        ..Palette::LIGHT
    };
    app.set_palette(custom);
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Custom,
        ..Config::default()
    }));
    assert_eq!(app.palette(), &custom, "Custom keeps the installed palette");
    assert_eq!(app.paint_plan().palette, custom);

    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Dark,
        ..Config::default()
    }));
    assert_eq!(
        app.palette(),
        &Palette::DARK,
        "a built-in choice replaces it"
    );

    // The installed palette is remembered: Custom resolves it again.
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Custom,
        ..Config::default()
    }));
    assert_eq!(app.palette(), &custom);
}

#[test]
fn set_palette_is_remembered_but_never_paints_under_a_built_in_theme() {
    let mut app = app_with("hello", 400.0, 120.0);
    assert_eq!(app.config().theme, ThemeChoice::System);
    let custom = Palette {
        background: Color::rgb(1, 2, 3),
        ..Palette::LIGHT
    };
    app.set_palette(custom);
    assert_eq!(app.custom_palette(), Some(custom), "it is remembered");
    assert_eq!(
        app.palette(),
        &Palette::LIGHT,
        "System still paints its own palette"
    );
    assert_eq!(app.paint_plan().palette, Palette::LIGHT);
    // The sheet label and the paint agree.
    app.handle(Event::SettingsOpen);
    let plan = app.paint_plan();
    assert_eq!(
        plan.sheet.expect("sheet painted").rows[0].value,
        "System",
        "the theme row names what is painted"
    );
    app.handle(Event::SettingsClose);
    // Custom is the only choice that uses the installed palette.
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Custom,
        ..Config::default()
    }));
    assert_eq!(app.palette(), &custom);
}

#[test]
fn with_config_installs_the_startup_settings_without_effects() {
    let config = Config {
        theme: ThemeChoice::Dark,
        font_size: 20.0,
        ..Config::default()
    };
    let app = app_with("hello", 400.0, 120.0).with_config(config.clone());
    assert_eq!(app.config(), &config);
    assert_eq!(app.palette(), &Palette::DARK);
    // Metrics are the host's job at startup: with_config does not rebuild.
    assert_eq!(
        app.state().metrics().line_height(),
        MockMetrics::LINE_HEIGHT
    );
}

// -- the metrics seam ------------------------------------------------------

#[test]
fn font_size_changes_go_through_set_metrics_and_keep_the_caret() {
    let mut app = app_with("first line\nsecond line", 400.0, 200.0);
    app.state_mut().set_caret(Caret::before(13));
    let caret = app.state().caret();
    let before = app.state().metrics().line_height();
    assert_eq!(before, MockMetrics::LINE_HEIGHT);

    let effects = app.handle(Event::SettingsChanged(Config {
        font_size: 32.0,
        ..Config::default()
    }));

    let after = app.state().metrics().line_height();
    assert_eq!(after, 40.0, "32 pt at the mock's 1.25 px/pt");
    assert_eq!(
        app.state().caret(),
        caret,
        "the caret's offset is preserved"
    );
    assert_eq!(app.state().selection().head, caret);
    assert_eq!(app.state().text(), "first line\nsecond line");
    assert_eq!(app.paint_plan().lines[0].height, after);
    assert!(effects.contains(&Effect::Repaint));

    // Shrinking keeps it too.
    app.handle(Event::SettingsChanged(Config {
        font_size: MIN_FONT_SIZE,
        ..Config::default()
    }));
    assert_eq!(app.state().caret(), caret);
    assert_eq!(app.state().metrics().line_height(), MIN_FONT_SIZE * 1.25);
}

#[test]
fn a_font_size_change_resizes_the_find_strip() {
    let mut app = app_with("one two one two", 400.0, 200.0);
    key_with(&mut app, Key::Char('f'), Modifiers::CTRL);
    let before = app.find_strip_height();
    app.handle(Event::SettingsChanged(Config {
        font_size: 24.0,
        ..Config::default()
    }));
    let after = app.find_strip_height();
    assert_eq!(after, 24.0 * 1.25 + 8.0);
    assert!(after > before);
    // The editor viewport shrinks by the strip, so the plan's editor height
    // plus the strip is still the client height.
    let plan = app.paint_plan();
    let strip = plan.find.as_ref().expect("find bar is open");
    assert_eq!(strip.height, after);
    let status = plan.status.as_ref().expect("status line is shown");
    assert_eq!(plan.height + strip.height + status.rect.height, 200.0);
}

#[test]
fn tab_width_changes_the_layout_through_tabbed_metrics() {
    let metrics = TabbedMetrics::new(MockMetrics::monospace(), 4);
    let mut app = App::from_text(metrics, "\tx", 400.0, 120.0);
    let line_width = |app: &App<TabbedMetrics<MockMetrics>>| {
        app.state().layout().line(0).expect("one line").width
    };
    // Four columns of 8 px spaces plus the 8 px `x`.
    assert_eq!(line_width(&app), 40.0);

    app.handle(Event::SettingsChanged(Config {
        tab_width: 8,
        ..Config::default()
    }));
    assert_eq!(app.state().metrics().tab_width(), 8);
    assert_eq!(line_width(&app), 72.0, "the wider tab stop moves the text");

    // The app's config records it even when the choice is clamped.
    app.handle(Event::SettingsChanged(Config {
        tab_width: usize::MAX,
        ..Config::default()
    }));
    assert_eq!(app.config().tab_width, MAX_TAB_WIDTH);
}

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
fn a_failed_metrics_rebuild_keeps_the_old_settings() {
    let mut app = App::from_text(
        RefusingMetrics(MockMetrics::monospace()),
        "hello",
        400.0,
        120.0,
    );
    let effects = app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::Dark,
        font_size: 32.0,
        ..Config::default()
    }));
    assert_eq!(app.config(), &Config::default(), "nothing is committed");
    assert_eq!(
        app.palette(),
        &Palette::LIGHT,
        "the palette is not switched"
    );
    assert_eq!(
        app.state().metrics().line_height(),
        MockMetrics::LINE_HEIGHT
    );
    assert!(!saves(&effects), "an unapplied config is never saved");
    assert!(warns(&effects), "the failure is reported: {effects:?}");
}

// -- seeded randomized invariants -----------------------------------------

/// One random settings value set, valid or not.
fn random_config(rng: &mut SplitMix64) -> Config {
    let themes = ThemeChoice::ALL;
    let sizes = [
        f32::NAN,
        MIN_FONT_SIZE,
        10.0,
        16.0,
        24.0,
        48.0,
        96.0,
        1000.0,
    ];
    let tab_widths = [0usize, 1, 4, 8, 32, 33, usize::MAX];
    let readable = [
        None,
        Some(120.0),
        Some(640.0),
        Some(-3.0),
        Some(f32::INFINITY),
        Some(f32::NAN),
    ];
    let versions = [0u32, 1, 99];
    Config {
        theme: themes[rng.below(themes.len())],
        font_size: sizes[rng.below(sizes.len())],
        tab_width: tab_widths[rng.below(tab_widths.len())],
        readable_width: readable[rng.below(readable.len())],
        version: versions[rng.below(versions.len())],
        ..Config::default()
    }
}

/// The app's expected values for `config`, written with literal bounds so a
/// changed constant in the implementation fails this test.
fn expected_values(config: &Config) -> (f32, usize, Option<f32>) {
    let font_size = if config.font_size.is_finite() {
        config.font_size.clamp(6.0, 96.0)
    } else {
        16.0
    };
    let tab_width = config.tab_width.clamp(1, 32);
    let readable_width = config
        .readable_width
        .filter(|width| width.is_finite() && *width > 0.0);
    (font_size, tab_width, readable_width)
}

/// The palette a theme resolves to, written out explicitly (not through
/// `Palette::for_choice`, which is the code under test).
fn expected_palette(theme: ThemeChoice, custom: Option<Palette>) -> Palette {
    match theme {
        ThemeChoice::Light => Palette::LIGHT,
        ThemeChoice::Dark => Palette::DARK,
        ThemeChoice::HighContrast => Palette::HIGH_CONTRAST,
        ThemeChoice::Custom => custom.unwrap_or(Palette::DARK),
        preset => Palette::for_choice(preset),
    }
}

#[test]
fn seeded_settings_changes_keep_the_plan_invariants() {
    let mut rng = SplitMix64::new(0x5EED_0027);
    let dir = scratch_dir("seeded");
    for round in 0..40 {
        let mut app = app_with(&markdown_document(&mut rng), 360.0, 200.0);
        // Some editing so the caret and selection are non-trivial.
        app.handle(Event::Text("typed ".into()));
        app.state_mut()
            .set_selection(Selection::new(Caret::before(0), Caret::before(3)));
        let document = app.text();

        // Some rounds install a distinctive custom palette.
        let custom = (round % 5 == 0).then(|| Palette {
            background: Color::rgb(10, 20, 30),
            text: Color::rgb(240, 230, 220),
            find_hit: Color::rgb(60, 40, 20),
            find_active: Color::rgb(90, 60, 20),
            ..Palette::LIGHT
        });
        if let Some(custom) = custom {
            app.set_palette(custom);
        }

        // Some rounds open find with a query that must match, and some set a
        // composition, so the hit/composition assertions are not vacuous.
        let find_open = round % 3 == 0;
        if find_open {
            key_with(&mut app, Key::Char('f'), Modifiers::CTRL);
            let query = document
                .chars()
                .find(|ch| ch.is_alphanumeric())
                .unwrap_or('a')
                .to_string();
            app.handle(Event::Text(query));
        }
        let composition = round % 4 == 0;
        if composition {
            app.state_mut().set_composition(Some(Composition {
                range: 0..0,
                text: "zz".to_string(),
            }));
        }

        let config = random_config(&mut rng);
        let before = app.config().clone();
        let effects = app.handle(Event::SettingsChanged(config.clone()));

        let context = format!("round {round}: {config:?}");
        // Independent oracle: literal bounds, explicit palette constants.
        let (font_size, tab_width, readable_width) = expected_values(&config);
        assert_eq!(app.config().font_size, font_size, "{context}");
        assert_eq!(app.config().tab_width, tab_width, "{context}");
        assert_eq!(app.config().readable_width, readable_width, "{context}");
        assert_eq!(
            app.config().version,
            CONFIG_VERSION,
            "{context}: settings from this build carry this schema"
        );
        let palette = expected_palette(config.theme, custom);
        assert_eq!(app.palette(), &palette, "{context}");

        // Warnings exactly when the input needed normalizing.
        let needs_warning = !config.font_size.is_finite()
            || !(6.0..=96.0).contains(&config.font_size)
            || !(1..=32).contains(&config.tab_width)
            || config
                .readable_width
                .is_some_and(|width| !width.is_finite() || width <= 0.0);
        assert_eq!(warns(&effects), needs_warning, "{context}: {effects:?}");

        // Save only when something changed.
        let changed = app.config() != &before;
        assert_eq!(saves(&effects), changed, "{context}: {effects:?}");
        if changed {
            assert_eq!(saved_config(&effects), Some(app.config()), "{context}");
            assert!(effects.contains(&Effect::Repaint), "{context}");
        }

        // The plan measures at the expected size and resolves from the
        // expected palette.
        let line_height = font_size * 1.25;
        assert_eq!(
            app.state().metrics().line_height(),
            line_height,
            "{context}"
        );
        let plan = app.paint_plan();
        assert_eq!(plan.palette, palette, "{context}");
        assert_eq!(plan.width, app.state().width(), "{context}");
        assert_eq!(plan.style_color(Style::PLAIN), palette.text, "{context}");
        for line in &plan.lines {
            assert_eq!(line.height, line_height, "{context}");
            assert!(line.y.is_finite(), "{context}");
            let mut last_x = f32::NEG_INFINITY;
            for run in &line.runs {
                assert!(run.x.is_finite() && run.x >= last_x, "{context}: {run:?}");
                assert!(run.width.is_finite() && run.width >= 0.0, "{context}");
                last_x = run.x;
            }
            for hit in &line.hits {
                assert!(hit.width >= 0.0, "{context}");
                let expected = if hit.active {
                    palette.find_active
                } else {
                    palette.find_hit
                };
                assert_eq!(plan.hit_color(hit.active), expected, "{context}");
            }
            for span in &line.selection {
                assert!(span.width >= 0.0, "{context}");
            }
            if let Some(caret) = line.caret {
                assert!(line.caret_visible, "{context}");
                assert!(
                    caret.x.is_finite() && caret.y.is_finite() && caret.width > 0.0,
                    "{context}: {caret:?}"
                );
            }
        }
        // With the status line and the find strip, a maximum font can leave
        // no editor room at all in this window: then nothing can be painted,
        // and asserting a hit would assert the impossible.
        let editor_has_room = app.state().viewport_height() > 0.0;
        if find_open && editor_has_room {
            let hits = plan.lines.iter().map(|line| line.hits.len()).sum::<usize>();
            assert!(hits > 0, "{context}: the query matches something");
        }
        if composition && editor_has_room {
            let painted = plan
                .lines
                .iter()
                .find_map(|line| line.composition.as_ref())
                .expect("the composition is painted");
            assert_eq!(
                plan.style_color(painted.style),
                palette.composition,
                "{context}"
            );
        }

        // The document survived every settings change, and the saved config
        // loads back as the app's config.
        assert_eq!(app.text(), document, "{context}");
        let path = dir.join(format!("round-{round}.json"));
        app.config()
            .save(&path)
            .unwrap_or_else(|error| panic!("{context}: save: {error}"));
        let loaded = Config::load(&path);
        assert_eq!(&loaded.config, app.config(), "{context}");
        assert!(
            loaded.warnings.is_empty(),
            "{context}: {:?}",
            loaded.warnings
        );
        assert!(!loaded.read_only, "{context}");
    }
}

#[test]
fn theme_import_preserves_utf8_and_applies_typography_only_once() {
    let json = r##"{
        "version": 1, "name": "  종이  ", "appearance": " DarK ",
        "fontFamily": " Georgia ", "fontSize": 16.5,
        "textColor": " #a1b2C3 ", "linkColor": "ccddff",
        "codeBlockBackground": "11111100", "codeBlockStroke": "ffffff80",
        "inlineCodeBackground": "#302135ff", "future": true
    }"##;
    let bytes = [b"\xef\xbb\xbf".as_slice(), json.as_bytes()].concat();
    let mut app = app_with("# title\ntext", 400.0, 150.0);
    let config = CustomTheme::import(&bytes, app.config()).unwrap();
    assert_eq!(config.theme, ThemeChoice::Custom);
    assert_eq!(config.font_family, "Georgia");
    assert_eq!(config.font_size, 16.5);
    let effects = app.handle(Event::SettingsChanged(config.clone()));
    assert_eq!(saved_config(&effects), Some(&config));
    app.handle(Event::SettingsOpen);
    assert_eq!(app.paint_plan().sheet.unwrap().rows[0].value, "종이");
    app.handle(Event::SettingsAdjust(1));
    assert_eq!(app.config().theme, ThemeChoice::System);
    app.handle(Event::SettingsAdjust(-1));
    assert_eq!(app.config().theme, ThemeChoice::Custom);
    app.handle(Event::SettingsClose);
    let dark = Palette::for_choice(ThemeChoice::KernDark);
    let palette = *app.palette();
    assert_eq!(palette.background, dark.background);
    assert_eq!(palette.link, Color::rgb(204, 221, 255));
    assert_eq!(palette.text, Color::rgb(161, 178, 195));
    let colors = palette.document.unwrap();
    assert_eq!(colors.inline_fill, Color::rgb(48, 33, 53));
    assert_eq!(colors.code_fill, dark.background);
    assert_eq!(colors.code_border, dark.background.mix(Color::WHITE, 128));
    assert!(app.set_system_palette(Palette::LIGHT).is_empty());
    let path = scratch_dir("imported-theme").join("config.json");
    Config {
        font_size: 19.0,
        ..config
    }
    .save(&path)
    .unwrap();
    let loaded = Config::load(&path);
    assert!(loaded.warnings.is_empty());
    let restored = app_with("", 400.0, 150.0).with_loaded_config(loaded);
    assert_eq!(*restored.palette(), palette);
    assert_eq!(restored.config().font_size, 19.0);
}

#[test]
fn validate_theme_files_before_touching_appearance() {
    let valid = br#"{"fontSize":10}"#;
    let mut bytes = valid.to_vec();
    bytes.resize(64_000, b' ');
    assert!(CustomTheme::parse(&bytes).is_ok());
    bytes.push(b' ');
    assert!(CustomTheme::parse(&bytes).is_err());
    for invalid in [
        b"\xff".as_slice(),
        br#"{}"#,
        br#"{"name":"Only","appearance":"light"}"#,
        br#"{"textColor":123456}"#,
        br#"{"textColor":"00ee00","linkColor":"cs1234"}"#,
        br#"{"textColor":"11aabbc"}"#,
        br#"{"fontSize":36.01}"#,
        br#"{"fontSize":9.99}"#,
        br#"{"fontFamily":"   "}"#,
        br#"{"fontFamily":"Arial","appearance":"silver"}"#,
    ] {
        assert!(
            CustomTheme::import(invalid, &Config::default()).is_err(),
            "{invalid:?}"
        );
    }
    let path = scratch_dir("bad-theme").join("config.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{"theme":"custom","custom_theme":{"textColor":"no"},"tab_width":6}"#,
    )
    .unwrap();
    let loaded = Config::load(&path);
    assert!(loaded.config.custom_theme.is_none());
    assert_eq!(loaded.config.tab_width, 6);
    assert!(loaded.warnings.iter().any(|w| matches!(
        w,
        ConfigWarning::Field {
            field: "custom_theme",
            ..
        }
    )));
}

#[test]
fn system_notifications_preserve_editing_state_and_explicit_appearance() {
    let mut app = app_with("old", 400.0, 180.0);
    app.handle(Event::Text("new ".into()));
    let text = app.text();
    let selection = app.state().selection();
    let layout = app.state().layout().lines().collect::<Vec<_>>();
    assert_eq!(app.config().theme, ThemeChoice::System);
    assert_eq!(
        app.set_system_palette(Palette::DARK),
        [Effect::SetPalette(Palette::DARK), Effect::Repaint]
    );
    assert!(app.set_system_palette(Palette::DARK).is_empty());
    let theme = CustomTheme::import(
        br#"{"textColor":"ff0000","appearance":"system"}"#,
        app.config(),
    )
    .unwrap();
    app.handle(Event::SettingsChanged(theme));
    assert_eq!(app.palette().background, Palette::DARK.background);
    let effects = app.set_system_palette(Palette::LIGHT);
    assert!(!saves(&effects));
    assert_eq!(app.palette().text, Color::rgb(255, 0, 0));
    assert_eq!(app.palette().background, Palette::LIGHT.background);
    app.handle(Event::SettingsChanged(Config {
        theme: ThemeChoice::KernPaper,
        ..app.config().clone()
    }));
    assert!(app.set_system_palette(Palette::DARK).is_empty());
    assert_eq!(
        app.paint_plan().palette.background,
        Color::rgb(250, 249, 245)
    );
    assert_eq!(app.text(), text);
    assert_eq!(app.state().selection(), selection);
    assert_eq!(app.state().layout().lines().collect::<Vec<_>>(), layout);
    assert!(app.state().can_undo());
}

#[test]
fn every_named_theme_has_an_independent_identity_and_all_surface_colors() {
    let mut names = std::collections::HashSet::new();
    for choice in ThemeChoice::ALL {
        let json = serde_json::to_string(&choice).unwrap();
        assert_eq!(serde_json::from_str::<ThemeChoice>(&json).unwrap(), choice);
        assert!(names.insert(choice.label()));
    }
    let named = &ThemeChoice::BUILT_INS[1..30];
    assert_eq!(named.len(), 29);
    for &choice in named {
        let palette = Palette::for_choice(choice);
        let colors = palette.document.expect("missing surface colors");
        assert_ne!(palette.text, palette.background);
        for (role, color) in [
            Role::Link,
            Role::Widget,
            Role::Code,
            Role::Math,
            Role::Marker,
            Role::Text,
        ]
        .into_iter()
        .zip(colors.syntax)
        {
            assert_eq!(palette.style_color(Style::Syntax(role)), color);
        }
    }
    assert_eq!(
        serde_json::from_str::<ThemeChoice>(r#""kernGraphite""#).unwrap(),
        ThemeChoice::KernGraphite
    );
    let graphite = Palette::for_choice(ThemeChoice::KernGraphite)
        .document
        .unwrap();
    assert_eq!(graphite.callout[2], Color::rgb(0x73, 0xc9, 0x90));
    assert_eq!(graphite.quote[0], Color::rgb(0x8a, 0xb4, 0xff));
    assert_eq!(graphite.table, Color::rgb(0x18, 0x18, 0x16));
}
