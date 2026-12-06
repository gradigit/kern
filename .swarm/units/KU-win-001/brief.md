# KU-win-001 brief

## Objective
Create the `windows/` Rust workspace with a rope-backed text buffer, a line index, a baseline Markdown parse wrapper, and a benchmark binary that runs against the repo's existing 3.8 MB fixture.

## Why
This is the portable core every later Windows unit builds on. It must be measurable before any UI exists.

## Non-goals
- No Windows UI, DirectWrite, Direct2D, or Win32 code.
- No WYSIWYG editing, no incremental parser yet.
- No changes to the macOS Swift sources, `wiki/`, or any file outside `windows/` and `.swarm/units/KU-win-001/build/`.

## Repo state
- Root: ~/Projects/kern
- Fixture: `test-fixtures/native-editor-benchmark.md` (~3.8 MB)
- Toolchain: Rust 1.94 (stable), cargo works with crates.io.

## File scope
- OWN: `windows/**`, `.swarm/units/KU-win-001/build/**`
- READ: `test-fixtures/**`, `wiki/**`, `BENCHMARKS.md`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cd windows && cargo test` passes, including randomized buffer tests that compare the rope against a naive `String` oracle over at least 2,000 mixed insert/delete operations with a fixed seed.
- AC-3: `cd windows && cargo run --release -p kern-bench` prints doc size, rope build time, parse time, and 2,000-edit timings for rope vs flat `String`.
- AC-4: The bench reads `test-fixtures/native-editor-benchmark.md` from the repo (path resolved from the workspace, not hardcoded absolute).
- AC-5: No file outside the OWN scope is modified.

## Eval contract
```
cd windows && cargo build --release      -> exit 0
cd windows && cargo test                -> 0 failures
cd windows && cargo run --release -p kern-bench -> prints all required metrics
git status --porcelain                  -> only windows/** and .swarm/units/KU-win-001/build/**
```

## Output contract
Write `.swarm/units/KU-win-001/build/report.md` with status, changed files, commands run, and known limitations.
