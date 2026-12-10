# KU-win-029 regression review

- Unit: KU-win-029 (link handling + status line)
- Role: regression reviewer
- Baseline: `ed8cdda` (KU-win-028), working tree carrying the KU-win-029 change
- Date: 2026-12-11
- Review-only session: no product or test file was modified; scratch lives in `.swarm/scratch/KU-win-029/`
  (`regression-test-workspace.log`, `regression-check-windows-gnu.log`, `probe/`).

## Checks

| # | Check | Baseline | Current | Result |
|---|---|---|---|---|
| 1 | Previous tests pass, assertions intact | KU-win-028 reported 865 tests, 0 failures | 63 suites, **897 passed, 0 failed, 4 ignored** (`cargo test --workspace --no-fail-fast`, exit 0) | pass (one assertion pair made conditional, F-RR-002) |
| 2 | Goldens changed only for viewport shrink/status | 2 golden files at `ed8cdda` | Both regenerated; every hunk accounted for (details below) | pass |
| 3 | All previous suites pass | - | `--no-fail-fast` run exit 0; no failure anywhere. The known `kern-bench cli_contract` timing flake did not occur this run | pass |
| 4 | Cargo.lock unchanged/additive; Cargo.toml only the intended feature | - | `windows/Cargo.lock` unchanged (0 lines); `kern-shell/Cargo.toml` adds only `Win32_UI_Shell` | pass |
| 5 | GNU-target check still passes | passed at KU-win-028 | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0; only the pre-existing `windres` warning | pass |
| 6 | Scope: OWN paths only (+ orchestrator program.md) | - | All 19 modified tracked files are under `windows/crates/kern-shell/**`, `windows/crates/kern-view/**` or `.swarm/program.md`; the new files are all in OWN paths. `windows/.swarm/` is untracked scratch dated Dec 8-10, before this unit started (Dec 11), so it is pre-existing, not this unit's | pass |

## Golden inspection (check 2)

`git diff -- windows/crates/kern-shell/tests/golden/` was read hunk by hunk:

- `paint_plan.golden`, showcase: `plan height 400 -> 376` (exactly the 24 px status height); a `status` block is added; every painted line's `y` moves `-4`; the last table row (line 19, `y=380`) is clipped; no run width, style, text, hit or selection span changed.
- `paint_plan.golden`, find: `plan height 212 -> 188` and `find y 212 -> 188`; a `status` block is added; line 10 is clipped at the new bottom. Nothing else changed.
- `paint_plan_shaped.golden`: `plan height 200 -> 176`; a `status` block is added; line 0 is unchanged.
- `paint_plan_golden.rs`: the renderer gained the status lines only; it is not an assertion change.

The `-4` is not a second change: the scenario's caret is on line 18 (`y=360..380`). With the 376 px viewport the view scrolls by 4 to keep it visible. Verified with a scratch probe replaying the same fixture: client 400 -> `scroll=4, viewport=376, caret_y=356`; client 424 (the old editor height) -> `scroll=0, viewport=400, caret_y=360`, i.e. the old golden. So both goldens differ only by the deliberate shrink and the status row.

## Findings

### F-RR-001 - Clicks on the status strip reach the editor link gesture

- Severity: S3 (minor)
- Confidence: high (executed probe)
- Evidence: `windows/crates/kern-shell/src/app.rs`, `handle_mouse` Down branch: `caret_at` then `state.link_at(caret.offset)`; `caret_at` falls back to the current caret when the hit test returns `None`, and `HeightSummary::line_at_y` (`windows/crates/kern-layout/src/summary.rs:112`) clamps a `y` past the document to the last line. The find strip is intercepted before this (`app.rs:1520-1540`), the status strip is not. Scratch probe, 400x200, `"[docs](https://example.com)\n"`, `status_height=24`, `viewport=176`: Ctrl+click at `(20, 178)` (inside the status strip) produced `[OpenUrl("https://example.com")]`; the same click at `(20, 5)` produces the same effect. A plain click at `(20, 178)` also moves the caret into the hidden line.
- Expected: a click on the status strip is chrome and has no document effect (the Win32 host already restricts the hand cursor to `y < viewport_height` in `WM_SETCURSOR`).
- Actual: Ctrl+click on the status strip can open the link on the document line at the clamped y; a plain click moves the caret there.

### F-RR-002 - One seeded settings test no longer asserts its hit/composition invariants when the editor has no room

- Severity: S4 (nit, justified)
- Confidence: high
- Evidence: `windows/crates/kern-shell/tests/settings.rs` (`seeded_settings_changes_keep_the_plan_invariants`): `if find_open { hits > 0 }` and `if composition { ... }` are now gated by `editor_has_room = viewport_height() > 0`. The window is 360x200, the maximum font is 96 -> line height 120, so status 124 + find strip 128 = 252 > 200 and the viewport really is 0: no hit or composition can be painted. The gate is exact, not a broad relaxation, and every other assertion in the round is unchanged.
- Expected: previous assertions intact.
- Actual: two invariants are skipped only in rounds where nothing can be painted. No behavior regression; noted because it is the only assertion relaxation in the diff.

### F-RR-003 - Status strip and find strip overlap in a client shorter than their sum

- Severity: S4 (nit, extreme font/window edge)
- Confidence: high
- Evidence: `status_paint` uses `height = min(status_height, client_height)`, `y = client_height - height`; `editor_viewport_height` clamps the editor to 0 and the find strip is placed at `plan.height`. At client 200 with font 96: find strip `0..128`, status `76..200` (52 px overlap), and GDI paints the status after the strip, so it covers the lower find row. The new `tests/status.rs` asserts `strip.y + strip.height == status.rect.y` only for a normal-size window.
- Expected: the chrome never overlaps (strip shrinks or status yields when there is no room).
- Actual: overlap once `client_height < status_height + find_strip_height`.

## Accepted deltas (not findings)

- Test files `app.rs`, `composition.rs`, `editing.rs`, `find.rs`, `replace.rs`: expected values now subtract `app.status_height()`; all assertions remain exact. `settings.rs` also updates the `plan.height + strip.height + status.height == 200` identity.
- `repro.rs`: `Effect::OpenUrl(_)` added to the no-op arm of the replay host (exhaustiveness for the new effect).
- `set_client_height` now reports "changed" when the client height changes even if the clamped viewport did not: correct, because the status rect still moves.
- `set_metrics` now always re-applies the viewport height (previously only with find open): intended, since the status height follows the line height.

## Verdict

**pass-with-findings** - no regression in previous tests, goldens, lockfile, GNU target or scope; one S3 edge (F-RR-001, status-strip clicks reach the link gesture) and two S4 nits.
