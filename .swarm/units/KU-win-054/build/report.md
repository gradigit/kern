# KU-win-054 build report - owned decode and chunk-streaming find

Status: **COMPLETE** (implemented, reviewed, gated with noted shared-host timing flakes).

## Change
`windows/crates/kern-core/src/buffer.rs`:
- `TextBuffer` derives `PartialEq` and exposes `chunks()` (ropey chunk
  stream) so readers scan the document without flattening it.
- `slice_bytes` / `replace_byte_range_copy` address the buffer by find byte
  ranges, validating bounds and char boundaries; the copy shares untouched
  rope chunks copy-on-write (O(log n) for a replacement).

`windows/crates/kern-shell/src/encoding.rs`:
- `DecodedFile.round_trips` records whether `encode(text, meta)` would
  reproduce the original bytes; computed during decode from uniform line
  endings + repair flags without re-encoding the document.
- `decode_file_owned(Vec<u8>)` takes ownership of the file bytes and, for the
  common BOM-less LF UTF-8 file, reuses that allocation as the text (zero
  document copy, no encode comparison). It returns the original bytes only
  when `!round_trips`.
- `normalize_line_endings`, `normalize_and_detect`, `detect_line_ending`,
  `encode_with_encoding` use single-pass normalization and borrow the input
  when there is no CR / when line endings are already LF (no redundant full
  copies).

`windows/crates/kern-view/src/find.rs`:
- Added chunk-streaming matchers over `TextBuffer::chunks()` for exact,
  ASCII-folded and Unicode-folded KMP searches, with the same non-overlapping
  left-to-right ranges, smart-case policy, char boundaries, cap and
  truncation flag as `&str`.
- `FindState::{set_query_in_buffer, refresh_in_buffer}` and
  `replace_one_in_buffer` operate directly on a rope snapshot; the existing
  `&str` APIs are unchanged. `replace_one_in_buffer` validates only the
  matched range and computes post-replace matches over a copy-on-write rope
  (remove + insert on a snapshot), avoiding full-document allocations on a
  replace.

`windows/crates/kern-shell/src/app.rs`:
- `open_path_inner` / `open_decoded` use the owned decode and `round_trips`
  flag instead of `encode(&text, &meta) != bytes` over the whole document;
  `open_text` behavior is preserved.
- `FindBar.haystack` is a `TextBuffer` snapshot (O(1) clone). Query changes,
  refresh after edits and replace-one use the buffer APIs, so opening find /
  editing while find is open no longer flattens the document into a 38 MB
  `String`.

## Tests added
- `kern-shell/tests/encoding.rs`: `round_trips` equals the actual
  `encode == original` comparison across UTF-8/UTF-8 BOM/UTF-16 LE/BE/Latin-1,
  LF/CRLF/CR/mixed/no-break and malformed inputs; owned decode equals borrowed
  decode and keeps original bytes exactly when non-round-tripping; generated
  files re-decode with `round_trips == true`; `normalize_line_endings` matches
  the reference and is invariant.
- `kern-view/tests/find.rs`: chunk search equals `&str` search across rope
  chunk boundaries, ASCII/Unicode, edited ropes, long queries, cap and
  truncation; refresh parity; `replace_one_in_buffer` equals `replace_one`
  (matches, active range, replacement, truncation); byte-range buffer helper
  bounds/char-boundary validation.
- Existing `kern-shell/tests/find.rs` and `encoding.rs` cover find-bar
  behavior, save/round-trip and the shell open path.

## Evidence
- Paired open-decode benchmark on the 37.9 MB fixture (270,960 blocks;
  `encoding_ab`, 5 alternating pairs under load ~42-67; old path =
  `decode_file(&bytes)` + `encode` comparison, new path =
  `decode_file_owned(owned_bytes)`): old median **331.8 ms** (range
  210.9-520.6 ms), new median **13.5 ms** (range 6.7-16.6 ms) — **24.6x
  faster (-95.9%)**. Every pair asserted identical text/meta, `round_trips`
  true, and no original bytes retained.
- Paired find benchmark on the same fixture (`findab`, 3 alternating pairs
  under load ~42-67): `"the"` old flatten+search median **116.3 ms** (96.6,
  116.3, 188.7) -> new snapshot+chunk search median **40.1 ms** (36.3, 40.1,
  48.7), **-65.5%**; `"alpha"` 263.9 -> 232.0 ms (-12.1%); absent query
  365.2 -> 337.7 ms (-7.5%, noisy). Snapshot copy is ~0.0001-0.0006 ms vs
  50.2-84.4 ms flatten copy; match counts and truncation equal the `&str`
  path.
- End-to-end `shell-bench` A/B against the saved KU-win-053 binary on the
  37.9 MB fixture (`--runs 1 --warmup 0`, 3 alternating pairs, load 54-78):
  `open_to_first_layout_ms` stayed inside shared-host contention noise
  (KU-win-053 p50s 25,487.6 / 14,676.5 / 45,782.2 ms; KU-win-054 27,314.1 /
  59,383.5 / 15,246.3 ms; direction flips each pair, and unrelated
  `decoration_sweep_ms` also swung 88-331 ms -> 26-163 ms). The load is
  54-111 throughout, so no wall-clock end-to-end open claim is made; the
  changed paths are isolated by the paired benchmarks above.
- Full workspace gate: `cargo test --workspace --no-fail-fast` — **1,386
  passed**, 4 ignored, 3 failed only in pre-existing load-sensitive timing
  tests: `kern-core --test fixture_line_perf` (42.42 ms vs 8 ms budget at
  load >85; `TextBuffer::line` behavior untouched) and `kern-bench --test
  cli_contract` (2 variance-gate cases, `edit_rope_ms` CV 100.3% > 100.0% at
  load 85-111). Targeted after the final lint-only test edit: `kern-shell`
  encoding 34 passed, `kern-view` find 17 passed, `kern-shell` find 18
  passed, `kern-core` buffer 19 passed.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean (host).
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --
  -D warnings`: clean (only the environment `windres` warning from the build
  script).
- `cargo check --workspace --target x86_64-pc-windows-gnu`: clean.
- `cargo fmt --all -- --check`: clean.

## Review disposition
- Orchestrator review (subagent reviews unavailable): audited `round_trips`
  equivalence with `encode == original` for every encoding/line-ending and
  malformed case (covered by generated tests), the owned fast path's guard
  (no BOM, no CR, valid UTF-8) and fallback parity, single-pass
  normalization edge cases (CRLF/CR/lone CR/trailing), and original-bytes
  retention (`!round_trips`). Audited chunk matchers for non-overlapping
  resets, ASCII-fold fallback on non-ASCII bytes, Unicode fold window and
  cap/truncation semantics, with parity tests across chunk boundaries,
  edited ropes and long queries. Audited buffer byte-range validation
  (`try_byte_to_char` plus round-trip boundary check) and
  `replace_one_in_buffer` parity against `replace_one`; found and fixed a
  clippy `reversed_empty_ranges` test-expression issue. Confirmed the find
  bar snapshot/stale-flag semantics are unchanged.
