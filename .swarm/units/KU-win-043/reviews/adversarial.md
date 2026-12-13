# KU-win-043 adversarial review - UI Automation provider

- **Unit:** KU-win-043, UI Automation accessibility provider for the Win32 host
- **Reviewer:** adversarial reviewer subagent (read-only on source)
- **Date:** 2026-12-13
- **Scope reviewed:** `windows/crates/kern-shell/src/a11y.rs`, `windows/crates/kern-shell/src/uia.rs`, `windows/crates/kern-shell/examples/uia_probe.rs`, the `WM_GETOBJECT`/`A11yHost` integration in `windows/crates/kern-shell/src/win32.rs`, `windows/LIMITATIONS.md`, and the build evidence under `.swarm/units/KU-win-043/build/`.
- **Method:** line-by-line reading; comparison against the Microsoft UIA provider contract; `cargo test -p kern-shell --lib` (170 passed on the host), `cargo clippy -p kern-shell --all-targets -- -D warnings` (clean), `cargo check -p kern-shell --target x86_64-pc-windows-gnu` (ok) and `cargo check -p kern-shell --no-default-features` (ok); and a scratch checker compiled against the workspace's built rlib (`.swarm/scratch/KU-win-043/range_checks.rs`) to execute the range arithmetic directly.
- **Severity legend:** S1 blocker (crash/data loss/security) · S2 major (memory safety or a core contract) · S3 functional spec deviation · S4 minor/hardening.
- **Summary:** 12 findings (1 x S2, 5 x S3, 6 x S4). The provider's lifetime design, offset clamping and COM plumbing hold up; the range model deviates from the documented UIA normalization contract in several places, and event raising happens under a live `&mut Host` borrow.

---

## Findings

### F-AR-001 · S2 · confidence: medium · UIA events are raised while `&mut Host` is borrowed

**Evidence**

- `windows/crates/kern-shell/src/win32.rs:934-949`: `dispatch` holds one `&mut Host` for the whole closure and calls `host.a11y.after_event(&host.app)` inside it; `after_event` ends in `bridge.raise(changes)`.
- `windows/crates/kern-shell/src/uia.rs:204-222`: `raise` calls `UiaRaiseAutomationEvent` three times.
- `windows/crates/kern-shell/src/win32.rs:149`: the UI thread is a COM STA (`CoInitializeEx(None, COINIT_APARTMENTTHREADED)`), and `win32.rs:631-635` shows `WM_PAINT` re-entering `with_host`.
- Microsoft's `UiaRaiseAutomationEvent` documentation says the function AddRefs the provider and "UI Automation decrements the reference counter when the event handlers finish processing the event", i.e. delivery can be synchronous. Chromium's confirmed accessibility bugs (issuetracker.google.com/issues/503419515 and 517023053) document that on Windows `UiaRaiseAutomationEvent` synchronously pumps the STA message loop when a UIA client is attached.
- The code comment at `win32.rs:938-941` only argues that *provider* callbacks never touch the host (true); it does not cover *window-message* re-entry during the pump.

**Repro**

Attach a UIA client that subscribes to text events (Narrator, or the native probe with an event handler), leave a message pending for the Kern HWND (e.g. type two keys quickly so the `WM_PAINT` posted by the first keystroke's `Effect::Repaint` is still queued), then type again. During the raise the STA pump can dispatch `WM_PAINT`, whose arm calls `with_host` and creates a second `&mut Host` while the outer `dispatch` still holds one. A synchronous `WM_GETOBJECT` sent by UIA during the pump reaches the same path.

**Expected vs actual**

- Expected: no `&mut Host` lives across a call that can pump COM or window messages (the file's own rule for effects: "no borrow of the host is held across an effect that pumps messages").
- Actual: `UiaRaiseAutomationEvent` runs inside the borrow; a nested dispatch aliases `&mut Host` (Rust UB, and in practice a nested paint can mutate `app`/`a11y` while the outer closure is between `handle(event)` and the use of `effects`).

**Fix**

Publish the snapshot inside the borrow (safe), but raise events after `with_host` returns: let `A11yHost::after_event` return `Option<(IRawElementProviderSimple, A11yChanges)>`, then call `UiaRaiseAutomationEvent` from `dispatch` after the closure has ended (or post a private `WM_APP` message and raise from the next message). Never call COM/UIA code while `&mut Host` is alive.

---

### F-AR-002 · S3 · confidence: high · TextPattern2 is never exposed, so `GetCaretRange` is unreachable through UIA

**Evidence**

- `windows/crates/kern-shell/src/uia.rs:265-275`: `GetPatternProvider` answers only `UIA_TextPatternId` (10014) and `UIA_ValuePatternId` (10002); everything else is `S_OK`/null.
- UIA has a distinct `UIA_TextPattern2Id` (10024) - present in the windows crate as `UIA_PATTERN_ID(10024)` - which clients request to obtain `IUIAutomationTextPattern2`. Real clients do exactly that (e.g. AutoIt's UIA code calls `$Element.GetCurrentPattern($UIA_TextPattern2Id, ...)` before `GetCaretRange`).
- The provider implements `ITextProvider2` (`uia.rs:233-238`, `357-380`) and the build report counts `GetCaretRange` as provided, but the probe never queries pattern 10024, so this was not caught.

**Expected vs actual**

- Expected: `GetPatternProvider(UIA_TextPattern2Id)` returns the object's `ITextProvider2`, as `UIA_TextPatternId` returns its `ITextProvider`.
- Actual: `S_OK` with a null interface, so a client asking for TextPattern2 gets "pattern not available" and cannot call `GetCaretRange`/`RangeFromAnnotation`.

**Fix**

Add a branch: `if patternid == UIA_TextPattern2Id { return self.to_interface::<ITextProvider2>().cast(); }`, and extend `uia_probe.rs` to retrieve the pattern by `UIA_TextPattern2Id` and call `GetCaretRange`.

---

### F-AR-003 · S3 · confidence: high · Moving one endpoint past the other leaves `start > end`

**Evidence**

- `windows/crates/kern-shell/src/a11y.rs:405-415` (`move_endpoint_by_unit` sets only the chosen endpoint) and `windows/crates/kern-shell/src/uia.rs:549-583` (`MoveEndpointByUnit`, `MoveEndpointByRange`).
- The Microsoft docs for both methods are explicit: "If the endpoint being moved crosses the other endpoint of the same text range, the other endpoint is also moved, resulting in a degenerate range and ensuring the correct ordering of the endpoint (that is, that the start is always less than or equal to the end)."

**Repro** (`.swarm/scratch/KU-win-043/range_checks.rs`, run against the built rlib)

```
MoveEndpointByUnit(Start, Character, +5) on 0..1 of "abcdef"  -> span 5..1
MoveEndpointByRange(Start <- 5)           on 0..1              -> span 5..1
```

**Expected vs actual**

- Expected: the other endpoint follows, giving 5..5 (degenerate).
- Actual: 5..1. `GetText` hides it by normalizing, but `CompareEndpoints`, `ExpandToEnclosingUnit`, `Move` and further endpoint moves all operate on a range that violates the documented invariant.

**Fix**

After moving, if `start > end`, set the unmoved endpoint to the moved one (and normalize before returning).

---

### F-AR-004 · S3 · confidence: high · `ExpandToEnclosingUnit` only expands, it never shortens to one unit

**Evidence**

- `windows/crates/kern-shell/src/a11y.rs:373-390`: Word/Line/Paragraph expand both ends outward; Character returns a multi-char span unchanged.
- The Microsoft contract says the range is "expanded if it is smaller than the specified unit, or shortened if it is longer" and spells out: "If there is more than one text unit boundary between the starting and ending endpoints, the ending endpoint is moved backward to the next unit boundary after the starting endpoint, resulting in a text range that is one text unit in length."

**Repro**

```
Expand(Word) on 0..12 of "one two\nthree" -> 0..13 ("one two\nthree")
Expand(Character) on 0..3 of "abc"         -> 0..3
```

**Expected vs actual**

- Expected: one unit - 0..3 ("one") and 0..1 ("a").
- Actual: the whole multi-unit range is kept (and for Word even expanded to 13).

**Fix**

Implement the documented normalization: snap the start back to its unit start, then set the end to the *next* boundary after the start (one unit), regardless of the original end.

---

### F-AR-005 · S3 · confidence: high · `Move` on a non-degenerate range keeps the span length instead of collapsing and moving

**Evidence**

- `windows/crates/kern-shell/src/a11y.rs:396-402`: `move_by_unit` normalizes, then moves start and end independently by the same count.
- The Microsoft contract for a non-degenerate range is a four-step algorithm: collapse to the starting endpoint, move back to the unit boundary if needed, move by `count` units, then expand the ending endpoint forward by one unit.

**Repro**

```
Move(Character, +1) on 2..4 of "abcdef" -> 3..5
```

**Expected vs actual**

- Expected: 3..4 (collapse to 2, normalize, move to 3, expand end by one character).
- Actual: 3..5 - the range keeps its two-character length.

**Fix**

For non-degenerate ranges: collapse to start (`count > 0`) or end (`count < 0`), move the degenerate point, then move the end endpoint forward one unit. Leave the range unchanged for `count == 0` (the current code swaps a reversed span even then - `Move(..., 0)` should have no effect).

---

### F-AR-006 · S3 · confidence: medium · `GetSelection` can return a reversed range

**Evidence**

- `windows/crates/kern-shell/src/uia.rs:306-317`: `GetSelection` builds `TextSpan::new(anchor_utf16, active_utf16)` from the raw selection ends.
- `windows/crates/kern-shell/src/a11y.rs:89-96` already provides the normalized `A11ySnapshot::range()`, but the provider never uses it.
- Provider guidance requires ranges to keep `start <= end` (see the `MoveEndpointByUnit` quote in F-AR-003).

**Repro**

Backwards selection (Shift+Left / Shift+Home), anchor = 5, active = 0:

```
GetSelection range span = 5..0
CompareEndpoints(Start, DocumentRange, Start) = +1   (client sees the range start at the caret, not at 0)
GetText = "hello"                                     (works only because GetText normalizes)
```

**Expected vs actual**

- Expected: a single range 0..5 in logical text order (the caret is separately available from `GetCaretRange`).
- Actual: 5..0. Clients that use `Start`/`End`, `ExpandToEnclosingUnit` or `MoveEndpointByUnit` on the selection get the wrong geometry. (The alternative reading - deliberately exposing the caret as the start - conflicts with the endpoint-ordering rule and is redundant with `GetCaretRange`.)

**Fix**

Use `TextSpan::new(min(anchor, active), max(anchor, active))` for the selection range.

---

### F-AR-007 · S4 · confidence: medium · Surrogate-pair edges: `GetText` can return nothing, and mid-pair offsets step past the document

**Evidence**

- `windows/crates/kern-shell/src/a11y.rs:204-208` / `340-348`: `utf16_slice` snaps a requested end down to a char boundary, so a `maxLength` cut inside a surrogate pair returns fewer units than requested.
- `windows/crates/kern-shell/src/a11y.rs:470-477`: `next_char` computes `offset + ch.len_utf16()` from the *unsnapped* offset, even though it looked the char up from the snapped byte position. Mid-pair endpoints are reachable from a held range after an edit (documented stale-range case) or from `MoveEndpointByRange` with a range over different text (which the provider's own cross-provider test accepts).

**Repro**

```
GetText(0..2 of "😀x", maxLength=1) = ""      (maxLength=2 -> "😀")
Move(Character, +1) from 2 in "a😀" (len 3) -> 4..4  (beyond the document; GetText = "")
```

**Expected vs actual**

- Expected: at least one whole code point returned when `maxLength >= 1`, and movement clamped to the document.
- Actual: an empty string for the first case (a client walking the text by returned length can stall at the emoji) and an out-of-range endpoint (4 in a 3-unit document) in the second.

**Fix**

When the `maxLength` cut lands inside a pair, include the whole pair (or document the truncation rule). In `next_char`/`prev_char`, derive the result from the snapped byte offset (`byte_to_utf16(text, byte + ch.len_utf8())`) and clamp to `utf16_len(text)`.

---

### F-AR-008 · S4 · confidence: high · Event conformance: focus event on focus loss, no Value property event

**Evidence**

- `windows/crates/kern-shell/src/uia.rs:204-222`: on any focus change `UIA_AutomationFocusChangedEventId` is raised for this element; `win32.rs:578-586` dispatches `Event::Focus(false)` on `WM_KILLFOCUS`.
- The provider exposes both TextPattern and ValuePattern. Microsoft's text-pattern guidance says: "When both control patterns are implemented, the TextChanged event and AutomationPropertyChanged event (UIA_AutomationPropertyChangedEventId) are equivalent for the Value property (UIA_ValueValuePropertyId). Both events must be supported." Only `UIA_Text_TextChangedEventId` is raised (`uia.rs:218-220`).

**Expected vs actual**

- Expected: `AutomationFocusChanged` only when this element *gains* focus (and `HasKeyboardFocus` property-changed on loss); `UIA_AutomationPropertyChangedEventId` for `UIA_ValueValuePropertyId` together with the text-changed event.
- Actual: the focus event is also announced on blur, and Value clients get no property-changed event on edits.

**Fix**

Raise the focus event only on the `false -> true` transition (raise a property-changed event for `HasKeyboardFocus` otherwise), and raise `UiaRaiseAutomationPropertyChangedEvent(UIA_ValueValuePropertyId, old, new)` alongside the text-changed event.

---

### F-AR-009 · S4 · confidence: high · `TextUnit_Format` is a no-op/character step instead of falling back to the next larger unit

**Evidence**

- `windows/crates/kern-shell/src/a11y.rs:268-283` (Format documented as "a no-op"), `373-390` (expand), `435-467` (move maps Format to a character step); `uia.rs:628-640` maps `TextUnit_Format` to it.
- The UIA contract: "If a text-based control does not support the text unit specified by the unit parameter, the provider should substitute the next larger supported text unit", with the order Character < Format < Word < Line < Paragraph < Page < Document.

**Repro**

```
Expand(Format) at 1 in "one two" -> 1..1     (no-op)
Move(Format, +1) at 1            -> 2..2     (one character; Format is larger than Character)
```

**Expected vs actual**

- Expected: Word fallback (e.g. expand to 0..3, move word-wise).
- Actual: inconsistent - expand does nothing, move steps a character.

**Fix**

Map an unsupported `Format` to `Word` in `unit_kind` (or in the model), or explicitly document in `LIMITATIONS.md` that Format degrades to no-op/character.

---

### F-AR-010 · S4 · confidence: high · `GetAttributeValue` returns `VT_EMPTY` instead of the NotSupported reserved value

**Evidence**

- `windows/crates/kern-shell/src/uia.rs:514-523`: only `UIA_IsReadOnlyAttributeId` is answered; every other attribute gets `VARIANT::default()` (VT_EMPTY).
- The contract: `GetAttributeValue` "must return the address acquired from the `UiaGetReservedMixedAttributeValue` or `UiaGetReservedNotSupportedValue` function if the associated attribute varies in the range, or if the attribute is not supported by the text control."

**Expected vs actual**

- Expected: a `VT_UNKNOWN` variant holding `UiaGetReservedNotSupportedValue()` for unsupported attributes.
- Actual: `VT_EMPTY`, which a client can read as "empty value" rather than "not supported".

**Fix**

Return the reserved variant (`UiaGetReservedNotSupportedValue` is available from `Win32::UI::Accessibility`); use the Mixed value where an attribute varies.

---

### F-AR-011 · S4 · confidence: medium · Selection methods report success without acting

**Evidence**

- `windows/crates/kern-shell/src/uia.rs:585-601`: `Select`, `AddToSelection`, `RemoveFromSelection` and `ScrollIntoView` all return `Ok(())` and do nothing.
- The guidance says `Select` "should select the text ... If Select is called on a degenerate text range, the provider should move the insertion point", and for a single-selection control `AddToSelection`/`RemoveFromSelection` "should either return an E_INVALIDOPERATION error, or should extend or truncate the current selection".

**Expected vs actual**

- Expected: either the operation (selection moved in the app) or an honest error.
- Actual: `S_OK` with no effect, so a client believes the selection/caret/scroll changed. This is knowingly read-only (`windows/LIMITATIONS.md`), but the HRESULT hides it.

**Fix**

While read-only, return `UIA_E_NOTSUPPORTED` (or `E_INVALIDOPERATION` for Add/Remove) instead of `S_OK`; implementing `Select` by moving the app selection would require a host write path the provider deliberately does not have.

---

### F-AR-012 · S4 · confidence: medium · Client-controlled work can hang the UI thread

**Evidence**

- `windows/crates/kern-shell/src/a11y.rs:419-432` + `435-467`: `step_many` loops `count.unsigned_abs()` times and each character step calls `utf16_to_byte`, which scans from the start of the text. `Move(Character, count)` is therefore O(document x count) on the UI thread.
- `windows/crates/kern-shell/src/a11y.rs:597-635`: `find_text` collects `Vec<char>` (4 bytes/char) and `Vec<usize>` (8 bytes/char) for the whole search range.

**Repro**

With a multi-megabyte document attached to a client: `Move(Character, -2147483648)` (a single COM call allowed by the contract) walks to the document start with a from-the-start scan per step; `FindText` over the document range allocates ~12 bytes per character (for the 38 MB document mentioned in `LIMITATIONS.md`, several hundred MB transient on top of the snapshot copy).

**Expected vs actual**

- Expected: bounded work or a documented cap; the app stays responsive.
- Actual: the UI thread can be tied up for a very long time and the process can exhaust memory; neither is mentioned in `LIMITATIONS.md` (which only documents the per-edit text materialization).

**Fix**

Scan incrementally (keep the char iterator position instead of re-scanning from 0 per step), cap the work per call, and search without collecting the whole range (iterate `char_indices` and map the match to UTF-16 on demand).

---

## What held up

- **Provider lifetime is decoupled from the HWND.** `DocumentProvider`/`TextRange` hold only `Arc<Mutex<A11ySnapshot>>` and COM references - no `HWND`, `App` or `Host` pointer. When `WM_DESTROY` frees the host (`win32.rs:647-651`), a client that still holds the provider gets the last snapshot and cannot touch freed memory. This is the right design and it survived the lifetime attack.
- **No panics on hostile inputs.** `clamp_boundary` (usize::MAX, non-char-boundary offsets), `utf16_to_byte` (offset > length, inside a surrogate pair), empty documents, inverted spans and poisoned mutexes are all handled by clamping/recovery. Fuzzing the offsets by hand and through the scratch checker found no panic - only the out-of-range endpoint in F-AR-007.
- **UTF-16/UTF-8 conversion is correct for valid offsets.** Surrogate pairs, astral needles in `find_text`, and byte offsets inside a pair (snapped to the pair start on reads) behave as documented.
- **`GetSelection` SAFEARRAY ownership is sound.** I checked the doubt that the array could hold a dangling interface pointer: Microsoft's `SafeArrayPutElement` docs state "If the data element is a VT_DISPATCH or VT_UNKNOWN, AddRef is called to increment the object's reference count", and `SafeArrayDestroy` releases interface elements - so the local `IUnknown` drop in `range_array` is balanced. This also supports the managed-client crash being client-side (see below).
- **COM threading.** The host runs the UI thread as an STA (`win32.rs:149`); windows-rs `#[implement]` objects are agile by default (`windows-implement` `agile: true`), and the snapshot and each range's endpoints are mutex-protected. I found no lock-order inversion (snapshot -> span, never the reverse; no mutex is held across a COM call except the span lock inside short arithmetic).
- **Pattern/property failure policy.** Unsupported patterns return `S_OK`/null (`GetPatternProvider`), unsupported element properties return `VT_EMPTY` (correct for `GetPropertyValue`), and `SetValue` returns `UIA_E_NOTSUPPORTED`. `GetCaretRange` correctly reports `isActive = focused`.
- **Feature gating.** `--no-default-features` builds on the host, the GNU target builds with the feature on, and with UIA off `WM_GETOBJECT` falls through to `DefWindowProcW` (verified by re-running both checks; gate logs agree).
- **Probe credibility.** The native log is internally consistent with the code and the fixture: the document is exactly 37 UTF-16 units (`uia-doc.md`), the caret offsets 0 -> 4 -> 4..6 -> 5 -> 4 match the keystroke script, `Selection.Text="A "` is exactly offsets 4..6, and `Selection.Moved.Text="ro"` matches a 3-character move from 4..6. `offset_of` really exercises `Clone`, `MoveEndpointByRange` and `GetText`. The managed-client crash attribution is credible: the native client works on the same array-derived ranges, the cdb stack shows `LocalPatternProxy::QueryInterface` being handed `rdx = 0xffffffff` as an IID (a client-side garbage argument, not a dangling provider pointer - and the array ownership is sound per the SafeArray check above), and the same failure is reported for Microsoft's own WPF sample. I could not independently reproduce the crash on this Linux host.
- **Build-report claims match the evidence.** I checked the gate logs: 1270 passing workspace test lines, 175 native shell tests including the five `uia::tests`, clippy/fmt clean, GNU and no-UIA checks finished successfully. The report's "12 a11y tests / 5 uia tests" counts are correct.
- **Open questions, not findings:** `HostRawElementProvider` returns `S_OK`/null even though the fragment-root guidance says a host provider must be returned for a fragment root; the probe resolves the element anyway, so the practical impact is unverified (and returning `UiaHostProviderFromHwnd` would conflict with the deliberate HWND-free lifetime). `A11yChanges::from_state` is documented as "a host uses this", but the host uses `A11yTracker::update`; the public API is tested but unused - a doc/API mismatch, not a defect.

---

## Verdict

**pass-with-findings**

The unit delivers a real, working fragment-root provider whose core (element identity, document/selection text, caret, events, lifetime safety, feature gating) is validated by the probe and the native tests. The S2 re-entrancy finding (F-AR-001) should be fixed before calling the event path production-ready, and the S3 range-normalization findings (F-AR-002 through F-AR-006) are contract deviations that a screen reader exercising `Move`, `ExpandToEnclosingUnit` or `MoveEndpointByUnit` on a selection will hit. None of the findings invalidate the probe evidence or the managed-client-crash attribution.
