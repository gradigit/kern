//! Themes: the semantic color roles of the editor and their palettes.
//!
//! [`Role`] is what a piece of the frame means (plain text, a hidden Markdown
//! marker, the caret, a find hit, ...); a [`Palette`] maps every role to a
//! [`Color`]. [`Style::role`](crate::paint::Style::role) is the total mapping
//! from the paint plan's run styles to roles, so a backend never matches on
//! individual style bits to pick a color.
//!
//! [`ThemeChoice`] is the persisted selection: the three built-in palettes
//! ([`ThemeChoice::Light`], [`ThemeChoice::Dark`], [`ThemeChoice::HighContrast`])
//! and [`ThemeChoice::Custom`], whose palette the host installs
//! ([`App::set_palette`](crate::App::set_palette)) - there is no theme editor
//! yet, so custom colors are not part of the config file.
//!
//! `Custom` without an installed palette is not left undefined: it falls back
//! to the dark palette ([`Palette::for_choice_with`]), and the settings sheet
//! says so instead of silently painting some other theme's colors.

use crate::paint::Color;

/// The semantic color role of one painted element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The window background.
    Background,
    /// Plain visible text.
    Text,
    /// Revealed Markdown syntax.
    Marker,
    /// Link labels.
    Link,
    /// Code spans.
    Code,
    /// Widget placeholders.
    Widget,
    /// Normalized math text.
    Math,
    /// The caret.
    Caret,
    /// The selection highlight behind text.
    Selection,
    /// Inactive find-match highlights.
    FindHit,
    /// The active find match.
    FindActive,
    /// The find strip background.
    FindBar,
    /// Provisional IME composition text and its underline.
    Composition,
    /// The fill of a Mermaid diagram node.
    DiagramNodeFill,
    /// The outline of a Mermaid diagram node.
    DiagramNodeBorder,
    /// Mermaid diagram node labels.
    DiagramNodeText,
    /// Mermaid diagram edges (lines and arrowheads).
    DiagramEdge,
    /// Mermaid diagram edge labels.
    DiagramEdgeText,
}

impl Role {
    /// Every role, in palette-field order: a palette defines exactly these.
    pub const ALL: [Role; 18] = [
        Role::Background,
        Role::Text,
        Role::Marker,
        Role::Link,
        Role::Code,
        Role::Widget,
        Role::Math,
        Role::Caret,
        Role::Selection,
        Role::FindHit,
        Role::FindActive,
        Role::FindBar,
        Role::Composition,
        Role::DiagramNodeFill,
        Role::DiagramNodeBorder,
        Role::DiagramNodeText,
        Role::DiagramEdge,
        Role::DiagramEdgeText,
    ];
}

/// The persisted theme selection.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeChoice {
    /// Dark text on a light background.
    #[default]
    Light,
    /// Light text on a dark background.
    Dark,
    /// Maximum contrast (black background, white text, saturated highlights).
    HighContrast,
    /// A palette the host installed; not persisted yet (no theme editor).
    ///
    /// Without an installed palette it falls back to [`Palette::DARK`].
    Custom,
}

impl ThemeChoice {
    /// Every choice, in config order.
    pub const ALL: [ThemeChoice; 4] = [
        ThemeChoice::Light,
        ThemeChoice::Dark,
        ThemeChoice::HighContrast,
        ThemeChoice::Custom,
    ];
}

/// One color per semantic role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Palette {
    /// The window background.
    pub background: Color,
    /// Plain visible text.
    pub text: Color,
    /// Revealed Markdown syntax.
    pub marker: Color,
    /// Link labels.
    pub link: Color,
    /// Code spans.
    pub code: Color,
    /// Widget placeholders.
    pub widget: Color,
    /// Normalized math text.
    pub math: Color,
    /// The caret.
    pub caret: Color,
    /// The selection highlight behind text.
    pub selection: Color,
    /// Inactive find-match highlights.
    pub find_hit: Color,
    /// The active find match.
    pub find_active: Color,
    /// The find strip background.
    pub find_bar: Color,
    /// Provisional IME composition text and its underline.
    pub composition: Color,
    /// The fill of a Mermaid diagram node.
    pub diagram_node_fill: Color,
    /// The outline of a Mermaid diagram node.
    pub diagram_node_border: Color,
    /// Mermaid diagram node labels.
    pub diagram_node_text: Color,
    /// Mermaid diagram edges (lines and arrowheads).
    pub diagram_edge: Color,
    /// Mermaid diagram edge labels.
    pub diagram_edge_text: Color,
}

impl Palette {
    /// The light palette: dark text on white.
    pub const LIGHT: Self = Self {
        background: Color::rgb(255, 255, 255),
        text: Color::rgb(30, 30, 30),
        // Dimmer than the old #8c8c8c, which was only 3.36:1 on white.
        marker: Color::rgb(0x6b, 0x6b, 0x6b),
        link: Color::rgb(0, 102, 204),
        code: Color::rgb(0, 128, 128),
        widget: Color::rgb(120, 90, 160),
        math: Color::rgb(0x7b, 0x2d, 0x8e),
        caret: Color::BLACK,
        selection: Color::rgb(0x33, 0x99, 0xFF),
        find_hit: Color::rgb(255, 238, 140),
        find_active: Color::rgb(255, 170, 60),
        find_bar: Color::rgb(242, 242, 242),
        composition: Color::rgb(30, 30, 30),
        diagram_node_fill: Color::rgb(0xee, 0xf3, 0xf9),
        diagram_node_border: Color::rgb(0x3f, 0x66, 0x93),
        diagram_node_text: Color::rgb(0x1c, 0x2b, 0x3a),
        diagram_edge: Color::rgb(0x55, 0x63, 0x6f),
        diagram_edge_text: Color::rgb(0x40, 0x4a, 0x54),
    };

    /// The dark palette: light text on near-black.
    pub const DARK: Self = Self {
        background: Color::rgb(30, 30, 30),
        text: Color::rgb(212, 212, 212),
        // Lighter than the old #808080 (4.22:1 on the background).
        marker: Color::rgb(0x9a, 0x9a, 0x9a),
        link: Color::rgb(86, 156, 214),
        code: Color::rgb(78, 201, 176),
        widget: Color::rgb(197, 134, 192),
        math: Color::rgb(0xd9, 0xa6, 0xe0),
        caret: Color::rgb(255, 255, 255),
        selection: Color::rgb(38, 79, 120),
        // Both fills stay dark enough for light text over them: the old
        // #b8860b active match was 2.20:1 under the text.
        find_hit: Color::rgb(0x3f, 0x52, 0x20),
        find_active: Color::rgb(0x7a, 0x4a, 0x00),
        find_bar: Color::rgb(37, 37, 38),
        composition: Color::rgb(212, 212, 212),
        diagram_node_fill: Color::rgb(0x25, 0x31, 0x3d),
        diagram_node_border: Color::rgb(0x8f, 0xb4, 0xd9),
        diagram_node_text: Color::rgb(0xe8, 0xee, 0xf5),
        diagram_edge: Color::rgb(0xa9, 0xbc, 0xcd),
        diagram_edge_text: Color::rgb(0xcd, 0xd9, 0xe5),
    };

    /// The high-contrast palette: white on black with saturated highlights.
    ///
    /// The highlights are dark enough that white text stays readable over
    /// them (the old yellow active match was 1.07:1) and the yellow caret
    /// stays visible on top.
    pub const HIGH_CONTRAST: Self = Self {
        background: Color::BLACK,
        text: Color::WHITE,
        marker: Color::rgb(192, 192, 192),
        link: Color::rgb(0, 255, 255),
        code: Color::rgb(0, 255, 0),
        widget: Color::rgb(255, 0, 255),
        math: Color::rgb(255, 159, 255),
        caret: Color::rgb(255, 255, 0),
        selection: Color::rgb(0x40, 0x40, 0xFF),
        find_hit: Color::rgb(0x80, 0x60, 0x00),
        find_active: Color::rgb(0xB0, 0x00, 0xB0),
        find_bar: Color::BLACK,
        composition: Color::WHITE,
        diagram_node_fill: Color::rgb(0x10, 0x10, 0x10),
        diagram_node_border: Color::rgb(0, 255, 255),
        diagram_node_text: Color::WHITE,
        diagram_edge: Color::rgb(255, 255, 0),
        diagram_edge_text: Color::WHITE,
    };

    /// The color of one role.
    pub fn color(&self, role: Role) -> Color {
        match role {
            Role::Background => self.background,
            Role::Text => self.text,
            Role::Marker => self.marker,
            Role::Link => self.link,
            Role::Code => self.code,
            Role::Widget => self.widget,
            Role::Math => self.math,
            Role::Caret => self.caret,
            Role::Selection => self.selection,
            Role::FindHit => self.find_hit,
            Role::FindActive => self.find_active,
            Role::FindBar => self.find_bar,
            Role::Composition => self.composition,
            Role::DiagramNodeFill => self.diagram_node_fill,
            Role::DiagramNodeBorder => self.diagram_node_border,
            Role::DiagramNodeText => self.diagram_node_text,
            Role::DiagramEdge => self.diagram_edge,
            Role::DiagramEdgeText => self.diagram_edge_text,
        }
    }

    /// The palette of a theme choice, ignoring any host-installed custom one.
    ///
    /// [`ThemeChoice::Custom`] has no palette of its own: there is no theme
    /// editor yet, so it resolves to the defined fallback, [`Palette::DARK`].
    /// A host with a custom palette installs it with
    /// [`App::set_palette`](crate::App::set_palette), and
    /// [`for_choice_with`](Self::for_choice_with) is what the app resolves.
    pub fn for_choice(choice: ThemeChoice) -> Self {
        match choice {
            ThemeChoice::Light => Self::LIGHT,
            ThemeChoice::Dark => Self::DARK,
            ThemeChoice::HighContrast => Self::HIGH_CONTRAST,
            ThemeChoice::Custom => Self::DARK,
        }
    }

    /// The palette of a theme choice with the host's palette, if installed.
    ///
    /// Only [`ThemeChoice::Custom`] can use `custom`; a built-in choice always
    /// resolves to its own palette, so a stale installed palette can never
    /// leak into Light, Dark or High Contrast.
    pub fn for_choice_with(choice: ThemeChoice, custom: Option<Self>) -> Self {
        match choice {
            ThemeChoice::Custom => custom.unwrap_or_else(|| Self::for_choice(choice)),
            _ => Self::for_choice(choice),
        }
    }

    /// The color of one run style.
    pub fn style_color(&self, style: crate::paint::Style) -> Color {
        self.color(style.role())
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::LIGHT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::Style;

    #[test]
    fn every_choice_resolves_to_a_complete_palette() {
        for choice in ThemeChoice::ALL {
            let palette = Palette::for_choice(choice);
            // Every role resolves, and the mapping is total: no role falls
            // through to a default.
            for role in Role::ALL {
                let color = palette.color(role);
                assert_eq!(
                    color,
                    match role {
                        Role::Background => palette.background,
                        Role::Text => palette.text,
                        Role::Marker => palette.marker,
                        Role::Link => palette.link,
                        Role::Code => palette.code,
                        Role::Widget => palette.widget,
                        Role::Math => palette.math,
                        Role::Caret => palette.caret,
                        Role::Selection => palette.selection,
                        Role::FindHit => palette.find_hit,
                        Role::FindActive => palette.find_active,
                        Role::FindBar => palette.find_bar,
                        Role::Composition => palette.composition,
                        Role::DiagramNodeFill => palette.diagram_node_fill,
                        Role::DiagramNodeBorder => palette.diagram_node_border,
                        Role::DiagramNodeText => palette.diagram_node_text,
                        Role::DiagramEdge => palette.diagram_edge,
                        Role::DiagramEdgeText => palette.diagram_edge_text,
                    }
                );
            }
        }
        assert_eq!(Palette::for_choice(ThemeChoice::Light), Palette::LIGHT);
        assert_eq!(Palette::for_choice(ThemeChoice::Dark), Palette::DARK);
        assert_eq!(
            Palette::for_choice(ThemeChoice::HighContrast),
            Palette::HIGH_CONTRAST
        );
        // Custom has no stored colors: the defined fallback is dark.
        assert_eq!(Palette::for_choice(ThemeChoice::Custom), Palette::DARK);
    }

    #[test]
    fn custom_resolves_its_installed_palette_or_the_dark_fallback() {
        let custom = Palette {
            background: Color::rgb(1, 2, 3),
            ..Palette::LIGHT
        };
        assert_eq!(
            Palette::for_choice_with(ThemeChoice::Custom, None),
            Palette::DARK,
            "no installed palette: the documented fallback"
        );
        assert_eq!(
            Palette::for_choice_with(ThemeChoice::Custom, Some(custom)),
            custom
        );
        // Built-in choices ignore an installed custom palette.
        for (choice, expected) in [
            (ThemeChoice::Light, Palette::LIGHT),
            (ThemeChoice::Dark, Palette::DARK),
            (ThemeChoice::HighContrast, Palette::HIGH_CONTRAST),
        ] {
            assert_eq!(
                Palette::for_choice_with(choice, Some(custom)),
                expected,
                "{choice:?}"
            );
        }
    }

    #[test]
    fn built_in_themes_are_distinct() {
        let built_in = [Palette::LIGHT, Palette::DARK, Palette::HIGH_CONTRAST];
        for (index, first) in built_in.iter().enumerate() {
            for second in &built_in[index + 1..] {
                assert_ne!(first.background, second.background);
                assert_ne!(first.text, second.text);
                assert_ne!(first.caret, second.caret);
                assert_ne!(first.selection, second.selection);
                assert_ne!(first.find_hit, second.find_hit);
                assert_ne!(first.find_active, second.find_active);
                assert_ne!(first.find_bar, second.find_bar);
                for role in Role::ALL {
                    assert_ne!(
                        first.color(role),
                        second.color(role),
                        "{role:?} distinguishes the themes"
                    );
                }
            }
        }
    }

    /// Every foreground/background pair the painter actually composes must be
    /// readable: text is drawn over each highlight fill, each text-like role
    /// sits on the background, and the caret is drawn over the fills too.
    #[test]
    fn every_composed_color_pair_is_readable_in_every_built_in_theme() {
        for (theme, palette) in [
            ("light", Palette::LIGHT),
            ("dark", Palette::DARK),
            ("high contrast", Palette::HIGH_CONTRAST),
        ] {
            // Text over every fill it is painted on (the GDI painter fills
            // hits and selections behind the runs, in this order).
            for (name, fill) in [
                ("background", palette.background),
                ("selection", palette.selection),
                ("find hit", palette.find_hit),
                ("active find", palette.find_active),
                ("find bar", palette.find_bar),
            ] {
                let ratio = palette.text.contrast_ratio(fill);
                assert!(
                    ratio >= 4.5,
                    "{theme}: text on {name} is {ratio:.2}:1 (needs 4.5)"
                );
            }
            // Every text-like role on the background.
            for (name, color) in [
                ("marker", palette.marker),
                ("link", palette.link),
                ("code", palette.code),
                ("widget", palette.widget),
                ("math", palette.math),
                ("composition", palette.composition),
            ] {
                let ratio = color.contrast_ratio(palette.background);
                assert!(
                    ratio >= 4.5,
                    "{theme}: {name} on background is {ratio:.2}:1 (needs 4.5)"
                );
            }
            // The caret is a non-text indicator: 3:1 over whatever it may be
            // drawn on.
            for (name, fill) in [
                ("background", palette.background),
                ("selection", palette.selection),
                ("find hit", palette.find_hit),
                ("active find", palette.find_active),
                ("find bar", palette.find_bar),
            ] {
                let ratio = palette.caret.contrast_ratio(fill);
                assert!(
                    ratio >= 3.0,
                    "{theme}: caret on {name} is {ratio:.2}:1 (needs 3)"
                );
            }
            // Mermaid diagrams: labels are text on their box fill and on the
            // background; borders and edges are indicators (3:1).
            let node_ratio = palette
                .diagram_node_text
                .contrast_ratio(palette.diagram_node_fill);
            assert!(
                node_ratio >= 4.5,
                "{theme}: diagram node text on its fill is {node_ratio:.2}:1 (needs 4.5)"
            );
            for (name, color) in [
                ("diagram node text", palette.diagram_node_text),
                ("diagram edge text", palette.diagram_edge_text),
            ] {
                let ratio = color.contrast_ratio(palette.background);
                assert!(
                    ratio >= 4.5,
                    "{theme}: {name} on background is {ratio:.2}:1 (needs 4.5)"
                );
            }
            for (name, color) in [
                ("diagram node border", palette.diagram_node_border),
                ("diagram edge", palette.diagram_edge),
            ] {
                let ratio = color.contrast_ratio(palette.background);
                assert!(
                    ratio >= 3.0,
                    "{theme}: {name} on background is {ratio:.2}:1 (needs 3)"
                );
            }
        }
    }

    #[test]
    fn style_colors_follow_the_marker_link_code_priority() {
        let palette = Palette::DARK;
        let text = |marker, link, code| Style::Text {
            emphasis: false,
            strong: false,
            strikethrough: false,
            code,
            link,
            marker,
        };
        assert_eq!(palette.style_color(text(false, false, false)), palette.text);
        assert_eq!(palette.style_color(text(false, true, false)), palette.link);
        assert_eq!(palette.style_color(text(false, true, true)), palette.code);
        assert_eq!(palette.style_color(text(true, true, true)), palette.marker);
        assert_eq!(palette.style_color(Style::Widget), palette.widget);
        assert_eq!(palette.style_color(Style::Composition), palette.composition);
        assert_eq!(
            palette.style_color(Style::Math { display: false }),
            palette.math
        );
        assert_eq!(
            palette.style_color(Style::Math { display: true }),
            palette.math
        );
        assert_eq!(
            palette.style_color(Style::DiagramLabel { edge: false }),
            palette.diagram_node_text
        );
        assert_eq!(
            palette.style_color(Style::DiagramLabel { edge: true }),
            palette.diagram_edge_text
        );
    }
}
