# KU-win-021 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 | complete |
| AC-3 | tests: matching, smart case, unicode, navigation, find-bar state, paint hits, viewport strip, seeded randomized | 608 tests, 0 failures; kern-view 106+, kern-shell 117+; exhaustive 745,290-case matcher probe with no disagreement; 60 seeds x 500 events vs a model; 3,000 hit-span cases vs an independent oracle | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-view, kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S3, 8 S4). The memory blow-up was fixed (KMP streaming scan: ~100 ms -> ~0.3-0.5 ms, +92.8 MB -> +384 kB); Escape restore, Ctrl+Backspace, paint order, hidden-only policy and oracle independence fixed.
- Technical: accept with revisions (1 Medium, 6 Low). The per-keystroke fold/origins cost was fixed and measured; hit spans 22.2 -> 1.0 ms/frame; active-index/search-from, truncation signal, edit-while-open test and docs added.
- Regression: pass-with-findings (all S4). The repro test diff is a compiler-forced match arm; no assertion weakened.
- Brainstorm: next find unit (replace, regex, background worker, EDIT strip), then Windows bring-up, packaging and DPI.

## Notes
- Background search worker deferred; replace/regex/EDIT strip/match map remain.
- The Win32 GDI changes are type-checked only; the host has not run on Windows.
- Known kern-bench timing flake documented in program.md backlog.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
