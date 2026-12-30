//! Documentation consistency: the tracked user docs describe the real
//! binary, and they do not promise what the app does not do.
//!
//! The checks derive from the code, not from copies of the keymap:
//!
//! - every chord written in the docs parses and is handled (or is a known
//!   system shortcut, mouse gesture or modal-context chord),
//! - every binding reachable with Ctrl has at least one documented chord,
//! - every palette command's advertised shortcut is documented,
//! - the rows of the shortcut tables describe the action they run,
//! - the packaged docs only link to files the package stages,
//! - `USAGE.md` does not claim a startup file dialog, and `BRING-UP.md` does
//!   not deny a shipped capability.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use kern_shell::{shell_shortcut, Action, ShellAction, COMMANDS};
use kern_view::{keymap, Key, KeyEvent, Modifiers};

/// Commands whose `USAGE.md` row is pending.
///
/// Empty: `New` shipped in KU-win-038 and its row is now documented. The docs
/// assertions below skip these entries and fail once an entry becomes
/// documented, so the list cannot outlive the gap it records.
const DOCS_PENDING: &[Action] = &[];

/// Whether a `ctrl_bindings` key (`shell <Action>`) belongs to a pending action.
fn is_pending_binding(action: &str) -> bool {
    DOCS_PENDING
        .iter()
        .any(|pending| action == format!("shell {pending:?}"))
}

fn windows_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(relative: &str) -> String {
    let path = windows_dir().join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

/// Chords handled by a modal context instead of the global keymap.
///
/// `Alt` is reserved globally (menus), `Escape` is handled by the find bar,
/// the pickers and the settings sheet themselves, and `Shift+Enter` walks
/// find matches backwards.
const CONTEXTUAL_CHORDS: &[&str] = &["Esc", "Escape", "Alt+R", "Alt+A", "Shift+Enter"];

/// Mouse gestures written as chords: not key bindings.
const MOUSE_GESTURES: &[&str] = &["Ctrl+click", "Shift+click"];

/// The key event for a chord like `Ctrl+Shift+P`, `Alt+R` or `PageUp`.
///
/// `None` when the text is not a chord (prose, a file name, a mouse gesture
/// with an unknown word, ...).
fn split_chord(chord: &str) -> Option<(Modifiers, &str)> {
    let mut parts: Vec<&str> = chord.split('+').collect();
    let key = parts.pop()?;
    let mut modifiers = Modifiers::NONE;
    for part in parts {
        match part {
            "Ctrl" => modifiers.ctrl = true,
            "Shift" => modifiers.shift = true,
            "Alt" => modifiers.alt = true,
            _ => return None,
        }
    }
    Some((modifiers, key))
}

fn key_event(chord: &str) -> Option<KeyEvent> {
    let (modifiers, key) = split_chord(chord)?;
    let key = match key {
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Enter" => Key::Enter,
        "Tab" => Key::Tab,
        "Escape" | "Esc" => Key::Escape,
        "," => Key::Char(','),
        single if single.chars().count() == 1 => {
            Key::Char(single.chars().next()?.to_ascii_lowercase())
        }
        _ => return None,
    };
    Some(KeyEvent::new(key).with(modifiers))
}

/// The canonical chord text for a key event, e.g. `Ctrl+Shift+P`.
fn chord_text(event: KeyEvent) -> String {
    let mut chord = String::new();
    if event.modifiers.ctrl {
        chord.push_str("Ctrl+");
    }
    if event.modifiers.alt {
        chord.push_str("Alt+");
    }
    if event.modifiers.shift {
        chord.push_str("Shift+");
    }
    match event.key {
        Key::Char(ch) => chord.push(ch.to_ascii_uppercase()),
        Key::Left => chord.push_str("Left"),
        Key::Right => chord.push_str("Right"),
        Key::Up => chord.push_str("Up"),
        Key::Down => chord.push_str("Down"),
        Key::Home => chord.push_str("Home"),
        Key::End => chord.push_str("End"),
        Key::PageUp => chord.push_str("PageUp"),
        Key::PageDown => chord.push_str("PageDown"),
        Key::Backspace => chord.push_str("Backspace"),
        Key::Delete => chord.push_str("Delete"),
        Key::Enter => chord.push_str("Enter"),
        Key::Tab => chord.push_str("Tab"),
        Key::Escape => chord.push_str("Escape"),
    }
    chord
}

/// Every backticked span in `markdown`, in order.
fn backticked(markdown: &str) -> Vec<&str> {
    markdown.split('`').skip(1).step_by(2).collect()
}

/// Whether a backticked span reads as a chord rather than prose: it starts
/// with a modifier, or is exactly a key name.
fn looks_like_chord(span: &str) -> bool {
    span.starts_with("Ctrl+")
        || span.starts_with("Alt+")
        || span.starts_with("Shift+")
        || matches!(
            span,
            "Left"
                | "Right"
                | "Up"
                | "Down"
                | "Home"
                | "End"
                | "PageUp"
                | "PageDown"
                | "Backspace"
                | "Delete"
                | "Enter"
                | "Tab"
                | "Esc"
                | "Escape"
        )
}

/// Every chord the docs write, as canonical text.
fn documented_chords(markdown: &str) -> BTreeSet<String> {
    backticked(markdown)
        .into_iter()
        .filter(|span| key_event(span).is_some())
        .map(str::to_string)
        .collect()
}

/// Assert every chord-looking span in `markdown` is a real binding.
///
/// A misspelled or invented chord must fail, not be skipped: only the named
/// Windows system shortcuts, mouse gestures and modal chords are exempt from the global
/// keymap lookup.
fn check_chords(markdown: &str, name: &str) {
    for span in backticked(markdown) {
        // Windows delivers Alt+F4 via DefWindowProc and WM_SYSCOMMAND.
        // The native Test-Tabs gate verifies that it closes just one frame.
        // DefWindowProc also generates WM_CONTEXTMENU for Shift+F10.
        // The private Win32 spelling test checks the keyboard message.
        if matches!(span, "Alt+F4" | "Shift+F10") {
            continue;
        }
        let (mods, key) = split_chord(span).unwrap_or((Modifiers::NONE, span));
        if let Some(number) = key.strip_prefix('F').and_then(|v| v.parse::<u8>().ok()) {
            assert!(
                kern_shell::desktop::function_shortcut(number, mods).is_some(),
                "{name}: unbound {span}"
            );
            continue;
        }
        if !looks_like_chord(span) || MOUSE_GESTURES.contains(&span) {
            continue;
        }
        let event = key_event(span)
            .unwrap_or_else(|| panic!("{name}: {span:?} looks like a chord but does not parse"));
        assert!(
            shell_shortcut(event).is_some()
                || kern_shell::desktop::shortcut(event).is_some()
                || keymap(event).is_some()
                || CONTEXTUAL_CHORDS.contains(&span),
            "{name}: {span} is documented but nothing handles it"
        );
    }
}

#[test]
fn usage_documents_only_real_shortcuts() {
    check_chords(&read("USAGE.md"), "USAGE.md");
}

#[test]
fn readme_documents_only_real_shortcuts() {
    // The other shipped doc must not invent a shortcut either.
    check_chords(&read("README.windows.md"), "README.windows.md");
}

#[test]
fn usage_documents_every_primary_shortcut() {
    let chords = documented_chords(&read("USAGE.md"));
    // The primary file, edit, navigation and clipboard chords. Each one is
    // also checked against the real binding by the test above.
    const PRIMARY: &[&str] = &[
        "Ctrl+N",
        "Ctrl+O",
        "Ctrl+S",
        "Ctrl+Shift+S",
        "Ctrl+F",
        "Ctrl+H",
        "Ctrl+P",
        "Ctrl+Shift+P",
        "Ctrl+Shift+O",
        "Ctrl+,",
        "Ctrl+Z",
        "Ctrl+Y",
        "Ctrl+C",
        "Ctrl+X",
        "Ctrl+V",
    ];
    for chord in PRIMARY {
        assert!(chords.contains(*chord), "USAGE.md must document {chord}");
    }
}

/// Every key event reachable with Ctrl or Ctrl+Shift over the keys the shell
/// or the view binds.
fn ctrl_events() -> Vec<KeyEvent> {
    let mut keys = vec![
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
    keys.extend(('a'..='z').map(Key::Char));
    keys.extend([',', '=', '-', '0'].map(Key::Char));
    let mut events = Vec::new();
    for key in keys {
        for modifiers in [Modifiers::CTRL, Modifiers::CTRL_SHIFT] {
            events.push(KeyEvent::new(key).with(modifiers));
        }
    }
    events
}

/// Every distinct Ctrl binding, with all the chords that reach it.
fn ctrl_bindings() -> BTreeMap<String, BTreeSet<String>> {
    let mut bindings: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for event in ctrl_events() {
        let action = if let Some(action) = shell_shortcut(event) {
            format!("shell {action:?}")
        } else if let Some(command) = keymap(event) {
            format!("view {command:?}")
        } else {
            continue;
        };
        bindings
            .entry(action)
            .or_default()
            .insert(chord_text(event));
    }
    bindings
}

#[test]
fn every_ctrl_binding_has_a_documented_chord() {
    let chords = documented_chords(&read("USAGE.md"));
    let bindings = ctrl_bindings();
    assert!(!bindings.is_empty(), "no Ctrl binding found");
    for (action, bound) in &bindings {
        if is_pending_binding(action) {
            continue;
        }
        assert!(
            bound.iter().any(|chord| chords.contains(chord)),
            "{action} is reachable with {bound:?} but none is documented in USAGE.md"
        );
    }
    // A pending entry must still be a real binding: once the docs gain its row
    // and the entry is removed, the assertion above applies again.
    for pending in DOCS_PENDING {
        let key = format!("shell {pending:?}");
        assert!(
            bindings.contains_key(&key),
            "{key} is no longer bound; remove it from DOCS_PENDING"
        );
    }
    // A new shell action cannot ship undocumented: the map above is built from
    // the real key function, so this is the count of currently bound actions.
    assert!(
        bindings.keys().any(|action| action == "shell Open"),
        "{:?}",
        bindings.keys().collect::<Vec<_>>()
    );
}

#[test]
fn usage_covers_every_command_the_palette_lists() {
    let usage = read("USAGE.md");
    for command in COMMANDS {
        if let Some(detail) = command.detail {
            if DOCS_PENDING.contains(&command.action) {
                // Pending: once the docs gain the row, the entry must go.
                assert!(
                    !usage.contains(detail),
                    "{} is documented now; remove it from DOCS_PENDING",
                    command.label
                );
                continue;
            }
            assert!(
                usage.contains(detail),
                "{} advertises {detail}, which USAGE.md does not document",
                command.label
            );
        }
    }
}

/// Every `(chord, row text)` pair in a markdown table whose first cell has
/// backticked chords.
fn table_chords(markdown: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for line in markdown.lines() {
        let line = line.trim();
        if !line.starts_with('|') {
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').collect();
        let Some(first) = cells.first() else { continue };
        let row = cells[1..].join("|");
        for chord in backticked(first) {
            rows.push((chord.to_string(), row.clone()));
        }
    }
    rows
}

/// The word a USAGE row for `action` must contain. Exhaustive: a new shell
/// action is a compile error until it has a doc keyword.
fn action_keyword(action: ShellAction) -> &'static str {
    match action {
        ShellAction::New => "new",
        ShellAction::Open => "open",
        ShellAction::Save => "save",
        ShellAction::SaveAs => "save as",
        ShellAction::Reload => "reload",
        ShellAction::ToggleAutosave => "autosave",
        ShellAction::Copy => "copy",
        ShellAction::CopyMarkdown => "markdown",
        ShellAction::Cut => "cut",
        ShellAction::Paste => "paste",
        ShellAction::PastePlain => "plain text",
        ShellAction::Find => "find",
        ShellAction::Replace => "replace",
        ShellAction::ZoomIn => "zoom",
        ShellAction::ZoomOut => "zoom",
        ShellAction::ResetZoom => "reset",
        ShellAction::ChooseFont => "font",
        ShellAction::EditLink => "link",
        ShellAction::InsertImage => "image",
        ShellAction::Settings => "settings",
        ShellAction::QuickOpen => "quick open",
        ShellAction::Outline => "outline",
        ShellAction::ToggleSource => "source",
        ShellAction::ToggleReveal => "reveal",
        ShellAction::ToggleSidebar => "sidebar",
        ShellAction::Commands => "command palette",
    }
}

/// Every shell action, written out literally.
///
/// The row test compares against this list instead of only against sets derived
/// from `shell_shortcut`: a binding removed from the code shrinks both derived
/// sets together and would still pass. A new action is added here with its
/// `USAGE.md` row.
const SHELL_ACTIONS: &[&str] = &[
    "New",
    "Open",
    "Save",
    "SaveAs",
    "Reload",
    "ToggleAutosave",
    "Copy",
    "CopyMarkdown",
    "Cut",
    "Paste",
    "PastePlain",
    "Find",
    "Replace",
    "ZoomIn",
    "ZoomOut",
    "ResetZoom",
    "ChooseFont",
    "EditLink",
    "InsertImage",
    "Settings",
    "QuickOpen",
    "Outline",
    "ToggleSource",
    "ToggleReveal",
    "ToggleSidebar",
    "Commands",
];

#[test]
fn shortcut_rows_describe_the_action_they_run() {
    let mut checked = BTreeSet::new();
    for (chord, row) in table_chords(&read("USAGE.md")) {
        let Some(event) = key_event(&chord) else {
            continue;
        };
        let Some(action) = shell_shortcut(event) else {
            continue;
        };
        let row = row.to_lowercase();
        let keyword = action_keyword(action);
        assert!(
            row.contains(keyword),
            "the {chord} row does not describe {action:?} (expected {keyword:?}): {row}"
        );
        checked.insert(format!("{action:?}"));
    }
    // Every shell action except the pending ones is in a table row: a chord
    // dropped from the docs leaves this set short instead of silently
    // vacuous.
    let bound: BTreeSet<String> = ctrl_bindings()
        .into_keys()
        .filter(|action| !is_pending_binding(action))
        .filter_map(|action| action.strip_prefix("shell ").map(str::to_string))
        .collect();
    // The literal list is the independent side: without it, a binding lost
    // from `shell_shortcut` would shrink `checked` and `bound` together.
    let expected: BTreeSet<String> = SHELL_ACTIONS
        .iter()
        .filter(|action| !is_pending_binding(&format!("shell {action}")))
        .map(|action| action.to_string())
        .collect();
    assert_eq!(checked, expected, "USAGE rows: {checked:?}");
    assert_eq!(bound, expected, "bound actions: {bound:?}");
}

#[test]
fn usage_does_not_claim_a_startup_file_dialog() {
    let usage = read("USAGE.md");
    let lower = usage.to_lowercase();
    for claim in [
        "asks for a file to open",
        "prompts you for a document",
        "startup dialog",
        "opens a file dialog at start",
    ] {
        assert!(!lower.contains(claim), "USAGE.md still claims {claim:?}");
    }
    let running = usage.split("## Running").nth(1).expect("a Running section");
    let running = running
        .split("## ")
        .next()
        .unwrap_or(running)
        .to_lowercase();
    // The statement may wrap across lines: compare on collapsed whitespace.
    let running = running.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(running.contains("untitled"), "{running}");
    assert!(running.contains("does not ask"), "{running}");
}

/// Capabilities that shipped, with the stale text that would deny them.
const SHIPPED_CAPABILITIES: &[(&str, &[&str])] = &[
    (
        "new document (KU-win-038)",
        &["no \"new document\" command"],
    ),
    (
        "overlay mouse interaction (KU-win-036)",
        &[
            "overlay lists do not take mouse clicks",
            "rows are keyboard-only",
        ],
    ),
    ("panic reporting", &["panics are not recorded"]),
    (
        "find controls",
        &["find fields are keyboard-only", "find fields do not"],
    ),
    (
        "rendered widgets",
        &["images, math and mermaid are not rendered"],
    ),
    ("menus and drop", &["no menu bar", "no drag-and-drop open"]),
    (
        "accessibility",
        &[
            "there is no accessibility tree",
            "no accessibility tree (uia)",
        ],
    ),
    (
        "installer",
        &[
            "no compiled installer",
            "no installer",
            "there is no installer",
        ],
    ),
    (
        "native host",
        &["has not yet been validated on a real windows machine"],
    ),
];

#[test]
fn docs_do_not_contradict_shipped_capabilities() {
    // Both shipped docs, not only BRING-UP: USAGE's limitation list carried
    // the same stale "no new document command" sentence as BRING-UP's.
    for doc in [
        "BRING-UP.md",
        "USAGE.md",
        "LIMITATIONS.md",
        "README.windows.md",
        "packaging/README.md",
    ] {
        let text = read(doc)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        for (capability, forbidden) in SHIPPED_CAPABILITIES {
            for stale in *forbidden {
                assert!(
                    !text.contains(&stale.to_lowercase()),
                    "{doc} still says {stale:?}, contradicting the shipped {capability}"
                );
            }
        }
    }
    let bring_up = read("BRING-UP.md").to_lowercase();
    // The limitations that are real stay named: cleaning the list must not
    // turn into deleting it.
    assert!(bring_up.contains("native find and replace fields"));
    assert!(bring_up.contains("%localappdata%\\kern\\panic.log"));
    // The packaging checklist ships the Windows README, not the macOS one.
    assert!(bring_up.contains("readme.windows.md"));
}

/// The file names the packaging script stages, from its `Copy-Item` targets.
fn staged_names(script: &str) -> BTreeSet<String> {
    script
        .lines()
        .filter_map(|line| line.split("Join-Path $stageFull '").nth(1))
        .filter_map(|rest| rest.split('\'').next())
        .map(str::to_string)
        .collect()
}

/// The relative link targets of a Markdown document.
fn link_targets(markdown: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut rest = markdown;
    while let Some(open) = rest.find("](") {
        let after = &rest[open + 2..];
        let Some(close) = after.find(')') else {
            break;
        };
        targets.push(after[..close].trim().to_string());
        rest = &after[close + 1..];
    }
    targets
}

#[test]
fn packaged_docs_link_only_to_packaged_files() {
    let staged = staged_names(&read("scripts/package-windows.ps1"));
    for required in ["README.windows.md", "USAGE.md", "LIMITATIONS.md", "LICENSE"] {
        assert!(
            staged.contains(required),
            "{required} not staged: {staged:?}"
        );
    }
    for doc in ["README.windows.md", "USAGE.md", "LIMITATIONS.md"] {
        for target in link_targets(&read(doc)) {
            if target.starts_with("http://")
                || target.starts_with("https://")
                || target.starts_with('#')
            {
                continue;
            }
            let file = target.split('#').next().unwrap_or(&target);
            assert!(
                staged.contains(file),
                "{doc} links {target}, which the package does not stage: {staged:?}"
            );
        }
    }
}
