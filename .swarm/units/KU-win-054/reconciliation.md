# KU-win-054 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Owned/borrowed decode identical; `round_trips` equals `encode(text, meta) == original` | `encoding.rs` 34 passed incl. round-trip matrix across 5 encodings, line endings, malformed inputs and generated `encode` files; 5-pair 37.9 MB benchmark asserts identical text/meta and original retention | complete |
| AC-2 | `open_path` skips full re-encode comparison and keeps original bytes exactly when non-round-tripping; `open_text` unchanged | `app.rs` uses `decode_file_owned` + `round_trips`; existing encoding/file-lifecycle/save tests pass (34 encoding + 20 file_lifecycle etc. in workspace run) | complete |
| AC-3 | `normalize_line_endings`/`encode` identical with no redundant full copies on LF UTF-8 | reference/invariance test passes; `encode_with_encoding` borrows LF input and normalizes once when CR exists; generated encode round-trip matrix passes | complete |
| AC-4 | Chunk search byte-identical to `&str` across boundaries/Unicode/caps/edits; find improves | `kern-view` find 17 passed incl. edited-rope/Unicode/cap parity and `replace_one_in_buffer` parity; `findab` `"the"` median 116.3 -> 40.1 ms (-65.5%), `"alpha"` 263.9 -> 232.0 ms | complete |
| AC-5 | Workspace tests, clippy host+GNU `-D warnings`, GNU check, fmt clean | workspace 1,386 passed / 4 ignored / 3 pre-existing load-timing flakes (`fixture_line_perf`, `cli_contract` 2 cases at load 85-111); host+GNU clippy `-D warnings` clean (env `windres` warning only); GNU check clean; fmt clean | complete with noted pre-existing load flakes |
| Scope | No file outside OWN | only `windows/crates/kern-core/src/buffer.rs`, `kern-view/src/{find,lib}.rs`, `kern-view/tests/find.rs`, `kern-shell/src/{app,encoding,lib}.rs`, `kern-shell/tests/encoding.rs` + unit docs/wiki | complete |

## Review disposition
- Orchestrator review: accepted. Verified decode round-trip equivalence and
  owned fast-path guards, single-pass normalization, chunk matcher boundaries
  and case-fold parity, copy-on-write replace-one parity, and find-bar
  snapshot/staleness semantics. Fixed the test-only clippy
  `reversed_empty_ranges` issue and reran targeted tests + host/GNU clippy.

## Residual risk
- End-to-end `shell-bench` open wall-clock A/B is dominated by shared-host
  load swings (14.7-59.4 s; load 54-111) and is not claimed; direct paired
  benchmarks isolate the changed decode and find paths.
- Direct decode saves ~0.3-0.5 s linear work plus a 38 MB allocation per open;
  the remaining open cost is `BlockIndex::new` + layout (next unit).
- Absent find queries remain O(document) scanning (same as before); the win
  there is removing the 50-84 ms flatten copy + 38 MB allocation.
- Pre-existing `fixture_line_perf` 8 ms wall-clock budget and `kern-bench`
  `cli_contract` variance gate are load-sensitive and untargeted by this unit.
