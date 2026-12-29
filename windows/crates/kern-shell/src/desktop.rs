//! Desktop commands operate on a group of documents. A single-document
//! embedder still uses the App event API and its in-place New prompt.
use kern_view::{Key, KeyEvent, Modifiers};

/// The Windows F3 family. Ctrl seeds from the document selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindCommand {
    /// Find next.
    Next,
    /// Find previous.
    Previous,
    /// Find next selected.
    NextSelection,
    /// Find previous selected.
    PreviousSelection,
}

/// An action owned by the top-level window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    /// Navigate literal search results in the active editor.
    Find(FindCommand),
    /// Create a new, separate window with an untitled document.
    NewWindow,
    /// Add an untitled document to this window.
    NewTab,
    /// Close the active document, prompting for any unsaved changes.
    CloseTab,
    /// Keep the active document and close all its siblings.
    CloseOthers,
    /// Move this tab to its own window.
    Detach,
    /// Cycle forward through this window's tabs.
    Next,
    /// Cycle backward through this window's tabs.
    Previous,
    /// Select a tab by its zero-based position.
    Select(usize),
    /// Close a window with all its documents.
    CloseWindow,
    /// Send this window to the taskbar.
    Minimize,
    /// Toggle the Windows maximized placement.
    Maximize,
    /// Copy the active file's full path to the clipboard.
    CopyPath,
    /// Select the active file in Explorer.
    RevealFile,
    /// Open this document's containing directory.
    OpenFolder,
    /// Enter or leave full screen.
    FullScreen,
    /// Cycle between the editor and the heading list.
    CyclePane,
}

/// Function keys that the native window handles before text translation.
pub fn function_shortcut(number: u8, mods: Modifiers) -> Option<WindowCommand> {
    if mods.alt {
        return None;
    }
    match number {
        3 => Some(WindowCommand::Find(match (mods.ctrl, mods.shift) {
            (false, false) => FindCommand::Next,
            (false, true) => FindCommand::Previous,
            (true, false) => FindCommand::NextSelection,
            (true, true) => FindCommand::PreviousSelection,
        })),
        4 if mods == Modifiers::CTRL => Some(WindowCommand::CloseTab),
        6 if !mods.ctrl => Some(WindowCommand::CyclePane),
        11 if mods == Modifiers::NONE => Some(WindowCommand::FullScreen),
        _ => None,
    }
}

/// Window shortcuts are active in the editor and its native Find fields.
pub fn shortcut(event: KeyEvent) -> Option<WindowCommand> {
    let mods = event.modifiers;
    if !mods.ctrl || mods.alt {
        return None;
    }
    Some(match event.key {
        Key::Char('t' | 'T') if !mods.shift => WindowCommand::NewTab,
        Key::Char('e' | 'E') if mods.shift => WindowCommand::RevealFile,
        Key::Char('l' | 'L') if mods.shift => WindowCommand::CopyPath,
        Key::Char('d' | 'D') if mods.shift => WindowCommand::OpenFolder,
        Key::Char('w' | 'W') if mods.shift => WindowCommand::CloseOthers,
        Key::Char('w' | 'W') => WindowCommand::CloseTab,
        Key::Tab if mods.shift => WindowCommand::Previous,
        Key::Tab => WindowCommand::Next,
        Key::Char(c @ '1'..='9') if !mods.shift => WindowCommand::Select(c as usize - '1' as usize),
        _ => return None,
    })
}

#[cfg(any(windows, test))]
pub(crate) mod group {
    use super::WindowCommand;

    /// The editor controls own their document states. Moving a tab moves
    /// only its identity, leaving history and the file watcher in place.
    pub(crate) struct Group<T> {
        pub items: Vec<T>,
        active: usize,
    }

    impl<T> Default for Group<T> {
        fn default() -> Self {
            Self {
                items: Vec::new(),
                active: 0,
            }
        }
    }

    impl<T: Copy + Eq> Group<T> {
        pub fn active(&self) -> Option<T> {
            self.items.get(self.active).copied()
        }

        pub fn position(&self) -> usize {
            self.active
        }

        pub fn push(&mut self, item: T) {
            self.active = self.items.len();
            self.items.push(item);
        }

        pub fn remove(&mut self, item: T) {
            if let Some(index) = self.items.iter().position(|&v| item == v) {
                self.items.remove(index);
                if index < self.active || self.active == self.items.len() {
                    self.active = self.active.saturating_sub(1);
                }
            }
        }

        pub fn select(&mut self, command: WindowCommand) -> Option<T> {
            let count = self.items.len();
            if count == 0 {
                return None;
            }
            self.active = match command {
                WindowCommand::Next => (self.active + 1) % count,
                WindowCommand::Previous => (self.active + count - 1) % count,
                WindowCommand::Select(i) if i < count => i,
                _ => return None,
            };
            self.active()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_view::Modifiers;

    #[test]
    fn neighboring_document_wins_when_a_tab_closes() {
        let mut group = group::Group::<usize>::default();
        assert!(group.select(WindowCommand::Next).is_none());
        for i in 1..=5 {
            group.push(i);
        }
        assert_eq!(group.position(), 4);
        assert_eq!(group.select(WindowCommand::Next), Some(1));
        assert_eq!(group.select(WindowCommand::Previous), Some(5));
        assert_eq!(group.select(WindowCommand::Select(9)), None);
        assert_eq!(group.select(WindowCommand::Select(2)), Some(3));
        group.remove(2);
        assert_eq!(group.active(), Some(3));
        group.remove(3);
        assert_eq!(group.active(), Some(4));
        group.remove(5);
        assert_eq!(group.active(), Some(4));
        group.remove(4);
        assert_eq!(group.active(), Some(1));
        group.remove(1);
        assert!(group.active().is_none());
        group.push(6);
        assert_eq!(group.active(), Some(6));
    }

    #[test]
    fn function_keys_follow_windows_find_commands_without_eating_altgr() {
        for (mods, command) in [
            (Modifiers::NONE, FindCommand::Next),
            (Modifiers::SHIFT, FindCommand::Previous),
            (Modifiers::CTRL, FindCommand::NextSelection),
            (Modifiers::CTRL_SHIFT, FindCommand::PreviousSelection),
        ] {
            assert_eq!(
                function_shortcut(3, mods),
                Some(WindowCommand::Find(command))
            );
            assert!(function_shortcut(3, Modifiers { alt: true, ..mods }).is_none());
        }
    }

    #[test]
    fn window_shortcuts_do_not_touch_altgr_or_plain_tabs() {
        for key in [Key::Char('t'), Key::Char('w'), Key::Tab, Key::Char('2')] {
            let ctrl = KeyEvent::new(key).with(Modifiers::CTRL);
            assert!(shortcut(ctrl).is_some());
            assert!(crate::shell_shortcut(ctrl).is_none());
            assert!(shortcut(KeyEvent::new(key)).is_none());
            assert!(shortcut(KeyEvent::new(key).with(Modifiers {
                ctrl: true,
                alt: true,
                shift: false
            }))
            .is_none());
        }
        for (key, action) in [
            ('e', WindowCommand::RevealFile),
            ('l', WindowCommand::CopyPath),
            ('d', WindowCommand::OpenFolder),
        ] {
            let event = KeyEvent::new(Key::Char(key)).with(Modifiers::CTRL_SHIFT);
            assert_eq!(shortcut(event), Some(action));
            assert!(crate::shell_shortcut(event).is_none());
            assert!(kern_view::keymap(event).is_none());
            assert!(shortcut(KeyEvent::new(event.key).with(Modifiers {
                alt: true,
                ..Modifiers::CTRL_SHIFT
            }))
            .is_none());
        }
        for index in 0..9 {
            let key = Key::Char((b'1' + index) as char);
            assert_eq!(
                shortcut(KeyEvent::new(key).with(Modifiers::CTRL)),
                Some(WindowCommand::Select(index as usize))
            );
        }
    }
}
