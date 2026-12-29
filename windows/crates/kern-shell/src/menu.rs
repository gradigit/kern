//! Native menu entries dispatch through the same editor and modal key routing
//! as the keyboard. The IDs are also used by the Windows GUI smoke test.

use kern_view::{Key, KeyEvent, Modifiers};

// Exit is appended by the host without a Ctrl accelerator. Keep it in
// the same ID space as the commands and check the whole set for collisions.
pub(crate) const EXIT: usize = 199;
pub(crate) const ABOUT: usize = 900;
pub(crate) const EXPORT: usize = 113;

pub(crate) struct Item {
    pub id: usize,
    pub name: &'static str,
    key: char,
    shift: bool,
}

const fn ctrl(id: usize, name: &'static str, key: char) -> Item {
    Item {
        id,
        name,
        key,
        shift: false,
    }
}

const fn shifted(id: usize, name: &'static str, key: char) -> Item {
    Item {
        shift: true,
        ..ctrl(id, name, key)
    }
}

pub(crate) const MENUS: &[(&str, &[Item])] = &[
    (
        "&File",
        &[
            ctrl(101, "&New Window", 'n'),
            ctrl(102, "&Open...", 'o'),
            ctrl(103, "&Save", 's'),
            shifted(104, "Save &As...", 's'),
            ctrl(106, "&Reload from Disk", 'r'),
            shifted(107, "A&utosave", 'a'),
            ctrl(105, "Se&ttings...", ','),
        ],
    ),
    (
        "&Edit",
        &[
            ctrl(201, "&Undo", 'z'),
            ctrl(202, "&Redo", 'y'),
            ctrl(203, "Cu&t", 'x'),
            ctrl(204, "&Copy", 'c'),
            shifted(205, "Copy as &Markdown", 'c'),
            ctrl(206, "&Paste", 'v'),
            shifted(214, "Paste as Plain Te&xt", 'v'),
            ctrl(207, "Select &All", 'a'),
            ctrl(208, "&Find...", 'f'),
            ctrl(209, "Rep&lace...", 'h'),
        ],
    ),
    (
        "F&ormat",
        &[
            ctrl(301, "&Bold", 'b'),
            ctrl(302, "&Italic", 'i'),
            shifted(303, "&Strikethrough", 'x'),
            ctrl(304, "Inline &Code", 'e'),
            ctrl(305, "Insert or Edit &Link...", 'k'),
            shifted(306, "Insert I&mage...", 'i'),
        ],
    ),
    (
        "&View",
        &[
            shifted(501, "Markdown &Source", 'm'),
            shifted(502, "&Reveal Syntax at Caret", 'r'),
            ctrl(503, "Zoom &In", '='),
            ctrl(504, "Zoom &Out", '-'),
            ctrl(505, "Reset &Zoom", '0'),
            shifted(507, "&Heading Sidebar", 'b'),
            shifted(506, "Choose &Font...", 'f'),
        ],
    ),
    (
        "&Go",
        &[
            ctrl(401, "&Quick Open...", 'p'),
            shifted(402, "&Outline...", 'o'),
            shifted(403, "Command &Palette...", 'p'),
        ],
    ),
];

impl Item {
    pub fn label(&self) -> String {
        let shift = if self.shift { "Shift+" } else { "" };
        format!(
            "{}\tCtrl+{shift}{}",
            self.name,
            self.key.to_ascii_uppercase()
        )
    }

    fn event(&self) -> KeyEvent {
        KeyEvent::new(Key::Char(self.key)).with(if self.shift {
            Modifiers::CTRL_SHIFT
        } else {
            Modifiers::CTRL
        })
    }
}

pub(crate) fn shortcut(id: usize) -> Option<KeyEvent> {
    MENUS
        .iter()
        .flat_map(|(_, items)| *items)
        .find(|item| item.id == id)
        .map(Item::event)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn each_menu_entry_dispatches_one_real_shortcut() {
        let mut seen = HashSet::from([EXIT, EXPORT, ABOUT]);
        for (_, items) in MENUS {
            for item in *items {
                assert!(seen.insert(item.id));
                let key = shortcut(item.id).unwrap();
                assert_ne!(
                    crate::shell_shortcut(key).is_some(),
                    kern_view::keymap(key).is_some(),
                    "{}",
                    item.label()
                );
            }
        }
        assert!(shortcut(0).is_none());
    }
}
