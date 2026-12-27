//! The settings sheet: the rows over the settings model, their displayed
//! values and the step each adjustment takes.
//!
//! [`SettingsSheet`] is only the selection. The values live in the app's
//! [`Config`] and are read whenever a row is formatted or adjusted, so the
//! sheet can never show or change a setting the app does not have. [`adjust`]
//! is the pure step function; the app applies its result through the same
//! [`Event::SettingsChanged`](crate::Event::SettingsChanged) path a host uses,
//! which is where the palette, the metrics and the config save happen.
//!
//! Changes apply immediately: every accepted adjustment is applied, and saved
//! when the apply succeeds and the settings file is writable. Escape closes
//! the sheet without reverting - the settings are already in effect.
//!
//! The theme row cycles the built-in themes only: [`ThemeChoice::Custom`] has
//! no palette of its own without a host-installed one (there is no theme
//! editor yet), so cycling into it would change nothing visible. A document
//! already at `Custom` leaves it on the first adjustment.
//!
//! A stored `Custom` is still shown honestly: [`theme_value`] says when no
//! custom palette is installed and the dark fallback is what is painted.

use crate::config::{
    Config, DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MAX_TAB_WIDTH, MIN_FONT_SIZE, MIN_TAB_WIDTH,
};
use crate::theme::ThemeChoice;

/// The font size step, in logical pixels.
pub const FONT_SIZE_STEP: f32 = 1.0;

/// The tab width step, in columns.
pub const TAB_WIDTH_STEP: i64 = 1;

/// The themes the sheet cycles through, in display order.
pub const SHEET_THEMES: [ThemeChoice; 3] = [
    ThemeChoice::Light,
    ThemeChoice::Dark,
    ThemeChoice::HighContrast,
];

/// The readable-width presets the row cycles through; `None` is off (full
/// width).
pub const READABLE_WIDTH_PRESETS: [Option<f32>; 4] = [None, Some(640.0), Some(800.0), Some(1000.0)];

/// Common document faces reachable without a native dialog.
pub const FONT_PRESETS: [&str; 6] = [
    "Segoe UI",
    "Georgia",
    "Cambria",
    "Calibri",
    "Consolas",
    "Malgun Gothic",
];

/// One adjustable setting, in the sheet's top-to-bottom order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsRow {
    /// The color theme.
    Theme,
    /// The font size in logical pixels.
    FontSize,
    /// The number of columns between tab stops.
    TabWidth,
    /// The maximum text column width (off is full width).
    ReadableWidth,
    /// Body typeface. The native font dialog offers additional installed fonts.
    FontFamily,
}

impl SettingsRow {
    /// Every row, in sheet order.
    pub const ALL: [Self; 5] = [
        Self::Theme,
        Self::FontSize,
        Self::TabWidth,
        Self::ReadableWidth,
        Self::FontFamily,
    ];

    /// The row's label in the sheet.
    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::FontSize => "Font size",
            Self::TabWidth => "Tab width",
            Self::ReadableWidth => "Readable width",
            Self::FontFamily => "Font family",
        }
    }

    /// This row's position in [`Self::ALL`].
    ///
    /// The match is exhaustive: a new row is a compile error here, and the
    /// `every_row_is_in_all` test then catches it if it was not added to
    /// `ALL` as well (the old `position(..).unwrap_or(0)` silently treated a
    /// missing row as the first one).
    pub fn index(self) -> usize {
        match self {
            Self::Theme => 0,
            Self::FontSize => 1,
            Self::TabWidth => 2,
            Self::ReadableWidth => 3,
            Self::FontFamily => 4,
        }
    }

    /// This row moved `delta` rows, wrapping at both ends.
    pub fn next(self, delta: i32) -> Self {
        let len = Self::ALL.len() as i64;
        Self::ALL[(self.index() as i64 + i64::from(delta)).rem_euclid(len) as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    Select(SettingsRow),
    Step(SettingsRow, i32),
    ChooseFont,
    Done,
}

/// The settings sheet's headless state: which row is selected and whether the
/// read-only warning was shown this session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsSheet {
    selected: SettingsRow,
    pub(crate) pressed: Option<Hit>,
    /// The read-only settings warning was already shown since the sheet
    /// opened (the host shows warnings as modal boxes: one per session, not
    /// one per key press).
    warned_read_only: bool,
}

impl SettingsSheet {
    /// A sheet with the first row selected.
    pub fn new() -> Self {
        Self {
            selected: SettingsRow::Theme,
            pressed: None,
            warned_read_only: false,
        }
    }

    /// Whether the read-only warning should be shown now: `true` once per
    /// sheet session, `false` afterwards.
    pub fn take_read_only_warning(&mut self) -> bool {
        if self.warned_read_only {
            false
        } else {
            self.warned_read_only = true;
            true
        }
    }

    /// The selected row.
    pub fn selected(&self) -> SettingsRow {
        self.selected
    }

    /// Select `row` directly.
    pub fn select(&mut self, row: SettingsRow) {
        self.selected = row;
    }

    /// Move the selection `delta` rows, wrapping.
    pub fn move_selection(&mut self, delta: i32) {
        self.selected = self.selected.next(delta);
    }
}

impl Default for SettingsSheet {
    fn default() -> Self {
        Self::new()
    }
}

/// The displayed value of one row.
///
/// `custom_installed` is whether the host installed a custom palette; only the
/// theme row reads it (see [`theme_value`]).
pub fn value(config: &Config, row: SettingsRow, custom_installed: bool) -> String {
    match row {
        SettingsRow::Theme => theme_value(config.theme, custom_installed).to_string(),
        SettingsRow::FontFamily => config.font_family.clone(),
        SettingsRow::FontSize => format!("{} px", config.font_size),
        SettingsRow::TabWidth => {
            let width = config.tab_width;
            format!("{width} column{}", if width == 1 { "" } else { "s" })
        }
        SettingsRow::ReadableWidth => match config.readable_width {
            None => "Off".to_string(),
            Some(width) => format!("{width} px"),
        },
    }
}

/// The display name of a theme choice.
pub fn theme_label(choice: ThemeChoice) -> &'static str {
    match choice {
        ThemeChoice::Light => "Light",
        ThemeChoice::Dark => "Dark",
        ThemeChoice::HighContrast => "High Contrast",
        ThemeChoice::Custom => "Custom",
    }
}

/// The theme row's displayed value, including the custom-palette state.
///
/// `Custom` with an installed palette is just "Custom"; without one it names
/// the fallback, so a hand-edited `"theme": "custom"` cannot look like a theme
/// that silently does nothing.
pub fn theme_value(choice: ThemeChoice, custom_installed: bool) -> &'static str {
    match choice {
        ThemeChoice::Custom if custom_installed => "Custom",
        ThemeChoice::Custom => "Custom (not installed, using Dark)",
        other => theme_label(other),
    }
}

/// One step of `row` applied to `config`; `true` when it changed something.
///
/// Font size and tab width clamp at their accepted bounds (a step at the bound
/// is a no-op), the theme cycles the built-in themes and the readable width
/// cycles its presets, `None` (off) included.
pub fn adjust(config: &mut Config, row: SettingsRow, delta: i32) -> bool {
    if delta == 0 {
        return false;
    }
    let before = config.clone();
    match row {
        SettingsRow::FontFamily => {
            let index = FONT_PRESETS
                .iter()
                .position(|name| name.eq_ignore_ascii_case(&config.font_family))
                .map(|index| index as i64)
                .unwrap_or(if delta > 0 { -1 } else { 0 });
            let next = (index + i64::from(delta)).rem_euclid(FONT_PRESETS.len() as i64) as usize;
            config.font_family = FONT_PRESETS[next].into();
        }
        SettingsRow::Theme => config.theme = step_theme(config.theme, delta),
        SettingsRow::FontSize => {
            let stepped = config.font_size + FONT_SIZE_STEP * delta as f32;
            config.font_size = if stepped.is_finite() {
                stepped.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
            } else {
                DEFAULT_FONT_SIZE
            };
        }
        SettingsRow::TabWidth => {
            let stepped = config.tab_width as i64 + i64::from(delta) * TAB_WIDTH_STEP;
            config.tab_width = stepped.clamp(MIN_TAB_WIDTH as i64, MAX_TAB_WIDTH as i64) as usize;
        }
        SettingsRow::ReadableWidth => {
            config.readable_width = step_readable_width(config.readable_width, delta);
        }
    }
    *config != before
}

/// The theme `delta` steps from `theme` through the built-in cycle.
fn step_theme(theme: ThemeChoice, delta: i32) -> ThemeChoice {
    let len = SHEET_THEMES.len() as i64;
    let index = match SHEET_THEMES.iter().position(|choice| *choice == theme) {
        Some(index) => index as i64,
        // Custom is outside the cycle: a forward step starts it at Light and
        // a backward step at the last theme.
        None if delta > 0 => -1,
        None => 0,
    };
    SHEET_THEMES[(index + i64::from(delta)).rem_euclid(len) as usize]
}

/// The readable-width preset `delta` steps from `current`.
///
/// A value between presets (hand-edited) first snaps to the neighbouring
/// preset in the step's direction, then any remaining steps advance the
/// cycle.
fn step_readable_width(current: Option<f32>, delta: i32) -> Option<f32> {
    let len = READABLE_WIDTH_PRESETS.len() as i64;
    let exact = match current {
        None => Some(0),
        Some(width) => READABLE_WIDTH_PRESETS
            .iter()
            .position(|preset| *preset == Some(width)),
    };
    let (index, steps) = match exact {
        Some(index) => (index as i64, i64::from(delta)),
        None => {
            let width = current.expect("Some above");
            if delta > 0 {
                let target = READABLE_WIDTH_PRESETS
                    .iter()
                    .position(|preset| preset.is_some_and(|preset| preset > width))
                    .unwrap_or(0);
                (target as i64, i64::from(delta) - 1)
            } else {
                let target = READABLE_WIDTH_PRESETS
                    .iter()
                    .rposition(|preset| preset.is_some_and(|preset| preset < width))
                    .unwrap_or(READABLE_WIDTH_PRESETS.len() - 1);
                (target as i64, i64::from(delta) + 1)
            }
        }
    };
    READABLE_WIDTH_PRESETS[(index + steps).rem_euclid(len) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_ordered_labelled_and_wrap() {
        assert_eq!(
            SettingsRow::ALL,
            [
                SettingsRow::Theme,
                SettingsRow::FontSize,
                SettingsRow::TabWidth,
                SettingsRow::ReadableWidth,
                SettingsRow::FontFamily
            ]
        );
        let labels: Vec<&str> = SettingsRow::ALL.iter().map(|row| row.label()).collect();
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
        // Every walk of 5 rows comes back, in both directions.
        for row in SettingsRow::ALL {
            assert_eq!(row.next(0), row);
            assert_eq!(row.next(5), row);
            assert_eq!(row.next(-5), row);
            assert_eq!(row.next(1).next(-1), row);
        }
        assert_eq!(SettingsRow::FontFamily.next(1), SettingsRow::Theme);
        assert_eq!(SettingsRow::Theme.next(-1), SettingsRow::FontFamily);
        // Huge deltas do not overflow and still land in the cycle.
        assert_eq!(
            SettingsRow::Theme.next(i32::MAX),
            SettingsRow::Theme.next(i32::MAX % 5)
        );
        assert!(SettingsRow::ALL.contains(&SettingsRow::Theme.next(i32::MIN)));
    }

    #[test]
    fn every_row_is_in_all_at_its_index() {
        // The rows written out by hand. `index` is exhaustive, so a new
        // variant is a compile error there; this list is the second reminder
        // that `ALL` must grow with it.
        let every = [
            SettingsRow::Theme,
            SettingsRow::FontSize,
            SettingsRow::TabWidth,
            SettingsRow::ReadableWidth,
            SettingsRow::FontFamily,
        ];
        assert_eq!(SettingsRow::ALL, every);
        for row in every {
            assert_eq!(SettingsRow::ALL[row.index()], row, "{row:?}");
        }
        for (index, row) in SettingsRow::ALL.iter().enumerate() {
            assert_eq!(row.index(), index, "{row:?}");
        }
    }

    #[test]
    fn sheet_themes_are_the_built_in_choices() {
        // Derived from ThemeChoice::ALL: a new built-in theme that the sheet
        // forgets to cycle fails here.
        let expected: Vec<ThemeChoice> = ThemeChoice::ALL
            .iter()
            .copied()
            .filter(|choice| *choice != ThemeChoice::Custom)
            .collect();
        assert_eq!(SHEET_THEMES.to_vec(), expected);
    }

    #[test]
    fn values_format_every_row() {
        let config = Config::default();
        assert_eq!(value(&config, SettingsRow::Theme, false), "Light");
        assert_eq!(value(&config, SettingsRow::FontSize, false), "16 px");
        assert_eq!(value(&config, SettingsRow::TabWidth, false), "4 columns");
        assert_eq!(value(&config, SettingsRow::ReadableWidth, false), "Off");
        assert_eq!(
            value(
                &Config {
                    theme: ThemeChoice::HighContrast,
                    font_size: 21.5,
                    tab_width: 1,
                    readable_width: Some(640.0),
                    ..Config::default()
                },
                SettingsRow::Theme,
                false
            ),
            "High Contrast"
        );
        assert_eq!(
            value(
                &Config {
                    font_size: 21.5,
                    ..Config::default()
                },
                SettingsRow::FontSize,
                false
            ),
            "21.5 px"
        );
        assert_eq!(
            value(
                &Config {
                    tab_width: 1,
                    ..Config::default()
                },
                SettingsRow::TabWidth,
                false
            ),
            "1 column"
        );
        assert_eq!(
            value(
                &Config {
                    readable_width: Some(640.0),
                    ..Config::default()
                },
                SettingsRow::ReadableWidth,
                false
            ),
            "640 px"
        );
        // Every theme choice has a distinct, non-empty label.
        for choice in ThemeChoice::ALL {
            assert!(!theme_label(choice).is_empty());
        }
    }

    #[test]
    fn custom_theme_values_name_the_fallback_until_a_palette_is_installed() {
        // Without an installed palette the label says what is painted; it
        // must not read as a working custom theme.
        let fallback = theme_value(ThemeChoice::Custom, false);
        assert!(fallback.contains("not installed"), "{fallback}");
        assert!(fallback.contains("Dark"), "{fallback}");
        assert_eq!(theme_value(ThemeChoice::Custom, true), "Custom");
        // The built-in names never depend on the installed palette.
        for choice in [
            ThemeChoice::Light,
            ThemeChoice::Dark,
            ThemeChoice::HighContrast,
        ] {
            assert_eq!(theme_value(choice, false), theme_label(choice));
            assert_eq!(theme_value(choice, true), theme_label(choice));
        }
        let config = Config {
            theme: ThemeChoice::Custom,
            ..Config::default()
        };
        assert_eq!(
            value(&config, SettingsRow::Theme, false),
            "Custom (not installed, using Dark)"
        );
    }

    #[test]
    fn the_theme_row_cycles_the_built_in_themes() {
        let mut config = Config::default();
        // Light -> Dark -> High Contrast -> Light.
        for expected in [
            ThemeChoice::Dark,
            ThemeChoice::HighContrast,
            ThemeChoice::Light,
        ] {
            assert!(adjust(&mut config, SettingsRow::Theme, 1));
            assert_eq!(config.theme, expected);
        }
        // Backwards wraps the other way.
        assert!(adjust(&mut config, SettingsRow::Theme, -1));
        assert_eq!(config.theme, ThemeChoice::HighContrast);
        // A multi-row delta advances several steps.
        assert!(adjust(&mut config, SettingsRow::Theme, -2));
        assert_eq!(config.theme, ThemeChoice::Light);
        // A stored Custom is left in the cycle's direction.
        config.theme = ThemeChoice::Custom;
        assert!(adjust(&mut config, SettingsRow::Theme, 1));
        assert_eq!(config.theme, ThemeChoice::Light);
        config.theme = ThemeChoice::Custom;
        assert!(adjust(&mut config, SettingsRow::Theme, -1));
        assert_eq!(config.theme, ThemeChoice::HighContrast);
        // Zero is never a change.
        assert!(!adjust(&mut config, SettingsRow::Theme, 0));
    }

    #[test]
    fn font_size_steps_clamp_and_saturate() {
        let mut config = Config::default();
        assert!(adjust(&mut config, SettingsRow::FontSize, 1));
        assert_eq!(config.font_size, 17.0);
        assert!(adjust(&mut config, SettingsRow::FontSize, -2));
        assert_eq!(config.font_size, 15.0);
        config.font_size = MAX_FONT_SIZE - 0.5;
        assert!(adjust(&mut config, SettingsRow::FontSize, 1));
        assert_eq!(config.font_size, MAX_FONT_SIZE);
        assert!(
            !adjust(&mut config, SettingsRow::FontSize, 1),
            "a step at the bound changes nothing"
        );
        config.font_size = MIN_FONT_SIZE + 0.5;
        assert!(adjust(&mut config, SettingsRow::FontSize, -1));
        assert_eq!(config.font_size, MIN_FONT_SIZE);
        assert!(!adjust(&mut config, SettingsRow::FontSize, -1));
        // A non-finite value is repaired to the default instead of spreading.
        config.font_size = f32::NAN;
        assert!(adjust(&mut config, SettingsRow::FontSize, 1));
        assert_eq!(config.font_size, DEFAULT_FONT_SIZE);
    }

    #[test]
    fn tab_width_steps_clamp() {
        let mut config = Config::default();
        assert!(adjust(&mut config, SettingsRow::TabWidth, 1));
        assert_eq!(config.tab_width, 5);
        config.tab_width = MAX_TAB_WIDTH;
        assert!(!adjust(&mut config, SettingsRow::TabWidth, 1));
        assert_eq!(config.tab_width, MAX_TAB_WIDTH);
        config.tab_width = MIN_TAB_WIDTH;
        assert!(!adjust(&mut config, SettingsRow::TabWidth, -1));
        assert_eq!(config.tab_width, MIN_TAB_WIDTH);
    }

    #[test]
    fn readable_width_cycles_its_presets_including_off() {
        let mut config = Config::default();
        let mut seen = Vec::new();
        for _ in 0..READABLE_WIDTH_PRESETS.len() {
            assert!(adjust(&mut config, SettingsRow::ReadableWidth, 1));
            seen.push(config.readable_width);
        }
        assert_eq!(seen, [Some(640.0), Some(800.0), Some(1000.0), None]);
        // Back from off reaches the widest preset.
        assert!(adjust(&mut config, SettingsRow::ReadableWidth, -1));
        assert_eq!(config.readable_width, Some(1000.0));
        // A hand-edited width between presets steps to the neighbouring ones.
        config.readable_width = Some(700.0);
        assert!(adjust(&mut config, SettingsRow::ReadableWidth, 1));
        assert_eq!(config.readable_width, Some(800.0));
        config.readable_width = Some(700.0);
        assert!(adjust(&mut config, SettingsRow::ReadableWidth, -1));
        assert_eq!(config.readable_width, Some(640.0));
        // Wider than every preset: one step wraps to off.
        config.readable_width = Some(2000.0);
        assert!(adjust(&mut config, SettingsRow::ReadableWidth, 1));
        assert_eq!(config.readable_width, None);
    }

    #[test]
    fn selection_moves_and_wraps() {
        let mut sheet = SettingsSheet::new();
        assert_eq!(sheet.selected(), SettingsRow::Theme);
        sheet.move_selection(1);
        assert_eq!(sheet.selected(), SettingsRow::FontSize);
        sheet.move_selection(-1);
        assert_eq!(sheet.selected(), SettingsRow::Theme);
        sheet.move_selection(-1);
        assert_eq!(sheet.selected(), SettingsRow::FontFamily);
        sheet.select(SettingsRow::TabWidth);
        assert_eq!(sheet.selected(), SettingsRow::TabWidth);
        assert_eq!(SettingsSheet::default(), SettingsSheet::new());
    }
}
