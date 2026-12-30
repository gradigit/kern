//! The command registry behind the command palette.
//!
//! Pure data plus one action enum: no [`App`](crate::App), no metrics, no
//! effects. [`COMMANDS`] is the one table of what the palette can run,
//! [`available`] filters it by a [`CommandContext`], and [`command_for`] is the
//! reverse lookup (action -> command) the tests (and a future menu) use.
//!
//! The palette is a page of the one list overlay: [`rows`] turns the available
//! commands into [`ListItem`]s whose id is [`Action::id`], so the overlay's
//! filter matches the label and the shortcut detail with the same policy as
//! quick open and the outline, and an accepted row maps back to exactly one
//! action.
//!
//! # Availability
//!
//! A [`Command::when`] predicate sees only a [`CommandContext`] - the app
//! state that changes what a command means - never the whole app:
//!
//! - `has_document`: the editor has a document to act on. Every Kern app has
//!   one (an untitled empty buffer is a document), so this is `false` only for
//!   an embedder that builds the registry without an editor.
//! - `has_path`: the document has a file path. `Save` on a clean *untitled*
//!   document is not a no-op - it asks for one - so it stays available.
//! - `is_dirty`: the document differs from its save point. With a path there
//!   is nothing to save when it is clean.
//! - `picker_open`: a list overlay is open. `Close picker` only exists then;
//!   the palette is itself a picker, so it lists it.
//! - `has_recents`: the settings remember at least one recent file - the
//!   thing `Clear recent files` would forget.
//! - `read_only_config`: the settings file came from a newer Kern and is never
//!   written over, so `Clear recent files` could not persist.

use crate::overlay::ListItem;

/// One thing a command does.
///
/// This is the palette's vocabulary, not the key table's
/// ([`ShellAction`](crate::ShellAction)): it has actions no single key produces
/// (`OpenRecent`, `ClearRecents`, `ClosePicker`, `Quit`) and it is what a future menu bar
/// would dispatch too. The app maps each variant to the same entry point its
/// shortcut uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Insert or edit link.
    EditLink,
    /// Insert image.
    InsertImage,
    /// Zoom in.
    ZoomIn,
    /// Zoom out.
    ZoomOut,
    /// Reset zoom.
    ResetZoom,
    /// Choose font.
    ChooseFont,
    /// Start a new untitled document (prompting when dirty).
    New,
    /// Ask the host for a file to open.
    OpenFile,
    /// Save the document (or ask for a path first).
    Save,
    /// Ask the host for a path and save there.
    SaveAs,
    /// Export a separately formatted Markdown copy.
    ExportMarkdown,
    /// Open the find bar.
    Find,
    /// Find next.
    FindNext,
    /// Find previous.
    FindPrevious,
    /// Find next selected.
    FindNextSelection,
    /// Find previous selected.
    FindPreviousSelection,
    /// Open the find bar's replacement row.
    Replace,
    /// Open the file chooser in the current folder.
    QuickOpen,
    /// Choose a file from the recent documents list.
    OpenRecent,
    /// Open the outline.
    Outline,
    /// Toggle Markdown source view for this window.
    ToggleSource,
    /// Show or hide Markdown syntax at the caret.
    ToggleReveal,
    /// Show or hide the heading sidebar.
    ToggleSidebar,
    /// Reopen the current file with confirmation for unsaved edits.
    Reload,
    /// Enable or disable automatic saves to existing documents.
    ToggleAutosave,
    /// Open the settings sheet.
    Settings,
    /// Forget every recent file.
    ClearRecents,
    /// Close the open list overlay.
    ClosePicker,
    /// Close the window (prompting when the document is dirty).
    Quit,
}

impl Action {
    /// Every action, in [`COMMANDS`] order.
    ///
    /// A new variant is a compile error in [`id`](Self::id) and in the app's
    /// dispatch; its membership here, and the order against `COMMANDS`, are
    /// kept honest by the registry test rather than by the compiler.
    pub const ALL: [Action; 29] = [
        Action::New,
        Action::OpenFile,
        Action::Save,
        Action::SaveAs,
        Action::ExportMarkdown,
        Action::Find,
        Action::FindNext,
        Action::FindPrevious,
        Action::FindNextSelection,
        Action::FindPreviousSelection,
        Action::Replace,
        Action::QuickOpen,
        Action::OpenRecent,
        Action::Outline,
        Action::ToggleSource,
        Action::ToggleSidebar,
        Action::ToggleReveal,
        Action::Reload,
        Action::ToggleAutosave,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ResetZoom,
        Action::ChooseFont,
        Action::EditLink,
        Action::InsertImage,
        Action::Settings,
        Action::ClearRecents,
        Action::ClosePicker,
        Action::Quit,
    ];

    /// Stable identity: the palette row id and the reverse-table key.
    ///
    /// Dotted and grouped by area (`file.save`) so it reads as a command id in
    /// logs and tests. The match is exhaustive: a new variant cannot ship
    /// without an id, and the registry test pins that ids are unique.
    pub fn id(self) -> &'static str {
        match self {
            Action::New => "file.new",
            Action::OpenFile => "file.open",
            Action::Save => "file.save",
            Action::SaveAs => "file.save-as",
            Action::ExportMarkdown => "file.export-markdown",
            Action::Find => "edit.find",
            Action::FindNext => "edit.find-next",
            Action::FindPrevious => "edit.find-previous",
            Action::FindNextSelection => "edit.find-next-selected",
            Action::FindPreviousSelection => "edit.find-previous-selected",
            Action::Replace => "edit.replace",
            Action::QuickOpen => "app.quick-open",
            Action::OpenRecent => "file.open-recent",
            Action::Outline => "app.outline",
            Action::ToggleSource => "view.source",
            Action::ToggleReveal => "view.reveal",
            Action::ToggleSidebar => "view.sidebar",
            Action::Reload => "file.reload",
            Action::ToggleAutosave => "file.autosave",
            Action::ZoomIn => "view.zoom-in",
            Action::ZoomOut => "view.zoom-out",
            Action::ResetZoom => "view.zoom-reset",
            Action::ChooseFont => "view.font",
            Action::EditLink => "format.link",
            Action::InsertImage => "format.image",
            Action::Settings => "app.settings",
            Action::ClearRecents => "app.clear-recents",
            Action::ClosePicker => "app.close-picker",
            Action::Quit => "app.quit",
        }
    }

    /// The action whose id is `id`, if any.
    pub fn from_id(id: &str) -> Option<Action> {
        Self::ALL.iter().copied().find(|action| action.id() == id)
    }
}

/// The app state a [`Command::when`] predicate may look at.
///
/// Cheap to compute (four flags) and independent of the app, so the registry is
/// testable as data. The fields are documented on the module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CommandContext {
    /// The editor has a document to act on.
    pub has_document: bool,
    /// The document has a file path.
    pub has_path: bool,
    /// The document differs from its save point.
    pub is_dirty: bool,
    /// A list overlay is open.
    pub picker_open: bool,
    /// The settings remember at least one recent file.
    pub has_recents: bool,
    /// The settings file is read-only (written by a newer Kern).
    pub read_only_config: bool,
}

/// One command the palette can list and run.
#[derive(Debug, Clone, Copy)]
pub struct Command {
    /// What running it does.
    pub action: Action,
    /// The row's primary text: what the filter matches first.
    pub label: &'static str,
    /// Secondary text shown right-aligned (the shortcut chord), matched after
    /// the label. `None` for commands with no shortcut.
    pub detail: Option<&'static str>,
    /// Whether the command is listed in a context.
    pub when: fn(&CommandContext) -> bool,
}

/// Every command, in display order (input order is the empty-query order).
///
/// The order groups by area: file, edit, navigation, view, then the
/// window-level commands. It is the one table - adding a command is adding a
/// row here plus its [`Action`] variant and dispatch arm.
pub const COMMANDS: &[Command] = &[
    Command {
        action: Action::New,
        label: "New",
        detail: Some("Ctrl+N"),
        // Always meaningful: a clean document is reset at once, a dirty one
        // gets the save/discard/cancel prompt.
        when: |_| true,
    },
    Command {
        action: Action::OpenFile,
        label: "Open file",
        detail: Some("Ctrl+O"),
        when: |_| true,
    },
    Command {
        action: Action::Save,
        label: "Save",
        detail: Some("Ctrl+S"),
        // A dirty document needs saving; a clean untitled one still does
        // (Save asks for a path). A clean document with a path has nothing to
        // write.
        when: |context| context.has_document && (context.is_dirty || !context.has_path),
    },
    Command {
        action: Action::SaveAs,
        label: "Save as",
        detail: Some("Ctrl+Shift+S"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::ExportMarkdown,
        label: "Export Markdown",
        detail: None,
        when: |context| context.has_document,
    },
    Command {
        action: Action::Find,
        label: "Find",
        detail: Some("Ctrl+F"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::FindNext,
        label: "Find next",
        detail: Some("F3"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::FindPrevious,
        label: "Find previous",
        detail: Some("Shift+F3"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::FindNextSelection,
        label: "Find next selected",
        detail: Some("Ctrl+F3"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::FindPreviousSelection,
        label: "Find previous selected",
        detail: Some("Ctrl+Shift+F3"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::Replace,
        label: "Replace",
        detail: Some("Ctrl+H"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::QuickOpen,
        label: "Quick open",
        detail: Some("Ctrl+P"),
        when: |_| true,
    },
    Command {
        action: Action::OpenRecent,
        label: "Open recent file",
        detail: None,
        when: |context| context.has_recents,
    },
    Command {
        action: Action::Outline,
        label: "Outline",
        detail: Some("Ctrl+Shift+O"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::ToggleSource,
        label: "Toggle Markdown source",
        detail: Some("Ctrl+Shift+M"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::ToggleSidebar,
        label: "Toggle heading sidebar",
        detail: Some("Ctrl+Shift+B"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::ToggleReveal,
        label: "Reveal syntax at caret",
        detail: Some("Ctrl+Shift+R"),
        when: |context| context.has_document,
    },
    Command {
        action: Action::Reload,
        label: "Reload from disk",
        detail: Some("Ctrl+R"),
        when: |context| context.has_document && context.has_path,
    },
    Command {
        action: Action::ToggleAutosave,
        label: "Toggle autosave",
        detail: Some("Ctrl+Shift+A"),
        when: |_| true,
    },
    Command {
        action: Action::ZoomIn,
        label: "Zoom in",
        detail: Some("Ctrl+="),
        when: |_| true,
    },
    Command {
        action: Action::ZoomOut,
        label: "Zoom out",
        detail: Some("Ctrl+-"),
        when: |_| true,
    },
    Command {
        action: Action::ResetZoom,
        label: "Reset zoom",
        detail: Some("Ctrl+0"),
        when: |_| true,
    },
    Command {
        action: Action::ChooseFont,
        label: "Choose font",
        detail: Some("Ctrl+Shift+F"),
        when: |_| true,
    },
    Command {
        action: Action::EditLink,
        label: "Insert or edit link",
        detail: Some("Ctrl+K"),
        when: |_| true,
    },
    Command {
        action: Action::InsertImage,
        label: "Insert image",
        detail: Some("Ctrl+Shift+I"),
        when: |_| true,
    },
    Command {
        action: Action::Settings,
        label: "Settings",
        detail: Some("Ctrl+,"),
        when: |_| true,
    },
    Command {
        action: Action::ClearRecents,
        label: "Clear recent files",
        detail: None,
        // The privacy action changes the settings file: not offered when
        // there is nothing to forget or the file is read-only.
        when: |context| context.has_recents && !context.read_only_config,
    },
    Command {
        action: Action::ClosePicker,
        label: "Close picker",
        detail: Some("Esc"),
        // Only meaningful while a list is open - the palette included.
        when: |context| context.picker_open,
    },
    Command {
        action: Action::Quit,
        label: "Quit",
        detail: None,
        when: |_| true,
    },
];

/// The command for `action`.
///
/// Panics only if the registry is incomplete, which the
/// `every_action_has_exactly_one_command` test rules out.
pub fn command_for(action: Action) -> &'static Command {
    COMMANDS
        .iter()
        .find(|command| command.action == action)
        .expect("every action has exactly one command")
}

/// The commands available in `context`, in [`COMMANDS`] order.
pub fn available(context: CommandContext) -> Vec<&'static Command> {
    COMMANDS
        .iter()
        .filter(|command| (command.when)(&context))
        .collect()
}

/// The overlay rows for `commands`: the action id, the label and the detail.
pub fn rows(commands: &[&'static Command]) -> Vec<ListItem> {
    commands
        .iter()
        .map(|command| {
            let item = ListItem::new(command.action.id(), command.label);
            match command.detail {
                Some(detail) => item.with_detail(detail),
                None => item,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::ListOverlay;

    /// A context with a saved document, no edits, no picker, some recents and
    /// a writable config.
    fn context() -> CommandContext {
        CommandContext {
            has_document: true,
            has_path: true,
            is_dirty: false,
            picker_open: false,
            has_recents: true,
            read_only_config: false,
        }
    }

    fn actions(context: CommandContext) -> Vec<Action> {
        available(context)
            .iter()
            .map(|command| command.action)
            .collect()
    }

    #[test]
    fn the_registry_is_well_formed() {
        let mut ids = std::collections::BTreeSet::new();
        for command in COMMANDS {
            assert!(
                ids.insert(command.action.id()),
                "duplicate id {}",
                command.action.id()
            );
            assert!(
                !command.label.trim().is_empty(),
                "{:?} has no label",
                command.action
            );
            if let Some(detail) = command.detail {
                assert!(
                    !detail.trim().is_empty(),
                    "{:?} has an empty detail",
                    command.action
                );
            }
        }
        assert_eq!(ids.len(), COMMANDS.len());
    }

    #[test]
    fn every_action_has_exactly_one_command() {
        assert_eq!(COMMANDS.len(), Action::ALL.len());
        for action in Action::ALL {
            let count = COMMANDS
                .iter()
                .filter(|command| command.action == action)
                .count();
            assert_eq!(count, 1, "{action:?}");
            assert_eq!(command_for(action).action, action);
        }
        for command in COMMANDS {
            assert!(
                Action::ALL.contains(&command.action),
                "{:?}",
                command.action
            );
        }
        // The documented order invariant: ALL is COMMANDS' action order.
        let actions: Vec<Action> = COMMANDS.iter().map(|command| command.action).collect();
        assert_eq!(Action::ALL.as_slice(), actions.as_slice());
    }

    #[test]
    fn action_ids_round_trip_and_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for action in Action::ALL {
            assert!(seen.insert(action.id()), "duplicate id {}", action.id());
            assert_eq!(Action::from_id(action.id()), Some(action));
        }
        assert_eq!(Action::from_id("no.such"), None);
        assert_eq!(Action::from_id(""), None);
    }

    #[test]
    fn available_filters_by_every_context_field() {
        let all = context();
        // has_document: the document commands disappear without one.
        let no_document = CommandContext {
            has_document: false,
            ..all
        };
        for action in [
            Action::SaveAs,
            Action::ExportMarkdown,
            Action::Find,
            Action::FindNext,
            Action::FindPrevious,
            Action::FindNextSelection,
            Action::FindPreviousSelection,
            Action::Replace,
            Action::Outline,
            Action::ToggleSource,
            Action::ToggleReveal,
            Action::ToggleSidebar,
        ] {
            assert!(actions(all).contains(&action), "{action:?}");
            assert!(!actions(no_document).contains(&action), "{action:?}");
        }
        // is_dirty / has_path: Save is offered for a dirty document and for a
        // clean untitled one (it asks for a path), not for a clean saved one.
        assert!(!actions(all).contains(&Action::Save));
        let dirty = CommandContext {
            is_dirty: true,
            ..all
        };
        assert!(actions(dirty).contains(&Action::Save));
        let untitled = CommandContext {
            has_path: false,
            ..all
        };
        assert!(actions(untitled).contains(&Action::Save));
        let no_document_dirty = CommandContext {
            has_document: false,
            is_dirty: true,
            ..all
        };
        assert!(!actions(no_document_dirty).contains(&Action::Save));
        // picker_open: Close picker only exists while a picker is open.
        assert!(!actions(all).contains(&Action::ClosePicker));
        let in_picker = CommandContext {
            picker_open: true,
            ..all
        };
        assert!(actions(in_picker).contains(&Action::ClosePicker));
        // has_recents / read_only_config: clearing recents needs something to
        // forget and a writable settings file.
        assert!(actions(all).contains(&Action::ClearRecents));
        let no_recents = CommandContext {
            has_recents: false,
            ..all
        };
        assert!(!actions(no_recents).contains(&Action::ClearRecents));
        assert!(!actions(no_recents).contains(&Action::OpenRecent));
        let read_only = CommandContext {
            read_only_config: true,
            ..all
        };
        assert!(!actions(read_only).contains(&Action::ClearRecents));
        assert!(actions(read_only).contains(&Action::OpenRecent));
        // The rest does not depend on any of them.
        for action in [
            Action::New,
            Action::OpenFile,
            Action::QuickOpen,
            Action::Settings,
            Action::Quit,
        ] {
            for context in [
                all,
                no_document,
                dirty,
                in_picker,
                read_only,
                untitled,
                no_recents,
            ] {
                assert!(
                    actions(context).contains(&action),
                    "{action:?} in {context:?}"
                );
            }
        }
        // COMMANDS order is kept.
        let positions: Vec<usize> = available(dirty)
            .iter()
            .map(|command| {
                COMMANDS
                    .iter()
                    .position(|candidate| candidate.action == command.action)
                    .expect("available commands come from COMMANDS")
            })
            .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn availability_is_exact_under_every_context_combination() {
        // The documented predicate table, written out independently and
        // checked against all 64 contexts: a field can never leak into
        // another command's rule.
        for bits in 0..64 {
            let context = CommandContext {
                has_document: bits & 1 != 0,
                has_path: bits & 2 != 0,
                is_dirty: bits & 4 != 0,
                picker_open: bits & 8 != 0,
                has_recents: bits & 16 != 0,
                read_only_config: bits & 32 != 0,
            };
            let expected = [
                (Action::New, true),
                (Action::OpenFile, true),
                (
                    Action::Save,
                    context.has_document && (context.is_dirty || !context.has_path),
                ),
                (Action::SaveAs, context.has_document),
                (Action::ExportMarkdown, context.has_document),
                (Action::Find, context.has_document),
                (Action::FindNext, context.has_document),
                (Action::FindPrevious, context.has_document),
                (Action::FindNextSelection, context.has_document),
                (Action::FindPreviousSelection, context.has_document),
                (Action::Replace, context.has_document),
                (Action::QuickOpen, true),
                (Action::OpenRecent, context.has_recents),
                (Action::Outline, context.has_document),
                (Action::ToggleSource, context.has_document),
                (Action::ToggleSidebar, context.has_document),
                (Action::ToggleReveal, context.has_document),
                (Action::Reload, context.has_document && context.has_path),
                (Action::ToggleAutosave, true),
                (Action::ZoomIn, true),
                (Action::ZoomOut, true),
                (Action::ResetZoom, true),
                (Action::ChooseFont, true),
                (Action::EditLink, true),
                (Action::InsertImage, true),
                (Action::Settings, true),
                (
                    Action::ClearRecents,
                    context.has_recents && !context.read_only_config,
                ),
                (Action::ClosePicker, context.picker_open),
                (Action::Quit, true),
            ];
            let expected: Vec<Action> = expected
                .iter()
                .filter(|(_, listed)| *listed)
                .map(|(action, _)| *action)
                .collect();
            assert_eq!(actions(context), expected, "{context:?}");
        }
    }

    #[test]
    fn rows_carry_the_action_id_label_and_detail() {
        let command_rows = rows(&available(context()));
        assert_eq!(command_rows.len(), available(context()).len());
        for (row, command) in command_rows.iter().zip(available(context())) {
            assert_eq!(row.id, command.action.id());
            assert_eq!(row.label, command.label);
            assert_eq!(row.detail.as_deref(), command.detail);
        }
        // The detail is filter text: a chord only present there still matches.
        let mut overlay = ListOverlay::new(command_rows);
        overlay.set_query("shift+s");
        assert_eq!(overlay.len(), 1);
        assert_eq!(overlay.selected_item().unwrap().id, Action::SaveAs.id());
        // Labels match case-insensitively.
        overlay.set_query("OUTLINE");
        assert_eq!(overlay.selected_item().unwrap().id, Action::Outline.id());
        overlay.set_query("zzz");
        assert!(overlay.is_empty());
    }
}
