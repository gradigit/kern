# KU-win-030 adversarial review - readable-width insets

- **Unit:** KU-win-030 - apply the persisted `readable_width` as a centered content column (layout inset, wrap width, hit testing, engine key, settings path, empty-document caret).
- **Reviewer:** adversarial subagent
- **Date:** 2026-12-11
- **Scope reviewed:** `windows/crates/kern-layout/src/{layout,engine,hit,metrics,lib}.rs`, `windows/crates/kern-layout/tests/insets.rs`; `windows/crates/kern-view/src/{command,state}.rs`, `windows/crates/kern-view/tests/insets.rs`; `windows/crates/kern-shell/src/{app,config}.rs`, `windows/crates/kern-shell/tests/insets.rs`; `KU-win-030/{brief,plan,build/report}.md`; plus consumers of line geometry (`gdi.rs`, `win32.rs`, `paint.rs`, the pre-existing goldens).
- **Severity:** S1 = blocking (wrong results, panic, data loss, security) · S2 = major · S3 = minor but worth fixing · S4 = nit / observation
- **Verdict:** **pass-with-findings** - no correctness break was found in wrapping, the inset geometry, hit testing, the engine key or the paint pipeline; one S3 (a stale desired column across an inset change) and three S4 observations.

## Findings

### F-AR-001 - S3 - confidence: high

**Where:** `windows/crates/kern-view/src/state.rs:889-896` (`refresh_inset`), reached from `:775-779` (`Command::SetWidth`) and `:780-786` (`Command::SetReadableWidth`); consumed by `:1314-1393` (`move_line` / `move_page`) from the capture at `:1520-1523`.

**Evidence:** `desired_x` is an absolute client x captured on the first vertical motion and kept for the rest of the run. With a readable column the text origin moves whenever the column is re-derived (settings change or window resize), so the stored absolute x no longer names the same text column. `set_metrics` already clears it (`state.rs:657`) for the same reason, but the two inset-affecting commands do not.

**Repro:** `.swarm/scratch/KU-win-030/probe/src/main.rs::desired_column_across_inset_change` (`cargo run` in `.swarm/scratch/KU-win-030/probe`). Three equal 10-char lines at width 400 with readable 200 (inset 100): caret at byte 7 (local x 56), Down; set readable 400 (inset 0, the caret is still local x 56); Down. The probe prints `first Down -> 18, local 56; after inset change local 56; next Down local 80` and FAILs.

**Expected / actual:** expected the second Down to keep the caret's text column (local x 56); actual jumps to the line end (local x 80), because 156 is used as a local x in the new column.

**Fix:** clear `self.desired_x = None` when `refresh_inset` changes the inset (or in both command arms). One line; no behavior change when the inset is unchanged.

### F-AR-002 - S4 - confidence: medium

**Where:** `windows/crates/kern-shell/src/win32.rs:1225-1234` (`position_composition_window`), called at `:296` and `:329`.

**Evidence:** `EditorState::caret_rect()` is `None` for an empty document (`LayoutView::caret_rect_with` returns `None` at zero lines), so the IME composition/candidate window falls back to `(0, 0)`. But with a readable column the synthetic caret line is painted at `state.inset()` (`app.rs:2606-2613`) and the composition overlay is at the inset too (`state.rs:396-399`). The fallback comment "the synthetic caret line sits at the origin" is stale after this unit.

**Repro:** Windows host, empty document, readable width 640 in a 1000 px window, start an IME composition: the overlay paints at x = 180, the candidate window is placed at x = 0. (Host-only; the path is type-checked here but not executable on this Linux host.)

**Expected / actual:** expected the IME window at the caret, x = inset; actual x = 0.

**Fix:** use `app.state().inset()` as the fallback x (and update the comment), or make `EditorState::caret_rect()` return the synthetic caret at the inset when the layout is empty.

### F-AR-003 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/tests/insets.rs:179-197` (`seeded_randomized_columns_and_resizes`).

**Evidence:** the assertions over `line.hits`, `line.selection` and `line.composition` can never execute: the test never opens find, never sets a selection and never starts a composition, so those fields are always empty / `None`. Only the `runs` and `caret` assertions are live. `build/report.md:99-104` nevertheless claims "runs/hits/selection/caret/composition at or after the inset".

**Repro:** delete the three dead loops - the test stays green (no input can make them run).

**Expected / actual:** expected randomized coverage of all five paint fields; actual 3 of 5 are vacuous.

**Fix:** inside the randomized loop, open find with a query that matches, set a selection, and start/update a composition. The behavior itself is correct (see the `find_hits_in_column`, `selection_spans_in_column` and `composition_in_column` probes), so this is a coverage fix only.

### F-AR-004 - S4 - confidence: high

**Where:** `windows/crates/kern-view/src/state.rs:2348-2452` (`invariant_violations`).

**Evidence:** the checker validates caret legality, selection ordering, block coverage and scroll bounds, but not the new inset state. `self.inset`, `self.readable_width` and `engine.layout().inset()` can disagree - a future setter that forgets `refresh_inset`, or a direct `engine.set_inset` - and nothing detects it, even though the layout contract (`state.rs:105`) now includes the inset.

**Expected / actual:** expected `inset == centered_inset(width, readable_width)` and `layout().inset() == inset` among the checked invariants; actual neither is checked.

**Fix:** add both comparisons to `invariant_violations`.

## What held up

I tried hard to break the inset layout, hit testing, the engine key and the paint pipeline; everything below held:

- **A/B oracle is genuine and unchanged:** `kern-layout/tests/wrap_equivalence.rs` passes unmodified against `tests/golden/wrap_defaults.txt` (94 s here; the golden is unchanged in git and its regeneration is refused unless the `kern-layout` sources hash to the captured pre-change value, so it cannot be re-blessed from this tree). It digests every `LineBox` field including `x`, viewports, sampled hit testing and engine views.
- **Engine transitions:** 10 `(width, inset)` sequences including inset changes alone, width+inset together, repeated requests, inset == width/2, width 0, infinite width, and `set_inset` twice before a sync. Every line and every caret rect (both affinities) equal a fresh `Layout::build_with_inset`, and the second identical sync is idle.
- **Hit testing at the edges:** clicks at `line.x - 1`, `line.x`, `line.x + width`, `line.x + width + 1`, ±1e9, ±inf, and NaN x/y. Results stay inside the clicked line, are monotone in x, and no clamp panics.
- **Caret round trip with proportional metrics:** every char boundary of 5 documents × 2 metrics × 3 widths × 3 fractional insets. The only collapses are the documented same-display / same-painted-rect ones.
- **View relayout is fresh:** after `SetReadableWidth` at 6 `(width, readable)` pairs × 6 caret offsets (including offsets inside a heading and on an empty line), the view equals a fresh `Layout` at `Reveal::caret(caret)` line for line; caret and selection are preserved; clearing returns to full width. Same after `SetWidth` with the column active (3 × 6 transitions).
- **Randomized engine-vs-layout differential:** 120 steps mixing edits, width changes and raw inset changes (including inset > width/2). Every line, sampled caret rect and sampled point query agree with a fresh layout.
- **Pure-helper torture:** 16 interesting f32 values (subnormals, ±0, MAX, ±inf, NaN, negatives) for width / readable / inset. `content_width(w, 0)` is bit-identical to `w`; `centered_inset` is always finite and non-negative and never exceeds width/2; a positive inset never yields a negative or NaN wrap width.
- **Empty document:** the synthetic line, caret and composition paint at the inset in the view and the shell; an engine that synced an empty document first lays out later text at the inset.
- **Shell consumers:** find hit spans in a column (25 randomized rounds) equal the line-relative selection geometry plus `line.x`; selection spans equal `line.x + range_lines`; composition on a non-empty line stays line-relative inside the line. Status row, find strip and settings sheet stay full width / client-centered as designed.
- **Degenerate inputs:** NaN/±inf/negative/MAX widths and insets, `usize::MAX` source offsets, zero client width - no panic, caret rects finite where the layout is finite.
- **Gates reproduced here:** `cargo test -p kern-layout --test insets -p kern-view --test insets -p kern-shell --test insets` green (11 + 11 + 7); `cargo test -p kern-layout --test wrap_equivalence` green; `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo fmt --all -- --check` clean; `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds (pre-existing `windres` warning only); `cargo test --workspace --no-fail-fast` green.

## Verdict

**pass-with-findings.** The inset arithmetic is consistent across every producer and consumer I could reach (layout, engine view, caret rects, hit testing, selection spans, find spans, composition, paint runs), the engine key correctly invalidates on inset changes in any order, and the inset-0 path is pinned to the pre-change golden. The findings are one S3 (a stale absolute desired column after the inset changes, one-line fix) and three S4s (the IME candidate window still at the origin on an empty document, three vacuous assertions in the shell's randomized inset test, and the missing inset invariants). No S1/S2 defect was found.
