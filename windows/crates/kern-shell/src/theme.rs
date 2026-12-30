//! Themes: the semantic color roles of the editor and their palettes.
//!
//! [`Role`] is what a piece of the frame means (plain text, a hidden Markdown
//! marker, the caret, a find hit, ...); a [`Palette`] maps every role to a
//! [`Color`]. [`Style::role`](crate::paint::Style::role) is the total mapping
//! from the paint plan's run styles to roles, so a backend never matches on
//! individual style bits to pick a color.
//!
//! The default follows the Windows app appearance. Named presets come
//! from NativeEditorAppearance, and custom themes store their validated
//! fields with the user's settings. An embedding host can still supply
//! its own palette via [`App::set_palette`](crate::App::set_palette).

mod custom;
pub use custom::CustomTheme;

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

macro_rules! themes {
    ($($variant:ident, $raw:literal, $name:literal, $dark:literal, $rows:expr;)+) => {
        /// Appearance choice persisted with the per-user settings.
        #[derive(Debug,Clone,Copy,PartialEq,Eq,Hash,Default,serde::Serialize,serde::Deserialize)]
        #[serde(rename_all="kebab-case")]
        pub enum ThemeChoice {
            /// Follow the operating system's application theme.
            #[default]
            System,
            $(
                #[doc = $name]
                #[serde(alias=$raw)]
                $variant,
            )+
            /// The original Windows paper palette.
            Light,
            /// The original Windows dark palette.
            Dark,
            /// Black, white and saturated accents.
            HighContrast,
            /// Imported JSON, or a palette supplied by the embedding host.
            Custom,
        }

        impl ThemeChoice {
            /// Built-in themes in menu order.
            pub const BUILT_INS: [Self; Self::COUNT-1] = [
                Self::System, $(Self::$variant,)+ Self::Light,Self::Dark,Self::HighContrast,
            ];
            const COUNT:usize = [Self::System, $(Self::$variant,)+ Self::Light,Self::Dark,Self::HighContrast,Self::Custom].len();
            /// All choices, including the optional custom palette.
            pub const ALL:[Self;Self::COUNT] = [Self::System,$(Self::$variant,)+ Self::Light,Self::Dark,Self::HighContrast,Self::Custom];

            /// User-facing name in settings and native menus.
            pub fn label(self) -> &'static str {
                match self {
                    Self::System => "System",
                    $(Self::$variant => $name,)+
                    Self::Light => "Light",
                    Self::Dark => "Dark",
                    Self::HighContrast => "High Contrast",
                    Self::Custom => "Custom",
                }
            }
        }

        impl Palette {
            /// Resolve built-in choices without platform context. The app
            /// supplies the current system and custom colors at runtime.
            pub fn for_choice(choice: ThemeChoice) -> Self {
                match choice {
                    ThemeChoice::System | ThemeChoice::Light => Self::LIGHT,
                    ThemeChoice::Dark | ThemeChoice::Custom => Self::DARK,
                    ThemeChoice::HighContrast => Self::HIGH_CONTRAST,
                    $(ThemeChoice::$variant => Self::preset($dark, &$rows),)+
                }
            }
        }
    }
}
include!("theme/presets.rs");

/// Per-surface colors shared by the Windows brush cache and text renderers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocumentColors {
    /// Fenced-code fill.
    pub code_fill: Color,
    /// Fenced-code border.
    pub code_border: Color,
    /// Inline code background.
    pub inline_fill: Color,
    /// Table header background.
    pub table: Color,
    /// Quote bar and fill.
    pub quote: [Color; 2],
    /// Note, tip, success, warning, caution, important.
    pub callout: [Color; 6],
    /// Keyword, builtin, string, number, comment, variable.
    pub syntax: [Color; 6],
}

fn rgb(value: u32) -> Color {
    let [_, r, g, b] = value.to_be_bytes();
    Color::rgb(r, g, b)
}

/// One color per semantic role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Palette {
    /// Named and imported themes can specify individual surface colors.
    pub document: Option<DocumentColors>,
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
    /// The AppKit editor uses the link accent of the document theme.
    /// A system or custom palette can specify a separate insertion color.
    #[cfg(windows)]
    pub(crate) fn insertion_color(self) -> Color {
        if self.document.is_some() {
            self.link
        } else {
            self.caret
        }
    }

    /// Distinct spelling waves on light and dark backgrounds. Preserve
    /// the user's foreground in high contrast or unusual custom themes.
    pub fn spelling_color(&self) -> Color {
        if *self == Self::HIGH_CONTRAST {
            return self.text;
        }
        let red = if self.background.relative_luminance() > 0.20 {
            Color::rgb(194, 32, 52)
        } else {
            Color::rgb(255, 133, 139)
        };
        if self.background.contrast_ratio(red) >= 3. {
            red
        } else {
            self.text
        }
    }

    /// The light palette uses a warm paper background.
    pub const LIGHT: Self = Self {
        document: None,
        background: Color::rgb(252, 251, 248),
        text: Color::rgb(35, 37, 40),
        marker: Color::rgb(94, 100, 111),
        link: Color::rgb(0, 102, 204),
        code: Color::rgb(170, 47, 61),
        widget: Color::rgb(0, 103, 97),
        math: Color::rgb(0x7b, 0x2d, 0x8e),
        caret: Color::BLACK,
        selection: Color::rgb(183, 219, 255),
        find_hit: Color::rgb(255, 238, 140),
        find_active: Color::rgb(255, 170, 60),
        find_bar: Color::rgb(244, 243, 240),
        composition: Color::rgb(30, 30, 30),
        diagram_node_fill: Color::rgb(0xee, 0xf3, 0xf9),
        diagram_node_border: Color::rgb(0x3f, 0x66, 0x93),
        diagram_node_text: Color::rgb(0x1c, 0x2b, 0x3a),
        diagram_edge: Color::rgb(0x55, 0x63, 0x6f),
        diagram_edge_text: Color::rgb(0x40, 0x4a, 0x54),
    };

    /// The dark palette: light text on near-black.
    pub const DARK: Self = Self {
        document: None,
        background: Color::rgb(30, 30, 30),
        text: Color::rgb(212, 212, 212),
        // Lighter than the old #808080 (4.22:1 on the background).
        marker: Color::rgb(0x9a, 0x9a, 0x9a),
        link: Color::rgb(86, 156, 214),
        code: Color::rgb(255, 157, 147),
        widget: Color::rgb(106, 208, 188),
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
        document: None,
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

    fn preset(dark: bool, colors: &[[u32; 6]; 4]) -> Self {
        let [background, side, text, marker, link, code] = colors[0].map(rgb);
        let [code_fill, code_border, inline_fill, table, bar, fill] = colors[1].map(rgb);
        let syntax = colors[3].map(rgb);
        let callout = colors[2].map(rgb);
        let base = if dark { Self::DARK } else { Self::LIGHT };
        Self {
            background,
            text,
            marker,
            link,
            code,
            widget: syntax[1],
            math: syntax[3],
            caret: text,
            composition: text,
            find_bar: side,
            selection: background.mix(link, if dark { 76 } else { 43 }),
            diagram_node_fill: code_fill,
            diagram_node_border: link,
            diagram_node_text: text,
            diagram_edge: marker,
            diagram_edge_text: text,
            document: Some(DocumentColors {
                code_fill,
                code_border,
                inline_fill,
                table,
                quote: [bar, fill],
                callout,
                syntax,
            }),
            ..base
        }
    }

    pub(crate) fn surfaces(self) -> DocumentColors {
        self.document.unwrap_or_else(|| DocumentColors {
            code_fill: self.background.mix(self.text, 12),
            code_border: self.background.mix(self.text, 28),
            inline_fill: self.background.mix(self.text, 15),
            table: self.background.mix(self.text, 13),
            quote: [self.marker, self.background.mix(self.text, 12)],
            callout: [
                self.link,
                self.widget,
                self.widget,
                if self == Self::HIGH_CONTRAST {
                    self.caret
                } else if self.background.relative_luminance() < 0.4 {
                    Color::rgb(255, 198, 96)
                } else {
                    Color::rgb(148, 83, 0)
                },
                self.code,
                self.math,
            ],
            syntax: [
                self.link,
                self.widget,
                self.code,
                self.math,
                self.marker,
                self.math,
            ],
        })
    }

    pub(crate) fn resolve(config: &crate::Config, system: Self, host: Option<Self>) -> Self {
        match config.theme {
            ThemeChoice::System => system,
            ThemeChoice::Custom => host
                .or_else(|| {
                    config
                        .custom_theme
                        .as_deref()
                        .map(|theme| theme.palette(system))
                })
                .unwrap_or(Self::DARK),
            choice => Self::for_choice(choice),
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

    /// A standalone equation uses the panel foreground, while inline
    /// math keeps the document's formula color.
    pub fn run_color(&self, style: crate::paint::Style, shape: kern_layout::ShapeStyle) -> Color {
        if shape.math_panel {
            self.text
        } else {
            self.style_color(style)
        }
    }

    /// The color of one run style.
    pub fn style_color(&self, style: crate::paint::Style) -> Color {
        if let (Some(paints), crate::paint::Style::Syntax(role)) = (&self.document, style) {
            return match role {
                Role::Link => paints.syntax[0],
                Role::Widget => paints.syntax[1],
                Role::Code => paints.syntax[2],
                Role::Math => paints.syntax[3],
                Role::Marker => paints.syntax[4],
                _ => paints.syntax[5],
            };
        }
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
        // No imported or host palette in this call. The fallback is dark.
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
        let shape = kern_layout::ShapeStyle::from_set(
            kern_core::StyleSet::MATH | kern_core::StyleSet::MATH_PANEL,
        );
        assert_eq!(
            palette.run_color(Style::Math { display: true }, shape),
            palette.text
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
