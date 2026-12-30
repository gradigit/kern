//! Read the native virtual list in the UI test and select a heading using
//! the Windows provider for SysListView32.
use windows::core::Result;
use windows::Win32::UI::Accessibility::*;

pub(super) fn exercise(
    uia: &IUIAutomation,
    list: &IUIAutomationElement,
    select: &str,
) -> Result<()> {
    // SAFETY: the caller holds the COM apartment and both interfaces.
    unsafe {
        assert_eq!(list.CurrentClassName()?.to_string(), "SysListView32");
        let caption = list.CurrentName()?.to_string();
        assert_eq!(caption.trim(), "Headings");
        println!("SidebarName={}", caption.trim());
        let walker = uia.ControlViewWalker()?;
        let mut row = walker.GetFirstChildElement(list)?;
        let mut labels = Vec::new();
        let mut selected = String::new();
        loop {
            let name = row.CurrentName()?.to_string();
            let name = name.trim();
            if let Ok(pattern) = row.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                UIA_SelectionItemPatternId,
            ) {
                labels.push(name.to_string());
                if name == select {
                    pattern.Select()?;
                }
                if pattern.CurrentIsSelected()?.as_bool() {
                    selected = name.to_string();
                }
            }
            let Ok(next) = walker.GetNextSiblingElement(&row) else {
                break;
            };
            row = next;
        }
        println!("Sidebar={}", labels.join("|"));
        println!("SidebarSelected={selected}");
    }
    Ok(())
}
