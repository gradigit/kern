//! A native UI Automation client probe for the Win32 host.
//!
//! Connects to a running `kern-shell` window and reads the accessible element
//! and its Text/Value patterns through the COM client API (`IUIAutomation`),
//! printing every call's result. Unlike the managed `UIAutomationClient`
//! wrapper this reports the raw HRESULT of a failing call, which is what a
//! provider bug needs.
//!
//! Run it on Windows against a running app:
//!
//! ```text
//! cargo run --example uia_probe -- <hwnd decimal>
//! ```

#[cfg(windows)]
#[path = "uia_probe/controls.rs"]
mod controls;
#[cfg(windows)]
#[path = "uia_probe/listeners.rs"]
mod listeners;
#[cfg(windows)]
#[path = "uia_probe/picker.rs"]
mod picker;
#[cfg(windows)]
#[path = "uia_probe/ranges.rs"]
mod ranges;
#[cfg(windows)]
#[path = "uia_probe/sidebar.rs"]
mod sidebar;
#[cfg(windows)]
#[path = "uia_probe/tasks.rs"]
mod tasks;

/// Separate process startup and COM teardown from actual provider calls.
/// A partial report still identifies the last successful client operation.
#[cfg(windows)]
fn phase(name: &str) {
    use std::{io::Write, sync::OnceLock, time::Instant};
    static START: OnceLock<Option<Instant>> = OnceLock::new();
    if let Some(start) = START.get_or_init(|| {
        std::env::args()
            .any(|a| matches!(a.as_str(), "--pickers" | "--recent-picker"))
            .then(Instant::now)
    }) {
        println!("ElapsedMs.{}={}", name, start.elapsed().as_millis());
        std::io::stdout().flush().unwrap();
    }
}

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
        IUIAutomationTextPattern2, IUIAutomationValuePattern, TextPatternRangeEndpoint_End,
        TextPatternRangeEndpoint_Start, TextUnit_Character, UIA_TextPattern2Id, UIA_TextPatternId,
        UIA_ValuePatternId,
    };

    phase("Started");
    let hwnd: isize = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse().ok())
        .expect("usage: uia_probe <hwnd decimal>");
    // SAFETY: the probe process initializes COM itself and only calls COM
    // APIs with live objects it owns.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: balance initialization on this thread after
                // all COM interface variables below have gone out of scope.
                unsafe {
                    phase("Released");
                    windows::Win32::System::Com::CoUninitialize();
                    phase("Uninitialized");
                }
            }
        }
        let _apartment = Apartment;
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        phase("Client");
        let element: IUIAutomationElement = uia.ElementFromHandle(HWND(hwnd as *mut _))?;
        phase("Window");
        if let Some(index) = std::env::args().position(|arg| arg == "--controls") {
            let group = std::env::args().nth(index + 1).expect("control group");
            if group == "tasks" {
                return tasks::check(&uia, &element);
            }
            return controls::check(&uia, &element, &group);
        }
        if std::env::args().any(|arg| arg == "--code-headers") {
            use windows::Win32::UI::Accessibility::{
                IUIAutomationInvokePattern, TreeScope_Children, UIA_ButtonControlTypeId,
                UIA_InvokePatternId,
            };
            let text: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId)?;
            let children = text.DocumentRange()?.GetChildren()?;
            println!("CodeChildren={}", children.Length()?);
            let controls = element.FindAll(TreeScope_Children, &uia.CreateTrueCondition()?)?;
            for n in 0..controls.Length()? {
                let row = controls.GetElement(n)?;
                if row.CurrentControlType()? != UIA_ButtonControlTypeId
                    || !row
                        .CurrentAutomationId()?
                        .to_string()
                        .starts_with("KernCopyCode")
                {
                    continue;
                }
                let _: IUIAutomationInvokePattern = row.GetCurrentPatternAs(UIA_InvokePatternId)?;
                let rect = row.CurrentBoundingRectangle()?;
                assert!(
                    rect.right > rect.left
                        && rect.bottom > rect.top
                        && !row.CurrentIsOffscreen()?.as_bool()
                );
                let source = text.RangeFromChild(&row)?.GetText(-1)?.to_string();
                let name = row.CurrentName()?.to_string();
                println!("CodeButton={name}");
                let lang = name.strip_prefix("Copy code — ").unwrap();
                if source.starts_with(&format!("~~~{lang} other\nlast one\n~~~")) {
                    assert!(children.Length()? > 0);
                    println!("CodeRange={lang}");
                    return Ok(());
                }
            }
            panic!("Missing Copy button or its code range");
        }
        if let Some((i, menu)) = std::env::args()
            .enumerate()
            .find(|(_, arg)| matches!(arg.as_str(), "--spelling-menu" | "--code-menu"))
        {
            use windows::Win32::UI::Accessibility::{
                IUIAutomationInvokePattern, TreeScope_Descendants, UIA_InvokePatternId,
                UIA_MenuItemControlTypeId,
            };
            // Target only the native menu of the disposable test process.
            let process = std::env::args().nth(i + 1).unwrap().parse::<i32>().unwrap();
            assert_eq!(element.CurrentProcessId()?, process);
            assert_eq!(element.CurrentClassName()?.to_string(), "#32768");
            let items = element.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition()?)?;
            println!("Popup elements={}", items.Length()?);
            for n in 0..items.Length()? {
                let row = items.GetElement(n)?;
                if row.CurrentControlType()? != UIA_MenuItemControlTypeId {
                    continue;
                }
                assert_eq!(row.CurrentProcessId()?, process);
                let label = row.CurrentName()?.to_string();
                if menu == "--code-menu" {
                    if let Some(language) = label.strip_prefix("Copy code — ") {
                        // Avoid replacing the interactive user's clipboard.
                        let _: IUIAutomationInvokePattern =
                            row.GetCurrentPatternAs(UIA_InvokePatternId)?;
                        println!("CopyCode={language}");
                        return Ok(());
                    }
                } else if label == "spelling" {
                    let action: IUIAutomationInvokePattern =
                        row.GetCurrentPatternAs(UIA_InvokePatternId)?;
                    action.Invoke()?;
                    println!("Spelling=invoked");
                    return Ok(());
                }
            }
            panic!("Expected menu item missing from {menu}");
        }
        if let Some(i) = std::env::args().position(|arg| arg == "--sidebar") {
            let mut args = std::env::args().skip(i + 1);
            let list = args.next().unwrap().parse::<isize>().unwrap();
            let select = args.next().unwrap();
            let side = uia.ElementFromHandle(HWND(list as *mut _))?;
            assert_eq!(side.CurrentProcessId()?, element.CurrentProcessId()?);
            if std::env::args().any(|a| a == "--prepend-heading") {
                let value: IUIAutomationValuePattern =
                    element.GetCurrentPatternAs(UIA_ValuePatternId)?;
                let old = value.CurrentValue()?.to_string();
                assert_eq!(
                    old,
                    "# Alpha\n\nFirst\n\n### **Beta**\n\n> ## Gamma\n\n\t## Code, absent from the outline\n"
                );
                value.SetValue(&windows::core::BSTR::from(format!("# Added\n\n{old}")))?;
            }
            sidebar::exercise(&uia, &side, &select)?;
        }
        if std::env::args().any(|arg| arg == "--measure-ranges") {
            let text: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId)?;
            return measure_ranges(&text, &element);
        }
        if std::env::args().any(|arg| arg == "--watch-close") {
            use std::io::Write;
            let value: IUIAutomationValuePattern =
                element.GetCurrentPatternAs(UIA_ValuePatternId)?;
            let text: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId)?;
            let range = text.DocumentRange()?;
            let original = range.GetText(-1)?.to_string();
            assert!(matches!(original.as_str(), "Edited two" | ""));
            assert!(!value.CurrentIsReadOnly()?.as_bool());
            println!("Watching=OK");
            std::io::stdout().flush().unwrap();
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "closed");
            if let Ok(s) = range.GetText(1) {
                assert!(s.is_empty());
            }
            assert!(range.Select().is_err());
            assert!(value.SetValue(&windows::core::BSTR::from("stale")).is_err());
            println!("Disconnected=OK");
            return Ok(());
        }
        if std::env::args().any(|arg| arg == "--exercise-accessibility") {
            exercise_accessibility(&element)?;
        }
        if std::env::args().any(|arg| arg == "--recent-picker") {
            picker::recent(&uia, &element)?;
        }
        if std::env::args().any(|arg| arg == "--pickers") {
            picker::exercise(&uia, &element)?;
        }
        if std::env::args().any(|arg| arg == "--directions") {
            exercise_directions(&element)?;
        }
        phase("Document");
        println!("Name={:?}", element.CurrentName()?);
        println!("ControlType={:?}", element.CurrentControlType()?);
        println!(
            "IsKeyboardFocusable={:?}",
            element.CurrentIsKeyboardFocusable()?
        );
        println!("HasKeyboardFocus={:?}", element.CurrentHasKeyboardFocus()?);
        match element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            Ok(value) => println!(
                "Value={:?} ReadOnly={:?}",
                value.CurrentValue()?,
                value.CurrentIsReadOnly()?
            ),
            Err(error) => println!("ValuePattern=ERR {error:?}"),
        }
        let text: IUIAutomationTextPattern =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)?;
        let document = text.DocumentRange()?;
        // TextPattern2 is a distinct pattern id: it carries the caret range.
        match element.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id) {
            Ok(text2) => {
                let mut active = windows::core::BOOL(0);
                let caret = text2.GetCaretRange(&mut active)?;
                println!(
                    "TextPattern2=OK Caret.Active={:?} Caret.Text={:?} Caret.Offset={:?}",
                    active,
                    caret.GetText(-1)?,
                    offset_of(&document, &caret)?
                );
            }
            Err(error) => println!("TextPattern2=ERR {error:?}"),
        }
        if std::env::args().any(|arg| arg == "--geometry") {
            use windows::Win32::Foundation::POINT;
            use windows::Win32::System::Ole::{
                SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetUBound,
            };
            let visible = text.GetVisibleRanges()?;
            assert!(visible.Length()? > 0);
            let rows = visible.GetElement(0)?;
            let rectangles = rows.GetBoundingRectangles()?;
            let length = SafeArrayGetUBound(rectangles, 1)? + 1;
            assert!(length >= 4 && length % 4 == 0);
            let mut first = [0_f64; 4];
            for (i, value) in first.iter_mut().enumerate() {
                SafeArrayGetElement(rectangles, &(i as i32), (value as *mut f64).cast())?;
            }
            SafeArrayDestroy(rectangles)?;
            assert!(first[2] > 0. && first[3] > 0.);
            let at = text.RangeFromPoint(POINT {
                x: first[0].round() as i32,
                y: (first[1] + first[3] * 0.5).round() as i32,
            })?;
            assert_eq!(at.GetText(-1)?.len(), 0);
            assert!(
                at.CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &rows,
                    TextPatternRangeEndpoint_Start
                )? >= 0
            );
            assert!(
                at.CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &rows,
                    TextPatternRangeEndpoint_End
                )? <= 0
            );
            println!("Geometry=OK Rectangles={} First={first:?}", length / 4);
        }
        let document_text = document.GetText(-1)?;
        let preview: String = document_text.to_string().chars().take(40).collect();
        println!("DocumentText.len={} {preview:?}", document_text.len());
        println!(
            "Document.Length={:?}",
            document.CompareEndpoints(
                TextPatternRangeEndpoint_End,
                &document,
                TextPatternRangeEndpoint_Start
            )?
        );
        let selection = text.GetSelection()?;
        println!("Selection.Length={:?}", selection.Length()?);
        let range = selection.GetElement(0)?;
        println!("Selection.Text={:?}", range.GetText(-1)?);
        println!("Selection.Offset={:?}", offset_of(&document, &range)?);
        println!(
            "Selection.EndOffset={:?}",
            end_offset_of(&document, &range)?
        );
        println!(
            "Selection.Start.Cmp={:?}",
            range.CompareEndpoints(
                TextPatternRangeEndpoint_Start,
                &document,
                TextPatternRangeEndpoint_Start
            )?
        );
        println!(
            "Selection.End.Cmp={:?}",
            range.CompareEndpoints(
                TextPatternRangeEndpoint_End,
                &document,
                TextPatternRangeEndpoint_Start
            )?
        );
        let clone = range.Clone()?;
        println!(
            "Clone.Compare={:?}",
            clone.CompareEndpoints(
                TextPatternRangeEndpoint_Start,
                &range,
                TextPatternRangeEndpoint_Start
            )?
        );
        println!("Selection.Move(3)={:?}", range.Move(TextUnit_Character, 3)?);
        println!("Selection.Moved.Text={:?}", range.GetText(-1)?);
        println!("Probe=OK");
        phase("Verified");
    }
    Ok(())
}

/// Exercise both reading directions against live COM ranges and the
/// system's screen coordinates. Only invoked for the disposable sample.
#[cfg(windows)]
fn exercise_directions(
    element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
) -> windows::core::Result<()> {
    use windows::core::BSTR;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetUBound};
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, IUIAutomationValuePattern, TextPatternRangeEndpoint_End,
        TextPatternRangeEndpoint_Start, UIA_TextPatternId, UIA_ValuePatternId,
    };
    // SAFETY: COM was initialized on this thread. Each array is owned
    // by this caller, copied before destruction and never reused.
    unsafe {
        let value: IUIAutomationValuePattern = element.GetCurrentPatternAs(UIA_ValuePatternId)?;
        assert!(value
            .CurrentValue()?
            .to_string()
            .starts_with("# Field notes\n"));
        let raw = include_str!("../tests/common/directions.md").replace('\r', "");
        value.SetValue(&BSTR::from(raw))?;
        let text: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId)?;
        let document = text.DocumentRange()?;
        let first = document.FindText(&BSTR::from("ש"), false, false)?;
        first.ScrollIntoView(true)?;
        for (key, expected) in [("ש", 1), ("b א", 2), ("14:30", 1)] {
            let found = document.FindText(&BSTR::from(key), false, false)?;
            let rectangles = found.GetBoundingRectangles()?;
            let n = SafeArrayGetUBound(rectangles, 1)? + 1;
            let mut rect = [0_f64; 4];
            if n >= 4 {
                for (i, v) in rect.iter_mut().enumerate() {
                    SafeArrayGetElement(rectangles, &(i as i32), (v as *mut f64).cast())?;
                }
            }
            SafeArrayDestroy(rectangles)?;
            assert_eq!(n, expected * 4, "{key:?} bounds");
            if key == "ש" {
                assert!(rect[2] > 3.);
                for (x, offset) in [(rect[0] + 1., 1), (rect[0] + rect[2] - 1., 0)] {
                    let point = POINT {
                        x: x.round() as i32,
                        y: (rect[1] + rect[3] * 0.5).round() as i32,
                    };
                    let at = text.RangeFromPoint(point)?;
                    assert_eq!(offset_of(&document, &at)?, offset);
                }
            }
        }
        first.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            &document,
            TextPatternRangeEndpoint_Start,
        )?;
        first.Select()?;
        println!("Directions=OK");
    }
    Ok(())
}

/// Exercise the throwaway sample in test-ui-windows.ps1 through the
/// system UIA proxy. The normal probe only reads the target document.
#[cfg(windows)]
fn exercise_accessibility(
    element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
) -> windows::core::Result<()> {
    use windows::core::BSTR;
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, IUIAutomationValuePattern, TextPatternRangeEndpoint_End,
        TextPatternRangeEndpoint_Start, UIA_TextPatternId, UIA_ValuePatternId,
    };
    // SAFETY: COM is initialized by main and all strings/ranges are owned
    // for the duration of their calls.
    unsafe {
        let value: IUIAutomationValuePattern = element.GetCurrentPatternAs(UIA_ValuePatternId)?;
        assert!(value
            .CurrentValue()?
            .to_string()
            .starts_with("# Field notes\n"));
        assert!(!value.CurrentIsReadOnly()?.as_bool());
        let raw = format!(
            "**Kern** 한🙂\n\n{}outside\n\n{}end",
            "row\n\n".repeat(1300),
            "tail\n\n".repeat(80)
        );
        value.SetValue(&BSTR::from(raw.replace('\n', "\r\n")))?;
        assert_eq!(value.CurrentValue()?.to_string(), raw);
        let text: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId)?;
        let document = text.DocumentRange()?;
        let selected = document.FindText(&BSTR::from("한🙂"), false, false)?;
        let far = document.FindText(&BSTR::from("outside"), false, false)?;
        let point = selected.Clone()?;
        point.MoveEndpointByRange(
            TextPatternRangeEndpoint_Start,
            &selected,
            TextPatternRangeEndpoint_End,
        )?;
        point.Select()?;
        let caret = text.GetSelection()?.GetElement(0)?;
        assert_eq!(caret.GetText(-1)?.len(), 0);
        assert_eq!(offset_of(&document, &caret)?, 12);
        selected.Select()?;
        for top in [true, false] {
            far.ScrollIntoView(top)?;
            let rows = text.GetVisibleRanges()?.GetElement(0)?;
            assert!(rows.GetText(-1)?.to_string().contains("outside"));
            let stayed = text.GetSelection()?.GetElement(0)?;
            assert_eq!(stayed.GetText(-1)?.to_string(), "한🙂");
        }
        selected.ScrollIntoView(true)?;
        assert!(text
            .GetVisibleRanges()?
            .GetElement(0)?
            .GetText(-1)?
            .to_string()
            .contains("한🙂"));
        println!("Exercise=OK");
    }
    Ok(())
}

/// The UTF-16 offset of `range`'s start in `document`: a clone of the
/// document with its end moved onto the range's start, measured by its text.
#[cfg(windows)]
fn offset_of(
    document: &windows::Win32::UI::Accessibility::IUIAutomationTextRange,
    range: &windows::Win32::UI::Accessibility::IUIAutomationTextRange,
) -> windows::core::Result<usize> {
    use windows::Win32::UI::Accessibility::{
        TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
    };

    // SAFETY: both ranges are live COM objects the caller owns.
    unsafe {
        let prefix = document.Clone()?;
        prefix.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            range,
            TextPatternRangeEndpoint_Start,
        )?;
        Ok(prefix.GetText(-1)?.to_string().encode_utf16().count())
    }
}

/// The UTF-16 offset of `range`'s end in `document`, measured the same way.
#[cfg(windows)]
fn end_offset_of(
    document: &windows::Win32::UI::Accessibility::IUIAutomationTextRange,
    range: &windows::Win32::UI::Accessibility::IUIAutomationTextRange,
) -> windows::core::Result<usize> {
    use windows::Win32::UI::Accessibility::TextPatternRangeEndpoint_End;

    // SAFETY: both ranges are live COM objects the caller owns.
    unsafe {
        let prefix = document.Clone()?;
        prefix.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            range,
            TextPatternRangeEndpoint_End,
        )?;
        Ok(prefix.GetText(-1)?.to_string().encode_utf16().count())
    }
}

/// Read-only measurement. No document contents are printed in this mode.
#[cfg(windows)]
fn measure_ranges(
    text: &windows::Win32::UI::Accessibility::IUIAutomationTextPattern,
    element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
) -> windows::core::Result<()> {
    use std::time::Instant;
    use windows::Win32::UI::Accessibility::{IUIAutomationValuePattern, UIA_ValuePatternId};
    use windows::Win32::UI::Accessibility::{
        TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character,
        TextUnit_Line, TextUnit_Word,
    };
    // SAFETY: the caller initialized COM and retains the pattern.
    unsafe {
        let doc = text.DocumentRange()?;
        let at = doc.Clone()?;
        let mut results = Vec::new();
        for unit in [TextUnit_Character, TextUnit_Word, TextUnit_Line] {
            let mut ms = [0.0f64; 9];
            for elapsed in &mut ms {
                at.MoveEndpointByRange(
                    TextPatternRangeEndpoint_Start,
                    &doc,
                    TextPatternRangeEndpoint_End,
                )?;
                let start = Instant::now();
                let moved = at.Move(unit, -1)?;
                *elapsed = start.elapsed().as_secs_f64() * 1000.0;
                assert_eq!(moved, -1);
                at.MoveEndpointByRange(
                    TextPatternRangeEndpoint_End,
                    &doc,
                    TextPatternRangeEndpoint_End,
                )?;
            }
            ms.sort_by(f64::total_cmp);
            results.push(ms[ms.len() / 2]);
        }
        at.MoveEndpointByRange(
            TextPatternRangeEndpoint_Start,
            &doc,
            TextPatternRangeEndpoint_End,
        )?;
        assert_eq!(at.Move(TextUnit_Character, -1)?, -1);
        at.ExpandToEnclosingUnit(TextUnit_Character)?;
        let last = at.GetText(-1)?;
        assert!(!last.is_empty());
        let start = Instant::now();
        let found = doc.FindText(&last, true, false)?;
        results.push(start.elapsed().as_secs_f64() * 1000.0);
        assert!(at.Compare(&found)?.as_bool());
        let start = Instant::now();
        let all = doc.GetText(-1);
        results.push(start.elapsed().as_secs_f64() * 1000.0);
        let mut status = 0;
        let mut chunk_ms = 0.0;
        let len = match all {
            Ok(value) => value.len(),
            Err(error) => {
                // Keep the full read failure visible in the report. A
                // separate measurement checks whether bounded reads work.
                status = error.code().0;
                eprintln!("GetText(-1) failed for the whole document: {error:?}");
                let started = Instant::now();
                let len = ranges::chunks(&doc, |_| {})?;
                chunk_ms = started.elapsed().as_secs_f64() * 1000.0;
                len
            }
        };
        assert!(len > 0);
        let verification = if let Some(path) = std::env::args_os().nth(3) {
            let value: IUIAutomationValuePattern =
                element.GetCurrentPatternAs(UIA_ValuePatternId)?;
            let verified = ranges::verify(&doc, &value, std::path::Path::new(&path))?;
            format!(",{verified}")
        } else {
            String::new()
        };
        println!(
            "{},{status:#x},{len},{chunk_ms:.6}{verification}",
            results
                .iter()
                .map(|n| format!("{n:.6}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        Ok(())
    }
}

#[cfg(not(windows))]
fn main() {
    println!("the UIA probe runs on Windows only");
}
