//! UI Automation must toggle a real task without moving focus or selecting
//! its markup. The desktop script checks the saved document and undoes it.
use super::listeners::Subscription;
use windows::{core::Result, Win32::UI::Accessibility::*};

pub(super) fn check(uia: &IUIAutomation, root: &IUIAutomationElement) -> Result<()> {
    // SAFETY: the probe owns the COM client and all returned interfaces.
    unsafe {
        let text: IUIAutomationTextPattern = root.GetCurrentPatternAs(UIA_TextPatternId)?;
        let controls = root.FindAll(TreeScope_Children, &uia.CreateTrueCondition()?)?;
        let ranges = text.DocumentRange()?.GetChildren()?;
        let mut tasks = Vec::new();
        for n in 0..controls.Length()? {
            let row = controls.GetElement(n)?;
            if row.CurrentControlType()? != UIA_CheckBoxControlTypeId {
                continue;
            }
            assert!(row.CurrentIsEnabled()?.as_bool());
            assert!(row.CurrentIsContentElement()?.as_bool());
            assert!(!row.CurrentIsOffscreen()?.as_bool());
            let rect = row.CurrentBoundingRectangle()?;
            assert!(rect.right > rect.left && rect.bottom > rect.top);
            let id = row.CurrentAutomationId()?.to_string();
            assert!(id.starts_with("KernTask"));
            let name = row.CurrentName()?.to_string();
            let marker = text.RangeFromChild(&row)?.GetText(-1)?.to_string();
            let toggle: IUIAutomationTogglePattern =
                row.GetCurrentPatternAs(UIA_TogglePatternId)?;
            let state = toggle.CurrentToggleState()?;
            println!("Task={id} Label={name} Marker={marker} State={}", state.0);
            tasks.push((name, marker, state, toggle));
        }
        assert_eq!(tasks.len(), 3);
        assert_eq!(ranges.Length()?, 3);
        for (i, (name, marker, state)) in [
            ("Finished", "[x]", ToggleState_On),
            ("one", "[]", ToggleState_Off),
            ("two", "[]", ToggleState_Off),
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(&tasks[i].0, name);
            assert_eq!(&tasks[i].1, marker);
            assert_eq!(&tasks[i].2, state);
            assert_eq!(
                ranges.GetElement(i as i32)?.CurrentName()?.to_string(),
                *name
            );
        }
        let events = Subscription::tasks(uia, root)?;
        check_movement(root, &ranges.GetElement(0)?, &events)?;
        tasks[1].3.Toggle()?;
        assert_eq!(tasks[1].3.CurrentToggleState()?, ToggleState_On);
        events.toggled();
        println!("Controls=tasks");
        Ok(())
    }
}

fn check_movement(
    root: &IUIAutomationElement,
    checkbox: &IUIAutomationElement,
    events: &Subscription,
) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::RECT,
        UI::WindowsAndMessaging::{
            GetAncestor, GetWindowRect, SetWindowPos, GA_ROOT, SWP_NOACTIVATE, SWP_NOSIZE,
            SWP_NOZORDER,
        },
    };
    // SAFETY: move only the throwaway editor used by this test. Restore
    // its position before checking any result from the automation client.
    unsafe {
        let frame = GetAncestor(root.CurrentNativeWindowHandle()?.0, GA_ROOT);
        let mut bounds = RECT::default();
        assert_ne!(GetWindowRect(frame, &mut bounds), 0);
        let left = checkbox.CurrentBoundingRectangle()?.left;
        let place = |x| {
            SetWindowPos(
                frame,
                std::ptr::null_mut(),
                x,
                bounds.top,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
            )
        };
        assert_ne!(place(bounds.left + 12), 0);
        let moved = checkbox.CurrentBoundingRectangle();
        assert_ne!(place(bounds.left), 0);
        assert!(moved?.left > left);
        assert_eq!(checkbox.CurrentBoundingRectangle()?.left, left);
        events.moved();
        Ok(())
    }
}
