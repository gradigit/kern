# KU-win-043 brief

## Objective
Expose the Windows editor to UI Automation so screen readers and assistive tools can read it: handle `WM_GETOBJECT` (UIA root), provide a minimal but real document provider (fragment root with Name/ControlType/IsKeyboardFocusable, a Value/Text pattern returning the document text, selection/caret ranges, and focus/text-change events), and validate it with a UIA client on the real Windows host.

## Why
Accessibility is a production-grade gap: a custom-drawn editor is invisible to assistive technology without a UIA provider. The Windows host is available, so the provider can be validated programmatically with `UIAutomationClient` rather than only type-checked.

## Non-goals
- No full `ITextRangeProvider` editing (selection via UIA can be read-only in v1).
- No Narrator/NVDA manual session required for acceptance (the UIA client probe is the gate); document that manual screen-reader testing is a follow-up.
- No UIA for the overlays/settings sheet in v1 (document).

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `windows/LIMITATIONS.md`, `.swarm/units/KU-win-043/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - provider logic over an abstraction (document text, selection, focus) with unit tests: name, control type, keyboard focusability, value/text retrieval, selection range (anchor/active), caret offset, empty document, text-change notification triggers;
  - the UIA plumbing is feature-gated and falls back to the old behavior on failure (never panics).
- AC-4: On the real Windows host, a PowerShell `UIAutomationClient` probe launched against the running app reports: the element's Name and ControlType are a Document, the Text/Value pattern returns the document text prefix, and the selection/caret match the editor state after a click/keyboard move. Capture the probe output in the report.
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-043/build/report.md` with the provider design, the patterns implemented, the UIA probe output, and limitations.
