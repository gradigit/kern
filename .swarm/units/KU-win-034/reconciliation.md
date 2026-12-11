# KU-win-034 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: latency format/opt-in/privacy/rotation, instrumentation differential, shell-bench rows, packet validation | 1,079 tests, 0 failures; latency differential on/off; shell-bench JSON tests; packet section/placeholder tests; shell-bench parallel flake fixed (0/25 after, 1/20 before) | complete |
| AC-4 | BRING-UP.md rewritten and accurate | full matrix, known limitations, probe capture; flake and pid claims corrected | complete |
| AC-5 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-shell, windows/benchmarks, BRING-UP.md, Cargo files, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (no S1/S2; 14 S3/S4). Cross-launch monotonicity, concurrent rotation, Open boundaries, nested rows, variance gate, claims-template rules, BRING-UP, UTF-16 JSON, paths and test strength fixed.
- Technical: conditional pass (1 Major, 9 Minor, 3 Trivial). The Major parallel flake was fixed and stability shown; latency-reporting issues, helper duplication and CLI items fixed or documented.
- Regression: pass. Behavior unchanged with logging off; lockfile single edge.
- Brainstorm: next units overlay mouse rows and New document; DWrite style seam if shaping is v1 identity; bring-up session if a host appears.

## Notes
- `event` rows remain inclusive of nested write cost (documented, in-band note).
- Stats/env helpers remain duplicated with kern-bench (shared crate outside scope).
- GDI paint/present instrumentation is deferred to the first bring-up patch.
- The interactive host still has never run on Windows; Windows CI builds and tests the crate.

Verdict: ACCEPTED (headless + Windows-target type check; interactive runtime pending a Windows host).
