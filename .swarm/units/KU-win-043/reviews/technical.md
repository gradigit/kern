# KU-win-043 technical review

Technical review of the UI Automation accessibility provider in `windows/crates/kern-shell`
(`a11y.rs`, `uia.rs`, `win32.rs` bridge, `examples/uia_probe.rs`). This host is Linux, so the
Windows-only code was reviewed by reading it plus the checked-in native evidence; it was not
executed here.

Gates re-run on this tree (the only two permitted by the review brief):

- `cargo test -p kern-shell --lib a11y` -> `12 passed; 0 failed` (all `a11y::tests`).
- `cargo clippy -p kern-shell --all-targets -- -D warnings` -> clean.

The full workspace suite was not run. The native Windows results below are quoted from
`build/gates/windows-test-shell-lib.log` (`175 passed; 0 failed; 1 ignored`, including the five
`uia::tests`) and `build/uia-probe.log`, not reproduced here.

## Findings

### F-TR-001 - Document replacement can leave stale text in the shared snapshot (moderate, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:158`, `uia.rs:173-190`;
  `windows/crates/kern-shell/src/app.rs:1141-1147`, `app.rs:3624-3625`;
  `windows/crates/kern-core/src/block_index.rs:225`, `block_index.rs:563`.
- Expected: replacing the document (open / new) always republishes the text to the provider;
  the bridge's "did the text change" answer is document-scoped.
- Actual: change detection compares `app.state().index().revision()` against
  `bridge.revision`. `BlockIndex::new` starts at revision 0, and `open_decoded` /
  `new_document` install a brand-new `EditorState`/`BlockIndex`. After the bridge has seen one
  fresh document (revision 0), opening another fresh document also reports revision 0, so
  `text_changed` is false and the snapshot keeps the previous document's text (selection and
  focus are still updated). Concrete sequence: attach a UIA client, open file B (no edits),
  open file C -> the provider still serves B's text. `App::generation` (`app.rs:3576-3578`) is
  bumped on exactly these replacements but is private and unused here.
- Fix: key the bridge on document identity as well as revision - store
  `(app.generation(), revision)` (add a public `generation()` accessor) or reset the bridge on
  replacement - and treat a generation change as `text_changed`.

### F-TR-002 - `Err(Error::empty())` does not produce the documented `S_OK` + null out pointer (moderate, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:265-275` (`GetPatternProvider`, comment at
  272-273), `uia.rs:299-303` (`HostRawElementProvider`), `uia.rs:329-340`,
  `uia.rs:357-364`, `uia.rs:477-485`, `uia.rs:505`; generated ABI in
  `windows 0.61.3`, `src/Windows/Win32/UI/Accessibility/mod.rs:4371-4381`.
- Expected (UIA provider contract): for an unsupported pattern/host, return `S_OK` **and set
  the out pointer to null**.
- Actual: the windows-rs generated vtable glue on `Err` only returns `err.into()`; it never
  writes the out parameter (verified in the generated source above). `Error::empty()` is
  `HRESULT(0)`, so the method returns `S_OK` with the caller's out pointer untouched. It looks
  null only because windows-rs clients pre-zero the slot (`mod.rs:4317-4320`); a
  non-defensive caller (e.g. UIAutomationCore asking for a pattern the element does not
  support) can read an uninitialized interface pointer. The in-code comment claiming the ABI
  leaves it null is wrong.
- Fix: at minimum correct the comment and document the caller-pre-zero assumption. A real fix
  needs an explicitly null interface, which windows-core 0.61 cannot express
  (`IUnknown(NonNull<c_void>)`), so either return an error HRESULT that the UIA core maps to
  "pattern not available" (`UIA_E_NOTSUPPORTED` / `E_NOINTERFACE` - verify on the host) or add
  a raw vtable shim for these methods. Add a probe step that queries an unsupported pattern
  through `IUIAutomation` to validate the behaviour.

### F-TR-003 - `GetSelection` can return an inverted range (low, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:305-317`; `a11y.rs:89-97`.
- Expected: UIA text ranges are ordered (`Start <= End`); the active end of the selection is
  exposed through `ITextProvider2::GetCaretRange`.
- Actual: the span is built as `TextSpan::new(anchor_utf16, active_utf16)`. For a backwards
  selection (anchor > active, e.g. Shift+Left) the returned range's Start endpoint is after its
  End. `GetText` happens to normalize, but `CompareEndpoints(Start, ...)` and any client that
  assumes ordering see the anchor as the range start, and `Move` silently normalizes it.
- Fix: return `snapshot.range()` normalized in `GetSelection`; the caret stays available from
  `GetCaretRange`.

### F-TR-004 - UTF-16 arithmetic is linear per step; movement is O(n * count) on the UI thread (moderate, high)

- Evidence: `windows/crates/kern-shell/src/a11y.rs:187-200` (`utf16_to_byte` rescans from the
  text start), `a11y.rs:419-432` (`step_many` calls `step_one` per unit), `a11y.rs:435-467`,
  `a11y.rs:470-591` (each helper converts again).
- Expected: range operations stay usable for large documents (the report itself discusses
  multi-megabyte documents).
- Actual: every conversion is O(document), and `Move`/`MoveEndpointByUnit` convert once per
  unit. A 1 MB document with `Move(Character, 1000)` is roughly 10^9 character scans, on the
  UI thread (no `UseComThreading`), which can block the app while a screen reader walks text.
  `GetText` is also O(document) even for a small range at the end because both endpoints are
  converted from the start.
- Fix: build a UTF-16 <-> byte index once per snapshot revision (e.g. a `Vec<usize>` of char
  boundaries) or store the snapshot as UTF-16, and use it for every conversion; add a
  large-document benchmark.

### F-TR-005 - `uia_probe` example is not gated on the `uia` feature (low, high)

- Evidence: `windows/crates/kern-shell/examples/uia_probe.rs:15-25` (the `cfg(windows)` main
  imports `windows::Win32::UI::Accessibility`); `windows/crates/kern-shell/Cargo.toml:10-18`;
  no `[[example]]` section in `Cargo.toml`.
- Expected: `--no-default-features` (UIA off) still builds every target, as the report claims
  for the fallback.
- Actual: on Windows with `--no-default-features`, `Win32_UI_Accessibility` is not enabled (no
  other crate in `windows/` enables it), so the example fails to compile under `cargo test` or
  `cargo clippy --all-targets`. The report's "UIA off" gates only ran `cargo check -p kern-shell`
  (no examples), so this was not caught.
- Fix: add `[[example]] name = "uia_probe" required-features = ["uia"]` (or also cfg the example
  on the feature).

### F-TR-006 - Text materialization policy is a full copy per revision, with no cap (low, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:73` (`Shared` holds a `String`),
  `uia.rs:183-194` (`app.text()` on every revision change), `uia.rs:391-394` (a fresh BSTR per
  `Value`), `uia.rs:534-538`; acknowledged in `build/report.md:258-262` and
  `windows/LIMITATIONS.md:40-41`.
- Expected: a stated, bounded policy for large documents (the plan called this risk out).
- Actual: one full document copy in the snapshot plus a UTF-16 BSTR per `Value`/`GetText`
  call; every keystroke with a client attached costs an O(n) allocation on the UI thread, even
  if the client never reads the text. The policy is documented honestly, but there is no
  threshold or degradation.
- Fix: keep a cheap snapshot (the rope, or `Arc<str>`) in `A11ySnapshot` and materialize only
  inside `GetText`/`Value`, or add a documented size cap.

### F-TR-007 - Event coverage gaps and an untested event path (low, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:204-222`; `build/report.md:246-251` admits
  events were never observed by a real client.
- Expected: clients of every advertised pattern are notified; focus events describe the
  element that now has focus.
- Actual: (a) the Value pattern is advertised but a text change only raises
  `UIA_Text_TextChangedEventId`, not a `UIA_ValueValuePropertyId` property-changed event (or
  `EVENT_OBJECT_VALUECHANGE`), so a Value-only client keeps stale text; (b)
  `UIA_AutomationFocusChangedEventId` is raised on focus **loss** too, pointing at an element
  whose `HasKeyboardFocus` is now false; (c) `raise()` has no test or probe observation.
- Fix: raise the Value property change on text change; on focus loss raise a
  `UIA_HasKeyboardFocusPropertyId` property change instead of a focus-changed event; add at
  least a smoke test that the calls return without error.

### F-TR-008 - Managed-client crash attribution is plausible but stated more strongly than the evidence (low, medium)

- Evidence: `.swarm/units/KU-win-043/build/managed-client-crash.txt:31-37` ("The same failure is
  reported for Microsoft's own WPF sample"), `build/report.md:10-11`, `report.md:217-230`
  ("reproduced with Microsoft's own WPF sample", "known ... bug").
- Expected: claims match the evidence actually captured.
- Actual: the cdb stack (`LocalPatternProxy::QueryInterface` with IID `0xffffffff`) does
  support "the fault is in the client stack", and the document range working while array
  ranges fail is consistent with the linked .NET bug. But the WPF-sample statement is
  secondhand ("reported"), the issue link cannot be checked offline, and a provider-side
  lifetime problem in the one path only array ranges exercise (the SAFEARRAY element
  reference) is not conclusively excluded by the evidence.
- Fix: reword to "reported" unless it was actually reproduced; add a native test that takes
  the selection array, destroys the array, and then calls methods on the returned range (and
  the visible-ranges array) to rule out element lifetime.

### F-TR-009 - `after_event` does not run for every app mutation, and the bridge is untested (low, high)

- Evidence: `windows/crates/kern-shell/src/win32.rs:447-462` (`WM_MOUSEWHEEL` calls
  `host.app.handle(...)` directly) vs `win32.rs:929-949` (`dispatch` is the only caller of
  `after_event`); `build/report.md:82-84` claims "after every app event".
- Expected: the published snapshot is current after any app state change.
- Actual: wheel events bypass the bridge. Harmless today (the wheel does not change text,
  selection or focus), but the invariant in the report is not true and a future wheel-driven
  selection change would leave the provider stale. `A11yHost::after_event` itself has no test
  (it lives in the Windows-only module, so the composition App -> snapshot -> tracker ->
  provider is only covered indirectly by the probe).
- Fix: route the wheel through `dispatch` (or call `after_event` there); add a test for the
  bridge (e.g. move `A11yHost` behind a small platform-neutral sink trait, or a native test).

### F-TR-010 - `range_array` leaks on a cast failure (low, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:660-680`, the `range.cast()?` at
  `uia.rs:669`.
- Expected: the comment says the array "is destroyed on every failure path".
- Actual: if the cast to `IUnknown` fails after the array was created, `?` returns without
  `SafeArrayDestroy`, leaking the array and the references already stored. Casting an
  interface to `IUnknown` cannot fail in practice, but the code and comment disagree.
- Fix: handle the cast error explicitly (destroy the array) or use a drop guard.

### F-TR-011 - "Nothing in this module panics" is not accurate (low, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:23-27`; `uia.rs:713-727` (`variant_bstr`);
  `uia.rs:391-394`, `uia.rs:534-538`. `BSTR::from(&str)` goes through
  `windows-strings`' `from_wide`, which panics with "allocation failed" when `SysAllocStringLen`
  returns null.
- Expected: the failure policy is stated precisely.
- Actual: malformed input cannot panic (offsets are clamped, poisoned locks recovered), but an
  allocation failure in BSTR construction panics.
- Fix: reword to "no panics on malformed input; allocation failure follows Rust's normal
  abort/panic behaviour", or handle allocation failure explicitly.

### F-TR-012 - Re-entrancy claim only covers the provider, not the `&mut Host` borrow (low, medium)

- Evidence: `windows/crates/kern-shell/src/win32.rs:934-943` (`after_event`, and therefore
  `raise()`, runs inside the `with_host` closure), `win32.rs:920-927` (`with_host` creates
  `&mut Host` from the raw pointer), `uia.rs:204-222` (`UiaRaiseAutomationEvent`).
- Expected: the comment "re-entering them from the event call is safe" holds.
- Actual: the provider callbacks are re-entrancy-safe (they only lock the snapshot, never the
  host, and no lock is held while raising), but a synchronous `WM_GETOBJECT` during event
  raising would call `with_host` again and alias `&mut Host` while `dispatch` still holds one -
  undefined behaviour by Rust's aliasing rules. Practical risk is low (cross-process UIA
  clients cannot pump the UI thread inside `dispatch`), but the safety argument is incomplete.
- Fix: move `raise()` out of the `with_host` borrow (e.g. return the changes and raise after),
  or make the a11y host reachable without a `&mut Host`.

### F-TR-013 - `GetVisibleRanges` returns the whole document and is not in LIMITATIONS (low, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:319-327`; `windows/LIMITATIONS.md:30-41`
  does not mention it.
- Expected: visible ranges describe what is on screen, or the limitation is documented with
  the others.
- Actual: the provider returns the document range, so a client reading "visible" text reads
  everything (and can force a large BSTR) on a large document.
- Fix: derive the viewport range from the scroll and line-height state (the app knows it), or
  add it to LIMITATIONS next to bounding rectangles and `RangeFromPoint`.

### F-TR-014 - Selection methods return `S_OK` while doing nothing (low, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:585-601`.
- Expected: `Select`/`AddToSelection`/`RemoveFromSelection`/`ScrollIntoView` either act or
  report `UIA_E_NOTSUPPORTED` (`AddToSelection`/`RemoveFromSelection` are not even meaningful
  with `SupportedTextSelection_Single`).
- Actual: all return `Ok(())`, so a client that uses `Select` to follow its reading position
  believes the selection moved when it did not.
- Fix: return `UIA_E_NOTSUPPORTED` (or `UIA_E_INVALIDOPERATION` for the multi-selection
  methods) until the write path exists, or wire `Select` to the app selection.

### F-TR-015 - The five native tests cover only part of the provider surface (low, high)

- Evidence: `windows/crates/kern-shell/src/uia.rs:729-932`; `build/report.md:152-165`.
- Expected: the provider's COM methods are exercised, at least once each, in the automated
  suite.
- Actual: covered are element properties, `DocumentRange`, `GetSelection` array bounds,
  `Compare`/`CompareEndpoints`/`Move`, `Value`/`IsReadOnly`/`SetValue` and cross-provider
  comparison. Not covered by any test: `GetCaretRange`, `GetVisibleRanges`,
  `ExpandToEnclosingUnit`, `FindText`, `MoveEndpointByUnit`, `MoveEndpointByRange`,
  `GetAttributeValue`, `GetEnclosingElement`, `GetChildren`, `GetBoundingRectangles`,
  `Clone`+`Compare` of the selection range contents, backwards selections, and the
  `WM_GETOBJECT` bridge. The probe adds several of these end to end (caret offset,
  `MoveEndpointByRange`, `Clone`), but the test suite itself is thinner than the interface
  list suggests.
- Fix: extend the native tests over the remaining methods (they are cheap in-process calls),
  especially the inverted selection and the caret range.

## Strengths

- The model/provider split is the right shape: `a11y.rs` is pure, platform-neutral and fully
  testable on Linux; the COM layer is a thin adapter. The 12 `a11y` tests are independent,
  each over its own `App`/text, and they cover surrogate pairs, empty documents, inverted
  ranges, clamping, unit movement and the tracker.
- Surrogate safety is handled consistently: every UTF-16 -> byte conversion snaps to a char
  boundary, so no provider method can split a pair (`a11y.rs:171-208`).
- Lifetime design is good: the provider holds no HWND, so it (and its ranges, which hold a
  strong `IRawElementProviderSimple` reference) safely outlives the window; the `Host` drop on
  `WM_DESTROY` cannot leave a dangling provider. The shared snapshot is an `Arc<Mutex<...>>`
  with poison recovery, and text is materialized outside the lock.
- COM/threading: the UI thread is initialized STA (`win32.rs:145-149`), the provider is created
  there, does not claim `UseComThreading`, and the windows-rs objects are agile; the mutable
  state is `Mutex`-protected, so AddRef/Release from other threads is sound.
- The element and its patterns are one COM object, which respects UIA's element identity
  requirement; `HostRawElementProvider` correctly returns null for a fragment root.
- `WM_GETOBJECT` is narrowly bridged: only `UiaRootObjectId` is intercepted, everything else
  (including the MSAA client id) falls back to `DefWindowProcW`; with the feature off the old
  behaviour is unchanged.
- The probe is genuinely independent (a real `IUIAutomation` client through UIAutomationCore)
  and measures the caret/selection offset through UIA itself; the managed probe adds a second
  client implementation. The report's "validated vs type-checked only" section is unusually
  honest, and LIMITATIONS lists the main gaps.
- Failure policy is mostly defensive: errors from event raising are ignored, offsets are
  clamped, unknown pattern ids return without crashing, and the empty SAFEARRAY paths check
  for allocation failure.

## Verdict

**Accept for v1 (read-only document provider), with follow-ups.** The core design - pure
model, COM adapter, no HWND in the provider, feature-gated bridge - is sound, the two
permitted gates pass on this tree, and the Windows probe evidence supports the provider's
main behaviours. F-TR-001 (stale text after a document replacement) and F-TR-002 (`S_OK` with
an unwritten out pointer) are the two findings worth fixing before relying on the provider
with real clients; F-TR-004 is the main scale risk. The remaining findings are conformance
polish, documentation accuracy, or test-coverage gaps. What I could not verify here: anything
executed on Windows (no Windows host on this machine), the external .NET bug link, and the
`windows-test-shell-lib.log` provenance beyond reading it.
