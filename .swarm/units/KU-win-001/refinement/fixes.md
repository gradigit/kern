# KU-win-001 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 (S2)** Unify line semantics. `len_lines()`, `line()`, `line_range()`, `char_to_line()`, `line_to_char()` must agree. Use `\n`-based lines; `line()` strips a trailing `\r` so CRLF documents return "a", not "a\r" (also fixes F-AR-002). Add a test with `"a\rb"` and `"a\r\nb"` that iterates `0..len_lines()` without panicking.
- **F-TR-001 / F-AR-006 (S2/S3)** Delete the hand-rolled `LineIndex`; use ropey's built-in line tree (`line_to_char`, `char_to_line`, `len_lines`) which is O(log n) and already cached. Add a regression test asserting 100 edit+line-query cycles on the 3.8 MB fixture stay far below the 8 ms budget (report the measured time).
- **F-TR-002 / F-AR-005 (S2/S4)** Replace `Options::all()` with an explicit GFM set (tables, strikethrough, tasklists, autolinks; no smart punctuation, no YAML metadata, no math/wikilinks). Add a test that `"quoted" -- ...` is not rewritten.
- **F-TR-003 (S2)** Add a cheap snapshot accessor (`Rope::clone`, documented as O(1)) and ensure the buffer type is `Send + Sync` once the RefCell index is gone.
- **F-AR-003 / F-TR (S3)** Make the bench honest: label the flat-String metric as including UTF-8 boundary resolution, and add a `Vec<char>` comparison so the report shows the structural ratio separately from the inflated one.
- **F-TR (S3)** Fix clippy (`reversed_empty_ranges`) and `cargo fmt --check`; add `#![forbid(unsafe_code)]`, `rust-version`, and `license = "Apache-2.0"` to both crates.
- **F-TR (S3)** Add byte/UTF-16 conversions (`len_utf16`, `char_to_utf16`, `utf16_to_char`) backed by ropey summaries, with tests.
- **F-TR (S3)** Add parser offset support (`parse_with_offsets` returning `(Event, Range<usize>)`) and keep `count_events`.
- **F-TR (S3)** Extend tests: `line_range` after deletes, `len_lines` vs iteration, unicode line content, empty buffer.
- **F-AR-004 (S4)** Add `\r` to the randomized oracle alphabet.
- **F-TR (S4)** Allow a fixture path override via env var while keeping the CARGO_MANIFEST_DIR default.

## Deferred (next units)
- MD4C migration → after the incremental block parser exists.
- SumTree rope → only if a measured probe shows a need.
- Incremental block parser → KU-win-004.
- Claim-safe bench harness v1 → KU-win-003.

## Rejected
- None.
