//! The persisted user settings: schema, defaults, loading and atomic saving.
//!
//! [`Config`] is a small, versioned JSON document (unknown fields are ignored,
//! so a newer Kern's extra settings do not break an older one):
//!
//! ```json
//! {
//!   "version": 1,
//!   "theme": "dark",
//!   "font_family": "System default",
//!   "font_design": "system",
//!   "font_size": 16.0,
//!   "tab_width": 4,
//!   "readable_width": null,
//!   "reveal_syntax": false,
//!   "autosave": false,
//!   "remote_images": false,
//!   "heading_outline": true,
//!   "recent_files": ["C:\\notes\\todo.md"]
//! }
//! ```
//!
//! `recent_files` is quick open's source list. It is an additive field: a file
//! without it loads with an empty list (the struct's `serde(default)`), older
//! builds ignore it as an unknown key, and the schema version does not change.
//!
//! Loading never fails: a missing file is the defaults, and an unreadable or
//! malformed one is the defaults plus a recorded [`ConfigWarning`] (the app
//! keeps running; the host decides whether to tell the user). A valid document
//! is parsed per field, so one bad value falls back to that field's default
//! instead of discarding the rest. A UTF-8 BOM is tolerated; a file written by
//! a newer Kern loads what this build knows and is marked read-only
//! ([`LoadedConfig::read_only`]) so it is never overwritten with a lossy
//! version.
//!
//! Saving is atomic through [`crate::file::write_atomic`] - a sibling temp
//! file is written and synced before it is installed - so a crash or a failed
//! write never truncates a good config. A save normalizes first, so it can
//! never write a document the next load would reject, and it refuses outright
//! to write a newer-version document.
//!
//! # Location
//!
//! [`config_path`] is the per-user location from the environment:
//!
//! - Windows: `%APPDATA%\Kern\config.json`
//! - Unix: `$XDG_CONFIG_HOME/kern/config.json`, else
//!   `$HOME/.config/kern/config.json`
//!
//! [`config_path_for`] is the pure selection (platform plus the three
//! variables), so both platforms' rules are tested on any host without
//! mutating the process environment. Empty and relative values count as unset
//! (the XDG spec says a relative base directory is invalid), so settings never
//! follow the current working directory.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::de::{Error as DeError, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::theme::ThemeChoice;

/// The config schema version this build writes and understands.
pub const CONFIG_VERSION: u32 = 1;

/// The default DirectWrite body typeface.
pub const DEFAULT_FONT_FAMILY: &str = "Segoe UI";

/// Follow the chosen design instead of forcing a particular installed font.
pub const SYSTEM_FONT: &str = "System default";

/// Body design used when no explicit family resolves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FontDesign {
    /// The Windows document face.
    #[default]
    System,
    /// A round-ended sans serif, when available.
    Rounded,
    /// The reading serif.
    Serif,
    /// Equal-width letters.
    Monospaced,
}

impl FontDesign {
    /// Resolve only when installing a font. Missing optional families follow
    /// the same fallback as the Mac editor. The preference remains intact.
    pub fn resolve(self, family: &str, mut installed: impl FnMut(&str) -> bool) -> &str {
        if family != SYSTEM_FONT && (family == DEFAULT_FONT_FAMILY || installed(family)) {
            return family;
        }
        let candidates: &[&'static str] = match self {
            Self::System => &[],
            Self::Rounded => &[
                "Nunito",
                "Varela Round",
                "M PLUS Rounded 1c",
                // DirectWrite groups the Bold face under the family name.
                "Arial Rounded MT",
                "Arial Rounded MT Bold",
            ],
            Self::Serif => &["Georgia", "Cambria", "Times New Roman"],
            Self::Monospaced => &["Consolas", "Cascadia Mono", "Courier New"],
        };
        candidates
            .iter()
            .copied()
            .find(|f| installed(f))
            .unwrap_or(DEFAULT_FONT_FAMILY)
    }
}

/// The default font size, in logical pixels at 96 DPI.
pub const DEFAULT_FONT_SIZE: f32 = 16.0;

/// The smallest accepted font size.
pub const MIN_FONT_SIZE: f32 = 6.0;

/// The largest accepted font size.
pub const MAX_FONT_SIZE: f32 = 96.0;

/// The default number of columns between tab stops.
pub const DEFAULT_TAB_WIDTH: usize = 4;

/// The smallest accepted tab width.
pub const MIN_TAB_WIDTH: usize = 1;

/// The largest accepted tab width.
pub const MAX_TAB_WIDTH: usize = 32;

/// How many recent files are kept (quick open's list).
///
/// The list is most-recent-first; a new entry beyond this drops the oldest.
pub const MAX_RECENT_FILES: usize = 20;

/// Presentation of bullet-prefixed tasks. Both choices keep the same Markdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TaskRendering {
    /// Display the checkbox alone, as in GFM.
    #[default]
    Gfm,
    /// Also draw the bullet at the left of the checkbox.
    Kern,
}

/// Active area for the task toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum CheckboxHitTarget {
    /// Only the painted checkbox.
    #[default]
    Glyph,
    /// Include the bullet or number and the gaps before the task text.
    Marker,
}

/// Presentation of Mermaid fences in the rendered and hybrid views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MermaidMode {
    /// Native shapes and connectors.
    #[default]
    Rich,
    /// A monospaced text diagram.
    Ascii,
    /// Use text for larger or more complex diagrams.
    Auto,
    /// Prefer the official CLI when explicitly configured.
    OfficialExternal,
}

/// Optional external rendering preferences. The renderer receives only
/// the contents of the diagram in a temporary file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OfficialMermaid {
    /// Executable and optional arguments, with quotes around paths with spaces.
    pub command: String,
    /// Optional JSON file for the CLI's browser settings.
    pub puppeteer_config_file: String,
    /// Allow npx to obtain and launch the CLI when no command is supplied.
    pub use_npx: bool,
    /// Empty selects the current user's local Kern cache.
    pub cache_directory: String,
    /// Zero selects the default of 30 seconds.
    pub timeout_seconds: u32,
}

/// Format of a Markdown export. Save always preserves the original source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ExportDialect {
    /// GitHub Flavored Markdown.
    #[default]
    Gfm,
    /// Kern bullet markers, spacing and task styles.
    Kern,
}

/// Treatment of Kern extensions when exporting GFM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ExtensionExport {
    /// Keep Kern extension markers.
    #[default]
    Preserve,
    /// Use Unicode checkboxes in ordered tasks and headings.
    Portable,
    /// Use bullet tasks for ordered tasks and headings.
    Lint,
}

/// Numbering for ordinary ordered lists in an exported copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OrderedNumbering {
    /// Count from each list's initial marker.
    #[default]
    GfmDefault,
    /// Retain the numbers entered in the editor.
    PreserveTyped,
}

/// The user settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The schema version of the document.
    pub version: u32,
    /// The theme selection.
    pub theme: ThemeChoice,
    /// Imported once. The original file is not needed on the next launch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_theme: Option<Box<crate::CustomTheme>>,
    /// Windows family for document text. Code and application controls
    /// have their own fonts.
    pub font_family: String,
    /// When the family is automatic or missing, use this design.
    pub font_design: FontDesign,
    /// The font size in logical pixels at 96 DPI.
    pub font_size: f32,
    /// The number of columns between tab stops.
    pub tab_width: usize,
    /// The maximum text column width in logical pixels at 96 DPI, or `None`
    /// for full width.
    ///
    /// Logical like [`font_size`](Self::font_size): the shell scales it by the
    /// window DPI, so the column keeps its apparent width (and its character
    /// count) across monitors. Applied as a centered content column - the
    /// layout insets by `(window width - scaled width) / 2` per side (zero
    /// when it does not fit) and wraps at the scaled width. Only a finite
    /// positive length is a column; anything else normalizes to `None`.
    pub readable_width: Option<f32>,
    /// Last centered column width, also remembered in full width mode.
    pub centered_width: u16,
    /// Use the full Markdown source projection.
    pub source_mode: bool,
    /// Show the Markdown for the construct under the caret.
    pub reveal_syntax: bool,
    /// Save idle edits to an existing file after conflict checks.
    pub autosave: bool,
    /// Opt into starting at sign-in and keeping the tray after all
    /// document windows close.
    pub keep_running: bool,
    /// Allow the editor to fetch HTTPS images in the current view.
    pub remote_images: bool,
    /// How to render Mermaid diagrams.
    pub mermaid_mode: MermaidMode,
    /// Minimum complexity at which Auto switches to text (minimum 30).
    pub mermaid_auto_ascii_threshold: usize,
    /// Command and cache settings for the official Mermaid renderer.
    pub official_mermaid: Box<OfficialMermaid>,
    /// Defaults for File → Export Markdown.
    pub export_dialect: ExportDialect,
    /// How GFM export treats Kern extension syntax.
    pub gfm_extension_export_strategy: ExtensionExport,
    /// How ordered lists are numbered during export.
    pub ordered_list_numbering: OrderedNumbering,
    /// Show the heading sidebar in documents with headings.
    pub heading_outline: bool,
    /// Use the GFM or Kern presentation of bullet list tasks.
    pub task_rendering: TaskRendering,
    /// What part of a checkbox prefix toggles the task.
    pub checkbox_hit_target: CheckboxHitTarget,
    /// Treat an ordered task marker as a checkbox.
    pub ordered_tasks: bool,
    /// Treat a checkbox prefix inside a heading as a toggle.
    pub heading_checkboxes: bool,
    /// Keep wide table columns at natural width and scroll the table horizontally.
    pub horizontal_tables: bool,
    /// Underline spelling issues and offer corrections in rendered prose.
    pub spellcheck: bool,
    /// Recently opened or saved files, most recent first (quick open's list).
    ///
    /// Stored as display strings (a path that is not valid Unicode is stored
    /// lossily). Entries are deduped by [`recent_key`], capped at
    /// [`MAX_RECENT_FILES`] and never dropped for being missing from disk - a
    /// file on an unmounted drive comes back with the drive. Quick open filters
    /// the list by existence when it opens, not here.
    ///
    /// Identity is **lexical, not canonical** (a documented deviation from
    /// "dedupe by canonical path"): [`recent_key`] unifies separators, drops a
    /// trailing separator and lowercases on Windows, but never touches the
    /// filesystem. `notes/a.md` and `/abs/notes/a.md` (or `notes/./a.md`), a
    /// symlink and its target, or an 8.3 short name and its long name can
    /// therefore be separate entries. Canonicalizing is I/O, fails for files
    /// that are gone and returns `\\?\` verbatim paths that should be neither
    /// displayed nor reopened, so it is deliberately not done here.
    ///
    /// **Privacy:** this is a plaintext record of every file opened or saved,
    /// full local paths included, inside a config users may sync or share.
    /// [`Event::ClearRecentFiles`](crate::Event::ClearRecentFiles) forgets
    /// them; the settings sheet has no row for it yet.
    pub recent_files: Vec<String>,
}

impl Config {
    /// Snapshot the conversion options for the exported copy.
    pub fn export_options(&self) -> kern_core::ExportOptions {
        use kern_core::ExportStyle;
        kern_core::ExportOptions {
            style: match (self.export_dialect, self.gfm_extension_export_strategy) {
                (ExportDialect::Kern, _) => ExportStyle::Kern,
                (_, ExtensionExport::Preserve) => ExportStyle::Gfm,
                (_, ExtensionExport::Portable) => ExportStyle::Portable,
                (_, ExtensionExport::Lint) => ExportStyle::Lint,
            },
            preserve_numbers: self.ordered_list_numbering == OrderedNumbering::PreserveTyped,
            document: self.document_options(),
        }
    }

    pub(crate) fn document_options(&self) -> kern_core::DocumentOptions {
        kern_core::DocumentOptions {
            ordered_tasks: self.ordered_tasks,
            heading_checkboxes: self.heading_checkboxes,
            horizontal_tables: self.horizontal_tables,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            theme: ThemeChoice::default(),
            custom_theme: None,
            font_family: SYSTEM_FONT.to_owned(),
            font_design: FontDesign::default(),
            font_size: DEFAULT_FONT_SIZE,
            tab_width: DEFAULT_TAB_WIDTH,
            readable_width: None,
            centered_width: 760,
            source_mode: false,
            reveal_syntax: false,
            autosave: false,
            keep_running: false,
            remote_images: false,
            mermaid_mode: MermaidMode::Rich,
            mermaid_auto_ascii_threshold: 100,
            official_mermaid: Box::default(),
            export_dialect: ExportDialect::default(),
            gfm_extension_export_strategy: ExtensionExport::default(),
            ordered_list_numbering: OrderedNumbering::default(),
            heading_outline: true,
            task_rendering: TaskRendering::default(),
            checkbox_hit_target: CheckboxHitTarget::default(),
            ordered_tasks: true,
            heading_checkboxes: true,
            horizontal_tables: false,
            spellcheck: true,
            recent_files: Vec::new(),
        }
    }
}

/// Why a loaded config is not exactly the file, or the file could not be used.
///
/// A warning is never an error: [`Config::load`] always returns a usable
/// config, and the warnings say what was changed, dropped or ignored.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigWarning {
    /// The file exists but could not be read: the defaults are used.
    Read {
        /// The path that failed.
        path: PathBuf,
        /// The operating system error.
        error: String,
    },
    /// The file is not valid settings JSON: the defaults are used.
    Parse {
        /// The path that failed.
        path: PathBuf,
        /// The JSON error with its position.
        error: String,
    },
    /// One field could not be parsed: it fell back to its default and every
    /// other field was kept.
    Field {
        /// The field name.
        field: &'static str,
        /// The serde error.
        error: String,
    },
    /// The file was written by a newer Kern: known settings load, unknown
    /// ones are ignored, and the file is never saved over.
    NewerVersion {
        /// The version in the file.
        found: u32,
        /// The version this build understands.
        supported: u32,
    },
    /// The font size was outside the accepted range and was clamped.
    ClampedFontSize {
        /// The value in the file.
        found: f32,
        /// The value in use.
        used: f32,
    },
    /// The tab width was outside the accepted range and was clamped.
    ClampedTabWidth {
        /// The value in the file.
        found: usize,
        /// The value in use.
        used: usize,
    },
    /// The readable width was not a usable positive length and was dropped.
    DroppedReadableWidth {
        /// The value in the file.
        found: f32,
    },
}

impl fmt::Display for ConfigWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, error } => {
                write!(f, "could not read {}: {error}", path.display())
            }
            Self::Parse { path, error } => write!(
                f,
                "{} is not valid settings JSON ({error}); using defaults",
                path.display()
            ),
            Self::Field { field, error } => {
                write!(f, "settings field `{field}` is invalid ({error}); using its default")
            }
            Self::NewerVersion { found, supported } => write!(
                f,
                "settings version {found} is newer than {supported}: unknown settings are ignored and the file is read-only"
            ),
            Self::ClampedFontSize { found, used } => {
                write!(f, "font size {found} is out of range; using {used}")
            }
            Self::ClampedTabWidth { found, used } => {
                write!(f, "tab width {found} is out of range; using {used}")
            }
            Self::DroppedReadableWidth { found } => {
                write!(f, "readable width {found} is not a positive length; using full width")
            }
        }
    }
}

/// The result of loading: always a usable config, plus what was changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadedConfig {
    /// The settings in use (defaults when the file is missing or unreadable).
    pub config: Config,
    /// What was clamped, dropped, ignored or failed.
    pub warnings: Vec<ConfigWarning>,
    /// The file was written by a newer Kern: apply but never save it.
    pub read_only: bool,
}

impl Config {
    /// The settings with every field inside its accepted range.
    ///
    /// Values are clamped (never rejected), the readable width is dropped
    /// when it is not a finite positive length and the recent files are
    /// deduped (first occurrence wins, so the most recent stays first), with
    /// empty entries dropped and the list capped; each scalar change is
    /// reported as a warning, the recents cleanup is silent.
    pub fn normalized(self) -> (Self, Vec<ConfigWarning>) {
        let mut warnings = Vec::new();
        let mut config = self;
        if let Some(theme) = config.custom_theme.as_deref() {
            if let Err(error) = theme.validate() {
                warnings.push(ConfigWarning::Field {
                    field: "custom_theme",
                    error,
                });
                config.custom_theme = None;
            }
        }
        let face = config.font_family.trim();
        // LOGFONTW has room for 31 UTF-16 units plus a terminator.
        if face.is_empty()
            || face.starts_with('@')
            || face.chars().any(char::is_control)
            || face.encode_utf16().count() > 31
        {
            warnings.push(ConfigWarning::Field {
                field: "font_family",
                error: "Expected a horizontal Windows font family name".into(),
            });
            config.font_family = SYSTEM_FONT.to_owned();
        } else if face != config.font_family {
            config.font_family = face.to_owned();
        }
        let font_size = clamp_font_size(config.font_size);
        if font_size != config.font_size {
            warnings.push(ConfigWarning::ClampedFontSize {
                found: config.font_size,
                used: font_size,
            });
            config.font_size = font_size;
        }
        let tab_width = config.tab_width.clamp(MIN_TAB_WIDTH, MAX_TAB_WIDTH);
        if tab_width != config.tab_width {
            warnings.push(ConfigWarning::ClampedTabWidth {
                found: config.tab_width,
                used: tab_width,
            });
            config.tab_width = tab_width;
        }
        config.centered_width = ((config.centered_width.clamp(560, 1400) + 10) / 20) * 20;
        if let Some(width) = config.readable_width {
            if !width.is_finite() || width <= 0.0 {
                warnings.push(ConfigWarning::DroppedReadableWidth { found: width });
                config.readable_width = None;
            }
        }
        config.recent_files = normalize_recent_files(std::mem::take(&mut config.recent_files));
        (config, warnings)
    }

    /// Load the settings at `path`.
    ///
    /// A missing file is the defaults with no warning (the first save creates
    /// it). Any other failure - an unreadable file, malformed JSON - is the
    /// defaults plus a warning. A valid file is parsed field by field (one bad
    /// value warns and keeps its default, the rest survive), validated, and
    /// version-checked: a newer document is marked read-only.
    pub fn load(path: &Path) -> LoadedConfig {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return LoadedConfig::default();
            }
            Err(error) => {
                return LoadedConfig {
                    config: Config::default(),
                    warnings: vec![ConfigWarning::Read {
                        path: path.to_path_buf(),
                        error: error.to_string(),
                    }],
                    read_only: false,
                };
            }
        };
        let bytes = match strip_bom(&bytes) {
            Ok(bytes) => bytes,
            Err(detail) => return malformed(path, detail),
        };
        // The map is read with a duplicate-key check: a repeated setting is
        // ambiguous, so it is a document error like any other invalid JSON.
        let document: SettingsDocument = match serde_json::from_slice(bytes) {
            Ok(document) => document,
            Err(error) => return malformed(path, &error.to_string()),
        };
        let mut warnings = Vec::new();
        let config = Self::from_document(&document.0, &mut warnings);
        let read_only = config.version > CONFIG_VERSION;
        if read_only {
            warnings.push(ConfigWarning::NewerVersion {
                found: config.version,
                supported: CONFIG_VERSION,
            });
        }
        let (config, field_warnings) = config.normalized();
        warnings.extend(field_warnings);
        LoadedConfig {
            config,
            warnings,
            read_only,
        }
    }

    /// Read every known field of `document`, falling back per field.
    fn from_document(
        document: &serde_json::Map<String, serde_json::Value>,
        warnings: &mut Vec<ConfigWarning>,
    ) -> Self {
        let mut config = Self::default();
        macro_rules! field {
            ($name:literal, $target:expr) => {
                if let Some(raw) = document.get($name) {
                    match serde_json::from_value(raw.clone()) {
                        Ok(value) => $target = value,
                        Err(error) => warnings.push(ConfigWarning::Field {
                            field: $name,
                            error: error.to_string(),
                        }),
                    }
                }
            };
        }
        field!("version", config.version);
        field!("theme", config.theme);
        field!("custom_theme", config.custom_theme);
        field!("font_family", config.font_family);
        field!("font_design", config.font_design);
        field!("font_size", config.font_size);
        field!("tab_width", config.tab_width);
        field!("readable_width", config.readable_width);
        field!("centered_width", config.centered_width);
        field!("source_mode", config.source_mode);
        field!("reveal_syntax", config.reveal_syntax);
        field!("autosave", config.autosave);
        field!("keep_running", config.keep_running);
        field!("remote_images", config.remote_images);
        field!("mermaid_mode", config.mermaid_mode);
        field!("official_mermaid", config.official_mermaid);
        field!("export_dialect", config.export_dialect);
        field!(
            "gfm_extension_export_strategy",
            config.gfm_extension_export_strategy
        );
        field!("ordered_list_numbering", config.ordered_list_numbering);
        field!(
            "mermaid_auto_ascii_threshold",
            config.mermaid_auto_ascii_threshold
        );
        field!("heading_outline", config.heading_outline);
        field!("task_rendering", config.task_rendering);
        field!("checkbox_hit_target", config.checkbox_hit_target);
        field!("ordered_tasks", config.ordered_tasks);
        field!("heading_checkboxes", config.heading_checkboxes);
        field!("horizontal_tables", config.horizontal_tables);
        field!("spellcheck", config.spellcheck);
        field!("recent_files", config.recent_files);
        config
    }

    /// Save the settings to `path` atomically, creating the parent directory.
    ///
    /// The document is normalized first (a save never writes values the next
    /// load would reject), written to a sibling temp file, synced and only
    /// then installed over the target ([`crate::file::write_atomic`]): a
    /// failed installation preserves the old file, reporting its recovery
    /// location if Windows cannot restore its original name.
    ///
    /// A document from a newer Kern is refused ([`io::ErrorKind::PermissionDenied`]):
    /// writing it would drop the fields this build does not understand while
    /// claiming the newer version.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if self.version > CONFIG_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "settings version {} is newer than {CONFIG_VERSION}: the file is read-only",
                    self.version
                ),
            ));
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let json = self.to_json();
        #[cfg(windows)]
        {
            save_windows_settings(|| crate::file::write_atomic(path, &json))
        }
        #[cfg(not(windows))]
        crate::file::write_atomic(path, &json)
    }

    /// The JSON document a save writes (normalized, pretty, trailing newline).
    pub fn to_json(&self) -> String {
        let (config, _) = self.clone().normalized();
        let mut json = serde_json::to_string_pretty(&config).expect("a Config always serializes");
        json.push('\n');
        json
    }

    /// Record an opened or saved document relative to the launching directory.
    /// A later process can have a different working directory. Keep the
    /// spelling of symlinks and avoid filesystem access for absolute paths.
    pub(crate) fn remember_document(&mut self, path: &Path) {
        if path.is_relative() && !path.as_os_str().is_empty() {
            if let Ok(dir) = std::env::current_dir() {
                self.remember_recent(&dir.join(path));
                return;
            }
        }
        self.remember_recent(path);
    }

    /// Record `path` as the most recent file: it moves to the front (deduped
    /// by [`recent_key`], so a different case or separator spelling of the
    /// same file is not a second entry) and the list is capped at
    /// [`MAX_RECENT_FILES`].
    ///
    /// Returns whether the list changed; an empty path is ignored. The file
    /// is recorded whether or not it exists - quick open decides what to
    /// offer.
    pub fn remember_recent(&mut self, path: &Path) -> bool {
        let display = path.to_string_lossy().into_owned();
        if display.is_empty() {
            return false;
        }
        let key = recent_key(&display);
        let before = self.recent_files.clone();
        self.recent_files
            .retain(|existing| recent_key(existing) != key);
        self.recent_files.insert(0, display);
        self.recent_files.truncate(MAX_RECENT_FILES);
        self.recent_files != before
    }
}

/// The identity a recent file is deduped by.
///
/// Separators are unified to `/` (a path can be written with either on both
/// platforms, and a query types either), a trailing separator is dropped
/// (except after a drive or for a bare root), and on Windows letters are
/// lowercased because its paths are case-insensitive. Unix paths keep their
/// case: `Notes.md` and `notes.md` are different files there.
///
/// This is lexical: `.`/`..` segments, relative vs absolute forms, verbatim
/// prefixes, symlinks and short names are not resolved (see
/// [`Config::recent_files`] for why canonicalization is not done here).
pub fn recent_key(path: &str) -> String {
    recent_key_for(path, Platform::current())
}

/// [`recent_key`] for an explicit platform (the selection is testable on any
/// host).
fn recent_key_for(path: &str, platform: Platform) -> String {
    let mut unified: String = path
        .chars()
        .map(|ch| if ch == '\\' { '/' } else { ch })
        .collect();
    while unified.len() > 1 && unified.ends_with('/') && !unified.ends_with(":/") {
        unified.pop();
    }
    match platform {
        Platform::Windows => unified.to_lowercase(),
        Platform::Unix => unified,
    }
}

/// Dedupe (first occurrence wins), drop empties and cap a recent-file list.
fn normalize_recent_files(files: Vec<String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut kept = Vec::new();
    for file in files {
        if kept.len() == MAX_RECENT_FILES {
            // A hand-edited file can be far over the cap: stop working as
            // soon as the kept list is full.
            break;
        }
        if file.is_empty() {
            continue;
        }
        let key = recent_key(&file);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        kept.push(file);
    }
    kept
}

/// Clamp a font size, mapping non-finite values to the default.
fn clamp_font_size(font_size: f32) -> f32 {
    if font_size.is_finite() {
        font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
    } else {
        DEFAULT_FONT_SIZE
    }
}

/// Skip a UTF-8 BOM; a UTF-16 BOM is a specific error (JSON settings are
/// UTF-8).
fn strip_bom(bytes: &[u8]) -> Result<&[u8], &'static str> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Ok(&bytes[3..])
    } else if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        Err("UTF-16 settings are not supported; save the file as UTF-8")
    } else {
        Ok(bytes)
    }
}

/// The defaults plus one parse warning.
fn malformed(path: &Path, error: &str) -> LoadedConfig {
    LoadedConfig {
        config: Config::default(),
        warnings: vec![ConfigWarning::Parse {
            path: path.to_path_buf(),
            error: error.to_string(),
        }],
        read_only: false,
    }
}

/// The settings document as a map, rejecting duplicate keys.
///
/// (Deserializing straight to `serde_json::Value` would silently keep the last
/// duplicate; a repeated setting is ambiguous, so it is an error.)
#[derive(Debug)]
struct SettingsDocument(serde_json::Map<String, serde_json::Value>);

impl<'de> Deserialize<'de> for SettingsDocument {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct DocumentVisitor;

        impl<'de> Visitor<'de> for DocumentVisitor {
            type Value = SettingsDocument;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a settings object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut entries = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if entries.contains_key(&key) {
                        return Err(DeError::custom(format!("duplicate field `{key}`")));
                    }
                    entries.insert(key, map.next_value()?);
                }
                Ok(SettingsDocument(entries))
            }
        }

        deserializer.deserialize_map(DocumentVisitor)
    }
}

/// The platform whose config location rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// Windows: `%APPDATA%\Kern\config.json`.
    Windows,
    /// Unix: XDG config, falling back to `~/.config`.
    Unix,
}

impl Platform {
    /// The platform this build runs on.
    pub const fn current() -> Self {
        if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Unix
        }
    }
}

/// The config path for `platform` from the given environment values.
///
/// Empty and relative values count as unset (an empty `XDG_CONFIG_HOME` must
/// not resolve to a relative path, and the XDG spec says a relative base
/// directory is invalid). Windows uses only `%APPDATA%`; Unix prefers
/// `$XDG_CONFIG_HOME` and falls back to `$HOME/.config`. `None` when the
/// platform's variables are unset: the caller runs with defaults and never
/// saves.
pub fn config_path_for(
    platform: Platform,
    appdata: Option<&std::ffi::OsStr>,
    xdg_config_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    fn absolute(value: Option<&std::ffi::OsStr>) -> Option<&Path> {
        value
            .filter(|value| !value.is_empty())
            .map(Path::new)
            .filter(|path| path.is_absolute())
    }
    match platform {
        Platform::Windows => {
            absolute(appdata).map(|base| base.join(CONFIG_DIR_NAME_WINDOWS).join(CONFIG_FILE_NAME))
        }
        Platform::Unix => absolute(xdg_config_home)
            .map(|base| base.join(CONFIG_DIR_NAME).join(CONFIG_FILE_NAME))
            .or_else(|| {
                absolute(home).map(|home| {
                    home.join(".config")
                        .join(CONFIG_DIR_NAME)
                        .join(CONFIG_FILE_NAME)
                })
            }),
    }
}

/// File name of the settings document.
pub const CONFIG_FILE_NAME: &str = "config.json";

/// Settings directory name under the Unix base directory.
pub const CONFIG_DIR_NAME: &str = "kern";

/// Settings directory name under `%APPDATA%` on Windows (the product name).
pub const CONFIG_DIR_NAME_WINDOWS: &str = "Kern";

/// The settings path of this process, from the environment.
pub fn config_path() -> Option<PathBuf> {
    config_path_for(
        Platform::current(),
        std::env::var_os("APPDATA").as_deref(),
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

// A Windows reader can briefly prevent replacing config.json while a
// second settings change is already being saved. These two errors leave
// the destination in place. Never retry an ambiguous partial replacement.
// Keep this local to settings. Document writes have their own exact-byte
// conflict check immediately before installation.
#[cfg(any(windows, test))]
fn save_windows_settings(mut write: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    const SHARING_VIOLATION: i32 = 32;
    const UNABLE_TO_REMOVE_REPLACED: i32 = 1175;
    for delay in [0, 1, 4] {
        match write() {
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(SHARING_VIOLATION | UNABLE_TO_REMOVE_REPLACED)
                ) => {}
            result => return result,
        }
        if delay == 0 {
            std::thread::yield_now();
        } else {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
    }
    write()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn settings_retry_only_transient_windows_sharing_errors_and_surface_the_last_failure() {
        for (errors, expected) in [
            (&[][..], None),
            (&[1175, 32], None),
            (&[32, 32, 32, 1175], Some(1175)),
            (&[1176], Some(1176)),
            (&[1177], Some(1177)),
            (&[1175, 5], Some(5)),
        ] {
            let mut calls = 0;
            let result = save_windows_settings(|| {
                let result = errors
                    .get(calls)
                    .map_or(Ok(()), |e| Err(io::Error::from_raw_os_error(*e)));
                calls += 1;
                result
            });
            assert_eq!(result.err().and_then(|e| e.raw_os_error()), expected);
            assert_eq!(calls, errors.len() + usize::from(expected.is_none()));
        }
    }
    #[cfg(windows)]
    #[test]
    fn settings_can_be_replaced_after_a_reader_releases_the_file() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        let folder = crate::test_dirs::scratch_dir("settings-reader");
        let path = folder.join("config.json");
        std::fs::write(&path, "before").unwrap();
        let mut reader = Some(
            std::fs::File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(&path)
                .unwrap(),
        );
        let mut attempts = 0;
        save_windows_settings(|| {
            attempts += 1;
            let result = crate::file::write_atomic(&path, "after");
            if let Some(held) = reader.take() {
                assert!(result.is_err());
                assert_eq!(std::fs::read_to_string(&path).unwrap(), "before");
                drop(held);
            }
            result
        })
        .unwrap();
        assert!(attempts > 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "after");
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
    }

    /// Parse a document the way `load` does, without a file.
    fn parse(json: &str) -> (Config, Vec<ConfigWarning>) {
        let document: SettingsDocument = serde_json::from_str(json).expect("valid JSON document");
        let mut warnings = Vec::new();
        let config = Config::from_document(&document.0, &mut warnings);
        let (config, field_warnings) = config.normalized();
        warnings.extend(field_warnings);
        (config, warnings)
    }

    #[test]
    fn family_has_priority_and_design_fallback_keeps_the_user_choice() {
        let (c, warnings) = parse(r#"{"font_family":"Unavailable","font_design":"serif"}"#);
        assert!(warnings.is_empty());
        let installed = |f: &str| matches!(f, "Georgia" | "Inter" | "Consolas" | "Nunito");
        assert_eq!(c.font_design.resolve(&c.font_family, installed), "Georgia");
        assert_eq!(c.font_family, "Unavailable");
        assert_eq!(
            FontDesign::Rounded.resolve(SYSTEM_FONT, |s| s == "Arial Rounded MT"),
            "Arial Rounded MT"
        );
        for (design, face) in [
            (FontDesign::System, "Segoe UI"),
            (FontDesign::Serif, "Georgia"),
            (FontDesign::Monospaced, "Consolas"),
            (FontDesign::Rounded, "Nunito"),
        ] {
            assert_eq!(design.resolve(SYSTEM_FONT, installed), face);
            assert_eq!(design.resolve("Inter", installed), "Inter");
            assert_eq!(design.resolve("missing", |_| false), DEFAULT_FONT_FAMILY);
        }
        // Older installations store an explicit Windows family.
        let old = parse(r#"{"font_family":"Segoe UI"}"#).0;
        assert_eq!(
            old.font_design.resolve(&old.font_family, installed),
            DEFAULT_FONT_FAMILY
        );
        assert_eq!(parse(&serde_json::to_string(&c).unwrap()).0, c);
    }

    #[test]
    fn background_startup_is_explicit_and_persisted() {
        assert!(!Config::default().keep_running);
        assert!(!parse("{}").0.keep_running);
        assert!(!parse(r#"{"keep_running":"true"}"#).0.keep_running);
        let (settings, warnings) = parse(r#"{"keep_running":true}"#);
        assert!(settings.keep_running && warnings.is_empty());
        assert!(
            parse(&serde_json::to_string(&settings).unwrap())
                .0
                .keep_running
        );
    }

    #[test]
    fn spelling_is_on_for_existing_configs_and_preserves_an_explicit_opt_out() {
        let (old, warnings) = parse(r#"{"version":1}"#);
        assert!(old.spellcheck);
        assert!(warnings.is_empty());
        let (disabled, warnings) = parse(r#"{"spellcheck":false}"#);
        assert!(warnings.is_empty());
        assert!(!disabled.spellcheck);
        assert!(!parse(&disabled.to_json()).0.spellcheck);
        let (invalid, warnings) = parse(r#"{"spellcheck":"no","horizontal_tables":true}"#);
        assert!(invalid.spellcheck && invalid.horizontal_tables);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn defaults_are_valid_and_stable() {
        let config = Config::default();
        assert_eq!(config.version, CONFIG_VERSION);
        assert_eq!(config.theme, ThemeChoice::System);
        assert_eq!(config.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(config.tab_width, DEFAULT_TAB_WIDTH);
        assert_eq!(config.readable_width, None);
        assert_eq!(config.recent_files, Vec::<String>::new());
        let (normalized, warnings) = config.clone().normalized();
        assert_eq!(normalized, config);
        assert!(warnings.is_empty());
    }

    #[test]
    fn recent_files_round_trip_and_are_optional_in_the_file() {
        // A file written before recents existed loads with an empty list.
        let old: Config = serde_json::from_str(r#"{"version":1,"theme":"dark"}"#)
            .expect("an old settings document is valid");
        assert_eq!(old.recent_files, Vec::<String>::new());
        // The list survives a save/load round trip, order included.
        let config = Config {
            recent_files: vec!["/notes/b.md".to_string(), "/notes/a.md".to_string()],
            ..Config::default()
        };
        let json = config.to_json();
        let back: Config = serde_json::from_str(&json).expect("round trip parses");
        assert_eq!(back, config);
        // And an unknown future field still does not break the parse.
        let future: Config = serde_json::from_str(r#"{"recent_files":["/x"],"from_the_future":1}"#)
            .expect("unknown fields are ignored");
        assert_eq!(future.recent_files, vec!["/x".to_string()]);
    }

    #[test]
    fn remember_recent_is_mru_deduped_and_capped() {
        let mut config = Config::default();
        assert!(!config.remember_recent(Path::new("")), "empty is ignored");
        assert!(config.remember_recent(Path::new("/notes/a.md")));
        assert!(config.remember_recent(Path::new("/notes/b.md")));
        assert_eq!(config.recent_files, ["/notes/b.md", "/notes/a.md"]);
        // Re-opening a file moves it to the front instead of duplicating it.
        assert!(config.remember_recent(Path::new("/notes/a.md")));
        assert_eq!(config.recent_files, ["/notes/a.md", "/notes/b.md"]);
        // The same file spelled again changes nothing.
        assert!(!config.remember_recent(Path::new("/notes/a.md")));
        assert_eq!(config.recent_files, ["/notes/a.md", "/notes/b.md"]);
        // The oldest entries fall off the cap.
        for index in 0..MAX_RECENT_FILES + 3 {
            config.remember_recent(Path::new(&format!("/notes/{index}.md")));
        }
        assert_eq!(config.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(
            config.recent_files.first().map(String::as_str),
            Some("/notes/22.md")
        );
        assert!(
            !config.recent_files.iter().any(|file| file == "/notes/a.md"),
            "the oldest was dropped"
        );
    }

    #[test]
    fn recent_key_unifies_separators_and_follows_platform_case() {
        // Separators are the same path on every platform.
        assert_eq!(
            recent_key_for(r"C:\notes\todo.md", Platform::Unix),
            recent_key_for("C:/notes/todo.md", Platform::Unix)
        );
        // A trailing separator is not a different file...
        assert_eq!(
            recent_key_for("/notes/", Platform::Unix),
            recent_key_for("/notes", Platform::Unix)
        );
        // ...but a root stays a root.
        assert_eq!(recent_key_for("/", Platform::Unix), "/");
        assert_eq!(recent_key_for("C:/", Platform::Windows), "c:/");
        // Windows paths are case-insensitive; Unix paths are not.
        assert_eq!(
            recent_key_for(r"C:\Notes\TODO.md", Platform::Windows),
            recent_key_for(r"c:\notes\todo.md", Platform::Windows)
        );
        assert_ne!(
            recent_key_for("/notes/TODO.md", Platform::Unix),
            recent_key_for("/notes/todo.md", Platform::Unix)
        );
    }

    #[test]
    fn normalization_cleans_loaded_recents() {
        let config = Config {
            recent_files: vec![
                "/a.md".to_string(),
                "".to_string(),
                "/a.md".to_string(),
                "/b.md".to_string(),
            ],
            ..Config::default()
        };
        let (config, warnings) = config.normalized();
        assert_eq!(config.recent_files, ["/a.md", "/b.md"]);
        assert!(warnings.is_empty(), "the cleanup is silent");
        // A hand-edited file far over the cap is cut, first entries kept.
        let many: Vec<String> = (0..MAX_RECENT_FILES + 5)
            .map(|index| format!("/{index}.md"))
            .collect();
        let (config, _) = Config {
            recent_files: many,
            ..Config::default()
        }
        .normalized();
        assert_eq!(config.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(config.recent_files[0], "/0.md");
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let json = r#"{"version":1,"theme":"dark","font_size":18.0,"tab_width":2,
            "readable_width":640.0,"from_the_future":{"nested":[1,2,3]}}"#;
        let config: Config = serde_json::from_str(json).expect("unknown fields are ignored");
        assert_eq!(config.theme, ThemeChoice::Dark);
        assert_eq!(config.font_size, 18.0);
        assert_eq!(config.tab_width, 2);
        assert_eq!(config.readable_width, Some(640.0));
        // The field-by-field parser ignores them too.
        assert_eq!(parse(json), (config, Vec::new()));
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let config: Config = serde_json::from_str("{}").expect("an empty object is valid");
        assert_eq!(config, Config::default());
        let partial: Config = serde_json::from_str(r#"{"theme":"high-contrast"}"#)
            .expect("a partial object is valid");
        assert_eq!(partial.theme, ThemeChoice::HighContrast);
        assert_eq!(partial.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(parse(r#"{"theme":"high-contrast"}"#).0, partial);
    }

    #[test]
    fn one_bad_field_keeps_the_others() {
        let (config, warnings) = parse(r#"{"theme":"dark","font_size":"big","tab_width":8}"#);
        assert_eq!(config.theme, ThemeChoice::Dark, "the good field survives");
        assert_eq!(config.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(config.tab_width, 8);
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            warnings[0],
            ConfigWarning::Field {
                field: "font_size",
                ..
            }
        ));

        // An unknown enum value is one bad field, not a bad document.
        let (config, warnings) = parse(r#"{"theme":"solarized","font_size":20.0}"#);
        assert_eq!(config.theme, ThemeChoice::System);
        assert_eq!(config.font_size, 20.0);
        assert!(matches!(
            warnings.as_slice(),
            [ConfigWarning::Field { field: "theme", .. }]
        ));

        // Null is invalid for a scalar but valid for the optional width.
        let (config, warnings) = parse(r#"{"version":null,"theme":null,"readable_width":null}"#);
        assert_eq!(config.version, CONFIG_VERSION);
        assert_eq!(config.theme, ThemeChoice::System);
        assert_eq!(config.readable_width, None);
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        let error = serde_json::from_str::<SettingsDocument>(r#"{"font_size":1,"font_size":2}"#)
            .expect_err("a duplicate setting is ambiguous");
        assert!(error.to_string().contains("duplicate field `font_size`"));
    }

    #[test]
    fn json_round_trip_is_exact() {
        for theme in ThemeChoice::ALL {
            let config = Config {
                theme,
                font_size: 21.5,
                tab_width: 8,
                readable_width: Some(720.0),
                reveal_syntax: true,
                autosave: true,
                heading_outline: false,
                ..Config::default()
            };
            let json = config.to_json();
            let back: Config = serde_json::from_str(&json).expect("round trip parses");
            assert_eq!(back, config);
        }
    }

    #[test]
    fn to_json_normalizes_what_load_would_reject() {
        let config = Config {
            font_size: f32::NAN,
            tab_width: 0,
            readable_width: Some(f32::INFINITY),
            ..Config::default()
        };
        let json = config.to_json();
        let back: Config = serde_json::from_str(&json).expect("the saved document loads");
        let (expected, _) = config.normalized();
        assert_eq!(back, expected);
        assert_eq!(back.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(back.tab_width, MIN_TAB_WIDTH);
        assert_eq!(back.readable_width, None);
    }

    #[test]
    fn saving_a_newer_document_is_refused() {
        let error = Config {
            version: CONFIG_VERSION + 1,
            ..Config::default()
        }
        .save(Path::new("never-written.json"))
        .expect_err("a newer document is read-only");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!Path::new("never-written.json").exists());
    }

    #[test]
    fn theme_names_are_kebab_case() {
        for (choice, name) in [
            (ThemeChoice::Light, "\"light\""),
            (ThemeChoice::Dark, "\"dark\""),
            (ThemeChoice::HighContrast, "\"high-contrast\""),
            (ThemeChoice::Custom, "\"custom\""),
        ] {
            assert_eq!(serde_json::to_string(&choice).unwrap(), name);
        }
    }

    #[test]
    fn out_of_range_fields_are_clamped_with_warnings() {
        let config = Config {
            font_size: 1000.0,
            tab_width: 0,
            readable_width: Some(-5.0),
            ..Config::default()
        };
        let (config, warnings) = config.normalized();
        assert_eq!(config.font_size, MAX_FONT_SIZE);
        assert_eq!(config.tab_width, MIN_TAB_WIDTH);
        assert_eq!(config.readable_width, None);
        assert_eq!(
            warnings,
            vec![
                ConfigWarning::ClampedFontSize {
                    found: 1000.0,
                    used: MAX_FONT_SIZE
                },
                ConfigWarning::ClampedTabWidth { found: 0, used: 1 },
                ConfigWarning::DroppedReadableWidth { found: -5.0 },
            ]
        );

        let (config, warnings) = Config {
            font_size: f32::NAN,
            ..Config::default()
        }
        .normalized();
        assert_eq!(config.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(warnings.len(), 1);
        match &warnings[0] {
            ConfigWarning::ClampedFontSize { found, used } => {
                assert!(found.is_nan());
                assert_eq!(*used, DEFAULT_FONT_SIZE);
            }
            other => panic!("unexpected warning {other:?}"),
        }
    }

    #[test]
    fn platform_paths_follow_the_environment() {
        // The selection logic is platform-explicit; the path syntax that
        // counts as absolute is the host's, so tests use host-absolute bases.
        let base = |name: &str| {
            if cfg!(windows) {
                PathBuf::from(format!(r"C:\{name}"))
            } else {
                PathBuf::from(format!("/{name}"))
            }
        };
        let appdata = base("appdata");
        let xdg = base("xdg");
        let home = base("home");

        assert_eq!(
            config_path_for(Platform::Windows, Some(appdata.as_os_str()), None, None),
            Some(appdata.join("Kern").join(CONFIG_FILE_NAME))
        );
        // Windows ignores the Unix variables.
        assert_eq!(
            config_path_for(
                Platform::Windows,
                None,
                Some(xdg.as_os_str()),
                Some(home.as_os_str())
            ),
            None
        );

        assert_eq!(
            config_path_for(
                Platform::Unix,
                Some(appdata.as_os_str()),
                Some(xdg.as_os_str()),
                Some(home.as_os_str())
            ),
            Some(xdg.join("kern").join(CONFIG_FILE_NAME))
        );
        // No XDG: ~/.config.
        assert_eq!(
            config_path_for(Platform::Unix, None, None, Some(home.as_os_str())),
            Some(home.join(".config").join("kern").join(CONFIG_FILE_NAME))
        );
        // Empty values count as unset.
        assert_eq!(
            config_path_for(
                Platform::Unix,
                None,
                Some(OsStr::new("")),
                Some(OsStr::new(""))
            ),
            None
        );
        assert_eq!(
            config_path_for(
                Platform::Unix,
                None,
                Some(OsStr::new("")),
                Some(home.as_os_str())
            ),
            Some(home.join(".config").join("kern").join(CONFIG_FILE_NAME))
        );
        // Relative values are invalid (XDG spec): ignored, never followed
        // from the working directory.
        assert_eq!(
            config_path_for(
                Platform::Unix,
                None,
                Some(OsStr::new("relative/config")),
                Some(home.as_os_str())
            ),
            Some(home.join(".config").join("kern").join(CONFIG_FILE_NAME))
        );
        assert_eq!(
            config_path_for(
                Platform::Unix,
                None,
                None,
                Some(OsStr::new("relative-home"))
            ),
            None
        );
        assert_eq!(
            config_path_for(
                Platform::Windows,
                Some(OsStr::new("relative-appdata")),
                None,
                None
            ),
            None
        );
        assert_eq!(config_path_for(Platform::Unix, None, None, None), None);
    }

    #[test]
    fn display_names_every_warning() {
        let path = PathBuf::from("/x/config.json");
        for warning in [
            ConfigWarning::Read {
                path: path.clone(),
                error: "denied".into(),
            },
            ConfigWarning::Parse {
                path,
                error: "expected value".into(),
            },
            ConfigWarning::Field {
                field: "font_size",
                error: "invalid type".into(),
            },
            ConfigWarning::NewerVersion {
                found: 2,
                supported: 1,
            },
            ConfigWarning::ClampedFontSize {
                found: 1.0,
                used: 6.0,
            },
            ConfigWarning::ClampedTabWidth { found: 0, used: 1 },
            ConfigWarning::DroppedReadableWidth { found: f32::NAN },
        ] {
            assert!(!warning.to_string().is_empty(), "{warning:?}");
        }
    }
}
