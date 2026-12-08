# KU-win-013 adversarial review - `kern-layout` M0

| | |
|---|---|
| Unit | KU-win-013 (metrics, wrapping, line boxes, height summary, viewport, hit testing) |
| Role | Adversarial reviewer (subagent) |
| Date | 2026-12-08 |
| Repo | `~/Projects/kern` at `6069b17` + uncommitted KU-win-013 work |
| Sources read | `windows/crates/kern-layout/src/{metrics,summary,layout,hit,geometry}.rs`, `windows/crates/kern-layout/tests/`, `.swarm/units/KU-win-013/{brief,plan}.md`, `build/report.md`, `kern-core/src/display.rs` |
| Method | Read-only against the repo; probes built outside the workspace in `.swarm/scratch/KU-win-013/review` (path dependencies into `windows/crates`) and run against the crate's public API. Existing suite re-run on this host. No repo source was modified. |

**Verdict: pass-with-findings.** No crashes, no tiling violations and no width-accounting
errors were found, but hit testing past a line's own text resolves to a caret on a
different line (F-AR-001, S2), and fractional line heights break the `y_for_line` /
`line_at_y` agreement the height summary documents (F-AR-002). Two further
empty-display-line and documentation issues are recorded.

## Findings

### F-AR-001 - Hit testing walks caret stops past the end of the clicked line

| Field | Value |
|---|---|
| Severity | **S2** (wrong caret on a normal click; no crash, no data loss) |
| Confidence | High - reproduced by a failing regression test |
| Location | `hit.rs:84-120` (`walk_line_stops`), `hit.rs:123-145` (`nearest_display`), reached from `hit.rs:54-63` (`offset_at_point_with`) |

**Evidence.** The stop walk for a line starts at the line's first atom and then keeps
visiting atoms of the *rest of the display line*; `x` continues from the first line's pen
instead of stopping at `line.display.end`. `nearest_display` therefore chooses among
caret stops that do not belong to the line the point is on.

**Repro** (`.swarm/scratch/KU-win-013/review/tests/attack.rs`):

```rust
let layout = Layout::build(&BlockIndex::new("abcdef"), 20.0);
// Three visual lines: 0..2 at y=0, 2..4 at y=20, 4..6 at y=40.
layout.offset_at_point(Point::new(24.0, 5.0)); // -> Some(3)
layout.caret_rect(3);                          // -> Rect { x: 8.0, y: 20.0, .. }
layout.offset_at_point(Point::new(100.0, 5.0)); // -> Some(6)
layout.caret_rect(6);                          // -> Rect { x: 16.0, y: 40.0, .. }
```

**Expected vs actual.** `hit.rs` documents "`x` is clamped to the line (the nearest caret
boundary wins...)". For `(24, 5)` the line-0 stops end at x=16, so the result should be the
nearest stop *on line 0* (the wrap boundary, which the ropey rule may assign to line 1).
Actual: a stop strictly inside line 1 (x=8 on that line); at x=100 the caret lands at the
end of line 2. A scan of one wrapped paragraph at widths 24/40/64/100 found 32/1075,
60/1107, 176/1300 and 104/1212 one-pixel x positions that resolve past their line, with a
caret one line height away.

**Note on test blindness.** The existing round-trip tests cannot see this: the wrong
result is a fixed point of `point -> offset -> caret -> point` because both directions use
the same display-line ownership. The property that fails is "a point on line k resolves
to an offset no further than the end of line k".

**Fix.** Bound the walk to the clicked line: skip atoms with
`display.start >= line.display.end`, and register the line's own end at the x measured at
`line.display.end` (not at the display-line end). Equivalently, clamp the candidate stops
to `[line.display.start, line.display.end]` before choosing the nearest.

### F-AR-002 - Fractional line heights: `y_for_line` rounds to f32, `line_at_y` compares in f64

| Field | Value |
|---|---|
| Severity | **S3** (boundary-only, but a real geometry inconsistency with realistic fractional metrics) |
| Confidence | High - reproduced by a failing regression test |
| Location | `summary.rs:90-92` (`y_for_line`), `summary.rs:100-108` (`line_at_y`), `summary.rs:137-144` (`prefix_le`/`prefix_lt`) |

**Evidence.** Heights are accumulated exactly in `f64` but `y_for_line` returns
`prefix as f32`, while `line_at_y` compares `f64::from(y)` against the exact prefix. When
the exact prefix rounds *down* to f32, `y_for_line(k) < prefix(k)`, so `line_at_y` returns
line `k-1`. Example: the exact sum of ten `0.1f32` values is `1.0000000149011612` in
f64, whose nearest f32 is `1.0`; `line_at_y(1.0)` is 9.

**Repro** (`tests/attack.rs`):

```rust
let layout = Layout::build_with_metrics(
    &BlockIndex::new(&"x\n".repeat(200)),
    1000.0,
    MockMetrics::monospace().with_line_height(18.4),
);
// for (flat, line) in layout.lines().enumerate():
//   layout.summary().line_at_y(line.y) != Some(flat)   // 91 of 200 lines
// line 5 top 0.5 -> line_at_y = Some(4)
```

**Expected vs actual.**
- `y_for_line(k)` is documented as the top of line `k` and
  `y_for_line(i+1) - y_for_line(i)` as the height of line `i`; with 18.4 px heights,
  26 of 99 adjacent pairs have `y + height != next.y`, and the f32 running sum is
  3679.9932 vs `total_height()` 3680.
- The crate's own invariant 5 ("the height summary and the line boxes always agree",
  `lib.rs:30-31`) and the test helper `assert_tiling` (`y` accumulated in f32 equals
  `total_height`) both fail at fractional heights; they only ever run at 20.0.
- Consequence: `block_at_y(line.y)` returns the previous line for roughly half the lines,
  and a viewport requested at an exact line top starts one line early.

**Fix.** Compare in the precision the API exposes: round the running prefix to f32 before
the `<=`/`<` test in `prefix_le`/`prefix_lt` (or store the rounded f32 tops alongside the
Fenwick tree), or return `f64` from `y_for_line`. At minimum, do not claim exact agreement
between the two surfaces, and add a fractional-height case to `assert_tiling`.

### F-AR-003 - Empty-display visual lines are unreachable; their caret is drawn on a later line

| Field | Value |
|---|---|
| Severity | **S3** (hidden-only blocks and width-0 wrapping; visible only to selection/caret UX) |
| Confidence | High on behaviour; the "bug vs intended ropey collapse" call is the design question |
| Location | `layout.rs:288-298` (`line_at_display`), `hit.rs:26-40` (`caret_rect_with`), `hit.rs:54-63` (`offset_at_point_with`) |

**Evidence.** A visual line can have an empty display range (a hidden-only block, or a
hidden run split onto its own line at `width <= 0`). `caret_rect` resolves
`display -> line` with `line_at_display`, whose ropey rule gives a shared display start to
the *last* line starting there, so an empty-display line can never own a display offset.
`offset_at_point` maps the offset through the whole display map, so it cannot return an
offset in the clicked empty line either.

**Repro** (`tests/attack4.rs`, `tests/attack.rs`):

```rust
let layout = Layout::build(&BlockIndex::new("[a]: /x\n\n[b]: /y\n\nabc\n"), 1000.0);
// blocks 0 and 1 are hidden-only, each owns one 20 px line at y=0 and y=20
layout.caret_rect(0);                       // -> (x 0, y 40)   (two lines below block 0)
layout.offset_at_point(Point::new(0.0, 0.0)); // -> Some(0), whose caret is at y=40
// width 0:
let layout = Layout::build(&BlockIndex::new("*a*"), 0.0);
// line 0 = hidden "*" (display 0..0), line 1 = "a*" (display 0..1)
layout.caret_rect(0);                       // -> (x 0, y 20)
```

**Expected vs actual.** A caret for a source offset inside block 0 should be drawn on
block 0's line (y=0), or at worst on the first line sharing its display position. Actual:
it is drawn two lines down, so clicking y=0 shows the caret at y=40. `kern-core` documents
the display ambiguity for renderer "caret up/down", but here an exact source offset is
available and is discarded.

**Fix.** In `caret_rect`, resolve the owning display line from the source first
(`line_of_source`), then choose the visual line within it with a source-based tie-break.
In `offset_at_point`, resolve the display offset inside the clicked `LineBox`
(restrict the preimage to `line.source`), so a click on an empty line returns an offset in
that line.

### F-AR-004 - Width documentation contradicts behaviour for NaN and -infinity

| Field | Value |
|---|---|
| Severity | **S4** (documentation) |
| Confidence | High |
| Location | `layout.rs:121-126` |

**Evidence / repro.** The doc says "A non-finite width is treated as no wrapping". Actual
(`tests/attack.rs::probe_widths`):

```
width NaN  -> stored 0    -> 3 lines for "abc" (one atom per line)
width +inf -> stored inf  -> 1 line
width -inf -> stored -inf -> 3 lines (one atom per line)
```

**Expected vs actual.** Only `+inf` disables wrapping; `NaN` is coerced to 0 and `-inf`
behaves like any negative width. The code is defensible; the sentence is wrong.

**Fix.** Reword: "an infinite width disables wrapping; `NaN` is treated as 0; `width <= 0`
forces one atom per line".

## What held up

Attacked and did not break:

- **Existing suite**: 53/53 `kern-layout` tests pass on this Linux host
  (10 unit + 24 layout + 8 viewport + 10 hit + 1 randomized), matching the build report.
- **Tiling**: for a corpus with CRLF, astral chars, tabs, hidden markers and widgets, at
  widths `{NaN, +inf, -inf, -8, 0, 0.5, 7.5, 16, 40}` (plus 100, 1000 elsewhere), every
  block's line boxes tile its source and display ranges exactly, in order, with no gap or
  overlap, and `content_*` nested inside.
- **Width accounting**: an independent atom-by-atom recomputation (text chars, tab stops
  restarting per visual line, widget advance, hidden zero width) matched `LineBox::width`
  on 10 documents x 8 widths x 2 metric flavours with **0 mismatches**. No line exceeded
  the wrap width with more than one positive-advance atom and no trailing whitespace -
  the documented hanging-whitespace / single-atom overflow rule is the only overflow.
- **Height summary core**: Fenwick vs naive prefix oracle, `update == rebuild`,
  insertion/removal shifting, zero-height skipping and out-of-range clamping
  (`y_for_line(usize::MAX)` = total) behave as documented for integral heights.
- **Viewport**: naive-prefix agreement at many scroll positions, clamping of negative /
  beyond-end scroll, viewport taller than the document, zero height, and the documented
  zero-height-line rules (skip at the top boundary, include between visible lines).
- **Caret round trip within a line**: for every line of a 50-block document at four
  widths, a point at the line's start (`x = 0`, mid-line `y`) resolves to a source whose
  caret is on that same line; hit testing mid-line never moved vertically.
- **No panics**: 1190 combinations of documents (empty, blank-only, CRLF, hidden-only,
  fenced code, astral, tabs, widgets), widths (`NaN`, `±inf`, negative, 0, 0.5, 8, 1000,
  `f32::MAX`) and line heights (0, 0.1, 20, 20.5, -3, `NaN`, `inf`), each exercising every
  public surface incl. `usize::MAX` offsets and NaN/`±inf` points: **0 panics**.
  `HeightSummary::update` out of range panics as documented.
- **The single documented hit-test collapse** at the document end is the only display
  round-trip mismatch the suite's sweeps report.
- `cargo clippy -p kern-layout --all-targets -- -D warnings` and `cargo fmt --check` are
  clean on this host.

## Limits of this review

- Mock metrics only; no DirectWrite, no real font shaping. Cluster behaviour beyond
  surrogate pairs is the metrics contract, not tested here.
- The performance numbers in the build report were not re-measured; the benchmark binary
  was read for scope only.
- F-AR-003 (and the ropey-boundary aspect of F-AR-001) is a design judgement as much as a
  defect: if collapsing hidden positions forward is intended, F-AR-003 should be
  downgraded to a documented limitation, but the click -> caret two-line jump still
  deserves a decision.
