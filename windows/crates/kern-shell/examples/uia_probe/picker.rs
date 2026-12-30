//! Exercise only the throwaway sample and its already open palette.
//! All changes go through the actual out-of-process UI Automation client.
use super::phase;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result, BSTR};
use windows::Win32::UI::Accessibility::*;

#[path = "picker/listeners.rs"]
mod listeners;

fn picker(
    w: &IUIAutomationTreeWalker,
    root: &IUIAutomationElement,
) -> Result<(IUIAutomationElement, IUIAutomationElement)> {
    // SAFETY: initialized COM apartment and elements owned across the calls.
    unsafe {
        let mut child = w.GetFirstChildElement(root)?;
        loop {
            if child.CurrentAutomationId()? == "KernPickerQuery" {
                break;
            }
            child = w.GetNextSiblingElement(&child)?;
        }
        let list = w.GetNextSiblingElement(&child)?;
        assert_eq!(list.CurrentAutomationId()?.to_string(), "KernPickerResults");
        assert_eq!(child.CurrentControlType()?, UIA_EditControlTypeId);
        assert_eq!(list.CurrentControlType()?, UIA_ListControlTypeId);
        Ok((child, list))
    }
}

pub(super) fn recent(uia: &IUIAutomation, root: &IUIAutomationElement) -> Result<()> {
    // SAFETY: the caller owns an initialized apartment and the editor.
    unsafe {
        let w = uia.ControlViewWalker()?;
        let (edit, list) = picker(&w, root)?;
        let query: IUIAutomationValuePattern = edit.GetCurrentPatternAs(UIA_ValuePatternId)?;
        phase("Commands");
        query.SetValue(&BSTR::from("Open recent file"))?;
        phase("CommandFilter");
        let row = w.GetFirstChildElement(&list)?;
        phase("CommandRow");
        assert_eq!(row.CurrentName()?.to_string(), "Open recent file");
        let run: IUIAutomationInvokePattern = row.GetCurrentPatternAs(UIA_InvokePatternId)?;
        phase("CommandInvoke");
        run.Invoke()?;
        phase("CommandPosted");
        wait(|| {
            picker(&w, root)
                .and_then(|(_, l)| l.CurrentName())
                .is_ok_and(|n| n == "Recent files")
        });
        phase("RecentVisible");
        let (edit, list) = picker(&w, root)?;
        let query: IUIAutomationValuePattern = edit.GetCurrentPatternAs(UIA_ValuePatternId)?;
        phase("Recent");
        query.SetValue(&BSTR::from("sample.md"))?;
        phase("RecentFilter");
        let row = w.GetFirstChildElement(&list)?;
        phase("RecentRow");
        assert!(row.CurrentName()?.to_string().starts_with("sample.md "));
        let run: IUIAutomationInvokePattern = row.GetCurrentPatternAs(UIA_InvokePatternId)?;
        phase("RecentInvoke");
        run.Invoke()?;
        phase("RecentPosted");
        wait(|| picker(&w, root).is_err());
        phase("RecentOpened");
        println!("Recent=OK");
    }
    Ok(())
}

fn wait(mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "waiting for an invoked picker action"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn exercise(uia: &IUIAutomation, root: &IUIAutomationElement) -> Result<()> {
    // SAFETY: main established COM and owns every object for each call.
    unsafe {
        let doc: IUIAutomationTextPattern = root.GetCurrentPatternAs(UIA_TextPatternId)?;
        let old = doc.GetSelection()?.GetElement(0)?;
        let source = doc.DocumentRange()?.GetText(-1)?.to_string();
        assert!(source.starts_with("# Field notes\n"));
        let w = uia.RawViewWalker()?;
        println!("Picker.Root={}", root.CurrentName()?);
        let (edit, list) = picker(&w, root)?;
        let control = uia.ControlViewWalker()?;
        let (_, control_list) = picker(&control, root)?;
        assert!(uia.CompareElements(&list, &control_list)?.as_bool());
        phase("Commands");
        let events = listeners::Subscription::new(uia, root)?;
        phase("Subscribed");
        let document: IUIAutomationValuePattern = root.GetCurrentPatternAs(UIA_ValuePatternId)?;
        assert!(document.CurrentIsReadOnly()?.as_bool());
        assert!(document
            .SetValue(&BSTR::from("blocked during modal input"))
            .is_err());
        edit.SetFocus()?;
        assert!(edit.CurrentHasKeyboardFocus()?.as_bool());
        assert_eq!(list.CurrentName()?.to_string(), "Commands");
        assert_eq!(edit.CurrentName()?.to_string(), "Filter commands");
        let value: IUIAutomationValuePattern = edit.GetCurrentPatternAs(UIA_ValuePatternId)?;
        let results: IUIAutomationSelectionPattern =
            list.GetCurrentPatternAs(UIA_SelectionPatternId)?;
        let scroll: IUIAutomationScrollPattern = list.GetCurrentPatternAs(UIA_ScrollPatternId)?;
        assert!(!value.CurrentIsReadOnly()?.as_bool());
        assert!(!results.CurrentCanSelectMultiple()?.as_bool());
        assert!(results.CurrentIsSelectionRequired()?.as_bool());
        assert!(scroll.CurrentVerticallyScrollable()?.as_bool());
        assert_eq!(results.GetCurrentSelection()?.Length()?, 1);
        let first = w.GetFirstChildElement(&list)?;
        let second = w.GetNextSiblingElement(&first)?;
        let last = w.GetLastChildElement(&list)?;
        assert_eq!(first.CurrentControlType()?, UIA_ListItemControlTypeId);
        assert!(uia
            .CompareElements(&w.GetParentElement(&first)?, &list)?
            .as_bool());
        println!(
            "Picker.List={} first={} last={}",
            list.CurrentItemStatus()?,
            first.CurrentName()?,
            last.CurrentName()?
        );
        let pos: IUIAutomationElement4 = second.cast()?;
        assert_eq!(pos.CurrentPositionInSet()?, 2);
        assert!(pos.CurrentSizeOfSet()? > 10);
        let select: IUIAutomationSelectionItemPattern =
            second.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
        select.Select()?;
        second.SetFocus()?;
        assert!(second.CurrentHasKeyboardFocus()?.as_bool());
        assert!(select.CurrentIsSelected()?.as_bool());
        assert!(uia
            .CompareElements(&second, &results.GetCurrentSelection()?.GetElement(0)?)?
            .as_bool());
        assert!(uia
            .CompareElements(&list, &select.CurrentSelectionContainer()?)?
            .as_bool());
        let bounds = second.CurrentBoundingRectangle()?;
        assert!(bounds.right > bounds.left && bounds.bottom > bounds.top);
        assert!(last.CurrentIsOffscreen()?.as_bool());
        let reveal: IUIAutomationScrollItemPattern =
            last.GetCurrentPatternAs(UIA_ScrollItemPatternId)?;
        reveal.ScrollIntoView()?;
        assert_eq!(scroll.CurrentVerticalScrollPercent()?, 100.);
        assert!(!last.CurrentIsOffscreen()?.as_bool());
        scroll.SetScrollPercent(UIA_ScrollPatternNoScroll, 0.)?;
        assert_eq!(scroll.CurrentVerticalScrollPercent()?, 0.);
        phase("Scroll");
        println!("Picker.Scroll=OK");
        value.SetValue(&BSTR::from("한글🙂\r\n"))?;
        assert_eq!(value.CurrentValue()?.to_string(), "한글🙂");
        assert_eq!(results.GetCurrentSelection()?.Length()?, 0);
        assert!(w.GetFirstChildElement(&list).is_err());
        assert!(select.Select().is_err(), "filtered-out row must be stale");
        assert_eq!(
            list.CurrentItemStatus()?.to_string(),
            "No matching commands"
        );
        value.SetValue(&BSTR::from("Outline"))?;
        let row = w.GetFirstChildElement(&list)?;
        assert_eq!(row.CurrentName()?.to_string(), "Outline");
        assert_eq!(row.CurrentAcceleratorKey()?.to_string(), "Ctrl+Shift+O");
        // This result still exists after its rank changes.
        let run: IUIAutomationInvokePattern = row.GetCurrentPatternAs(UIA_InvokePatternId)?;
        value.SetValue(&BSTR::default())?;
        assert_eq!(row.CurrentName()?.to_string(), "Outline");
        println!("Picker.Filter=OK");
        phase("CommandFilter");
        events.verify();
        phase("Events");
        run.Invoke()?;
        phase("OutlinePosted");
        wait(|| {
            picker(&w, root)
                .and_then(|(_, l)| l.CurrentName())
                .is_ok_and(|name| name == "Headings")
        });
        assert!(value.SetValue(&BSTR::from("stale")).is_err());
        let (edit, list) = picker(&w, root)?;
        let query: IUIAutomationValuePattern = edit.GetCurrentPatternAs(UIA_ValuePatternId)?;
        assert!(query.CurrentValue()?.is_empty());
        phase("Headings");
        query.SetValue(&BSTR::from("relations"))?;
        phase("HeadingFilter");
        let row = w.GetFirstChildElement(&list)?;
        phase("HeadingRow");
        assert_eq!(row.CurrentName()?.to_string(), "Relationships");
        let pos: IUIAutomationElement4 = row.cast()?;
        assert_eq!(pos.CurrentPositionInSet()?, 1);
        assert_eq!(pos.CurrentSizeOfSet()?, 1);
        assert_eq!(pos.CurrentLevel()?, 2);
        let run: IUIAutomationInvokePattern = row.GetCurrentPatternAs(UIA_InvokePatternId)?;
        phase("HeadingInvoke");
        run.Invoke()?;
        phase("HeadingPosted");
        wait(|| picker(&w, root).is_err());
        let head = doc.GetSelection()?.GetElement(0)?;
        let position = super::offset_of(&doc.DocumentRange()?, &head)?;
        let target = source[..source.find("Relationships").unwrap()]
            .encode_utf16()
            .count();
        assert_eq!(position, target, "heading activation moved the caret");
        assert_eq!(doc.DocumentRange()?.GetText(-1)?.to_string(), source);
        events.invoked();
        phase("Invoked");
        old.Select()?;
        println!("Picker.Heading={position}");
        assert!(!document.CurrentIsReadOnly()?.as_bool());
        println!("Pickers=OK");
        phase("Restored");
        drop(events);
        phase("Unsubscribed");
    }
    Ok(())
}
