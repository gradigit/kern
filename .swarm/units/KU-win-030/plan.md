# KU-win-030 plan

## Approach A (chosen)
- kern-layout: `Layout::build_with_inset(index, metrics, width, reveal, inset: f32)` and `LayoutEngine` carry an `inset` in its key/state; `LineBox.x = inset`, wrap width = `width - 2*inset` (clamped at 0). Hit testing subtracts `line.x` before nearest-stop search; clamp the result to the line.
- kern-view: `EditorState::set_readable_width(Option<f32>)` forwards to the engine; the settings path marks readable width as layout-affecting.
- kern-shell: compute inset from config `readable_width` and client width (`inset = max(0, (client_w - readable_w)/2)`), pass to layout; status/find/sheet strips keep full width.
- Empty document: caret/composition x uses the inset.

## Approach B (rejected)
- A viewport-only margin in the painter: text would still wrap at full width and hit testing would disagree.

## Risks
- The A/B default must be exact: `inset == 0` must take the same code path (or be proven identical).
- `LineBox.x` is used in many places (selection spans, find hits, composition, hit tests); audit every consumer.
- Engine key must include the inset or stale slots are reused.
- Fractional insets and rounding.

## Rollback
Revert the commit; readable width stays a no-op.
