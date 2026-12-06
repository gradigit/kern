# KU-win-001 adversarial review

- Unit: KU-win-001 - Windows Rust workspace: rope buffer, line index, Markdown baseline, bench
- Role: adversarial reviewer (independent subagent)
- Base context: `~/Projects/kern` @ `1da1b9d`; reviewed the uncommitted `windows/` workspace plus `.swarm/units/KU-win-001/brief.md`, `plan.md`, `build/report.md`, `reviews/regression.md`, `refinement/ideas.md`
- Date: 2026-12-07
- Severity legend: S1 = critical (crash/data loss), S2 = major (wrong behaviour in a common case), S3 = minor, S4 = nit/info. The other swarm reviews use `info`/`low`; mapping is approximate.

Commands run for this review (repo untouched; all build output redirected to `/tmp`):

```
CARGO_TARGET_DIR=/tmp/opencode/kern-target cargo test --locked        # 18 unit + 3 integration, 0 failed
CARGO_TARGET_DIR=/tmp/opencode/kern-target cargo run --release -p kern-bench
# scratch adversarial harness: /tmp/opencode/kern-fuzz (40 seeds x 400 ops, edge cases, baseline timing)
```

## Findings

| ID | Severity | Confidence | Summary |
|---|---|---|---|
| F-AR-001 | S2 | High | `len_lines()` and the line accessors use different line-break conventions |
| F-AR-002 | S3 | High | CRLF line content keeps the trailing `\r` |
| F-AR-003 | S3 | High | The headline edit speedup compares against a strawman flat-String baseline |
| F-AR-004 | S4 | Medium-high | The randomized oracle test is not independent and never exercises `\r` |
| F-AR-005 | S4 | Medium | `parse_markdown` doc says GFM but `Options::all()` rewrites text (smart punctuation) |
| F-AR-006 | S3 | High | First line query after any edit rebuilds the whole index (~9 ms per keystroke on the fixture) |

No S1 issues were found.

### F-AR-001 - Mixed line-break conventions between `len_lines()` and every other line API

- Severity: S2
- Confidence: High
- Evidence: `windows/crates/kern-core/src/buffer.rs:57-60` documents `len_lines` as "ropey convention (`\n`s + 1)" and delegates to `self.rope.len_lines()`, but ropey counts `\n`, `\r\n` **and lone `\r`** as line breaks. `windows/crates/kern-core/src/line_index.rs:37-45` only pushes a start after `'\n'`, and `buffer.rs:124-137` (`char_to_line`, `line_to_char`, `line_range`, `line`) all use that index.
- Repro:
  ```rust
  let b = TextBuffer::from_str("a\rb");
  assert_eq!(b.len_lines(), 2);   // ropey counts the lone \r as a break
  assert_eq!(b.line(1), None);    // LineIndex only splits on \n
  // so this panics:
  (0..b.len_lines()).map(|i| b.line(i).unwrap()).count();
  ```
- Expected vs actual: one documented line model across the buffer API. Actual (harness output):
  ```
  lone-CR contract: len_lines=2 line(0)=Some("a\rb") line(1)=None for_loop_would_panic=true
  mixed: len_chars=7 len_lines=4 lines=[(0, Some("a\rb"), Some(0..3), Some(0)),
         (1, Some("c\r"), Some(4..6), Some(4)), (2, Some(""), Some(7..7), Some(7)),
         (3, None, None, None)]
  ```
  `char_to_line` can never return lines 1..len_lines for such text.
- Suggested fix: pick one convention. Either make `LineIndex` ropey-compatible (`\r\n` = one break, lone `\r` = break) or compute `len_lines()` from the `LineIndex` and document `\n`-only. Add an invariant test `len_lines() == line_index().line_count()` and CRLF/lone-CR fixtures.

### F-AR-002 - CRLF documents return `\r` as part of line content

- Severity: S3
- Confidence: High
- Evidence: `buffer.rs:116-121` (`line`) excludes only the trailing `\n` via `line_index.rs:72-80` (`end = next_start - 1`). For a CRLF file the `\r` stays in the returned content.
- Repro:
  ```rust
  let b = TextBuffer::from_str("a\r\nb\r\n");
  assert_eq!(b.line(0).as_deref(), Some("a\r")); // actual
  ```
  Harness output:
  ```
  CRLF: len_lines=3 line(0)=Some("a\r") line(1)=Some("b\r") line(2)=Some("") | str::lines=["a", "b"]
  ```
- Expected vs actual: expected `"a"` (the content without the line ending, as `str::lines` gives, and as any column/caret math would assume). Actual `"a\r"` - a phantom character at the end of every line of a Windows-native editor's most common input.
- Suggested fix: strip the full line ending (`\r\n`) from content accessors and expose the ending separately for source-preserving save. Test LF, CRLF and mixed input. (Already proposed in `refinement/ideas.md:82-85`.)

### F-AR-003 - The headline edit speedup is inflated by the flat-String baseline's O(n) UTF-8 scan

- Severity: S3
- Confidence: High
- Evidence: `windows/crates/kern-bench/src/main.rs:106-120` resolves every char offset on the flat `String` with a linear `char_indices()` scan before each edit; `main.rs:186-190` prints `edit_speedup_rope_vs_string`. `build/report.md:88` acknowledges the caveat, but the printed metric has none.
- Repro / measurement: replaying the bench's exact seeded 2,000-edit list in `/tmp/opencode/kern-fuzz` (release):
  ```
  edit_rope_ms = 0.757
  edit_flat_string_ms (bench baseline) = 2317.454
  edit_vec_char_ms = 250.568
  edit_text_buffer_ms = 0.862
  speedup_vs_string = 3060.3x, speedup_vs_vec_char = 330.9x
  ```
  Repo bench on the same machine: `3833.2x` (report: `3943.9x`; the prompt quotes `3936x`). The ratio moves ~25% run to run even though best-of-3 is applied symmetrically.
- Expected vs actual: expected a metric that measures structure (rope vs flat buffer). Actual measures rope vs a flat String that additionally pays a char->byte scan on every edit - ~8-9x of the headline comes from that scan, not from the rope.
- Suggested fix: add a `Vec<char>` (and/or byte-offset-maintained `String`) baseline to the bench output and print both ratios; rename the metric to `edit_speedup_rope_vs_charaddressed_string`. Best-of-3 itself is acceptable for a smoke benchmark, but quote a range or median/p95 rather than a single precise-looking multiplier. (Overlaps regression review F-RR-002; independently reproduced.)

### F-AR-004 - The randomized test's line oracle mirrors the implementation and avoids `\r`

- Severity: S4
- Confidence: Medium-high
- Evidence: `windows/crates/kern-core/tests/randomized_buffer.rs:9` alphabet has no `\r` and no combining mark; `:30-38` `oracle_line_starts` re-implements exactly `LineIndex::from_chars` (`line_index.rs:37-45`); `:42-86` compares `line_index()` against that oracle but never compares `buffer.len_lines()` to `line_index().line_count()`; `:166-190` only inserts before testing `line()`/`line_range()`.
- Repro: add `'\r'` to `ALPHABET` and the suite still passes (the checks only look at the `\n`-based index), while the independent harness in `/tmp/opencode/kern-fuzz` immediately exposed F-AR-001.
- Expected vs actual: expected the oracle to be independent enough to catch a line-model bug. Actual shares the implementation's assumption, so F-AR-001/F-AR-002 are invisible to it.
- Suggested fix: add `\r` to the alphabet, assert `len_lines() == line_index().line_count()`, and add explicit CRLF/lone-CR cases. Derive the line oracle from `str` primitives (`match_indices('\n')`, `str::lines`) instead of copying the implementation.

### F-AR-005 - `parse_markdown` doc says GFM but `Options::all()` enables smart punctuation and other extensions

- Severity: S4
- Confidence: Medium
- Evidence: `windows/crates/kern-core/src/parser.rs:12-14` documents "GFM extensions (tables, strikethrough, task lists, footnotes) are enabled" but calls `Options::all()`. pulldown-cmark 0.13.6 defines `ENABLE_SMART_PUNCTUATION` (`lib.rs:678` of the crate source), which `all()` includes and which rewrites text during parsing.
- Repro (harness output):
  ```
  parser smart-punct probe: input="\"quoted\" -- dash ..."
  events=[Start(Paragraph), Text("“"), Text("quoted"), Text("”"), Text(" "), Text("—"),
          Text(" dash "), Text("…"), End(Paragraph)]
  ```
- Expected vs actual: expected GFM parsing that preserves source text (important for a WYSIWYG editor with source offset mapping). Actual silently rewrites quotes, dashes and ellipses, and also enables metadata blocks, math, definition lists, etc.
- Suggested fix: build an explicit GFM option set, or document `Options::all()` and its text rewriting. Split parse variants in the bench (CommonMark / GFM / all), as `refinement/ideas.md:254-255` already proposes.

### F-AR-006 - O(n) line-index rebuild on the first line query after every edit

- Severity: S3
- Confidence: High
- Evidence: `buffer.rs:143-148` rebuilds the whole index from `self.rope.chars()` whenever `line_index_dirty` is set (`buffer.rs:68-91` sets it on every edit). Measured on the 3.8 MB fixture after one single-char insert:
  ```
  line_index_rebuild_ms = 8.986 (first query after 1 edit), second_query_ms = 0.000180 (cached)
  ```
- Repro: `let mut b = TextBuffer::from_str(fixture); b.insert(n/2, "x"); b.char_to_line(n/2);` - the query pays a full-document scan; the next one is free.
- Expected vs actual: expected edit-adjacent line queries to be cheap (ropey itself offers O(log n) char<->line). Actual ~9 ms per keystroke at 3.8 MB if any line query happens per frame, scaling linearly with document size (~240 ms at 100 MB). It is documented as a deliberate trade-off (`build/report.md:90`) and flagged in `refinement/ideas.md:77-81`, but it is still the one measured interactive-path cost in this core.
- Suggested fix: delegate char<->line to ropey's tree, or splice the `LineIndex` incrementally from the edited range; add a rebuild-latency probe to `kern-bench`.

## What held up

- **Core edit correctness is solid.** The scratch harness ran 40 seeds x 400 operations against an independent `Vec<char>` oracle with a 15-char alphabet (`\r`, `\n`, NUL, tab, combining acute, emoji, CJK, `ß`, `ﬁ`, ...), checking text, `len_chars`, `len_bytes`, `\n`-based line starts, `line`/`line_range`/`line_to_char`/`char_to_line`, `slice` and `char_at` after every third op and on staleness sequences: all matched, no panics.
- **Clamping is robust.** Out-of-range and inverted ranges (`usize::MAX` probed on `line`, `line_to_char`, `slice`, `remove`, `char_at`, `char_to_line`) return `None`/empty instead of panicking; `insert` past the end appends.
- **Empty-buffer semantics are sensible:** `line(0) == Some("")`, `line_range(0) == Some(0..0)`, `char_to_line(0) == 0`, `remove(0..n)` is empty, `line(1) == None`.
- **Lazy invalidation is correct.** Every insert/remove marks the index dirty and the next query rebuilds it; read-mutate-read sequences never returned stale line data.
- **The benchmark has a real correctness assertion.** `edit_equivalence` compares both end states and exits non-zero on mismatch; fixture resolution walks ancestors of `CARGO_MANIFEST_DIR` instead of hardcoding a path; best-of-3 is applied symmetrically to both sides.
- Repo suite: 18 unit + 3 integration tests pass, and the bench reproduces (`parse_events = 430114`, `edit_equivalence = ok`).

## Verdict

**pass-with-findings.** No S1 issues. One S2 (F-AR-001, line-break convention inconsistency that can panic a `len_lines`-driven loop), three S3 (F-AR-002 CRLF content, F-AR-003 bench headline, F-AR-006 rebuild cost) and two S4 (F-AR-004 test oracle, F-AR-005 parser options doc). The buffer's core text-edit behaviour held up under seeded adversarial fuzzing; the weak spot is line-ending semantics, which matter more on the Windows target than the current LF-only fixture shows.
