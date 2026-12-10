# KU-win-025 plan

## Approach A (chosen)
- `TextMetrics` gains defaulted methods:
  - `fn break_opportunities(&self, text: &str) -> Vec<usize>` default: after each space/tab and after hard line breaks (matching the current greedy atom wrap), plus end-of-text.
  - `fn run_advance(&self, text: &str) -> f32` default: sum of `advance(ch)`.
  - `fn cluster_starts(&self, text: &str) -> Vec<usize>` default: every char boundary.
- `MockMetrics` inherits the defaults; `ShapedMockMetrics` overrides them with a fixture-driven map.
- Layout wrapping switches to break opportunities; the default must be A/B-identical over the fixture (widths, metrics, reveals).
- Golden infrastructure:
  - `MetricsFixture { text, advances: Vec<f32>, clusters: Vec<usize>, breaks: Vec<usize> }` JSON (serde_json dev-dep in kern-layout, or hand-rolled JSON to avoid adding a dep - prefer serde_json as a dev-dependency only).
  - `ReplayMetrics` loads a fixture and implements the hooks.
  - A recording painter in kern-shell capturing `PaintPlan` to JSON and comparing against a committed golden.
- Tests per the brief.

## Approach B (rejected for now)
- Going straight to DirectWrite: unverifiable on this host and it would churn tests without a stable hook contract.

## Risks
- The default break policy must exactly match the current wrapping; the A/B test is the guard.
- Cluster maps interact with the display map (UTF-16 offsets); keep cluster starts as source char indices and document.
- Golden churn: keep the goldens small and regenerate via an explicit env var.

## Rollback
Revert the commit; the trait defaults preserve behavior.
