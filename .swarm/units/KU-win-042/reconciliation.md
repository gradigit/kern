# KU-win-042 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: PNG decode, malformed/missing, path policy, layout height, paint plan, cache, seeded randomized | 1,258 tests pass (my run; the report's 1,257 plus the pre-existing flake passes alone); widget_size 7, images 9 natively on Windows too | complete |
| AC-4 | Windows host capture shows the image painted | image capture: 1,600 green pixels in a 40x40 square at the source position and 1,524 blue framing a 160x100 block; missing-image capture 0/0; pixel-identical after the repair | complete |
| AC-5 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-layout, kern-shell, Cargo.lock, LIMITATIONS.md, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (3 S2, 3 S3, S4s). All fixed and cleared with the reviewer's own probe: 268 MB file rejected in 36 us with a 308-byte largest allocation; FIFO returns NotAFile in 41 ms instead of hanging; 8192^2 IHDR rejected with a 32 KiB allocation; pinned paint snapshot; byte-budgeted LRU (40 hits); UNC/device paths rejected.
- Technical: accept with follow-ups (12). All accepted items fixed: output-buffer validation from IHDR, column out of the cache key, document-dir re-layout, UNC policy, premultiplied downscale, placeholder style, docs.
- Regression: pass-with-findings (no S1/S2). Default layout unchanged (A/B golden unmodified); lockfile additive (+8 png packages); LIMITATIONS honest.
- The pre-existing `kern-bench cli_contract` timing flake remains unrelated.

## Notes
- PNG only (JPEG and other formats documented as limitations); remote images rejected.
- Deferred and documented: `WidgetSize` baseline/available width, cached BGRX composite, missing-file memoization, store sharing as a type guarantee.

Verdict: ACCEPTED (validated on the real Windows host for paint, plus Linux gates).
