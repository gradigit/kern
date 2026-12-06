# KU-win-001 plan

## Approach A (chosen)
- Cargo workspace `windows/Cargo.toml` with `crates/kern-core` and `crates/kern-bench`.
- `kern-core`: `TextBuffer` over `ropey::Rope` with char/line conversion; `parse_markdown` returning pulldown-cmark events; unit tests including a seeded randomized oracle test against `String`.
- `kern-bench`: locate the repo root from `CARGO_MANIFEST_DIR`, read the fixture, measure rope build, parse events, and 2,000 random edits for rope vs flat `String`.

## Approach B (rejected for this unit)
- Use a piece table instead of a rope: simpler open, worse worst-case after scattered edits (measured 130x slower than rope for random edits in the local eval). Revisit only if open time dominates.

## Risks
- crates.io fetch failure: report blocked rather than vendoring.
- Large fixture in tests: keep the fixture only in the bench binary, not in unit tests.
- Path resolution: derive from `CARGO_MANIFEST_DIR`, never hardcode `/home/...`.

## Rollback
Delete `windows/`; no other files are touched.
