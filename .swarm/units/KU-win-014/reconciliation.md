# KU-win-014 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | tests: caret/selection, motion matrix, edits vs reference model, undo/redo, reveal, viewport, seeded replay | 411 tests, 0 failures (1 ignored golden regen); kern-view 68 tests; affinity S2 cases pinned with rect assertions; per-command independent String model; widget deletion atomic | complete (grapheme atomicity partial, documented) |
| AC-3 | command throughput benchmark recorded | mixed 3.92 commands/s on 3.8 MB (full layout rebuild dominates); scroll 0 rebuilds/1000 | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-view, Cargo.toml/lock, kern-layout reveal entry points, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 3 S3, 2 S4). S2 affinity fixed via painted-line anchoring; Home/End fixed; widget deletion atomic; independent reference model added; width/viewport caret-follow fixed.
- Technical: pass-with-findings (1 S2, 6 S3, 7 S4). S2 fixed; command surface expanded (select-all, word delete, indent, clipboard/composition stubs, history seal); double rebuild removed; repaint flags fixed.
- Regression: pass-with-findings (1 S4 report wording, fixed). Layout changes additive only; previous suites unchanged.
- Brainstorm: next unit incremental layout M1 (block reuse first), then shell M0 with the view input/paint slice.

## Notes
- Grapheme/cluster atomicity remains partial: combining marks are separate caret stops, inherited from the display map; a unicode segmentation unit should fix it.
- Full-document layout rebuild per caret change is the M0 cost; incremental layout is the next performance unit.
- The known `cli_contract` load flake appeared once and passed in isolation.

Verdict: ACCEPTED.
