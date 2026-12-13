# KU-win-043 refinement ideas - after the UIA provider

Advisory brainstorm for what follows KU-win-043 (UI Automation accessibility) in the Windows
port. Nothing here is committed scope. Paths are relative to the repository root; line numbers
are from the tree at the time of reading.

State at reading: KU-win-043 is **in progress and uncommitted** - `git status` shows modified
`Cargo.toml`, `lib.rs`, `win32.rs` and new `a11y.rs`/`uia.rs`, `.swarm/program.md` lists it as
"in progress", and there is no `reconciliation.md` yet. The build report is complete and the
provider passes the native probe; independent review has not happened.

Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision). "Doc-verify" marks a claim about the UIA
specification I have not re-checked against Microsoft's documentation in this session - the
unit that takes it should check the docs first, because a wrong spec assumption is a wrong
test.

---

## 0. Facts found while reading (they shape every section below)

1. **The provider is a leaf, not a tree.** `DocumentProvider` implements
   `IRawElementProviderSimple` + `IValueProvider` + `ITextProvider`/`ITextProvider2`
   (`uia.rs:233-241`), but **not** `IRawElementProviderFragment` or
   `IRawElementProviderFragmentRoot`. There are no child elements and none can exist until
   those interfaces do; `RangeFromChild` and `GetChildren` are empty by construction
   (`uia.rs:329-335`, `603-607`).
2. **The snapshot carries no geometry.** `A11ySnapshot` is `{ text, anchor, active, focused }`
   (`a11y.rs:75-85`). The app has the geometry the provider lacks: the paint plan already
   produces client-space line boxes shifted by scroll (`app.rs:4134-4273`), `Layout` has exact
   caret hit testing (`hit.rs:72-115`), and `EditorState::line_stops` is public
   (`state.rs:509-516`).
3. **Text is materialized whole on every edit.** `after_event` calls `app.text()` whenever the
   document revision changed (`uia.rs:169-197`); `EditorState::text()` slices the entire rope
   (`state.rs:296-300`). But `TextBuffer` is `Clone` (`buffer.rs:27-30`) and `snapshot()` is an
   O(1) rope clone (`buffer.rs:45-52`), and the buffer already answers UTF-16 queries
   (`buffer.rs:64-67`, `181-190`). `state.index()` (`state.rs:240`) and
   `BlockIndex::text_buffer()` (`block_index.rs:244`) are public, so a lazy text source needs
   no new API.
4. **Every UTF-16 conversion is a full scan.** `byte_to_utf16` walks the text from the start
   (`a11y.rs:181-183`), and `GetSelection`/`GetCaretRange` call it on every client query
   (`uia.rs:306-317`, `366-379`). A screen reader polling the caret pays O(document) per call.
5. **Held ranges never rebase.** `TextRange` stores a `Mutex<TextSpan>` and its element, with
   no document revision (`uia.rs:409-426`); after an edit before a held range, its endpoints
   describe different text. The report already lists this as a limitation
   (`build/report.md:263-265`).
6. **`Select`/`AddToSelection`/`RemoveFromSelection`/`ScrollIntoView` return `S_OK` and do
   nothing** (`uia.rs:585-601`). `Select` is a selection operation, not an edit, so a
   "read-only" provider still owes it: today the range claims to have selected and has not.
7. **The focus event is raised on focus loss too.** `raise` emits
   `UIA_AutomationFocusChangedEventId` whenever `changes.focus` is set, regardless of the new
   `focused` value (`uia.rs:204-222`). UIA focus events are the gaining element's to raise; a
   losing element should raise a `HasKeyboardFocus` property change instead. Doc-verify.
8. **Events are never observed by a client.** `examples/uia_probe.rs` only polls element and
   range state; it subscribes to no UIA event. The report's "not exercised" list says so
   (`build/report.md:246-251`). The probe log proves state, not notification.
9. **The managed .NET range crash is a client bug, not the provider.** It reproduces with
   Microsoft's own WPF sample on Windows 11 and the native client works on the same ranges
   (`build/managed-client-crash.txt:31-41`). Range validation must use the native client.
10. **The docs are now behind the app.** `BRING-UP.md:351` still says "No accessibility tree
    (UIA) or screen-reader support", `BRING-UP.md:338` still says images are not rendered
    (they are since 042), and `README.windows.md:11-16` still says "GDI monospace" and that the
    host has never been validated - while `BRING-UP.md:8-14` records a real Windows run on
    2026-12-12 and 041 landed DirectWrite. `LIMITATIONS.md` is the only file that is current.
11. **The benchmark packet is diagnostic.** The 50-run Windows packet failed its variance gate
    on `edit_rope_ms` (CV 16.5%); a second run failed **every** metric (CV 14.6-21.1%) while
    p50s stayed stable (`benchmarks/runs/2026-12-13-windows-msvc-50runs/NOTES.md:15-22`,
    `50-56`).
12. **The claims log is local and starts empty.** `CLAIMS-TEMPLATE.md` is copied to a
    non-committed `claims.md`; every row starts `unverified` (`CLAIMS-TEMPLATE.md:4-12`,
    `33-39`), and `LIMITATIONS.md:52-57` says no benchmark number is a claim.
13. **The edit deltas a rebase needs are already exposed.** `EditorState::last_edits()` returns
    the primitive `AppliedEdit`s of the last command (`state.rs:483-484`), in **char** offsets
    with removed/inserted text (`history.rs:126-134`); undo and redo produce them too.

---

## 1. UIA follow-ups

Priority order I would use, then each item in detail:

| # | Item | Tag | Effort | Why now |
|---|---|---|---:|---|
| 1.1 | Events observed + a manual screen-reader session | **Recommend** | 1 | The central claim of 043 is unverified without it |
| 1.2 | Text model v2: lazy rope snapshot, cached UTF-16 ends | **Recommend** | 2 | Removes the O(document) cost per edit/query |
| 1.3 | Held-range rebase across edits | **Recommend** | 2 | Correctness bug a screen reader hits while typing |
| 1.4 | Geometry: bounding rectangles, `RangeFromPoint`, visible ranges | **Recommend** | 2.5 | Navigation and highlighting; geometry already exists |
| 1.5 | Writable selection + scroll pattern | **Option** | 3 | Makes it usable, not just readable; needs a command path |
| 1.6 | Editable text (what it really needs) | **Option** | 3 | Depends on 1.5; only if editing is a product goal |
| 1.7 | Overlay/settings announcements, then a tree | **Recommend** (announce) | 1 / 4 | A screen-reader user cannot see any picker today |
| 1.8 | Unit semantics + differential conformance probe | **Recommend** | 1 | Cheap oracle from built-in controls |
| 1.9 | Element properties and event correctness | **Recommend** | 0.5 | Small, real conformance gaps |
| 1.10 | MSAA fallback | **Reject for v1** | - | UIA is the modern path; document it |

### 1.1 Evidence first: events observed, and a manual session

**Recommend.** 043's report validates state, not notification. Two artifacts close that:

- **An event probe.** Extend `examples/uia_probe.rs` (or add `uia_events.rs`) to subscribe with
  the native client and print timestamped events while the existing key script runs:
  `AddAutomationFocusChangedEventHandler`, generic `AddAutomationEventHandler` for
  `UIA_Text_TextSelectionChangedEventId` and `UIA_Text_TextChangedEventId`, a property-changed
  handler for `UIA_HasKeyboardFocusPropertyId`, and `AddTextEditTextChangedEventHandler` if the
  binding exists. Expected: one selection event per arrow/selection move, one text event per
  typed/undone edit, focus events on activate/deactivate - and **no** focus event on our
  element when focus leaves. The log lines go next to `uia-probe.log` as evidence.
- **A manual session.** Narrator and NVDA, release build, packaged or `target\release`, with a
  filled checklist in `BRING-UP.md` (new section). Minimum script: read the open document on
  focus; arrow char/word/line and verify announcements; Shift+arrow selection; type, undo,
  redo; find open/query/next; each picker page; settings sheet; focus loss and restore;
  provider on vs off (`--no-default-features`) to see the difference.
  Evidence per row: PASS/FAIL/BLOCKED, the screen reader and version, a screenshot or short
  recording, and the NVDA log / probe event log where relevant.

Also worth doing in the same session: run the native probe against **Notepad (Edit)** and
**WordPad (RichEdit)** on the same text and record their answers for `Move`,
`ExpandToEnclosingUnit`, `CompareEndpoints`, `GetVisibleRanges` and `GetBoundingRectangles`.
That is a free conformance oracle for the questions in 1.8, and it costs ten minutes.

Acceptance: an event log showing the three event kinds, a filled a11y checklist, and the
reference-provider answers table.

### 1.2 Text model v2: a lazy rope snapshot and a materialization policy

**Recommend.** Replace `A11ySnapshot.text: String` with a cheap document handle:

```rust
pub struct DocumentText {
    buffer: TextBuffer, // Clone = O(1); rope summaries answer UTF-16 queries
    revision: u64,
}
```

- `len_utf16`, `slice_utf16(range) -> String`, `byte_to_utf16`, `utf16_to_byte` delegate to
  `TextBuffer`/the rope, so conversions are O(log n), not O(document).
- `A11yChanges::between` compares `revision`, not text (the tracker already works this way,
  `a11y.rs:216-255`).
- `A11ySnapshot` caches `anchor_utf16`/`active_utf16` computed once at publish time, so
  `GetSelection`/`GetCaretRange` are O(1) in document size.
- The host publishes `state.index().text_buffer().clone()` on revision change - no
  `app.text()` call, no second copy of a large document.

**Materialization policy: no arbitrary cap.** A cap on `Value` or `DocumentRange.GetText(-1)`
silently hides the end of the document from a screen reader and is indistinguishable from a
complete answer. Instead:

- `GetText(maxLength >= 0)` materializes only the requested slice (already the intent, but
  today the slice conversion scans the whole text).
- A client asking for the whole document pays O(n) - that is the client's explicit request,
  and it is what a screen reader does once on attach. Document that cost; do not hide it.
- Keep a guard at the BSTR/`i32` limit (a >2 GB UTF-16 document cannot be returned whole) and
  document that as the only cap.
- If profiling shows clients polling `Value`, cache the BSTR keyed by revision; measure
  before adding it.

Tests: every existing `a11y` text answer is unchanged on a corpus with surrogate pairs; a
slice counter proves that `GetText(k)` materializes only k units; a synthetic large document
shows the publish path does no whole-document work.

### 1.3 Held-range rebase across edits

**Recommend.** UIA text ranges are meant to be live: after an edit, endpoints adjust to the
new text (Doc-verify the exact wording, but this is the documented model). Today they do not.

Design, mostly pure in `a11y.rs`:

- The shared snapshot carries `revision: u64` and a bounded edit log
  `VecDeque<EditDelta { revision, at_utf16, removed_utf16, inserted_utf16 }>`.
- The host appends one delta per `AppliedEdit` from `state().last_edits()` (`state.rs:483`),
  converting its **char** range to UTF-16 with the rope (`history.rs:121-134`). Undo/redo are
  just edits with the opposite removed/inserted.
- Each `TextRange` stores `(revision, span)`. On any access, if its revision is old, replay
  every later delta on both endpoints: before the delta unchanged, after it shifted by
  `inserted - removed`, inside the replaced text clamped (start to `at`, end to
  `at + inserted`). Then update the stored revision.
- If a range is older than the oldest retained delta, clamp it into the document and mark it
  degraded rather than pretend to know. Bound the log (e.g., 1,024 deltas or 1 MiB) and
  document the trade.
- `Compare`/`CompareEndpoints` must rebase both operands before comparing.

Tests: a pure `rebase(span, deltas)` fuzz against a model `String` (random insert/delete/replace,
undo/redo, astral chars), plus a native test that creates a range, edits the snapshot and reads
the expected text back.

### 1.4 Geometry: bounding rectangles, `RangeFromPoint`, visible ranges

**Recommend.** These three are one capability: a viewport-bounded geometry frame. The app
already computes everything needed; the snapshot just does not carry it.

```rust
pub struct A11yFrame {
    origin_x: f32, origin_y: f32,   // client origin in screen pixels
    width: f32, height: f32,
    lines: Vec<A11yLine>,           // visible lines only
}
pub struct A11yLine {
    source: Range<usize>,           // content source range
    x: f32, y: f32, width: f32, height: f32, // client coords, scroll already applied
    stops: LineStops,              // the walk the paint plan already computes
}
```

- Built in `after_event` from `state.viewport()`, `state.layout().line(i)` and
  `state.line_stops(i)` (`state.rs:502-516`) only when layout, scroll or client size changed.
  It is O(viewport), not O(document) - the same order as one painted frame.
- `origin_x/y` comes from the host (`WM_MOVE`/`WM_SIZE`, or `ClientToScreen(0,0)` cached).
- Element `UIA_BoundingRectanglePropertyId` = client rect + origin.
- `ITextRangeProvider::GetBoundingRectangles`: intersect the range with each visible line,
  use `stops.x_at` for the start/end x (`stops.rs:169-231` has the API), emit
  `[left, top, width, height]` doubles in screen coordinates. Offscreen portions return an
  empty array, which UIA permits; `ScrollIntoView` (1.5) is how a client brings them in.
- `RangeFromPoint`: screen point -> client -> line by y -> `stops.nearest_display(x - line.x)`
  -> `stops.source_at` -> offset -> a collapsed range.
- `GetVisibleRanges`: the visible lines' content spans (merge adjacent lines), replacing the
  whole-document answer (`uia.rs:319-327`).
- `RangeFromChild`: if the child is this element, return the document range; foreign children
  keep the null answer.

Tests: pure mapping over an `App<MockMetrics>` (point -> offset for several points, rects for a
wrapped multi-line range, visible ranges at a scroll offset), plus a native COM test.

### 1.5 A writable selection and the scroll pattern

**Option, but the biggest usability step.** Today `Select` lies (`uia.rs:585-601`). The fix is
a command path from the provider back to the app. I would do it as an optimistic snapshot plus
a pending queue:

- `A11yCommands` is `Mutex<VecDeque<A11yCommand>>` in the bridge;
  `A11yCommand = SetSelection { anchor, active } | ScrollTo { offset_y }`.
- `Select` sets the snapshot's selection (so a client's immediate `GetSelection` is coherent)
  and pushes `SetSelection`. `ScrollIntoView` pushes `ScrollTo` (or `SetSelection` if the
  selection should follow). `IScrollProvider` on the element exposes vertical percent/view
  size from the snapshot and pushes `ScrollTo` for `Scroll`/`SetScrollPercent`.
- The host drains the queue at the **start of the next `dispatch`**, before applying the next
  event, so a `Select` followed by keystrokes lands on the new selection (the keystrokes are
  later messages).
- `AddToSelection`/`RemoveFromSelection` with `SupportedTextSelection_Single`: return
  `UIA_E_NOTSUPPORTED` rather than silently doing nothing (Doc-verify the expected HRESULT).
- `SetValue` stays not supported: it replaces the whole document, and without an undo-safe,
  product-approved path that is a destructive convenience, not accessibility.

Risks: the HWND must be checked for liveness (`IsWindow`) before posting; a client that never
sends another message still sees the optimistic snapshot but the app selection is stale until
then; a reentrant `SendMessage` into the window procedure is the trap to avoid.

Tests: pure command application, a native COM test (Select updates snapshot + queues), and a
host test draining the queue into `EditorState`.

### 1.6 Editable text: what it actually needs

**Option.** One correction to the report's wording (`build/report.md:255-257`): my reading of
the UIA text interfaces is that `ITextRangeProvider` has no replace/edit method - editing
through UIA is the keyboard path, or `IValueProvider::SetValue` for the whole document - and
`ITextEditProvider` is the **IME composition** interface (`GetActiveComposition`,
`GetConversionTarget`), not the editing interface. Doc-verify, but plan accordingly:

1. Real `Select` + the normal keyboard path (1.5) is the core of "editable" for a screen reader.
2. Accurate text-change events (with the changed range, via
   `UiaRaiseTextEditTextChangedEvent` once 1.2/1.3 land) are what keeps the reader in sync.
3. `ITextEditProvider` for the composition overlay is a nice extra (the composition state
   already exists in `kern-view`), not a prerequisite.
4. `SetValue` remains a product decision (whole-document replace).

### 1.7 Overlays and settings: announce now, tree later

**Recommend the announcement path; Option the tree.**

The provider describes the editor only. A screen-reader user who presses Ctrl+P, Ctrl+, or
Ctrl+F gets nothing: the overlay is painted, not exposed (`LIMITATIONS.md:37-41`). Two levels:

- **Announcements (recommended, ~1 day).** A pure `A11yAnnouncement { text, kind }` model
  produced by the app on state changes: "Quick open, 3 of 12: src/main.rs", "Outline, 1 of 27:
  Installation", "Command palette, Run tests", "Find: 4 matches, 2 of 4", "Settings: Theme
  Light", plus save/error status. The host raises it with `UiaRaiseNotificationEvent` if the
  binding exists, else as a live-region change (`UIA_LiveSettingPropertyId = Polite`, update a
  status/name property, raise `UIA_LiveRegionChangedEventId`). Strings are unit-tested
  headlessly; the probe subscribes and prints them.
- **A real tree (option, much bigger).** Needs `IRawElementProviderFragmentRoot` on the
  document plus child providers for the find strip (Edit fields), the picker (List +
  ListItem + SelectionItem) and the sheet (List + rows). The geometry already exists in
  `OverlayLayout` (`app.rs:4006-4028`) and `SheetPaint.rows` (`app.rs:4283-4336`), so boxes are
  cheap; the patterns, focus management, structure-changed events and testing are the work.
  The find fields are append/pop only (`BRING-UP.md:341-343`), so they cannot be honest Edit
  controls until the find-field text model lands - do the pickers and sheet first if a tree
  is done at all.

Decision rule: do announcements now; schedule the tree only after a manual session shows a
user blocked by it.

### 1.8 Unit semantics and a differential conformance probe

**Recommend** (cheap, fully headless):

- **Paragraph is a line today.** `TextUnitKind::Paragraph` maps to the line helpers
  (`a11y.rs:384-386`, `452-458`). A UIA paragraph should be a Markdown paragraph. Either use a
  blank-line-run heuristic over the text (pure, testable) or carry block starts in the
  snapshot (exact, O(blocks) memory). Start with the heuristic; note the block model as the
  exact source.
- **Format is a no-op on expand** (`a11y.rs:388`): expand to the enclosing line instead, so a
  client cannot loop on an unchanged range.
- **`Move` semantics**. The current implementation moves both endpoints independently
  (`a11y.rs:396-402`). UIA's documented behavior collapses a non-degenerate range to one end
  before moving (Doc-verify). Compare with Notepad/WordPad in the 1.1 session before changing.
- **`GetSelection` may return an inverted span** (`uia.rs:306-317` uses anchor then active
  verbatim). Most providers return a normalized range and expose the active end through
  `GetCaretRange`; verify with the reference providers.
- **`FindText` case-insensitivity is ASCII-only** (`a11y.rs:597-635`, documented). Unicode
  simple folding is a later improvement, not a bug.
- **`GetAttributeValue` for unsupported ids** returns `S_OK`/`VT_EMPTY` today
  (`uia.rs:514-523`); check whether UIA expects `UIA_E_NOTSUPPORTED` for unsupported
  attributes before changing.

The reference answers table from 1.1 turns each "Doc-verify" into a recorded expectation.

### 1.9 Element properties and event correctness (small, cheap)

**Recommend**, in one small unit with 1.1:

- Add `UIA_BoundingRectanglePropertyId` (needs 1.4), `UIA_ProcessIdPropertyId`, and
  `UIA_NativeWindowHandlePropertyId` (store the HWND at creation; return it as a value - no
  dereference - and document the window-outlives-provider case).
- `UIA_LocalizedControlTypePropertyId = "document"`, `UIA_IsPasswordPropertyId = false`.
- **Name**: "Kern document" is generic. A Document element is usually named after its
  document - `notes.md`, or "Untitled". Use the file's display name with "Kern document" as
  the untitled fallback, update it on open/save-as, and raise a property-changed event. This is
  what a screen reader says first.
- **Focus events**: on gain, raise `HasKeyboardFocus=true` property change plus
  `AutomationFocusChanged`; on loss, raise only `HasKeyboardFocus=false`. Add a test for the
  loss case (today both raise the focus event).
- Consider `UiaRaiseTextEditTextChangedEvent` once 1.2/1.3 provide the changed range.

### 1.10 MSAA fallback

**Reject for v1, document.** `WM_GETOBJECT` answers only `UiaRootObjectId` (`win32.rs:259-267`);
an MSAA client id falls through to `DefWindowProc`. UIA's MSAA bridge covers many legacy
clients, and a hand-written `IAccessible` is a second accessibility model to keep in sync. If a
real client is found that needs it, `CreateStdAccessibleObject` for `OBJID_CLIENT` is the cheap
first step - but only with evidence.

---

## 2. The remaining production-grade gaps

### 2.1 The three named gaps, scored

Scores 1-5 (impact = product value, effort = cost, risk = chance of subtle bugs/rework).

| Gap | State today | Impact | Effort | Risk | Ratio | Verifiable here |
|---|---|---:|---:|---:|---|---|
| **Math** | parsed, source kept; macOS has an approximation | 2.5 | 3 | 2 | 0.50 | yes (layout) |
| **Installer + signing** | portable zip; unsigned; SmartScreen warns | 2 | 1.5 | 0.5 | 1.00 | no (Windows) |
| **Bidi** | LTR-oriented; RTL cluster maps rejected, not mis-rendered | 2 | 5 | 4 | 0.22 | partly |
| **Mermaid** | source kept as a code block | 1.5 | 5 | 3 | 0.19 | partly |

### 2.2 Math: the best of the three next

**Recommend among the three.** Reasons: it is incremental over the existing layout/metrics
(no new coordinate model like bidi), it is fully testable headlessly (a pure box layout plus a
paint plan golden), the product has already decided an approximation is acceptable (macOS), and
technical Markdown documents hit it often. Scope it as a subset with a fixture corpus -
fractions, sub/superscripts, Greek/operators, inline vs block - and never claim TeX
completeness. The real risks are baseline/line-height integration, font coverage for math
symbols (the 035 fallback table helps), and block height reservation. Start with a
`MathBox` model + layout tests, then paint.

### 2.3 Installer and signing: when there is a release date

**Option.** An Inno Setup (or WiX) script + CI artifact + docs is a day or two and low risk;
signing is a certificate purchase and a secrets decision, not code - and an unsigned installer
warns exactly like the zip, so signing is what actually changes the user's first-run
experience. Do the installer when distribution starts; add a WinGet manifest only after a
tagged release exists. Do not do this next: it does not make the editor better, and it is not
verifiable on this host.

### 2.4 Bidi: only with a real RTL requirement

**Option, not next.** Today's behavior is honest - an RTL cluster map is rejected rather than
mis-rendered (`LIMITATIONS.md:26-27`). Full bidi is not a feature; it is a new coordinate
system: logical-to-visual reordering, caret affinity in visual order, selection, wrapping, hit
testing, marker reveal, and DirectWrite bidi analysis (the UTF-16 converter already carries
an optional bidi level from 035). If it is ever taken: a headless bidi model unit first, gated
on the Unicode `BidiTest.txt`/`BidiCharacterTest.txt` conformance files, before any paint.
Without an actual Arabic/Hebrew user, it is the most expensive way to add nothing.

### 2.5 Mermaid: last

**Reject for now.** A native subset renderer is a graph-layout engine (Sugiyama), which dwarfs
the editor work around it. The only cheap path is the optional external `mmdc` CLI producing a
PNG, which the image pipeline could then display - but it adds a Node/process dependency and a
security decision, and Mermaid diagrams are the least common of the three. Revisit if users ask
with a document in hand.

### 2.6 The dark horse: JPEG/GIF/WebP

**Recommend as the next rendering gap overall.** `LIMITATIONS.md:7-18` says PNG only; JPEG is
the most common photo format in real documents, and the hardened image path (path policy,
size/IHDR validation, LRU cache, GDI paint) already exists - only decoders are missing.
Pure-Rust decoders are available, tests are headless fixtures plus the existing host pixel
probe, and the risk is low. It scores better than all three named gaps (impact 2, effort 1.5,
risk 0.5). SVG is a different problem (vector layout) - keep it out.

### 2.7 Recommendation

If the question is "what should the program take next among math/Mermaid, installer/signing,
bidi": **math**. If it is "what makes the editor most production-grade per unit of work":
**JPEG/GIF/WebP**, then math. Installer/signing waits for a release date; bidi waits for an RTL
requirement; Mermaid waits for evidence.

---

## 3. Benchmark variance policy

### 3.1 What the gate says today

`kern-bench` and `shell-bench` both gate each metric on the coefficient of variation
(`CV = sd / mean`) with a 10% threshold and a minimum of 3 runs; a claim needs n >= 50
(`kern-bench/src/gate.rs:15-57`, `shell-bench.rs:65-70`, `benchmarks/README.md:72-96`). The
packet on the Windows desktop failed on `edit_rope_ms` (CV 16.5%), and a second run failed
every metric (CV 14.6-21.1%) while p50s barely moved (`NOTES.md:15-22`, `50-56`).

### 3.2 CV is a spread statistic, not a precision statistic

CV describes the sample distribution; a claim is about a statistic (usually the median) and
its uncertainty. The two differ exactly in the case at hand: scheduler preemption produces
rare large outliers, which inflate sd (and CV) while the median stays put. Conversely a low CV
does not prove a precise median if the distribution is bimodal. At n=50 a 10% CV is roughly a
+/-3% 95% CI on the mean; at n=10 it is +/-6%. The current gate is therefore an implicit,
n-dependent precision target - writing the target openly is the improvement.

### 3.3 Is a median-precision gate the right documented policy?

**Partly: right statistic, insufficient policy.** My position:

- **Yes** for claim precision: require the 95% CI of the median to be within a documented
  half-width (e.g., 3%, or 0.05 ms for sub-millisecond rows). The distribution-free CI (order
  statistics via the binomial) needs no normality assumption and is cheap: for n=50 the 95% CI
  is roughly between the 18th and 33rd sorted samples.
- **No** as the only gate, for two reasons. First, latency claims are about the tail too: a
  stable median with an unstable p95 is not a safe claim ("typical" is fine, "responsive" is
  not). Second, a median gate would let a run on a busy desktop become claim-safe, which is
  exactly what the packet's quiet-machine rule exists to prevent. Keep the environmental
  precondition; the median gate measures precision, not environment quality.

### 3.4 A proposed policy

Three tiers, three questions:

1. **Claim gate (can I state this number?).** Quiet machine precondition unchanged; n >= 50;
   median 95% CI half-width <= 3% (or <= 0.05 ms for sub-ms rows); report p95 with its CI and
   allow a p95 claim only if its half-width <= 10%; attach the report. Quote the CI, not just
   p50.
2. **Regression gate (did my change make it slower?).** Paired, interleaved A/B runs in one
   session, gated on the median of the paired differences with a sign test or bootstrap CI.
   Pairing removes environment drift, which no absolute CV gate can do.
3. **Environment canary.** Add deterministic rows (a fixed CPU loop; a fixed allocation loop)
   whose true cost is constant. Their CV estimates the environment's noise floor. Classify a
   run by the canary: if canary CV is high, the run is "environment-limited" (diagnostic), not
   "metric X is unstable". Optionally gate each metric at `max(10%, canary_cv + margin)` for
   regression purposes only - never for claims.

Plus one measurement fix: **batch sub-millisecond rows** so one sample is at least ~10 ms
(`KERN_BENCH_MIN_BATCH_MS` already exists). `edit_rope_ms` at 0.85 ms/sample is close to timer
and allocator noise; batching attacks the cause instead of relaxing the gate.

### 3.5 The evidence that would justify it

Do this before changing the documented policy:

1. Add a raw-sample dump option (the report has statistics only), so alternative gates can be
   evaluated offline from one run.
2. Add the canary rows.
3. Run the 50-run packet three times per condition on the same machine and fixture: idle,
   light load (one CPU-bound process), heavy load (browser + build). Record environment facts.
4. Compute per metric: CV, median, bootstrap/order-statistic median CI, p95 and its CI.
5. **Inject a known regression** (a documented env knob adding a fixed delay to one row) and
   measure which gate detects it in each condition. A policy that is merely permissive is not
   justified; it must be at least as sensitive as CV to a real slowdown.
6. Decision rule: adopt the median-CI claim gate only if (a) it agrees with CV on idle runs,
   (b) it refuses claims on busy runs that CV refuses (or the difference is explained), (c) it
   detects the injected regression at least as reliably, and (d) the canary classifies the
   environment consistently across days. If the canary does not correlate, keep CV and keep
   labeling busy runs diagnostic.
7. Repeat on three different days before writing the policy into `benchmarks/README.md`; one
   day's noise is not a policy.

The two existing runs are already evidence that CV and p50 disagree; what is missing is proof
that the median gate is *sensitive*, not just stable.

### 3.6 What to document either way

- The exact statistic a claim quotes (median with CI, n, condition, machine).
- That a passing gate is a floor, not a claim (already in `README.md:82-84`).
- That sub-ms rows are batched and why.
- That busy-desktop runs are diagnostic no matter which gate passes.

---

## 4. What "v1-complete" means now

### 4.1 Three states, not one word

- **Feature-complete**: every planned capability exists or is a declared limitation. The
  Windows editor is essentially here (editing, files, find, pickers, settings, links, images,
  DirectWrite, UIA read-only).
- **Evidence-complete**: every shipped behavior and every claim has host evidence - the
  first-session matrix executed, the UIA session done, the benchmark packet either claim-safe
  or explicitly diagnostic.
- **v1-complete**: feature-complete + evidence-complete + the contract files
  (`LIMITATIONS.md`, the claims log, `BRING-UP.md`) agree with each other and with the app,
  frozen for the release.

Today the project is feature-complete-ish and **not** evidence-complete. "v1-complete" should
not mean "all limitations fixed": math, Mermaid, bidi, multi-document, installer and signing
are accepted limitations, not release blockers.

### 4.2 The limitation list

`windows/LIMITATIONS.md` is the authoritative scope ("The app never claims more than this file
says", line 5). For v1-complete:

- Every entry is classified **documented limitation** or **open work**, and every open-work
  item has a decision: done, or accepted with a reason (already the file's shape).
- No entry contradicts the code, and no shipped behavior is missing from it. The a11y entry
  (`LIMITATIONS.md:30-41`) is current; the stale text is in the *other* files:
  `BRING-UP.md:338` (images), `BRING-UP.md:351` (UIA), `README.windows.md:11-16` (GDI
  monospace, host never validated). A v1 contract pass fixes those or drops them.
- One limitation list only. `BRING-UP.md`'s "Known limitations (NOT regressions)" should
  summarize and link, not duplicate in stale form.

### 4.3 The claims file

`CLAIMS-TEMPLATE.md` is the log; `claims.md` is local and starts `unverified`
(`CLAIMS-TEMPLATE.md:4-12`, `33-39`). For v1-complete:

- Every performance or behavior claim repeated in README/USAGE/LIMITATIONS has a row with
  evidence, or is reworded as a limitation. Today no performance claim is made (correct);
  the a11y statements are qualitative and should have rows backed by the probe log and the
  manual session, because "source reading" can verify "implemented", never "works on Windows"
  (`CLAIMS-TEMPLATE.md:41-48`).
- Decide whether `claims.md` stays local. My recommendation: at v1, commit a claims summary
  whose evidence cells are report hashes plus commands (raw reports stay local), so the
  release's claims are auditable without committing machine-specific data. The current
  "local, not committed" rule made sense during bring-up; it does not at a release.

### 4.4 The first-session checklist

`windows/BRING-UP.md` is the validation sequence (sections 0-14). For v1-complete:

- Its "What shipped" list matches the app (add images, DirectWrite, UIA).
- A new accessibility section: UIA probe (native client), event probe, Narrator and NVDA
  manual rows, provider on/off.
- Every item is PASS / FAIL / BLOCKED with an artifact path; BLOCKED is never PASS
  (`BRING-UP.md:359-376` defines the capture fields).
- The session kit (panic probe, no-UI mode, evidence script) would make the session shorter
  and safer; it still has not landed (see `.swarm/units/KU-win-038/refinement/ideas.md`).

### 4.5 A draft definition of done

1. `LIMITATIONS.md` is the frozen v1 scope; no open-work item without a decision; no stale
   entry in any doc.
2. `BRING-UP.md` matches the app and its matrix is fully executed on a Windows host with
   artifacts (PASS/FAIL/BLOCKED).
3. The a11y session is done (Narrator + NVDA), UIA events were observed, and the limitation
   entry says what was observed.
4. `claims.md` covers every claim in the docs; no unverified claim is repeated anywhere.
5. The benchmark policy is documented, and the packet is either claim-safe or explicitly
   diagnostic.
6. The package is built from a clean tree, launched from a clean folder, and its SHA-256 is
   recorded.
7. Every FAIL is fixed with a regression test or accepted as a limitation with a reason.
8. The knowledge base (wiki/OKF) records the session result (main agent - single writer).
9. `.swarm/program.md` has no "in progress" unit.

### 4.6 What v1-complete does not require

No math/Mermaid/bidi renderer, no installer, no signing, no multi-document UI, no full overlay
UIA tree, no editable-through-UIA document. Those are declared limitations until a product
decision says otherwise - and a limitation declared in `LIMITATIONS.md` is complete, not
missing.

---

## 5. Next units ranked

All candidates visible from this seat, including non-UIA ones. Scores 1-5; ratio =
impact / (effort + risk). Impact is subjective across domains - the ratio is a conversation
starter, not an answer.

| Rank | Unit | Impact | Effort | Risk | Ratio | Verifiable here | Note |
|---|---|---:|---:|---:|---|---|---|
| 1 | **UIA evidence kit**: event probe + Narrator/NVDA checklist + reference-provider answers | 3 | 1 | 0.5 | 2.00 | partly | Proves 043's central claim; rides the pending session |
| 2 | **Session kit**: panic probe, no-UI panic mode, evidence script | 2.5 | 1 | 0.5 | 1.67 | partly | Never landed; makes every host session safer |
| 3 | **UIA notifications for overlays**: announcement model + raise | 2 | 1 | 0.5 | 1.33 | partly | Screen-reader users currently see no picker at all |
| 4 | **Benchmark policy v2**: canary rows, median CI, paired A/B, batching | 2 | 1 | 0.5 | 1.33 | yes | Unblocks claim-safety with evidence (section 3) |
| 5 | **UIA unit semantics + differential probe**: paragraph/format/normalization | 1.5 | 1 | 0.5 | 1.00 | yes | Pure a11y.rs work; reference answers from Notepad/WordPad |
| 6 | **JPEG/GIF/WebP images** | 2 | 1.5 | 0.5 | 1.00 | yes + host | Best rendering gap by ratio (2.6) |
| 7 | **Installer (unsigned) + signing docs** | 2 | 1.5 | 0.5 | 1.00 | no | Release-engineering, not editor quality |
| 8 | **UIA text model v2**: lazy rope snapshot, cached UTF-16 ends | 2 | 1.5 | 0.5 | 1.00 | mostly | Removes O(document) per edit/query |
| 9 | **UIA range tracking**: edit log + rebase of held ranges | 2 | 1.5 | 0.75 | 0.89 | mostly | Correctness under editing; pure fuzzable core |
| 10 | **UIA geometry frame**: bounding rects, RangeFromPoint, visible ranges | 2.5 | 2.5 | 1.5 | 0.63 | mostly | Geometry already computed; needs a frame |
| 11 | **UIA selection write path + scroll pattern** | 3 | 3 | 2 | 0.60 | host only | Makes it usable; async command path |
| 12 | **Math subset** | 2.5 | 3 | 2 | 0.50 | yes | Best of the named gaps (2.2) |
| 13 | **Find-field text model** (caret/selection in the strip) | 1.5 | 2.5 | 1 | 0.43 | yes | Prerequisite for honest find-strip UIA |
| 14 | **Editable-through-UIA document** (SetValue/ITextEditProvider) | 2 | 3 | 2 | 0.40 | host only | After 11; product decision |
| 15 | **Full overlay UIA tree** (FragmentRoot + children) | 2 | 4 | 2 | 0.33 | partly | After announcements + session evidence |
| 16 | **Bidi/RTL** | 2 | 5 | 4 | 0.22 | partly | Only with a real RTL requirement |
| 17 | **Mermaid** | 1.5 | 5 | 3 | 0.19 | partly | Last |
| - | **First Windows session** (not a unit) | 5 | 3 | 3 | 0.83 | no | **#1 whenever a date exists** |

**The next 2:**

1. **UIA evidence kit** (rank 1). It is the only cheap unit that turns "the provider exists"
   into "a screen reader can read it", it produces the reference answers that settle the
   conformance questions in 1.8, and it folds into the first session instead of competing
   with it.
2. **Session kit** (rank 2). The a11y evidence only counts if the session is reliable; a
   panic with no no-UI mode hangs the script, and no evidence script means manual transcription.
   It is small and benefits every future host unit, not just this one.

If a Windows session is not in the horizon, the second slot goes to **UIA text model v2**
(rank 8) - the best pure-code a11y follow-up, fully testable here - with range tracking (rank
9) right behind it as one combined unit if the snapshot type is touched anyway. If performance
claims matter before the session, **benchmark policy v2** (rank 4) takes the second slot
instead.

Swap rules: a scheduled session replaces both (run the session kit first, fold the a11y
evidence in); a release date makes the installer jump; an RTL user makes bidi a program of its
own.

---

## 6. Open questions

1. Does the product require screen-reader **editing** or only **reading**? That decides whether
   1.5/1.6 are v1 or post-v1.
2. Is Narrator, NVDA, or both the acceptance target? (Both is my recommendation.)
3. Should the document element's Name be the file name (recommended) or stay "Kern document"?
4. Is any materialization cap acceptable, or must the whole document always be readable
   through UIA? (I recommend no cap; document client-driven cost.)
5. Do UIA notifications need a real tree for the pickers, or are announcements enough? Only a
   manual session can answer.
6. Is the median-CI gate adopted only after the canary experiment, or is the current CV gate
   kept and busy runs labeled diagnostic? (I recommend the experiment first.)
7. Should `claims.md` be committed at v1 as a summary with hashes?
8. Is installer/signing a v1 item or post-v1? Is there a certificate budget?
9. Is bidi ever in scope, and who is the RTL user? Without one it stays a documented
   limitation.
10. Are JPEG/GIF/WebP in v1's rendering scope? JPEG is the cheapest real fidelity win.
