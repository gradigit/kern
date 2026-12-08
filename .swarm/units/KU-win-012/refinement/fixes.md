# KU-win-012 finding triage (2026-12-07)

## Accepted (fix now)
- **F-TR-001 / F-AR-001 (S3/Medium)** `build_lines` retracts a content `\r` when the source is `"\r\r\n"`: for `"a\r\r\nb"` the first line's content is `0..1` instead of `0..2` (TextBuffer says `"a\r"`). Fix: retract only when the break entry itself is a bare `\n`; add `"a\r\r\nb"` and `"\r\r\n"` cases to `assert_lines`.
- **F-AR-004 (S4)** Unchecked display arithmetic: `display_base = usize::MAX` panics in debug and yields inverted ranges in release. Fix with checked/saturating arithmetic that returns an error or clamps consistently, and add a test.
- **F-TR-004 (Medium)** Missing helpers needed by the next layout unit: range mapping with end affinity (`source_range_to_display`, `display_range_to_source`), a caret-boundary predicate (`is_caret_position`/normalize), and a canonical display-string helper. Add with tests.
- **F-AR-002 / F-TR (S4/Medium)** The naive differential oracle derives its cell table from `map.entries()`, so it cannot detect a wrong entry partition. Add a piece-derived oracle (from the decoration pieces, not the map) to the repo tests.
- **F-TR-005 (Medium)** `DisplayMap::build` bypasses the KU-win-011 `InlineCache`. Add a cached construction path (`build_cached`/`from_parse`) and use it in the bench.
- **F-TR-002 (Low)** Correct the false doc claim about empty lines between hidden breaks.
- **F-TR-003 (Low)** Document (and if cheap, cache) that lookups are O(log n + entry length) due to the per-entry UTF-16 prefix walk; add a micro-bench or note.
- **F-AR-003 (S4)** Widget owning the `\r` of a CRLF contradicts the documented line rule; make the line table consistent or document it as unreachable from decoration.

## Deferred
- Source-identity panic (only length-checked), out-of-range sentinel ambiguity, hidden-marker identity drop, 112 B/entry and per-map source copy, tabs/CRLF corpus coverage - next hardening unit.
- Display map caching per (block, reveal) - only after measurement.
- kern-layout M0 / kern-view M0 - next units.

## Rejected
- None.
