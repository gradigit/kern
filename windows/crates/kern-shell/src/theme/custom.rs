//! The theme JSON interchange format shared with NativeEditorAppearance.swift.
use super::{rgb, Color, Palette, ThemeChoice};
use crate::Config;
use serde::{Deserialize, Serialize};

/// A theme imported from a UTF-8 Kern theme file. Fields remain optional so
/// missing overrides follow the selected appearance, including OS changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTheme {
    version: Option<i64>,
    name: Option<String>,
    appearance: Option<String>,
    text_color: Option<String>,
    link_color: Option<String>,
    code_block_background: Option<String>,
    code_block_stroke: Option<String>,
    inline_code_background: Option<String>,
    font_family: Option<String>,
    font_size: Option<f64>,
}

fn color(hex: &str, background: Color) -> Option<Color> {
    let raw = hex.trim().replace('#', "");
    if !(raw.len() == 6 || raw.len() == 8) || !raw.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(&raw, 16).ok()?;
    Some(if raw.len() == 6 {
        rgb(value)
    } else {
        background.mix(rgb(value >> 8), value as u8)
    })
}

impl CustomTheme {
    /// Maximum theme file size accepted by the native editor.
    pub const MAX_BYTES: usize = 64_000;

    /// Decode the same six- or eight-digit (RGBA) color fields and optional
    /// font overrides as the Mac editor. Unknown extension fields are ignored.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > Self::MAX_BYTES {
            return Err("Theme files can be at most 64,000 bytes.".into());
        }
        let theme: Self =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
                .map_err(|error| format!("Invalid theme JSON ({error})."))?;
        theme.validate()?;
        Ok(theme)
    }

    /// The menu label, when supplied by the theme.
    pub fn name(&self) -> Option<&str> {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let fields = [
            ("textColor", &self.text_color),
            ("linkColor", &self.link_color),
            ("codeBlockBackground", &self.code_block_background),
            ("codeBlockStroke", &self.code_block_stroke),
            ("inlineCodeBackground", &self.inline_code_background),
        ];
        if self.font_size.is_none()
            && fields
                .iter()
                .map(|(_, value)| *value)
                .chain([&self.font_family])
                .all(|value| value.as_deref().is_none_or(|v| v.trim().is_empty()))
        {
            return Err("Include a color, fontFamily or fontSize in the theme.".into());
        }
        if let Some(mode) = &self.appearance {
            if !matches!(
                mode.trim().to_ascii_lowercase().as_str(),
                "system" | "light" | "dark"
            ) {
                return Err("Use system, light or dark for appearance.".into());
            }
        }
        for (name, value) in fields {
            if value
                .as_ref()
                .is_some_and(|v| color(v, Color::BLACK).is_none())
            {
                return Err(format!("Use a six- or eight-digit hex color for {name}."));
            }
        }
        if self.font_size.is_some_and(|n| !(10.0..=36.0).contains(&n)) {
            return Err("Set fontSize between 10 and 36.".into());
        }
        Ok(())
    }

    /// Import the file in a single settings transaction. Font overrides
    /// apply on import only, allowing later font changes to persist.
    pub fn import(bytes: &[u8], current: &Config) -> Result<Config, String> {
        let theme = Self::parse(bytes)?;
        let mut config = current.clone();
        if let Some(face) = theme
            .font_family
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            config.font_family = face.to_owned();
        }
        if let Some(size) = theme.font_size {
            config.font_size = size as f32;
        }
        config.theme = ThemeChoice::Custom;
        config.custom_theme = Some(Box::new(theme));
        Ok(config)
    }

    pub(crate) fn palette(&self, system: Palette) -> Palette {
        let mut palette = match self.appearance.as_deref().map(str::trim) {
            Some(a) if a.eq_ignore_ascii_case("light") => {
                Palette::for_choice(ThemeChoice::KernLight)
            }
            Some(a) if a.eq_ignore_ascii_case("dark") => Palette::for_choice(ThemeChoice::KernDark),
            _ => system,
        };
        let mut surfaces = palette.surfaces();
        for (field, dest) in [
            (&self.text_color, &mut palette.text),
            (&self.link_color, &mut palette.link),
            (&self.code_block_background, &mut surfaces.code_fill),
            (&self.code_block_stroke, &mut surfaces.code_border),
            (&self.inline_code_background, &mut surfaces.inline_fill),
        ] {
            if let Some(value) = field.as_deref().and_then(|v| color(v, palette.background)) {
                *dest = value;
            }
        }
        palette.document = Some(surfaces);
        palette
    }
}
