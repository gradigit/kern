# KU-win-013 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | tests: wrapping, line boxes, height summary, viewport, hit testing, seeded randomized | 343 tests, 0 failures (1 ignored golden regen); kern-layout 60 tests; exact repro `"abcdef"`@20 `(21,5) -> 2`; line-locality property; fractional-height (18.4) round trips | complete |
| AC-3 | layout benchmark recorded in report | build 230.3 ms for 3.8 MB at width 960 (27,096 blocks / 56,454 lines / 1,129,080 px); caret-rect 1.68 us/op; point-offset 1.52 us/op | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-layout, windows/Cargo.toml, windows/Cargo.lock, .swarm (program.md bookkeeping) | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 2 S3, 1 S4). S2 hit-test clamp fixed with the line-locality property; fractional-height model unified; empty-line geometry fixed; non-finite width documented.
- Technical: pass with findings (1 S2, 3 S3, 10 S4). S2 fixed; affinity-aware caret API added; splice-test claim corrected; reveal-aware build and incremental layout deferred to the next units with performance attribution recorded.
- Regression: pass, no findings (additive crate, lockfile +7/-0, previous suites identical).
- Brainstorm: next units kern-view M0 then kern-shell M0, with incremental layout M1 as runner-up; DirectWrite needs a shaped-run metrics API.

## Notes
- Full layout build (~230 ms for 3.8 MB) is not keystroke-viable; incremental layout and reusable display maps are the next performance unit.
- Blank-line addressability is left to the view unit.
- MSRV 1.71.1 was not compile-checked (only Rust 1.94 installed).

Verdict: ACCEPTED.
