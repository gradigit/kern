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

    let hwnd: isize = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse().ok())
        .expect("usage: uia_probe <hwnd decimal>");
    // SAFETY: the probe process initializes COM itself and only calls COM
    // APIs with live objects it owns.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let element: IUIAutomationElement = uia.ElementFromHandle(HWND(hwnd as *mut _))?;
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

#[cfg(not(windows))]
fn main() {
    println!("the UIA probe runs on Windows only");
}
