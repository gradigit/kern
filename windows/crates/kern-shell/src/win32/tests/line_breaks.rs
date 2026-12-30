//! Synchronous WM_KEYDOWN and WM_CHAR on the same private thread as
//! the window. Do not send synthetic input to the desktop.
use super::*;
use kern_view::Caret;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState};

struct Keyboard([u8; 256]);

impl Drop for Keyboard {
    fn drop(&mut self) {
        // SAFETY: the saved 256-byte state belongs to this test thread.
        unsafe {
            SetKeyboardState(self.0.as_ptr());
        }
    }
}

#[test]
fn shift_enter_keeps_one_break_through_the_native_key_and_character_messages() {
    let window = Window::new("KernTestShiftEnter");
    let hwnd = window.0;
    // SAFETY: this test owns the window and its private keyboard queue.
    // All pointers address 256-byte key tables. Restore even on panic.
    unsafe {
        let mut saved = [0u8; 256];
        assert_ne!(GetKeyboardState(saved.as_mut_ptr()), 0);
        let _restore = Keyboard(saved);
        let plain = [0u8; 256];
        let mut shift = plain;
        shift[VK_SHIFT as usize] = 0x80;
        assert_ne!(SetKeyboardState(plain.as_ptr()), 0);
        with_host(hwnd, |h| h.app.enable_desktop()).unwrap();
        for (before, at, expected) in [
            ("abc한글", 3, "abc\\\n한글"),
            ("- [ ] **abc**", 13, "- [ ] **abc**\n  "),
            (
                "| A | B |\n|---|---|\n| abc한글 | right |",
                25,
                "| A | B |\n|---|---|\n| abc<br>한글 | right |",
            ),
        ] {
            with_host(hwnd, |h| {
                h.app.state_mut().apply(kern_view::Command::SelectAll);
                h.app
                    .state_mut()
                    .apply(kern_view::Command::InsertPaste(before.into()));
                h.app.state_mut().set_caret(Caret::before(at));
            })
            .unwrap();
            let original = with_host(hwnd, |h| h.app.state().selection()).unwrap();
            let previous = with_host(hwnd, |h| h.app.state().caret_rect().unwrap()).unwrap();
            assert_ne!(SetKeyboardState(shift.as_ptr()), 0);
            SendMessageW(hwnd, WM_KEYDOWN, usize::from(VK_RETURN), 1);
            SendMessageW(hwnd, WM_CHAR, 13, 1);
            assert_ne!(SetKeyboardState(plain.as_ptr()), 0);
            with_host(hwnd, |h| {
                assert_eq!(h.app.text(), expected, "{before:?}");
                let caret = h.app.state().caret_rect().unwrap();
                assert!(caret.y > previous.y, "{before:?} {previous:?} {caret:?}");
                assert!(h
                    .app
                    .paint_plan()
                    .lines
                    .iter()
                    .flat_map(|l| &l.runs)
                    .all(|r| !r.text.contains("<br>") && !r.text.contains('\\')));
                h.app.state().assert_invariants();
            })
            .unwrap();
            SendMessageW(hwnd, WM_COMMAND, 201, 0);
            with_host(hwnd, |h| {
                assert_eq!(h.app.text(), before);
                assert_eq!(h.app.state().selection(), original);
            })
            .unwrap();
        }
    }
}
