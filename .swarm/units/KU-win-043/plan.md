# KU-win-043 plan

## Approach A (chosen)
- `kern-shell/src/uia.rs` (`cfg(windows)`): implement `IRawElementProviderSimple`, `IValueProvider`, and `ITextProvider`/`ITextRangeProvider` (minimal document range: `GetText`, `GetSelection`, caret range, `CompareEndpoints`), a fragment root created for the main HWND, returned from `WM_GETOBJECT` with `UIA_ROOT_OBJECT_ID` via `UiaReturnRawElementProvider`.
- A pure `A11ySnapshot { text, anchor, active, focused }` produced from `App` (unit-tested); the COM provider reads it behind a shared lock.
- Raise events on focus, selection change, and text change (`UiaRaiseAutomationEvent` / `UiaRaiseTextEditTextChangedEvent` or `NotifyWinEvent(EVENT_OBJECT_...)` as available in the `windows` crate).
- Feature-gate the UIA APIs; on any COM failure return the default handling (never panic).
- Validate with a PowerShell UIA probe: `AutomationElement.FromHandle($hwnd)`, read `Current.Name`, `Current.ControlType`, `GetCurrentPattern(TextPattern)`, `DocumentRange.GetText(-1)`, `GetSelection()`.

## Approach B (rejected for v1)
- Full editable `ITextRangeProvider` with `ReplaceRange`/`SetValue` (screen-reader editing): much larger, and a read-only document is a meaningful first step.

## Risks
- COM threading: UIA calls arrive on the UI thread via WM_GETOBJECT; the provider must be apartment-correct and re-entrant-safe.
- `windows` crate feature names for UIA (`Win32_UI_Accessibility`, `Win32_System_Com`).
- HWND lifetime: provider must not outlive the window.
- The UIA client probe may need a STA thread in PowerShell.
- Text length: UIA expects the full document text; cap or stream for huge documents (document the policy).

## Rollback
Feature-gate + revert; WM_GETOBJECT returns default when disabled.
