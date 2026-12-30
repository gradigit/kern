//! Read and toggle tasks using the same editor HWND as the mouse path.
use super::*;
use crate::{AccessibleAction, BlockPaint};
use kern_view::{Caret, Command};
use windows::core::Interface;
use windows::Win32::{
    System::{
        Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        Ole::{SafeArrayDestroy, SafeArrayGetUBound},
        Variant::VariantClear,
    },
    UI::Accessibility::*,
};

struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: balanced with the apartment initialized by this test.
        unsafe { CoUninitialize() }
    }
}

#[test]
fn task_controls_use_painted_bounds_and_share_undo_with_the_editor() {
    // SAFETY: the test thread owns the editor, apartment and automation objects.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let _com = Com;
        let window = Window::new("KernTestTaskControls");
        let hwnd = window.0;
        let original = "한🙂\n\n- [ ] **Plan** [누구](notes.md)\n- [X] Done\n\n~~~rust\ncode\n~~~\n\n## [ ] Ship\n\n[] Today";
        let root = with_host(hwnd, |h| {
            h.app.enable_desktop();
            h.app
                .state_mut()
                .apply(Command::InsertPaste(original.into()));
            h.app
                .state_mut()
                .set_caret(Caret::before(original.find("code").unwrap()));
            h.a11y.set_origin(12, 38);
            h.a11y.root_provider(&h.app).unwrap()
        })
        .unwrap();
        let text = || with_host(hwnd, |h| h.app.text()).unwrap();
        let selection = || with_host(hwnd, |h| h.app.state().selection()).unwrap();
        let read = |el: &IRawElementProviderSimple| {
            let mut value = el.GetPropertyValue(UIA_NamePropertyId).unwrap();
            let name = value.Anonymous.Anonymous.Anonymous.bstrVal.to_string();
            VariantClear(&mut value).unwrap();
            name
        };
        let fragment: IRawElementProviderFragment = root.cast().unwrap();
        let owner: IRawElementProviderFragmentRoot = root.cast().unwrap();
        let document: ITextProvider = root.cast().unwrap();
        let all = document.DocumentRange().unwrap();
        let children = all.GetChildren().unwrap();
        assert_eq!(SafeArrayGetUBound(children, 1).unwrap(), 4);
        SafeArrayDestroy(children).unwrap();
        let first = fragment.Navigate(NavigateDirection_FirstChild).unwrap();
        let first_el: IRawElementProviderSimple = first.cast().unwrap();
        assert_eq!(read(&first_el), "Plan 누구");
        assert!(first_el.GetPatternProvider(UIA_InvokePatternId).is_err());
        let checkbox: IToggleProvider = first_el
            .GetPatternProvider(UIA_TogglePatternId)
            .unwrap()
            .cast()
            .unwrap();
        assert_eq!(checkbox.ToggleState().unwrap(), ToggleState_Off);
        let checked = first.Navigate(NavigateDirection_NextSibling).unwrap();
        let el: IRawElementProviderSimple = checked.cast().unwrap();
        let next_box: IToggleProvider = el
            .GetPatternProvider(UIA_TogglePatternId)
            .unwrap()
            .cast()
            .unwrap();
        assert_eq!(next_box.ToggleState().unwrap(), ToggleState_On);
        let copy = checked.Navigate(NavigateDirection_NextSibling).unwrap();
        let copy_el: IRawElementProviderSimple = copy.cast().unwrap();
        assert_eq!(read(&copy_el), "Copy code — rust");
        assert!(copy_el.GetPatternProvider(UIA_TogglePatternId).is_err());
        let heading = copy.Navigate(NavigateDirection_NextSibling).unwrap();
        assert_eq!(read(&heading.cast().unwrap()), "Ship");
        let last = fragment.Navigate(NavigateDirection_LastChild).unwrap();
        let last_el: IRawElementProviderSimple = last.cast().unwrap();
        assert_eq!(read(&last_el), "Today");
        let range = document.RangeFromChild(&first_el).unwrap();
        assert_eq!(range.GetText(-1).unwrap().to_string(), "[ ]");
        let painted = with_host(hwnd, |h| {
            h.app
                .paint_plan()
                .lines
                .into_iter()
                .flat_map(|l| l.markers)
                .find_map(|m| match m {
                    BlockPaint::Task { rect, .. } => Some(rect),
                    _ => None,
                })
                .unwrap()
        })
        .unwrap();
        let bounds = first.BoundingRectangle().unwrap();
        assert_eq!(bounds.left, f64::from(painted.x) + 12.);
        assert_eq!(bounds.top, f64::from(painted.y) + 38.);
        let hit = owner
            .ElementProviderFromPoint(
                bounds.left + bounds.width / 2.,
                bounds.top + bounds.height / 2.,
            )
            .unwrap();
        assert_eq!(read(&hit.cast().unwrap()), "Plan 누구");
        let before = selection();
        checkbox.Toggle().unwrap();
        assert_eq!(checkbox.ToggleState().unwrap(), ToggleState_On);
        assert_eq!(text(), original.replacen("[ ]", "[x]", 1));
        assert_eq!(selection(), before);
        assert_eq!(next_box.ToggleState().unwrap(), ToggleState_On);
        SendMessageW(hwnd, WM_COMMAND, 201, 0);
        assert_eq!(text(), original);
        assert_eq!(checkbox.ToggleState().unwrap(), ToggleState_Off);
        let compact: IToggleProvider = last_el
            .GetPatternProvider(UIA_TogglePatternId)
            .unwrap()
            .cast()
            .unwrap();
        compact.Toggle().unwrap();
        assert_eq!(compact.ToggleState().unwrap(), ToggleState_On);
        assert_eq!(text(), original.replace("[]", "[x]"));
        SendMessageW(hwnd, WM_COMMAND, 201, 0);
        assert_eq!(text(), original);
        // Same offset and accessible name, but a different document link.
        let replaced = original.replace("notes.md", "tasks.md");
        dispatch(
            hwnd,
            Event::Accessible(AccessibleAction::SetValue(replaced.clone())),
        );
        assert!(checkbox.Toggle().is_err());
        assert!(checkbox.ToggleState().is_err());
        assert_eq!(text(), replaced);
        let live = fragment.Navigate(NavigateDirection_FirstChild).unwrap();
        let el: IRawElementProviderSimple = live.cast().unwrap();
        let current: IToggleProvider = el
            .GetPatternProvider(UIA_TogglePatternId)
            .unwrap()
            .cast()
            .unwrap();
        assert_eq!(read(&el), "Plan 누구");
        let replaced = replaced.replace("**Plan**", "**Mail**");
        dispatch(
            hwnd,
            Event::Accessible(AccessibleAction::SetValue(replaced.clone())),
        );
        assert!(current.Toggle().is_err());
        assert_eq!(text(), replaced);
        let live = fragment.Navigate(NavigateDirection_FirstChild).unwrap();
        let el: IRawElementProviderSimple = live.cast().unwrap();
        assert_eq!(read(&el), "Mail 누구");
        let current: IToggleProvider = el
            .GetPatternProvider(UIA_TogglePatternId)
            .unwrap()
            .cast()
            .unwrap();
        SendMessageW(hwnd, WM_COMMAND, 501, 0);
        assert!(fragment.Navigate(NavigateDirection_FirstChild).is_err());
        assert!(current.Toggle().is_err());
        assert_eq!(text(), replaced);
        drop(window);
        crate::uia::deliver();
    }
}
