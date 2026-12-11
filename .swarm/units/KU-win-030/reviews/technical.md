# KU-win-030 technical review: readable-width insets

Reviewer role: technical reviewer (read-only) · Date: 2026-12-11
Repository: `~/Projects/kern` (changes uncommitted on top of `6990695`)

Reviewed: the full diff of `kern-layout`, `kern-view` and `kern-shell` against HEAD, the three
new `tests/insets.rs` suites, the brief/plan/build report, and the KU-win-029/030 refinement
notes. Severity is the impact if the finding is real (Critical/High/Medium/Low); confidence is
how sure I am it is real (High/Medium/Low).

**Summary: no correctness defect found.** Seven low-severity findings: one small UX state bug,
one unit-semantics gap, one avoidable performance cost, and four documentation/test-evidence
nits. The core geometry change is correct, the default path is genuinely unchanged, and every
gate I re-ran passes.

## Verification I ran (not taken from the report)

All in `windows/`:

| Check | Result |
|---|---|
| `cargo build --release` | exit 0 |
| `cargo test --workspace --no-fail-fast` | exit 0, 65 test suites ok, 0 failures |
| `cargo test -p kern-layout --test wrap_equivalence` | 1 passed, 1 ignored (107 s) - the pre-change A/B golden |
| `cargo test --workspace --test insets` (all three suites) | 11 + 11 + 7 passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean (warm target) |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | clean (only the pre-existing `windres` warning) |
| `cargo fmt --all -- --check` | exit 0 |

The full test log is at `.swarm/scratch/KU-win-030/reviewer-workspace-test.log`.

## Findings

### F-TR-001 - `desired_x` survives an inset change and keeps an absolute column

- **Severity**: Low · **Confidence**: High
- **Evidence**: `windows/crates/kern-view/src/state.rs:95` (field), `:1521-1522` (captured as an
  absolute `rect.x`), `:1321`/`:1367` (reused as an absolute point), `:780-786` and `:889-896`
  (`SetReadableWidth`/`refresh_inset` never clear it; `set_metrics` at `:657` does).
- **Expected**: after a readable-width change or a resize that recenters the column, the next
  Up/Down/Page motion keeps the same column **in the text**.
- **Actual**: `desired_x` is an absolute window x captured before the change. The column moves by
  the inset delta while `desired_x` does not, so the next vertical motion lands at a column
  shifted by that delta (e.g. Down, resize/recenter, Down).
- **Fix**: clear `desired_x` in `refresh_inset` when the inset changes (or store the desired
  column line-relative and add `line.x` when resolving).

### F-TR-002 - `width` is still documented as the wrap width

- **Severity**: Low · **Confidence**: High
- **Evidence**: `windows/crates/kern-layout/src/engine.rs:724` ("`width` is the wrap width"),
  `windows/crates/kern-view/src/state.rs:259` ("The wrap width in pixels (the full coordinate
  space)" - self-contradictory) and `:610`, `windows/crates/kern-view/src/command.rs:147`.
  `engine.rs:13-27` also lists "all four key components" without the global inset invalidation.
- **Expected**: `width` is the full layout coordinate space; text wraps at
  `content_width(width, inset)` (`Layout::width` at `layout.rs:338-342` was correctly reworded).
- **Actual**: four public docs still equate `width` with the wrap width, which is false once an
  inset is set, and the reuse contract omits the inset condition that `set_inset` documents.
- **Fix**: reword those docs to "full layout width; wraps at `content_width(width, inset)`" and
  add the inset to the reuse contract.

### F-TR-003 - `build_with_inset` parameter order diverges from its siblings

- **Severity**: Low · **Confidence**: High
- **Evidence**: `windows/crates/kern-layout/src/layout.rs:186` `build_with_metrics(index, width,
  metrics)`, `:198` `build_with_metrics_and_reveal(index, width, metrics, reveal)`, `:218-224`
  `build_with_inset(index, metrics, width, reveal, inset)`; `engine.rs:553`
  `LayoutEngine::new(index, width, metrics)`.
- **Expected**: the new public constructor follows the established `(index, width, metrics, ...)`
  order.
- **Actual**: `metrics` precedes `width`, so a caller switching constructors (or wrapping a test
  double) must reorder arguments; both orders type-check in some generic contexts.
- **Fix**: reorder to `(index, width, metrics, reveal, inset)`, or document the grouping reason.

### F-TR-004 - The "direct A/B test" is a delegation equivalence; the column oracle is parameterized by the implementation

- **Severity**: Low · **Confidence**: High
- **Evidence**: `windows/crates/kern-layout/tests/insets.rs:100-123` compares
  `build_with_inset(..., 0.0)` with `build_with_metrics_and_reveal`, which now delegates to it
  (`layout.rs:198-205`); `tests/insets.rs:126-153` builds its "independent oracle" at
  `layout.content_width()`; `.swarm/units/KU-win-030/build/report.md:78-81` calls the first a
  "Direct test".
- **Expected**: a test that would fail if the zero-inset path were wrong.
- **Actual**: the zero test compares a function to its own delegate, so it can only pin the
  delegation, not the behavior; the column oracle would also accept a wrong (but
  self-consistent) `content_width` because it is fed from the implementation. The genuine A/B is
  the untouched pre-change `wrap_defaults.txt` golden, which I re-ran and which passes (its
  digest includes `line.x`, `wrap_equivalence.rs:98`).
- **Fix**: keep the golden as the A/B claim, reword the report, and add a literal expectation
  (e.g. a known document at `width=100, inset=10` wraps exactly like `width=80`) so the arithmetic
  is pinned independently of `content_width`. The explicit `content_width_math` test already
  covers the simple cases.

### F-TR-005 - No non-zero-inset paint-plan golden

- **Severity**: Low · **Confidence**: High
- **Evidence**: the paint goldens (`windows/crates/kern-shell/tests/golden/paint_plan.golden`,
  `paint_plan_shaped.golden`, driven by `tests/paint_plan_golden.rs`) are inset-0 only; no golden
  was added in this diff (`git status`). The paint-side composition of `line.x` lives at
  `windows/crates/kern-shell/src/app.rs:2575,2589,2597,2808`. The KU-win-030 refinement (§1.6)
  recommends the same.
- **Expected**: at least one golden plan with a readable column (and one margin click) pinning
  runs, find hits, selection spans, caret and composition at the inset.
- **Actual**: only property assertions (`run.x >= inset`, etc.) and the zero-inset goldens; a
  regression that adds `line.x` twice or drops it from one of the four sites would have to break
  an invariant to be caught.
- **Fix**: add one inset paint golden (and one margin-click case) to `paint_plan_golden.rs`.

### F-TR-006 - Opening or starting with a readable column lays out twice

- **Severity**: Low (Medium on very large documents) · **Confidence**: High
- **Evidence**: `windows/crates/kern-shell/src/app.rs:710-719` (`open_decoded` builds
  `EditorState::new` and then calls `set_readable_width`), `:975-985` (`with_config` after
  `App::new`), `windows/crates/kern-view/src/state.rs:188-198` (the constructor lays out at inset
  0), `:884-896` with `windows/crates/kern-layout/src/engine.rs:632-638` (an inset change
  re-wraps every block). A settings change touching font size and readable width also re-wraps
  twice (`app.rs:1317-1328`).
- **Expected**: one layout pass at the configured inset on open/startup.
- **Actual**: a full layout at inset 0 followed by a full rewrap of every block whenever
  `readable_width` is set and fits; on the 3.8 MB fixture that is a second full pass on every
  open. (Correctness is unaffected.)
- **Fix**: thread the inset/readable width into `EditorState::new` (or `LayoutEngine`
  construction) before the first sync, and in `apply_settings_with` apply the readable width
  before/with the metrics rebuild so the document re-wraps once.

### F-TR-007 - `readable_width` is physical pixels while `font_size` is logical pixels

- **Severity**: Low (Medium if the setting is meant to be DPI-independent) · **Confidence**: Medium
- **Evidence**: `windows/crates/kern-shell/src/config.rs:83-84` (font size is "logical pixels at
  96 DPI") vs `:87-93` (readable width is "in pixels", unqualified); `app.rs:1093-1100` applies
  `Event::Resize` width directly (the physical client rect under per-monitor DPI awareness,
  `win32.rs:115,778-779`); GDI fonts are re-scaled on DPI change (`win32.rs:354-387`).
- **Expected**: one stated unit for persisted UI lengths - either logical pixels scaled by
  `dpi/96`, or explicitly physical pixels.
- **Actual**: the font is DPI-scaled but the column is not, so the same `readable_width = 640`
  holds fewer characters at 150%/200% DPI. The report's limitation only covers font-size
  changes, not DPI.
- **Fix**: decide and document the unit; if logical, scale the readable width by `dpi/96` when
  deriving the inset. Add a DPI case to the shell insets test.

## Strengths

- **One geometry owner.** `LineBox.x` is the inset in `Layout`, in `LayoutView` (including the
  synthetic empty-block line), and in every engine line; the paint plan adds it at exactly the
  four window-space sites; `range_lines` stays line-relative; `link_at_point` subtracts it for
  its extent check. I found no x consumer that was missed.
- **Default path exact by construction, and proven.** `content_width` returns `width` bit-for-bit
  at inset 0, `line.x` is 0, and the engine's `inset_changed` is only set by a real `set_inset`.
  The pre-change `wrap_defaults.txt` golden (digest includes `line.x`) passes unmodified - I
  re-ran it - and the full workspace suite is green.
- **Engine integration is complete.** `inset_dirty` guards both idle early-outs, is consumed
  into `SyncStats::inset_changed`, is part of `is_empty`, forces the width-change rewrap path,
  clears the per-slot atom/stop caches, and all three slot-build sites use `wrap_width`.
- **Hit testing is right.** Both copies use `(point.x - line.x).clamp(0.0, max_x)` with the
  existing NaN/negative guards; left-margin clicks resolve to the line start (the stop walk seeds
  the line start at x 0), right-margin clicks to the content end, never to another line, and the
  round-trip tests check the documented collapses.
- **Settings integration is correct.** A readable-width change is layout-affecting but not
  metric-owned: it goes through `set_readable_width`, never rebuilds metrics, preserves the
  caret/selection, and keeps the palette-only theme path separate. The updated sheet test now
  observes the applied inset instead of only the stored value.
- **Normalization is consistent and layered.** Config, the view command and the layout helper
  all reject non-finite/non-positive values; the empty-document caret and composition use the
  inset; chrome stays full width and the sheet centers on the client.
- **Honest report.** The limitations (pixels vs ems, symmetric inset, non-client scrollbar,
  the pre-existing tiny-width CRLF hit corner, host-only GDI claims) match what the code shows.

## Open questions (not findings against this unit)

1. **Units.** Pixels today (F-TR-007 plus the report's font-size note). Ems/ch presets are the
   natural follow-up; the schema can stay pixels.
2. **Asymmetric insets.** `content_width`/`centered_inset` are the seam; the outline sidebar
   would need `{left, right}` and an engine key change.
3. **Measurement.** There is no benchmark row for the inset rewrap cost on the 3.8 MB fixture
   (the 030 refinement lists one). If the sheet step is noticeable, debounce it.
4. **Docs outside scope.** `windows/BRING-UP.md` still describes readable width as a no-op; it
   is outside this unit's file scope, so it is a follow-up, not a finding.

## Verdict

**Accept.** Every acceptance gate I re-ran passes (release build, workspace tests, GNU check,
clippy, fmt), and the pre-change A/B golden is genuine and green. The inset model is coherent
across layout, hit testing, the incremental engine, the view and the shell, and the default path
is exact. All findings are low severity: F-TR-001 (stale `desired_x`) and F-TR-006 (double
layout) are worth folding into the next polish unit, F-TR-002/003/004/005 are documentation and
test-evidence improvements, and F-TR-007 needs a product decision on units.
