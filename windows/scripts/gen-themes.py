#!/usr/bin/env python3
"""Translate NativeEditorAppearance's named presets into a static Rust table.

Run python3 scripts/gen-themes.py --check from windows/ to check for drift.
Only dynamic system colors have Windows defaults. Resolve translucent fills
against their actual surfaces once so paint never parses or blends a theme.
"""
import argparse
from pathlib import Path
import re

WINDOWS = Path(__file__).resolve().parents[1]
SOURCE = WINDOWS.parent / "KernApp/Sources/Editor/NativeEditorAppearance.swift"
OUTPUT = WINDOWS / "crates/kern-shell/src/theme/presets.rs"


def rgb(value):
    return tuple(int(value[i:i+2], 16) for i in (0, 2, 4))


def blend(base, color, fraction):
    return tuple(round(a * (1-fraction) + b * fraction) for a, b in zip(base, color))


def preset(body):
    fields = dict(re.findall(r'(\w+): "([0-9a-fA-F]{6})"', body))
    imported = body.startswith("importedTheme")
    dark = "dark: true" in body or ".darkAqua" in body
    # The system label, secondary label, control surface and other semantic
    # fallbacks are the native Windows light/dark palette roles.
    label, secondary, bg, side, teal, red, purple, orange, green, yellow = map(
        rgb, ("d4d4d4", "9a9a9a", "1e1e1e", "252526", "6ad0bc", "ff9d93",
              "d9a6e0", "ffba7c", "61d68a", "ffc660") if dark else
             ("232528", "5e646f", "ffffff", "f4f3f0", "006761", "aa2f3d",
              "7b2d8e", "a15111", "248a4b", "945300"))
    if imported:
        colors = {key: rgb(value) for key, value in fields.items()}
        bg, fg, code, inline = (colors[k] for k in (
            "background", "foreground", "codeBackground", "inlineCodeBackground"))
        link, quote, muted, high, heading = (colors[k] for k in (
            "link", "quote", "secondary", "highlight", "heading"))
        side = code if dark else blend(bg, code, .45)
        stroke = blend(bg, colors.get("marker", muted), .65 if dark else .55)
        header = blend(code, fg, .18 if dark else .08)
        fill = blend(bg, quote, .13 if dark else .10)
        inline_text = colors["code"]
        syntax = [heading, link, inline_text, high, quote,
                  blend(code, high, .92) if dark else heading]
        accents = [link, link, green, yellow, red, heading]
    else:
        raw = dict(re.findall(r"^ +(\w+): ([^\n]*?)\,?$", body, re.M))
        def get(key, default=None):
            if key not in raw:
                if default is None:
                    raise ValueError(f"Missing {key} in {body[:60]}")
                return default
            expr = raw[key]
            if expr == ".labelColor":
                return label
            hex_value = re.fullmatch(r'hex(A?)\("(\w{6})"(?:, ([0-9.]+))?\)', expr)
            if hex_value:
                return blend(bg, rgb(hex_value[2]), float(hex_value[3] or 1))
            if expr.startswith("NSColor("):
                *channels, alpha = map(float, re.findall(r"\d+\.\d+", expr))
                if len(channels) == 1:
                    channels *= 3
                assert len(channels) == 3
                return blend(bg, tuple(c * 255 for c in channels), alpha)
            opacity = {"defaultDarkBg": .12, "defaultDarkStroke": .18,
                       "defaultDarkInline": .16, "defaultLightBg": .08,
                       "defaultLightStroke": .10, "defaultLightInline": .08}
            if expr in opacity:
                return blend(bg, rgb("ffffff" if dark else "000000"), opacity[expr])
            raise ValueError(f"Unrecognized {key} color {expr}")
        bg = get("editorBackground", bg)
        side, fg = get("sidebarBackground", side), get("textColor")
        muted, link = get("secondaryTextColor", secondary), get("linkColor")
        code, stroke = get("codeBlockBackground"), get("codeBlockStroke")
        inline, inline_text = get("inlineCodeBackground"), get("inlineCodeText", fg)
        header = get("tableHeaderBackground", code)
        quote, fill = get("quoteBar", stroke), get("quoteFill", blend(bg, code, .18))
        syntax = [get(k, default) for k, default in zip(
            ("keyword", "builtin", "string", "number", "comment", "variable"),
            (link, teal, red, purple, muted, orange))]
        accents = [get(k+"Accent", default) for k, default in zip(
            ("note", "tip", "success", "warning", "caution", "important"),
            (link, syntax[1], green, yellow, red, syntax[0]))]
    return dark, [[bg, side, fg, muted, link, inline_text],
                  [code, stroke, inline, header, quote, fill], accents, syntax]


def generate():
    source = SOURCE.read_text(encoding="utf-8")
    modes = re.findall(r'^ +case (\w+)$', source.split("enum NativeEditorFontDesign")[0], re.M)
    data = source.split("private static let presetThemes:", 1)[1].split("static var builtInThemeChoices", 1)[0]
    bodies = dict(re.findall(r"^ {12}\.(\w+): ((?:ThemePreset|importedTheme)\(.*?\n {12}\)),?", data, re.M | re.S))
    choices = re.findall(r'\("([^"]+)", NativeEditorThemeMode\.(\w+)\.rawValue\)', source)
    assert set(modes) == set(bodies) | {"system", "custom"}
    assert len(choices) == len(modes) and set(modes) == {m for _, m in choices}
    lines = [
        "// Generated by windows/scripts/gen-themes.py from NativeEditorAppearance.swift.",
        "// Each row contains editor, sidebar, text, muted, link and inline code colors,",
        "// then code fill/stroke, inline fill, table header, quote bar and quote fill,",
        "// then six callout accents and six syntax colors in Mac declaration order.",
        "themes! {",
    ]
    for title, mode in choices:
        if mode not in bodies:
            continue
        dark, rows = preset(bodies[mode])
        variant = mode[0].upper()+mode[1:]
        lines.append(f'    {variant}, "{mode}", "{title}", {str(dark).lower()}, [')
        for group in rows:
            cells = ", ".join("0x" + bytes(c).hex() for c in group)
            lines.append("        [" + cells + "],")
        lines.append("    ];")
    lines.append("}")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    result = generate()
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != result:
            raise SystemExit("Preset colors changed. Run python3 scripts/gen-themes.py")
    else:
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        OUTPUT.write_bytes(result.encode("utf-8"))
