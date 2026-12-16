# KU-win-046 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | builder run pass; orchestrator re-run pass | complete |
| AC-2 | GNU-target check succeeds | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0 | complete |
| AC-3 | tests: parser, layout, widget, paint, fallback, seeded random | 1,366 passed, 1 failed (pre-existing load-flaky `kern-bench` `cli_contract` test, passes in isolation), 4 ignored (builder run); 45 new tests across 20 parser, 10 decoration, 11 layout, 1 widget-size, 3 paint-plan | complete |
| AC-4 | Windows capture shows boxes and connecting lines vs fallback | `C:\kern-build-046` MSVC release; `mermaid.png`: 1,306 node-border (cyan) + 482 edge (yellow) px, bbox ~184x356; `mermaid-fallback.png`: 1/21 artifact px outside bbox; identical repeated captures; evidence under `build/evidence/` | complete |
| AC-5 | clippy `-D warnings` (host + GNU) and fmt clean | host and GNU clippy pass, fmt pass | complete |
| AC-6 | No file outside OWN scope | kern-core, kern-layout, kern-shell, LIMITATIONS.md, .swarm | complete |

## Review disposition
- The subagent review fan-out could not run in this session ("free usage limit reached"), so the orchestrator did the
  review pass itself: the parser only indexes through `bytes.get(...)` (no slicing panics), labels are capped at a
  char boundary, ranks are capped at the node count so `layers[rank]` is always in bounds, metrics are sanitized to
  finite non-negative values, the layout is bounded and downscaled, GDI objects are created once per theme and always
  restored, `f32 as i32` saturates (no UB), and invalid edges are skipped via `rects.get`.
- No S1/S2 found. Diagram roles are contrast-asserted in the theme tests.
- The full gate was re-run by the orchestrator on the combined 045+046 tree: build, 1,367 passed / 0 failed / 4
  ignored, clippy host + GNU, GNU check, fmt.

## Notes
- Supported grammar: `graph`/`flowchart` with TD/TB/BT/LR/RL, ids, `[]`/`()`/`{}` shapes, directed/undirected edges
  `-->`/`---`/`-.->`/`-.-`/`==>`/`===` with optional `|label|`, chained edges, duplicate-id merge, `%%` comments.
  Anything else returns a typed error and falls back to the exact code-block rendering (A/B tests).
- Caps: 4 KiB source, 64 nodes, 128 edges; layout extent capped at 560 x 4096 px and scaled down if needed.
- Windows suite: 1,370 passed, 2 pre-existing failures (environmental packaging test path and a Unix-path
  portability assertion in `kern-shell --test status`), 5 ignored; kern-shell lib 184 passed / 1 ignored.
- Limitations: no crossing minimization/edge bundling, parallel edges overlap; no subgraphs, styling, other node
  shapes or other diagram kinds; diamond labels may touch the slant border; diagram layout is recomputed per paint
  (deterministic; a cache keyed by widget + metrics fingerprint is future work).
