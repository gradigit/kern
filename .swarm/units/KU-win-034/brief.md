# KU-win-034 brief

## Objective
Prepare everything a first Windows bring-up session needs: an opt-in latency log, shell-level benchmark rows, a benchmark artifact/claims template, and a rewritten `BRING-UP.md` that reflects the app as it exists now.

## Why
The app has never run on Windows. The one thing this Linux host cannot do is execute the Win32 host, so the deliverable is a packet that makes the first Windows session productive and claim-safe instead of a checklist of guesses.

## Non-goals
- No actual Windows run.
- No cross-editor benchmark numbers.
- No renderer changes.

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/benchmarks/**`, `windows/BRING-UP.md`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-034/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - `LatencyLog`: opt-in via `KERN_LATENCY_LOG`, header `# kern-latency v1`, rows `monotonic_us,event,phase,dur_us`, monotonic timestamps, disabled by default (zero overhead path), privacy (static-only fields, no paths or text), truncation/rotation policy, and malformed-env handling;
  - instrumentation of app event handling records open/edit/find/save phases without changing behavior (asserted by differential tests);
  - `shell-bench` rows: open a fixture, a command mix, a find query, a decoration sweep - each measured and printed in a machine-readable form with environment metadata;
  - the benchmark claims template and README exist and are validated (e.g. required sections present, no placeholder left).
- AC-4: `windows/BRING-UP.md` is rewritten: current features, prerequisites, build/run, the full manual matrix (editing, mouse, clipboard, find/replace, outline, quick open, palette, settings, links, IME, DPI, files/encodings, close prompts, packaging), known limitations that are NOT regressions, and how to capture probe data and file issues.
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-034/build/report.md` with the latency format, shell bench rows, packet layout, and what only a Windows run can produce.
