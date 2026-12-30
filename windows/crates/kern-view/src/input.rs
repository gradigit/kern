//! Pure key event -> editor command mapping.
//!
//! This is the seam between a platform host and the view: the host translates
//! its native key messages into a [`Key`] plus [`Modifiers`], and the shell
//! executes the [`Command`] this module returns. Nothing here reads editor
//! state, so every binding is table-testable without a window.
//!
//! # Scope
//!
//! Only view commands are mapped. Shell actions - Ctrl+S (save) - are
//! intercepted by the shell before it calls [`keymap`], so this crate never
//! learns what a file is.
//!
//! # Conventions
//!
//! - Plain arrows/Home/End/PageUp/PageDown move; with Shift they extend the
//!   selection.
//! - Home/End are the soft (visual) line edges; Ctrl+Home/End are the document
//!   edges.
//! - Ctrl+Left/Right are word motions; Ctrl+Backspace/Delete delete words.
//! - Ctrl+Z undoes, Ctrl+Shift+Z and Ctrl+Y redo, Ctrl+A selects all.
//! - Printable characters arrive through the host's character message
//!   (`Key::Char`) and insert. Ctrl (without Alt) and Alt (without Ctrl) never
//!   insert; Ctrl+Alt is AltGr and does - it is how many layouts type real
//!   characters.
//! - Control characters are never text.
//! - Unknown keys (Escape, unbound shortcuts) map to `None` so the host can
//!   pass them on.

use crate::command::{Command, Motion};
use crate::InlineFormat;

/// A platform-independent key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Enter,
    Tab,
    Escape,
    /// A character from the host's character message.
    Char(char),
}

/// Modifier state at the time of a key event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Modifiers {
    /// No modifier held.
    pub const NONE: Self = Self {
        shift: false,
        ctrl: false,
        alt: false,
    };

    /// Shift only.
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };

    /// Ctrl only.
    pub const CTRL: Self = Self {
        ctrl: true,
        ..Self::NONE
    };

    /// Ctrl and Shift.
    pub const CTRL_SHIFT: Self = Self {
        ctrl: true,
        shift: true,
        ..Self::NONE
    };

    /// Ctrl and Alt (AltGr).
    pub const ALT_GR: Self = Self {
        ctrl: true,
        alt: true,
        ..Self::NONE
    };
}

/// One key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl KeyEvent {
    /// A key press with no modifier.
    pub fn new(key: Key) -> Self {
        Self {
            key,
            modifiers: Modifiers::NONE,
        }
    }

    /// This event with different modifiers.
    pub fn with(self, modifiers: Modifiers) -> Self {
        Self {
            key: self.key,
            modifiers,
        }
    }
}

/// Map one key event to the command it triggers, or `None` when unbound.
pub fn keymap(event: KeyEvent) -> Option<Command> {
    let KeyEvent { key, modifiers } = event;
    if modifiers.ctrl && modifiers.alt {
        // AltGr is Ctrl+Alt: text, not a shortcut chord.
        return match key {
            Key::Char(ch) if !ch.is_control() => Some(Command::Insert(ch.to_string())),
            _ => None,
        };
    }
    if modifiers.alt {
        // Alt is reserved for menus and system keys in M0.
        return None;
    }
    if modifiers.ctrl {
        return ctrl(key, modifiers.shift);
    }
    let extend = modifiers.shift;
    let command = match key {
        Key::Left => motion(Motion::Left, extend),
        Key::Right => motion(Motion::Right, extend),
        Key::Up => motion(Motion::Up, extend),
        Key::Down => motion(Motion::Down, extend),
        Key::Home => motion(Motion::LineStart, extend),
        Key::End => motion(Motion::LineEnd, extend),
        Key::PageUp => motion(Motion::PageUp, extend),
        Key::PageDown => motion(Motion::PageDown, extend),
        Key::Backspace => Command::Backspace,
        Key::Delete => Command::Delete,
        Key::Enter if extend => Command::LineBreak,
        Key::Enter => Command::Enter,
        Key::Tab if extend => Command::Outdent,
        Key::Tab => Command::Indent,
        Key::Escape => return None,
        Key::Char(ch) => {
            if ch.is_control() {
                return None;
            }
            Command::Insert(ch.to_string())
        }
    };
    Some(command)
}

/// Ctrl bindings (Alt is already excluded; Ctrl+S belongs to the shell).
fn ctrl(key: Key, shift: bool) -> Option<Command> {
    Some(match key {
        Key::Char('a' | 'A') if !shift => Command::SelectAll,
        Key::Char('b' | 'B') if !shift => Command::ToggleFormat(InlineFormat::Bold),
        Key::Char('i' | 'I') if !shift => Command::ToggleFormat(InlineFormat::Italic),
        Key::Char('x' | 'X') if shift => Command::ToggleFormat(InlineFormat::Strike),
        Key::Char('e' | 'E') if !shift => Command::ToggleFormat(InlineFormat::Code),
        Key::Char('z' | 'Z') => {
            if shift {
                Command::Redo
            } else {
                Command::Undo
            }
        }
        Key::Char('y' | 'Y') => Command::Redo,
        Key::Left => motion(Motion::WordLeft, shift),
        Key::Right => motion(Motion::WordRight, shift),
        Key::Home => motion(Motion::DocumentStart, shift),
        Key::End => motion(Motion::DocumentEnd, shift),
        Key::Backspace => Command::DeleteWordBackward,
        Key::Delete => Command::DeleteWordForward,
        _ => return None,
    })
}

/// A plain move or a selection extension.
fn motion(motion: Motion, extend: bool) -> Command {
    if extend {
        Command::Select(motion)
    } else {
        Command::Move(motion)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One row of the binding table.
    type Row = (KeyEvent, Option<Command>);

    fn key(key: Key) -> KeyEvent {
        KeyEvent::new(key)
    }

    fn shift(key: Key) -> KeyEvent {
        KeyEvent::new(key).with(Modifiers::SHIFT)
    }

    fn ctrl(key: Key) -> KeyEvent {
        KeyEvent::new(key).with(Modifiers::CTRL)
    }

    fn ctrl_shift(key: Key) -> KeyEvent {
        KeyEvent::new(key).with(Modifiers::CTRL_SHIFT)
    }

    fn alt_gr(key: Key) -> KeyEvent {
        KeyEvent::new(key).with(Modifiers::ALT_GR)
    }

    fn move_to(motion: Motion) -> Option<Command> {
        Some(Command::Move(motion))
    }

    fn select_to(motion: Motion) -> Option<Command> {
        Some(Command::Select(motion))
    }

    fn command(command: Command) -> Option<Command> {
        Some(command)
    }

    #[test]
    fn binding_table() {
        let rows: Vec<Row> = vec![
            // Plain motion.
            (key(Key::Left), move_to(Motion::Left)),
            (key(Key::Right), move_to(Motion::Right)),
            (key(Key::Up), move_to(Motion::Up)),
            (key(Key::Down), move_to(Motion::Down)),
            (key(Key::Home), move_to(Motion::LineStart)),
            (key(Key::End), move_to(Motion::LineEnd)),
            (key(Key::PageUp), move_to(Motion::PageUp)),
            (key(Key::PageDown), move_to(Motion::PageDown)),
            // Shift extends the selection.
            (shift(Key::Left), select_to(Motion::Left)),
            (shift(Key::Right), select_to(Motion::Right)),
            (shift(Key::Up), select_to(Motion::Up)),
            (shift(Key::Down), select_to(Motion::Down)),
            (shift(Key::Home), select_to(Motion::LineStart)),
            (shift(Key::End), select_to(Motion::LineEnd)),
            (shift(Key::PageUp), select_to(Motion::PageUp)),
            (shift(Key::PageDown), select_to(Motion::PageDown)),
            // Editing keys.
            (key(Key::Backspace), command(Command::Backspace)),
            (key(Key::Delete), command(Command::Delete)),
            (key(Key::Enter), command(Command::Enter)),
            (shift(Key::Enter), command(Command::LineBreak)),
            (key(Key::Tab), command(Command::Indent)),
            (shift(Key::Tab), command(Command::Outdent)),
            // Character input.
            (key(Key::Char('a')), command(Command::Insert("a".into()))),
            (key(Key::Char(' ')), command(Command::Insert(" ".into()))),
            (shift(Key::Char('A')), command(Command::Insert("A".into()))),
            (key(Key::Char('é')), command(Command::Insert("é".into()))),
            // AltGr types text (it is Ctrl+Alt on Windows).
            (alt_gr(Key::Char('@')), command(Command::Insert("@".into()))),
            (alt_gr(Key::Char('é')), command(Command::Insert("é".into()))),
            // Ctrl shortcuts.
            (ctrl(Key::Char('a')), command(Command::SelectAll)),
            (ctrl(Key::Char('z')), command(Command::Undo)),
            (ctrl(Key::Char('Z')), command(Command::Undo)),
            (ctrl(Key::Char('y')), command(Command::Redo)),
            (ctrl(Key::Char('Y')), command(Command::Redo)),
            (ctrl_shift(Key::Char('z')), command(Command::Redo)),
            (ctrl(Key::Left), move_to(Motion::WordLeft)),
            (ctrl(Key::Right), move_to(Motion::WordRight)),
            (ctrl(Key::Home), move_to(Motion::DocumentStart)),
            (ctrl(Key::End), move_to(Motion::DocumentEnd)),
            (ctrl(Key::Backspace), command(Command::DeleteWordBackward)),
            (ctrl(Key::Delete), command(Command::DeleteWordForward)),
            // Ctrl+S is a shell action: the keymap does not bind it.
            (ctrl(Key::Char('s')), None),
            (ctrl(Key::Char('S')), None),
            // Control characters are never text.
            (key(Key::Char('\n')), None),
            (key(Key::Char('\r')), None),
            (alt_gr(Key::Char('\u{1}')), None),
            // Unknown keys are ignored.
            (key(Key::Escape), None),
            (ctrl(Key::Escape), None),
            (ctrl(Key::Char('c')), None),
            (ctrl(Key::Char('v')), None),
            (ctrl(Key::Char('x')), None),
            (ctrl(Key::Char('q')), None),
            (ctrl(Key::Up), None),
            (ctrl(Key::Tab), None),
            (ctrl(Key::Char(' ')), None),
            // Alt alone is reserved.
            (
                KeyEvent::new(Key::Left).with(Modifiers {
                    alt: true,
                    ..Modifiers::NONE
                }),
                None,
            ),
            (
                KeyEvent::new(Key::Char('z')).with(Modifiers {
                    ctrl: true,
                    alt: true,
                    ..Modifiers::NONE
                }),
                command(Command::Insert("z".into())),
            ),
        ];
        for (event, expected) in rows {
            assert_eq!(keymap(event), expected, "keymap({event:?})");
        }
    }

    #[test]
    fn every_key_and_modifier_combination_is_defined() {
        // Exhaustive over keys x modifiers: the table above pins the values,
        // this proves no combination panics and only AltGr (Ctrl+Alt) can
        // insert text.
        let keys = [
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
            Key::Char('a'),
            Key::Char('z'),
            Key::Char('s'),
            Key::Char('y'),
            Key::Char('?'),
            Key::Char(' '),
        ];
        for key in keys {
            for bits in 0..8u8 {
                let modifiers = Modifiers {
                    shift: bits & 1 != 0,
                    ctrl: bits & 2 != 0,
                    alt: bits & 4 != 0,
                };
                let action = keymap(KeyEvent { key, modifiers });
                let insert = matches!(action, Some(Command::Insert(_)));
                let alt_gr = modifiers.ctrl && modifiers.alt;
                let plain = !modifiers.ctrl && !modifiers.alt;
                assert!(
                    !insert || alt_gr || plain,
                    "only plain text or AltGr may insert: {key:?} {modifiers:?} -> {action:?}"
                );
            }
        }
    }

    #[test]
    fn shift_tab_outdents_and_tab_indents() {
        assert_eq!(
            keymap(shift(Key::Tab)),
            command(Command::Outdent),
            "Shift+Tab"
        );
        assert_eq!(keymap(key(Key::Tab)), command(Command::Indent), "Tab");
    }

    #[test]
    fn alt_gr_without_a_character_is_not_a_shortcut() {
        // Ctrl+Alt+Left must not move by words: AltGr is text-only.
        assert_eq!(keymap(alt_gr(Key::Left)), None);
        assert_eq!(keymap(alt_gr(Key::Backspace)), None);
    }
}
