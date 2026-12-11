# KU-win-030 finding triage (2026-12-11)

## Accepted (fix now)
- **F-TR-001 / F-AR-001 (S3)** `desired_x` is an absolute client column that is not rebased when the readable column changes (settings or resize), so the next Up/Down jumps to the wrong text column (repro: local x 56 -> 80). Fix: clear `desired_x` in `refresh_inset` and add a test.
- **F-TR-002 (Low)** `width` is still documented as "wrap width" in `LayoutEngine::sync`, `EditorState::width`/`set_width`, `Command::SetWidth`, and the reuse contract omits inset invalidation. Fix the docs/contract.
- **F-TR-003 (Low)** `Layout::build_with_inset(index, metrics, width, ...)` reorders arguments versus sibling constructors and `LayoutEngine::new`. Make the order consistent.
- **F-TR-004 (Low)** The report's "direct A/B test" is a delegation tautology and the column oracle is parameterized by the implementation's `content_width`. Correct the report to credit the genuine pre-change golden A/B.
- **F-TR-005 (Low)** Add a non-zero-inset paint-plan golden so the four `line.x` paint sites are pinned, not just property-tested.
- **F-TR-006 (Low)** Opening with a readable column lays out twice (full at inset 0, then rewrap), and a font-size+readable settings change rewraps twice. Fix the ordering so there is one layout.
- **F-TR-007 (Low)** `readable_width` is physical pixels while `font_size` is logical-at-96-DPI, so the column changes character count with DPI. Decide and document the unit (prefer logical units for consistency, or document physical explicitly).
- **F-AR-002 (S4)** IME composition window falls back to `(0,0)` on an empty document while the caret/composition paint at the inset. Fix the host fallback (type-checked).
- **F-AR-003 (S4)** The shell randomized test's `hits`/`selection`/`composition` assertions are vacuous (find never opened, no selection/composition set). Make them exercise the claims.
- **F-AR-004 (S4)** `invariant_violations` does not check `inset == centered_inset(width, readable_width)` or `layout().inset() == inset`. Add them.
- **F-RR-001/002 (S4)** Report omits the setup-width change; `LayoutView` reads the live `engine.inset` while wrapping comes from the last sync. Fix the trap (read the synced inset) and the report.

## Deferred
- Em/ch presets, asymmetric insets, per-document override, zoom.
- Quick open + list overlay, outline, tabs, images, DirectWrite pure half, benchmark packet, Windows bring-up - later units.

## Rejected
- None.
