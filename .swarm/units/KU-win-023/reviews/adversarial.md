# Adversarial review - KU-win-023 (IME composition + DPI metrics seam)

- **Reviewer:** adversarial subagent (independent of the builder)
- **Repository:** `~/Projects/kern`, unit `KU-win-023`
- **Reviewed:** `kern-view` (`state`, `command`, `caret`), `kern-layout` (`engine`, `layout`, `metrics`),
  `kern-shell` (`app`, `paint`, `gdi`, `win32`), the new/updated tests and `build/report.md`.
- **Date:** 2026-12-10
- **Verdict:** **pass-with-findings** - the metrics seam survived everything I threw at it; the
  composition findings are edge-case policy and geometry issues, plus one unverifiable Win32 risk.

## Severity scale (matching earlier repo reviews)

S1 blocker (wrong output / data loss / crash on ordinary input) · S2 high (user-visible content
loss or wrong hiding in a reachable edge) · S3 medium (minor wrong behavior, edge-case text
mangling) · S4 low (cosmetic, test-strength, or design question).

## Method

- Read every file in scope plus the brief, plan and build report.
- Re-ran the gates against the working tree: the full workspace test suite (all test binaries
  green), `cargo fmt --all -- --check` (clean), `cargo check`/`cargo clippy -D warnings` for
  `x86_64-pc-windows-gnu` (clean). The Win32 code is only type-checked - it cannot execute here.
- Wrote an adversarial probe crate with path dependencies on the three crates
  (`.swarm/scratch/KU-win-023/adv/`, run with `cargo run --offline`): 500 randomized
  document/selection/composition/DPI cases, 300 randomized `LayoutEngine::set_metrics` cases
  compared line-for-line against a fresh `Layout` (including a simultaneous width change), a
  composition edge-case matrix, paint-geometry checks, degenerate metrics, and `App`/shell
  interleavings. The shell's own `App` was driven headlessly for the composition/repaint
  findings.

---

## Findings

### F-AR-001 · S2 · `WM_CHAR` is guarded by "composition is live", not by "this text came from the IME", so a result commit can insert twice (or a pre-result char can be lost)

- **Confidence:** low - Win32/IME message order cannot be executed on this Linux host; this is
  code inspection plus documented Win32 behavior.
- **Where:** `windows/crates/kern-shell/src/win32.rs:217-224` (guard),
  `:256-271` (`GCS_RESULTSTR` -> `Commit`), `:272-277` (`WM_IME_ENDCOMPOSITION` -> `Cancel`),
  `windows/crates/kern-view/src/state.rs:1664-1677` (commit clears synchronously).
- **Evidence:** `WM_IME_CHAR` is not handled by the wndproc, so `DefWindowProcW` translates it
  into `WM_CHAR` (MSDN: "The DefWindowProc function sends this message on to the window as a
  WM_CHAR message"). The `WM_CHAR` arm swallows the char only while
  `app.state().composition().is_some()`. `WM_IME_COMPOSITION` with `GCS_RESULTSTR` dispatches
  `Commit`, which clears the composition synchronously. Any `WM_IME_CHAR`/`WM_CHAR` delivered
  after that is no longer guarded and inserts the same characters a second time. In the other
  order, a `WM_IME_CHAR` delivered while the composition is live is swallowed and its text is
  lost unless a result string also carries it.
- **Expected:** every committed character appears exactly once.
- **Actual:** unverified; the guard's condition admits both double insertion and loss depending
  on the IME's message order. The build report itself lists this as an open question.
- **Fix:** handle `WM_IME_CHAR` explicitly and always swallow it (its text is already delivered
  through the composition/commit path), or arm a "post-commit" flag on `GCS_RESULTSTR` that
  swallows `WM_CHAR` until `WM_IME_ENDCOMPOSITION`. A Windows-only log of the message order
  with one CJK IME would settle it.

### F-AR-002 · S3 · An empty `GCS_RESULTSTR` commits - and therefore deletes - a non-empty anchored selection

- **Confidence:** medium (the code path is certain; whether a real IME sends an empty result on
  cancel is not).
- **Where:** `windows/crates/kern-shell/src/win32.rs:869-917` (the doc explicitly says an
  empty result still commits/deletes), `windows/crates/kern-view/src/state.rs:1664-1677`.
- **Evidence:** `read_composition_string` returns `Some((true, ""))` for a zero-length result
  string, the shell dispatches `CompositionEvent::Commit("")`, and
  `commit_composition_in` calls `replace_source(range, "")`. A composition started over a
  selection replaces that selection with nothing.
- **Repro:**
  ```rust
  let mut s = EditorState::from_text("hello world", 400.0, 200.0);
  s.set_selection(Selection::new(Caret::before(0), Caret::before(5)));
  s.set_composition(Some(Composition { range: 0..5, text: String::new() }));
  s.commit_composition();
  assert_eq!(s.text(), " world"); // the selected text is gone
  ```
- **Expected:** an empty final result carries no text; destroying the pre-composition
  selection silently is data loss, and `WM_IME_ENDCOMPOSITION` would have cancelled instead.
- **Actual:** the selection is deleted (documented as intentional).
- **Fix:** treat an empty result with a non-empty anchored range as a cancel (or a zero-width
  insert at `range.start`); keep the delete semantics only when the IME result is non-empty.
  If deleting is intended, add a Windows test proving the IME sends an empty result only when
  it means "replace with nothing".

### F-AR-003 · S3 · Identity edits keep the composition, and the later commit overwrites the text the edit just consumed

- **Confidence:** high (reproduced through `App`).
- **Where:** `windows/crates/kern-view/src/state.rs:1719-1732` (identity early return) runs
  before `:1738-1740` (composition cleared).
- **Evidence:** `replace_source_parked` returns before clearing the composition when
  `removed == replacement`, even though it consumes the selection and moves the caret. The
  probe: document `"abc"`, selection `0..1`, composition `0..1 "X"`,
  `Command::Insert("a")` -> caret 1, selection collapsed, composition still `0..1`,
  `outcome.composition_changed == false`. Through the shell the same happens with a paste of
  the selected text (`Event::Clipboard(Some("a"))`), and the following
  `Commit("X")` produces `"Xbc"`: the pasted `"a"` is lost.
- **Expected:** the documented policy is "any document edit (including undo/redo) clears the
  composition"; an operation that consumes the selection and moves the caret must not leave an
  overlay anchored on it.
- **Actual:** the composition survives and retargets the old range.
- **Fix:** in the identity branch, drop the composition and set `composition_changed` when the
  range is non-empty (or cancel at the top of `replace_source_parked` whenever a non-empty
  range is consumed).

### F-AR-004 · S3 · A composition anchored inside a revealed widget survives a motion; commit then edits hidden source

- **Confidence:** high (reproduced).
- **Where:** `windows/crates/kern-view/src/state.rs:1640-1649` (range stored once),
  `:1664-1677` (commit uses `replace_source`), `:1689-1776` (`replace_source` edits the exact
  source range and deliberately bypasses widget/CRLF atomicity).
- **Evidence:** the probe composes at a caret inside the revealed image syntax, moves the caret
  away (the image becomes an atomic widget again), then commits:
  `"![img](x.png) tail"` -> `"![img]Z(x.png) tail"`. `invariant_violations()` stays empty (the
  text re-parses), but bytes the user could not see were edited. Motions and mouse clicks are
  allowed to keep a composition by policy, so this is reachable.
- **Expected:** a commit re-anchors or cancels when the anchored range stops being a legal
  caret range, or clamps to a legal position.
- **Actual:** the hidden widget source is split.
- **Fix:** at commit, re-normalize both range ends against the current layout (as
  `set_selection` does) and widen/refuse ranges inside an atomic widget; or cancel the
  composition whenever the caret or selection moves while it is live.

### F-AR-005 · S3 · The IME composition is invisible in an empty document

- **Confidence:** high.
- **Where:** `windows/crates/kern-view/src/state.rs:334-364` (`composition_paint` ->
  `caret_rect_with`), `windows/crates/kern-layout/src/engine.rs:1580-1583` (`None` when
  `line_count == 0`), `windows/crates/kern-shell/src/app.rs:1872-1889` (empty-document fallback
  line is built with `composition: None`).
- **Evidence:** `EditorState::from_text("", ...)` has zero layout lines;
  `set_composition(Some(0..0, "にほ"))` leaves `composition_paint()` at `None`, and the shell's
  fallback caret line never carries a composition. The first thing a user does in an empty
  buffer - type with an IME - shows nothing until commit.
- **Expected:** the provisional text paints on the fallback caret line, like the caret does.
- **Actual:** no composition run until commit.
- **Fix:** in `composition_paint`, synthesize the caret rect (`0, 0, 1, line_height`) when the
  layout has no lines, and attach the composition to the fallback `LinePaint`.

### F-AR-006 · S4 · `set_metrics` re-normalizes the selection anchor across hidden runs (not idempotent, not flagged)

- **Confidence:** high (reproduced).
- **Where:** `windows/crates/kern-view/src/state.rs:502-530`.
- **Evidence:** normalize is not a fixed point at hidden runs. With
  `"[ref]: /url\n- item \n**strong** word \n- item \n- item \n\n"` at width 64:
  `set_selection(Caret::after(0), Caret::after(39))` stores anchor `12 After` (end of the hidden
  definition run); `set_metrics(MockMetrics::proportional())` moves it to `14 After` (end of the
  hidden `"- "` run). The document and display map are unchanged - the display map does not
  depend on metrics - so this is purely a second normalization pass that `set_selection` only
  applied once. `outcome.selection_changed` stays false because only the caret is tracked.
- **Expected:** a metrics change leaves the selection exactly as it was, or reports the change.
- **Actual:** the selected source range shrinks by two hidden bytes (Copy as Markdown changes
  after a DPI change).
- **Fix:** only re-normalize when the caret was actually clamped, or iterate to a fixed point in
  both setters; set `selection_changed` when the anchor moves.

### F-AR-007 · S4 · Composition underline width is measured from pen 0, not from the anchor - wrong for tabs

- **Confidence:** high (reproduced).
- **Where:** `windows/crates/kern-view/src/state.rs:349-357`.
- **Evidence:** the width loop starts at `width = 0.0`, but `TextMetrics::tab_advance` depends on
  the pen position (`windows/crates/kern-layout/src/metrics.rs:36-42`).
  Line `"xx\tb"`, caret 2, composition `2..2 "\tb"`: `paint.x` is correctly 16, but
  `paint.width` is 40 while the layout advances 24 from x = 16 (tab to stop 32, then `b` = 8).
- **Expected:** underline width equals the layout's advance from the anchor.
- **Actual:** 40 (16 px too wide).
- **Fix:** seed the pen with `rect.x - line.x`.

### F-AR-008 · S4 · Composition paint line can disagree with the anchored caret

- **Confidence:** high.
- **Where:** `windows/crates/kern-view/src/state.rs:344-347`.
- **Evidence:** `caret_rect_with(anchor, Affinity::Before)` is used unconditionally and the line
  is then re-derived with `line_at_y(rect.y)`.
  - At a soft-wrap boundary the anchored caret can be stored with `After` affinity and paint on
    the *next* line, while `Before` paints the composition on the previous one (probe: boundary
    5 of a wrapped 200-char line - composition line 0, caret source line 1).
  - `line_at_y` skips zero-height lines (`summary.rs:103-120`): with
    `line_height = 0.0`, a composition on line 0 is reported as `line: 2`
    (`CompositionPaint { line: 2, x: 0.0, ... }`). The shell's viewport is empty at zero height,
    but any consumer that trusts `paint.line` gets the wrong line.
- **Expected:** the composition paints on the line owning the anchored caret.
- **Actual:** previous line / last line.
- **Fix:** derive the line with `caret_line_among` using the anchor's affinity (store it in
  `Composition`), not through `line_at_y`.

### F-AR-009 · S4 · Cancelling a composition while the find bar is focused returns no repaint

- **Confidence:** high (reproduced).
- **Where:** `windows/crates/kern-shell/src/app.rs:1046-1056`.
- **Evidence:** the find-focused branch calls `self.state.cancel_composition()` and discards
  the outcome; for `Cancel` it returns immediately. A composition painted before `FindOpen`
  stays on screen until some other event invalidates. Probe: composition painted before, then
  `FindOpen`, then `Update` -> effects `[]` (no `Repaint`) while the composition was dropped
  from the state.
- **Expected:** a repaint whenever a painted composition is dropped.
- **Actual:** none; stale overlay until the next repaint.
- **Fix:** `self.note_outcome(outcome, effects)` in the branch (and run the cancel for the
  `Cancel` variant too).

### F-AR-010 · S4 · Focus loss leaves a composition live

- **Confidence:** medium.
- **Where:** `windows/crates/kern-shell/src/app.rs:1696-1706`,
  `windows/crates/kern-shell/src/win32.rs:398-404`.
- **Evidence:** `Event::Focus(false)` seals the undo run but does not cancel the composition.
  If the IME does not send `WM_IME_ENDCOMPOSITION` on deactivation, the `WM_CHAR` guard keeps
  swallowing ordinary characters and a later commit applies to a stale anchor.
- **Fix:** cancel the composition on focus loss and report the repaint (defensive: the IME
  usually cancels first, and a second cancel is a no-op).

### F-AR-011 · S4 · `App::dpi` starts at 96 and is not tied to the metrics

- **Confidence:** high.
- **Where:** `windows/crates/kern-shell/src/app.rs:494`, `:708-710`, `:756-761`.
- **Evidence:** on a 144 DPI monitor at startup `app.dpi()` is 96 (no `WM_DPICHANGED` is sent
  for the initial monitor). `Event::DpiChanged` records the scale without touching metrics, so
  a host that dispatches it without `App::set_metrics` leaves `dpi` and the metrics
  disagreeing. The field is informational - no consumer - but it is part of the public API.
- **Fix:** initialize `dpi` from the host's `GetDpiForWindow`, or derive the scale from the
  metrics instead of tracking it separately.

### F-AR-012 · S4 · Repeated `set_metrics` with identical metrics re-measures the whole document

- **Confidence:** high (measured).
- **Where:** `windows/crates/kern-layout/src/engine.rs:576-586`, `:736-760`.
- **Evidence:** `TextMetrics` is not comparable, so `metrics_dirty` defeats both idle
  early-outs. With `CountingMetrics` over 200 lines, calling `set_metrics` with the identical
  metrics re-measured 1496 chars. The build report documents this as a limitation.
- **Expected (attack list):** cheap/no-op for identical metrics.
- **Actual:** O(document) work per call.
- **Fix (optional):** a defaulted `fn fingerprint(&self) -> Option<u64> { None }` on
  `TextMetrics`; skip the re-measure when the fingerprints are equal. A DPI change is rare, so
  this is a nice-to-have.

### F-AR-013 · S4 · `SyncStats::is_empty` ignores `metrics_changed` / `width_changed` / `definitions_changed`

- **Confidence:** high.
- **Where:** `windows/crates/kern-layout/src/engine.rs:326-336`.
- **Evidence:** for an empty document a metrics sync reports `metrics_changed == true` but
  `is_empty() == true`. `EditorState::rebuild_layout` maps that to `layout_rebuilt = false`;
  only the explicit override in `EditorState::set_metrics`
  (`windows/crates/kern-view/src/state.rs:528`) keeps the repaint. A future caller that trusts
  `is_empty()` to decide a repaint would miss it.
- **Fix:** include those flags in `is_empty` (or document that it only counts block/line work).

### F-AR-014 · S4 · The seeded random composition test's edit oracle is the state's own trace

- **Confidence:** high (code reading).
- **Where:** `windows/crates/kern-view/tests/composition.rs:249-255`,
  `windows/crates/kern-view/tests/common/mod.rs:268-292`.
- **Evidence:** ordinary commands are replayed from `state.last_edits()` - char ranges plus the
  removed/inserted strings the state itself produced - not from an independent edit model.
  Composition commit and cancel *are* modeled independently (`model.replace_range(range, ...)`
  from the captured composition), the text is compared after every step, and layout freshness
  is checked every step. It does not model the caret/selection, and `assert_composition_sane`
  tolerates a lingering composition after ordinary edits - which is why F-AR-003 slipped
  through.
- **Expected:** a reference model derived from first principles.
- **Actual:** a consistency check of the index against its own primitive trace (still useful:
  it catches divergence after undo/redo and after the independently modeled commits).
- **Fix (optional):** extend the naive char model (`SelectionModel` in the shell soup) to this
  command set, and assert the composition is cleared after every ordinary edit.

---

## What held up

**Composition as an overlay (kern-view).**
- The provisional string never enters the document or the history; the paint piece is
  measured with the layout's metrics and follows the anchor across metrics changes.
- Commit inserts exactly once; a second commit and a cancel after a commit are no-ops.
- A selection made before the composition is replaced exactly once at commit, including a
  reversed selection, even when the selection moved since.
- Multi-line and multibyte text commits in full while painting only its first line; a
  ~800k-char composition stays an overlay and commits once; CRLF is normalized by the shell
  before it reaches the view.
- Edits (other than the identity case), paste with different text, replace-all, undo and redo
  clear the composition and report `composition_changed`; undo of a commit restores the
  pre-commit text.
- `EditOutcome` flags were correct in every probe: set/clear only when the painted composition
  changed, update only when the text changed, commit always when one existed, cancel only when
  one existed.

**DPI / metrics seam (kern-layout + kern-view + kern-shell).**
- `LayoutEngine::set_metrics` is one-shot (`metrics_changed`, then idle), re-measures every
  block, bumps generations, preserves display maps and block ids, and afterwards equals a
  fresh `Layout` - line for line, including `x`, `baseline` and exact `f32` heights.
- My 300-case random comparison held for 0.0/0.5/18.4/31/44 px line heights, proportional
  advances, changed widget advances, random reveal offsets, and a width change in the same
  sync. The exact-`f64` height model stays consistent between the block summary and the line
  summary.
- `EditorState::set_metrics` leaves the document and the composition untouched, re-clamps the
  scroll, keeps the caret in the viewport (also with the find strip open), and passed
  `invariant_violations` plus a fresh-layout comparison in all 500 randomized cases. The one
  selection change it makes is F-AR-006.
- Degenerate line heights (0, negative, NaN, infinite, fractional) did not panic in
  `set_metrics`, paint, commit or viewport.

**Gates.**
- The full workspace suite passes in this checkout; `cargo fmt --check` is clean; `cargo check`
  and `cargo clippy -D warnings` pass for `x86_64-pc-windows-gnu`. The working tree touches only
  files under the unit's OWN scope (`windows/crates/{kern-view,kern-layout,kern-shell}` plus
  the untracked unit directory), so AC-5 holds as far as I can tell.

**Not verifiable here.** Everything in `win32.rs` (IME message order, `ImmGetCompositionStringW`
results, `WM_DPICHANGED` rect/font handling) is type-checked only; there is no Windows host, no
IME and no second monitor in this environment. F-AR-001 and F-AR-002 are the findings that need
that hardware.
