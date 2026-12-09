# Technical review - KU-win-023 (IME composition + DPI metrics seam)

Reviewer: technical subagent. Scope: `windows/crates/kern-view/src/{state,command,lib}.rs`,
`kern-view/tests/{composition,metrics,commands,common}`,
`windows/crates/kern-layout/src/{engine,layout,metrics}.rs`,
`kern-layout/tests/metrics_seam.rs`,
`windows/crates/kern-shell/src/{app,paint,gdi,win32,lib}.rs`,
`kern-shell/tests/{composition,randomized}.rs`, and the unit record
(`brief.md`, `plan.md`, `build/report.md`).

Read-only review: no repo file was modified; probes live in the git-ignored
`.swarm/scratch/KU-win-023/probe` (a scratch crate over the three edited crates).

## Verification (all re-run from `windows/` on this machine)

- `cargo test --workspace --no-fail-fast` - 51 test binaries, 50 green. The one failure is
  the known timing-flaky `kern-bench` CLI test
  `cli_contract::json_combines_with_save_and_compare_baseline` (58 s under load; the report and
  `.swarm/program.md` document it as pre-existing and untouched). Every
  `kern-view`/`kern-layout`/`kern-shell` binary passed, including the new suites: `kern-view`
  composition 9, metrics 6; `kern-layout` metrics_seam 3; `kern-shell` composition 8; the
  updated `kern-view` commands 14 and `kern-shell` randomized 3.
  (Log: `.swarm/scratch/KU-win-023/reviewer-test.log`.)
- `cargo build --release` - ok.
- `cargo check --workspace --target x86_64-pc-windows-gnu` - ok.
- `cargo clippy --workspace --all-targets -- -D warnings` (host) and the same with
  `--target x86_64-pc-windows-gnu` - clean.
- `cargo fmt --all -- --check` - clean.

The report's gate claims reproduce (the only red is the documented flaky `kern-bench` CLI
test), and the scope check holds: every modified file is in
`kern-view`/`kern-layout`/`kern-shell` (`.swarm/program.md` was already modified before the
unit and is untouched by it), `windows/Cargo.lock` did not change, and the IME feature was added
to an existing dependency.

## Findings

### F-TR-001 - IME composition is invisible on an empty document

- **Severity:** MEDIUM
- **Confidence:** HIGH (reproduced headlessly)
- **Evidence:**
  - `windows/crates/kern-view/src/state.rs:334-346`: `composition_paint` bails out with
    `layout.caret_rect_with(anchor, Affinity::Before)?`; it has no fallback when the layout has
    no lines.
  - `windows/crates/kern-layout/src/engine.rs:1580-1583`: `LayoutView::caret_rect_with`
    returns `None` when `line_count() == 0`.
  - `windows/crates/kern-shell/src/app.rs:1872-1888`: `paint_plan` still emits a synthetic
    caret line for an empty document, but hardcodes `composition: None` (line 1885), so even a
    paint piece from the view would not be drawn.
  - Probe (`.swarm/scratch/KU-win-023/probe`): empty document, `set_composition(0..0, "に")`
    -> `line_count=0`, `composition_paint=None`; `commit_composition` inserts `"に"` fine.
    A document of only `"\n"` has zero blocks and behaves the same.
- **Expected:** an empty document paints the provisional composition on the fallback caret
  line (line 0, x 0), exactly like the caret it already paints.
- **Actual:** nothing is painted while composing - the first CJK composition in a new file is
  invisible until commit.
- **Fix:** when the layout has no lines, return
  `CompositionPaint { line: 0, x: 0.0, width: <measured>, text }`; wire it into the fallback
  `LinePaint` in `paint_plan` (line 1885) and use the same fallback for
  `position_composition_window` (its `caret_rect` is `None` on an empty document). Add a
  `kern-shell` composition test on an empty `App`.

### F-TR-002 - Composition paint uses `Affinity::Before`, so it paints on the previous line at a soft-wrap boundary

- **Severity:** LOW
- **Confidence:** HIGH (reproduced)
- **Evidence:**
  - `windows/crates/kern-view/src/state.rs:346`: the affinity is hardcoded to `Before`,
    ignoring the caret's own affinity.
  - `windows/crates/kern-layout/src/hit.rs:122-142`: `caret_line_among` keeps `Before` at the
    end of the previous visual line at a soft boundary.
  - Probe: width 80 over `"aaaaaaaaaa bbbbbbbbbb"`; the wrap boundary is offset 11.
    `paint.line=0`, `paint.x=88` (past the 80 px line), while the commit inserts at line 1.
    With the caret at `Affinity::After` the paint is still line 0.
- **Expected:** the overlay sits where the committed text will start (line 1, x 0), and its x
  stays inside the line.
- **Actual:** the composition is drawn at the end of the previous line and jumps to the next
  line on commit.
- **Fix:** anchor with `Affinity::After` (or resolve the line by source containment like
  `caret_at_source`), clamp `x` into the line, and add a wrap-boundary test.

### F-TR-003 - Tab advance inside composition text is measured from the composition start, not the line pen position

- **Severity:** LOW
- **Confidence:** HIGH (reproduced)
- **Evidence:**
  - `windows/crates/kern-view/src/state.rs:349-357`: the pen `width` starts at 0 while the run
    starts at `rect.x - line.x`; `metrics.tab_advance(width)` therefore uses the wrong tab phase.
  - Probe: `"a\tb"`, caret at 1 (x = 8), composition text `"\tx"` -> reported width 40;
    measured at the run's real x it is 32.
- **Expected:** `CompositionPaint.width` equals the text's advance at the run's x.
- **Actual:** the underline is over-wide by the phase difference for every tab.
- **Fix:** seed the pen with `rect.x - line.x` (or call `tab_advance(x + width)`).

### F-TR-004 - `WM_CHAR` suppression keys on a live composition, which a result commit clears before `WM_IME_ENDCOMPOSITION`

- **Severity:** MEDIUM
- **Confidence:** MEDIUM (Win32-only, unverified; the report acknowledges it)
- **Evidence:**
  - `windows/crates/kern-shell/src/win32.rs:217-224`: `WM_CHAR` is swallowed only while
    `state().composition().is_some()`.
  - `windows/crates/kern-shell/src/win32.rs:256-271`: `GCS_RESULTSTR` dispatches
    `CompositionEvent::Commit`.
  - `windows/crates/kern-view/src/state.rs:1664-1677`: commit clears the composition
    immediately.
  - `windows/crates/kern-shell/src/win32.rs:272-277`: `WM_IME_ENDCOMPOSITION` (Cancel) arrives
    later; there is no `WM_IME_CHAR` arm at all.
  - `.swarm/units/KU-win-023/build/report.md:160-163` lists this as unverified.
- **Expected:** after a result commit, IME-generated `WM_IME_CHAR`/`WM_CHAR` text is
  suppressed until `WM_IME_ENDCOMPOSITION`.
- **Actual:** the guard is already false when those messages arrive, so a duplicate insert is
  possible; `WM_IME_CHAR` goes to `DefWindowProc`.
- **Fix:** a `suppress_char` flag on `Host` set when a `GCS_RESULTSTR` commit is dispatched
  (and while a `GCS_COMPSTR` is consumed), cleared on `WM_IME_ENDCOMPOSITION`, checked in
  `WM_CHAR`, and an explicit `WM_IME_CHAR` arm returning 0 while it is set.

### F-TR-005 - Find-focus composition branch: `Cancel` leaves the editor composition alive, and cancels are not repainted

- **Severity:** LOW
- **Confidence:** HIGH (reproduced)
- **Evidence:**
  - `windows/crates/kern-shell/src/app.rs:1046-1056`: the find-focused branch returns early
    for `Cancel`, and it drops the `EditOutcome` of `cancel_composition` for the other
    variants (no `Effect::Repaint`).
  - `windows/crates/kern-shell/src/app.rs:1277-1316`: `open_find` never clears a live
    composition; only document edits and undo/redo do (`state.rs:1738, 2072, 2097`).
  - Probe (kern-shell): composition live -> `FindOpen` -> `Composition(Cancel)` leaves
    `composition = Some`, `effects = []`; a following `Start` cancels it silently too.
- **Expected:** while the find bar owns the keyboard the editor composition is gone (as
  `build/report.md:73-74` states) and the host repaints when an overlay was dropped.
- **Actual:** `Cancel` keeps it (it can be painted again after the bar closes), and dropping it
  in the other variants emits no repaint.
- **Fix:** cancel for every variant (including `Cancel`) and pass the outcome through
  `note_outcome`, or handle the branch uniformly at one call site.

### F-TR-006 - Composition ranges are only clamped to the document, not normalized to caret positions

- **Severity:** LOW
- **Confidence:** HIGH (reproduced)
- **Evidence:**
  - `windows/crates/kern-view/src/state.rs:1628-1636`: `clamp_composition_range` only clamps
    to the document end and char boundaries.
  - `windows/crates/kern-view/src/state.rs:1689-1719`: commit replaces the exact source range
    (`replace_source` intentionally edits raw ranges for find/replace).
  - Probe: a composition at the position between `\r` and `\n` commits `"a\rX\nb"` (a lone CR
    now in the document); one inside an inline widget commits `"a ![iXmg](pic.png) b"`. Both
    pass the structural invariants but edit an atomic unit.
- **Expected:** an IME-anchored range is a caret range (the app passes
  `selection().range()`, which is), and the public `set_composition` either normalizes both
  ends like `set_caret`/`set_selection` or documents that it takes a raw source range.
- **Actual:** a caller can split CRLF pairs and widgets; only the doc comment's
  "clamped to the document and to char boundaries" hints at the contract.
- **Fix:** normalize both ends with `normalize_caret` in `set_composition_in`, or document the
  raw-range contract explicitly and add tests for the intended range classes.

### F-TR-007 - The "clamps into the new geometry" half of the DPI AC is unobservable and untested

- **Severity:** LOW
- **Confidence:** HIGH
- **Evidence:**
  - `windows/crates/kern-view/src/state.rs:502-530`: caret and anchor re-normalization plus
    the conditional second sync.
  - Display maps are metric-independent (`windows/crates/kern-layout/tests/metrics_seam.rs:103-113`),
    and every setter and edit normalizes the caret, so a pure `set_metrics` cannot change
    `normalize_caret`'s result.
  - `windows/crates/kern-view/tests/metrics.rs`: no case forces or observes a clamp; all six
    tests would pass with the clamp block removed.
- **Expected:** a test that distinguishes "clamped" from "kept", or an explicit statement that
  the clamp is defensive.
- **Actual:** the AC reads as proven but only caret preservation is; the second `sync_layout`
  is effectively dead code.
- **Fix:** add a test that starts from an unnormalized selection (if a public path exists) and
  then changes metrics, or document the clamp as defensive and consider dropping it.

### F-TR-008 - Stale field comment still calls the composition a "policy stub"

- **Severity:** LOW
- **Confidence:** HIGH
- **Evidence:** `windows/crates/kern-view/src/state.rs:104`:
  `/// Provisional IME composition (policy stub; cleared by any edit).`
- **Expected:** the implemented contract: a source-anchored overlay, cleared by document
  edits and undo/redo, kept by motions/selection/metrics changes.
- **Actual:** the comment is from the earlier skeleton and understates the unit.
- **Fix:** update the comment (and mention that metrics changes keep it).

### F-TR-009 - No OKF wiki update or no-impact justification for the unit

- **Severity:** LOW
- **Confidence:** HIGH
- **Evidence:**
  - `git status`: no change under `wiki/`.
  - `wiki/log.md`'s newest unit entry is KU-win-022; `wiki/windows-rewrite.md` ends at [S21]
    (line 112).
  - `AGENTS.md` (OKF contract): a shipped change updates the wiki in the same unit of work, or
    records `Okf-Impact: none` with a reason.
- **Expected:** at ship time a `## [2026-12-10] unit | KU-win-023 ...` log entry and an [S22]
  paragraph (composition policy, source-anchored range, metrics seam), or a written no-impact
  reason.
- **Actual:** neither exists and the report does not mention it.
- **Fix:** add both entries when the unit is committed (or an `Okf-Impact: none` trailer with
  a reason). If the orchestrator owns the commit, record it as an open item.

## Assessment by check area

- **API design.** `Composition` on a **source** range is the right coordinate system - the
  previous display range could not name what a commit replaces - and set/update/commit/cancel
  plus the four commands cover the IME lifecycle. `CompositionPaint` keeps the shell out of
  layout, `EditOutcome::composition_changed` folds into `needs_repaint`, and
  `SyncStats::metrics_changed` makes the metrics path observable. `EditorState::set_metrics`
  and `LayoutEngine::set_metrics` stay generic over `M`, consistent with the rest of the
  codebase, and `Event::DpiChanged(u32)` keeps the non-generic `Event` with an explicit host
  contract. Coherent and sufficient overall. Nits: `set_metrics` bypasses `apply` (so it does
  not clear `last_edits` or seal history like every other entry point - deliberate but
  undocumented); `App::set_metrics` returns an outcome the Win32 host discards and relies on
  the following `DpiChanged` event for the repaint; `App::dpi` stays 96 on a high-DPI monitor
  until the first `WM_DPICHANGED`; `Composition`'s range contract is under-specified
  (F-TR-006).
- **Composition semantics.** The provisional string never enters the document or history
  (pinned by tests and by the random model); commit inserts once through the existing
  `replace_source` pipeline, so undo/redo, dirty tracking and grouping need no special cases;
  the anchored selection wins even after the selection moved; any document edit (including
  undo/redo) clears it; motions, selection changes and metrics changes keep it; a second
  commit and a cancel without one are no-ops. Undo restores the exact pre-commit selection.
  The identity-commit early return is handled explicitly. Sound.
- **Metrics seam.** Ownership is clear: the engine owns `M`, the view forwards, the app
  replaces; `GdiMetrics` is `Rc`-backed, so replacing it cannot dangle. Invalidation is sound:
  `metrics_dirty` defeats both idle early-outs and routes every block through the existing
  re-wrap path, which is valid because display maps are metric-independent. Cost is one full
  re-measure per change (documented). The caret keeps its source offset, the scroll is
  re-clamped and the caret followed, the viewport reflects the new heights. The re-normalization
  is unobservable in practice (F-TR-007).
- **Paint.** `Style::Composition` plus a separate `LinePaint.composition` run is a clean seam:
  the document runs still tile the line (the randomized plan test keeps checking that), the
  overlay is drawn last, and the GDI painter adds the underline under the baseline. Because
  the overlay is not part of `runs`, every `Painter` must remember it - documented on the
  field, and the only painter is GDI. The underline width inherits F-TR-003; the paint position
  inherits F-TR-001/002.
- **Win32 arms.** `GCS_RESULTSTR` preferred over `GCS_COMPSTR` is correct, an empty result still
  commits, `WM_IME_ENDCOMPOSITION` -> Cancel is a no-op after a commit, and `WM_DPICHANGED`
  does the right sequence (apply the suggested rect first, then recreate the font at
  `GetDpiForWindow`, push metrics, dispatch `DpiChanged`, invalidate); PMv2 awareness is set
  before the window exists. `WM_GETMINMAXINFO` is not scaled (documented). Open questions I
  could not settle without a Windows host: the post-commit `WM_CHAR`/`WM_IME_CHAR` window
  (F-TR-004), `WM_IME_SETCONTEXT` (not handled, so the IME's own composition window is not
  explicitly suppressed while the app draws its overlay), and `ImmSetCompositionWindow`
  following the caret rather than the composition anchor. Type-checked only; nothing here ran
  on Windows.
- **Tests.** Independence is real where it matters: the `kern-view` seeded composition mix
  replays primitive edits into a plain `String` model and compares the layout against a fresh
  `Layout::build_with_metrics_and_reveal` after every step (4 seeds x 150 steps); the
  `metrics_seam` tests compare against a fresh `Layout` and also prove the incremental path ran
  (generations, `metrics_changed`, one-shot). Coverage follows the brief bullet by bullet.
  Gaps: no empty-document composition (would have caught F-TR-001), no wrap-boundary or tab
  geometry, no find-focused `Cancel`, no assertion on the composition paint in the randomized
  mixes, and no DPI-clamp case (F-TR-007).
- **Docs/report honesty.** The report's gates reproduce (the sole red is the documented
  timing-flaky `kern-bench` test) and its headless vs type-checked split is accurate. Its
  limitations are candid (real IME, per-clause/caret/multi-line paint, find fields,
  multi-monitor DPI, identical metrics). It does not mention the empty-document paint or the
  wrap/tab geometry, the "clamps" AC is stronger than what is proven (F-TR-007), the
  `composition` field comment is stale (F-TR-008), and the OKF wiki update is missing
  (F-TR-009).

## Strengths

- Composition is a true overlay in source coordinates, and commit reuses the one edit pipeline:
  one primitive edit, one undo step, exact selection restore, dirty tracking for free.
  `commit_inserts_once_and_a_second_commit_is_a_no_op` and the seeded model pin it.
- The policy is explicit and tested, including the awkward cases: anchored range vs moved
  selection, edit-clears, undo-clears, metrics-keeps, cancel, identity commit, multi-line
  provisional text (first line painted, all committed).
- The metrics seam is minimal and principled: a dirty flag over the existing re-wrap path
  instead of a new layout mode, with the display-map reuse argument stated in the docs and the
  result checked against a fresh layout.
- `EditorState::set_metrics` is a complete operation: re-measure, keep the source caret,
  re-clamp scroll, follow the caret, report flags - and it leaves history alone.
- The randomized `kern-view` test is genuinely strong: an independent text model plus a
  full-layout oracle after every step, mixing composition, edits, undo, reveal and DPI.
- The paint seam is small and complete: one style, one run field, one underline, and a
  headless test that asserts the exact underlined run without a device context.
- Win32 code stays thin and policy-free: string extraction, message mapping, IME window
  placement, DPI rect + font recreation. DPI awareness is set at startup.
- Honest bookkeeping: gates reproduce, the Windows-only split is stated, known limitations are
  listed instead of hidden.

## Verdict

**Accept with revisions.** The composition model, the metrics seam and their tests are
correct and well integrated; every gate for the touched crates passes on this machine (the only
red in the workspace run is the documented flaky `kern-bench` CLI test). F-TR-001 should be
fixed before shipping (an invisible composition in a new document defeats the unit's purpose
for its main users), and F-TR-004 should be closed with the post-commit suppression guard
because it is the only data-integrity risk and cannot be validated here. F-TR-002/003 are small
paint geometry fixes, F-TR-005/006/007/008 are polish, and F-TR-009 is a ship-time
documentation item.
