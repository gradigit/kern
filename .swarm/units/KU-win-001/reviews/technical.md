# Technical review - KU-win-001 (windows/ Rust workspace)

Reviewer role: technical reviewer (read-only on source; scratch work under `/tmp/opencode`).
Scope reviewed: `windows/Cargo.toml`, `windows/.gitignore`, `windows/Cargo.lock`,
`windows/crates/kern-core/{Cargo.toml,src/*,tests/*}`, `windows/crates/kern-bench/{Cargo.toml,src/main.rs}`,
`.swarm/units/KU-win-001/{brief.md,plan.md,build/report.md}`, `wiki/windows-rewrite.md`.

Severity scale used here: **S1** = must fix before merge (incorrectness, crash, security, broken AC);
**S2** = should fix in this unit (design flaw that will cost later units); **S3** = should fix soon / follow-up;
**S4** = nit. Every finding has a confidence and file:line evidence.

## Verdict

**pass-with-findings** - all five acceptance criteria reproduce
(`cargo build --release`, `cargo test` = 21/21, bench prints every required metric, fixture path is
derived from `CARGO_MANIFEST_DIR`, nothing outside scope changed). The buffer is correct against the
oracle and the benchmark is reproducible. Two design decisions should be revisited before later units
build on them: the hand-rolled `LineIndex` (O(n) rebuild, 8.2 ms measured per query after an edit, while
`ropey` already answers the same query in 0.00034 ms) and `pulldown-cmark`'s `Options::all()` (not GFM,
and it rewrites text events).

## Findings

### F-TR-001 - `LineIndex` duplicates `ropey`'s built-in line tree and costs an O(n) rebuild on the first line query after every edit

- Severity: **S2** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/buffer.rs:143-148` - `line_index()` rebuilds `LineIndex::from_chars(self.rope.chars())` whenever `line_index_dirty` is set; every `char_to_line`/`line_to_char`/`line_range`/`line` call goes through it (`buffer.rs:124-137`).
  - `windows/crates/kern-core/src/line_index.rs:37-45` - rebuild is a full char scan of the document.
  - `windows/crates/kern-core/src/buffer.rs:39-45` - constructor also builds the index eagerly, adding an O(n) scan to open.
  - Measured (release, 3.8 MB fixture, this machine): one rebuild after an edit = **8.205 ms**; the same query via `ropey::Rope::char_to_line` + `line_to_char` = **0.00034 ms**; 100 edit+line-query cycles = **824.8 ms** for `TextBuffer` vs **0.0223 ms** for `Rope` (probe in `/tmp/opencode/lineindex-probe`).
  - `wiki/windows-rewrite.md:43` sets an 8 ms P99 keystroke-to-present budget; a single line query after a keystroke already spends it.
- Expected: line queries are O(log n) on a rope with line summaries (`wiki/windows-rewrite.md:16`), so caret/line lookups per keystroke are cheap.
- Actual: every edit invalidates the whole index and the next line query pays a full-document scan; `ropey` already maintains a line-break tree internally, so the materialized index adds cost and a second source of truth for zero benefit on the current buffer.
- Suggested fix: delete `LineIndex` for now and delegate to `self.rope.char_to_line`/`line_to_char`/`len_lines` (also makes `TextBuffer` `Sync` since the `RefCell`/`Cell` disappear), or make the index incremental (splice line starts at the edit point) and only keep it for a future custom SumTree rope that lacks line summaries. If kept, measure it as part of the bench.

### F-TR-002 - Parser is configured with `Options::all()`, which is neither GFM nor the macOS codec default, and it rewrites text events

- Severity: **S2** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/parser.rs:13-14` and `parser.rs:18-20` - both functions use `Options::all()`; the doc comment at `parser.rs:10-12` says "GitHub-flavored Markdown ... GFM extensions (tables, strikethrough, task lists, footnotes) are enabled".
  - `pulldown-cmark 0.13.6` `Options::all()` also enables `ENABLE_SMART_PUNCTUATION`, `ENABLE_HEADING_ATTRIBUTES`, `ENABLE_YAML_STYLE_METADATA_BLOCKS`, `ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS`, `ENABLE_OLD_FOOTNOTES`, `ENABLE_MATH`, `ENABLE_DEFINITION_LIST`, `ENABLE_SUPERSCRIPT`, `ENABLE_SUBSCRIPT`, `ENABLE_WIKILINKS` (registry source `pulldown-cmark-0.13.6/src/lib.rs:651-735`).
  - Concrete divergence (probe `/tmp/opencode/lineindex-probe/src/bin/opts.rs`): for `"quoted" -- dash ... ellipsis`, `Options::all()` emits typographic quote/dash/ellipsis text events instead of the literal source; `$x$` becomes `InlineMath`; a leading `---\ntitle: yaml\n---` becomes a `MetadataBlock`. With a GFM option set all three stay literal text / `Rule` + heading.
  - macOS default is GFM import with Kern extensions (`KernApp/Sources/Editor/NativeMarkdownCodec.swift:439`, `:393-467`), not smart punctuation/YAML metadata/math/wikilinks.
  - Measured parse of the fixture: `Options::all()` = **29.7 ms / 430114 events**, GFM-only = **28.6 ms**, CommonMark (no extensions) = **13.0 ms**. The wiki baseline of 13.4 ms (`wiki/windows-rewrite.md:30`) corresponds to a CommonMark-ish configuration, so the bench's 31 ms is not comparable to it.
- Expected: one explicit, shared option set that matches the product's GFM profile (plus intentionally chosen Kern extensions), so parser output is stable and comparable to the macOS codec and to MD4C.
- Actual: every extension is on, the doc comment is inaccurate, and the option set is duplicated in two functions with no single source of truth.
- Suggested fix: define `const KERN_MARKDOWN_OPTIONS: Options = ENABLE_TABLES | ENABLE_STRIKETHROUGH | ENABLE_TASKLISTS | ENABLE_FOOTNOTES | ...` (intentionally chosen), use it from both functions, and make it a parameter or a small `ParseOptions` struct so tests can exercise strict CommonMark. Update the doc comment to match.

### F-TR-003 - No snapshot/rope accessor, so parser workers cannot consume immutable rope snapshots as the architecture requires

- Severity: **S2** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/buffer.rs:28-149` - the public surface exposes only `&str`/`String` copies (`slice`, `line`, `Display`, `chars`); there is no `rope()`, `rope_slice()`, or `snapshot()`.
  - `windows/crates/kern-bench/src/main.rs:14` - the bench has to depend on `ropey` directly and benchmark a raw `Rope` because `kern-core` does not expose the one it owns.
  - `wiki/windows-rewrite.md:40` - "Parser workers consume immutable rope snapshots".
  - Measured: `Rope::clone()` on the 3.8 MB document is ~3 ns (probe `/tmp/opencode/lineindex-probe/src/bin/threads.rs`), i.e. cheap Arc-shared snapshots are available.
- Expected: a way to hand a cheap immutable snapshot (plus a version/revision tag) to a worker without copying the document.
- Actual: the only way out of `TextBuffer` is a full `String` copy, so later units will either bypass `kern-core` and touch `ropey` directly (as the bench already does) or pay an O(n) copy per parse.
- Suggested fix: add `pub fn rope(&self) -> &Rope`, `pub fn snapshot(&self) -> Rope` (or `Arc<Rope>`), and a monotonically increasing `revision: u64` updated on every edit so workers can tag and discard stale results.

### F-TR-004 - `line_index()` returns a `Ref` guard: leaky interior-mutability API, `!Sync`, guard is not `Send`

- Severity: **S3** - Confidence: **high**
- Evidence: `windows/crates/kern-core/src/buffer.rs:22-26` (`RefCell<LineIndex>`, `Cell<bool>`), `buffer.rs:139-148` (returns `Ref<'_, LineIndex>`), doc comment `buffer.rs:141-142` warns "do not call another buffer method that needs the index while holding it".
- Expected: an accessor that returns an owned snapshot (e.g. `Arc<LineIndex>`) or a plain `&LineIndex`, so callers cannot hold an internal borrow and the value can cross threads.
- Actual: `TextBuffer` is `Send` but `!Sync` (verified by compile check); the guard is `!Send` and cannot be shared with a parser/layout worker; the API exposes `RefCell` semantics in a public signature.
- Suggested fix: if the index survives F-TR-001, return `Arc<LineIndex>` (or `Rc` if single-threaded is intentional) from a revision-keyed cache, or take `&mut self` for the rebuild and return `&LineIndex`. This is not a blocker for the planned worker model (workers should get `Rope` snapshots, see F-TR-003), but the current shape is the wrong default to build on.

### F-TR-005 - Parser wrapper returns offset-less events, which blocks incremental/block-level parsing and WYSIWYG source mapping

- Severity: **S3** - Confidence: **high**
- Evidence: `windows/crates/kern-core/src/parser.rs:13-15` returns `Vec<Event<'_>>`; `pulldown-cmark` offers `Parser::into_offset_iter()` yielding `(Event, Range<usize>)` byte ranges; `wiki/windows-rewrite.md:18` and `:40-41` require a derived block tree where "only the dirty block is reparsed".
- Expected: consumers can map each event to its source span (needed for a block tree, dirty-block reparse, and WYSIWYG attribution) and can parse a sub-slice/block in isolation.
- Actual: events carry no offsets, so a block tree cannot be built without re-scanning the source; whole-document `Vec` collection also prevents lazy/streaming use.
- Suggested fix: expose `parse_markdown_with_offsets(src) -> Vec<(Event, Range<usize>)>` (or return `OffsetIter`), and add a block-level entry point that parses one block range so later units can reparse only dirty blocks. Keep the plain event function if it is useful for tests.

### F-TR-006 - Bench compares raw `Rope` against a char-addressed flat `String`, inflating the headline speedup; it does not benchmark `TextBuffer`

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-bench/src/main.rs:152-166` - rope edits run on `ropey::Rope`, not `kern_core::TextBuffer`; `main.rs:99-120` - each flat `String` edit first does a linear `char_indices().nth()` scan to convert the char offset to a byte offset, then an O(n) memmove.
  - Reproduced output: `edit_rope_ms = 0.638`, `edit_flat_string_ms = 2470.769`, `edit_speedup_rope_vs_string = 3875.5x`; the wiki's structurally comparable flat baseline is `Vec<char>` at 310 ms (`wiki/windows-rewrite.md:32-34`).
  - The build report acknowledges this (`build/report.md:88`), but the headline number is still what gets quoted.
- Expected: an apples-to-apples comparison at one addressing convention (byte offsets for both, or `Vec<char>` for the flat side), and benchmarking the actual `TextBuffer` type the editor will use.
- Actual: the flat side is charged an extra O(n) scan per edit that the rope side gets natively, so the speedup is inflated by roughly the ratio to the `Vec<char>` baseline (~8x); `TextBuffer`'s own overhead (index invalidation) is unmeasured.
- Suggested fix: report three rows - `TextBuffer`, raw `Rope`, `Vec<char>` - and either address edits by byte offset for both rope and `String` or clearly label the char-addressed `String` number as a worst case. Keep the equivalence assertion.

### F-TR-007 - `cargo clippy --all-targets` fails (deny-by-default lint) and has warnings; no lint gate

- Severity: **S3** - Confidence: **high**
- Evidence (clippy 1.94.0, `--locked --all-targets --workspace`):
  - `windows/crates/kern-core/src/buffer.rs:236` - `error: this range is empty so it will yield no values` (`clippy::reversed_empty_ranges`, deny by default) on `buffer.remove(5..2)`.
  - `windows/crates/kern-core/src/buffer.rs:39` - warning `should_implement_trait` for `TextBuffer::from_str` (ambiguous with `std::str::FromStr::from_str`; `From<&str>` already exists at `buffer.rs:157-161`).
  - `windows/crates/kern-bench/src/main.rs:173` - warning `cmp_owned` (`rope.to_string() == flat`).
  - `windows/crates/kern-core/tests/randomized_buffer.rs:90` - warning `unusual_byte_groupings` for `0x5EED_1BAD_C0FFEE`.
- Expected: clippy clean (or at least no deny-by-default errors), so a CI gate can be added without noise.
- Actual: `cargo clippy` on all targets errors out on the lib test target; `cargo test` still passes because these lints only run under clippy.
- Suggested fix: replace the inverted-range assertion with an explicit `let mut empty = 5..2;` style or test the documented clamping another way (e.g. `remove(5..5)`), implement `FromStr` or rename `from_str` to `from_text`, compare `rope.to_string() == flat` via slice/`as_str`-style comparison, regroup the seed literal, and add `[workspace.lints.clippy]` plus a CI step.

### F-TR-008 - Randomized oracle is strong on text/line-starts but leaves line ranges, slices, and cross-checks untested

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/tests/randomized_buffer.rs:42-86` - after every op it checks text, char/byte length, line count and line starts; `full_line_check` only compares `line_to_char`/`char_to_line`.
  - `line()`/`line_range()` are only compared in `line_accessors_match_oracle` (`randomized_buffer.rs:167-190`), which performs inserts only - never after a removal.
  - `len_lines()` (ropey) and `line_index().line_count()` (index) are two sources of the same convention (`buffer.rs:57-60`, `line_index.rs:47-50`) but no test asserts they agree.
  - No randomized coverage of `slice`, `char_at`, `chars`, or `remove`-returned text beyond the fixed unit cases in `buffer.rs:184-286`; no CRLF or lone-`\r` input.
- Expected: the oracle covers every public accessor after both operation kinds, and the two line-count sources are cross-checked.
- Actual: a bug in `line_range` after a deletion, or a divergence between `len_lines` and `line_count`, would pass the suite.
- Suggested fix: extend `check()` to compare `line_range` for a few sampled lines (or all on `full_line_check`), assert `buffer.len_lines() == index.line_count()`, and add `slice`/`char_at`/`chars` comparisons plus a `\r\n` fixture case.

### F-TR-009 - Workspace declares MIT while the repository is Apache-2.0

- Severity: **S3** - Confidence: **high**
- Evidence: `windows/Cargo.toml:8` (`license = "MIT"`), propagated by `windows/crates/kern-core/Cargo.toml:5` and `windows/crates/kern-bench/Cargo.toml:5`; repository `LICENSE:1` is Apache License 2.0 and `README.md:268` says "licensed under Apache-2.0".
- Expected: first-party crates declare the repository's license (Apache-2.0).
- Actual: the workspace metadata says MIT, which is wrong for shipped artifacts and license tooling.
- Suggested fix: set `license = "Apache-2.0"` in `[workspace.package]` (dependencies may of course stay MIT).

### F-TR-010 - `TextBuffer` hides ropey's byte and UTF-16 conversions that the Windows UI and parser will need

- Severity: **S3** - Confidence: **medium**
- Evidence: `windows/crates/kern-core/src/buffer.rs:16-20` declares "never byte or UTF-16 offsets"; the public surface has only char offsets. `ropey` already provides `byte_to_char`, `char_to_byte`, `utf16_cu_to_char`, `char_to_utf16_cu`, `len_utf16_cu` (`ropey-1.6.1/src/rope.rs:261,634,670,727`). The Windows stack uses DirectWrite (`wiki/windows-rewrite.md:14`, UTF-16 based) and pulldown-cmark emits byte offsets (`parser.rs:13`).
- Expected: one place converts between char, byte and UTF-16 offsets (O(log n) via the rope), so every later unit does not re-implement it.
- Actual: callers must scan the text themselves, which is exactly the O(n) trap the bench demonstrates for `String` (`main.rs:99-104`).
- Suggested fix: add thin `byte_to_char`/`char_to_byte`/`utf16_to_char`/`char_to_utf16` wrappers over the rope (and document the units on each API), keeping char offsets as the primary address space.

### F-TR-011 - Seeded RNG is only reproducible on 64-bit targets and has modulo bias

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/crates/kern-core/src/rng.rs:29-40` - `next_usize` casts `u64` to `usize` and `below` uses `% bound`.
- Expected: a fixed seed produces the same edit sequence everywhere (the test doc claims determinism from a seed).
- Actual: on a 32-bit target the `usize` truncation changes the sequence; `% bound` is biased (irrelevant for tests, but it is a shared test/bench utility exported publicly via `lib.rs:10`).
- Suggested fix: document the 64-bit assumption (Windows targets are 64-bit), or use a width-independent reduction (e.g. Lemire's method on `u64`), and consider gating the module behind a `testing` feature since it is in the public API.

### F-TR-012 - No MSRV (`rust-version`) declared

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/Cargo.toml:5-8` has no `rust-version`; `pulldown-cmark 0.13.6` declares `rust-version = "1.71.1"` (registry `Cargo.toml:14`), and `ropey 1.6.1` declares none.
- Expected: the workspace states the minimum supported Rust version so CI/toolchains are pinned deliberately.
- Actual: any older toolchain gives an opaque dependency error instead of a clear MSRV message.
- Suggested fix: add `rust-version = "1.71"` (or the version actually tested, e.g. 1.94) to `[workspace.package]` and to each crate via `rust-version.workspace = true`.

### F-TR-013 - No `#![forbid(unsafe_code)]` despite an all-safe implementation

- Severity: **S4** - Confidence: **high**
- Evidence: no `unsafe` exists in `windows/crates/**` (grep), but `windows/crates/kern-core/src/lib.rs:1-14` and `windows/crates/kern-bench/src/main.rs:1-8` have no crate-level lint attribute.
- Expected: the "no unsafe" property is enforced by the compiler, not convention.
- Actual: a future edit can introduce `unsafe` silently.
- Suggested fix: add `#![forbid(unsafe_code)]` to `lib.rs` and `main.rs` (or a `[workspace.lints.rust] unsafe_code = "forbid"` entry).

### F-TR-014 - Bench fixture path is compile-time only and cannot be overridden

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/crates/kern-bench/src/main.rs:29-41` walks ancestors of `env!("CARGO_MANIFEST_DIR")`; there is no CLI argument.
- Expected (AC-4): path resolved from the workspace, not hardcoded - satisfied.
- Actual: the binary always benches the checkout it was compiled in, even if copied elsewhere, and other fixtures (the repo has `test-fixtures/` variants) cannot be benched without a rebuild.
- Suggested fix: accept an optional `--fixture <path>` argument that defaults to the current resolution.

### F-TR-015 - `cargo fmt --check` fails; no rustfmt configuration

- Severity: **S4** - Confidence: **high**
- Evidence: `cargo fmt --check` in `windows/` reports diffs in `windows/crates/kern-bench/src/main.rs:9,42-49,188-191` (import order, collapsed `best_of`, `println!` wrapping) and `windows/crates/kern-core/tests/randomized_buffer.rs:108-112`; no `rustfmt.toml` exists.
- Expected: the workspace is rustfmt-clean so a format gate can be enabled.
- Actual: formatting is manual and already drifting.
- Suggested fix: run `cargo fmt`, add `rustfmt.toml` if a style is intended, and gate it in CI.

## Strengths

- Clean module split (`buffer`, `line_index`, `parser`, `rng`) with complete doc comments on every public item and documented clamping semantics (`buffer.rs:16-20`).
- The randomized oracle is genuinely operation-by-operation: text, char length, byte length, line count and line starts after every op, two seeds (mixed and delete-heavy), a multibyte/newline alphabet, and a sanity check that both insert and delete paths ran (`tests/randomized_buffer.rs:88-164`).
- No `unsafe`, no panics in library paths; out-of-range positions are clamped rather than panicking, which is the right default for a UI buffer (`buffer.rs:67-114`).
- `LineIndex` itself is small, well documented, and correct against ropey's line convention including the trailing-newline empty line (`line_index.rs:1-86`).
- Bench is honest engineering where it counts: repo-root discovery from `CARGO_MANIFEST_DIR`, a pre-generated seeded edit list replayed against both buffers, an end-state equivalence assertion that exits non-zero on mismatch, best-of-3 timing, and stable greppable output (`main.rs:29-41,150-196`).
- Minimal, current dependency set (`ropey 1.6.1`, `pulldown-cmark 0.13.6`) with `Cargo.lock` present, and a 20-line deterministic PRNG instead of pulling in `rand`.

## Verification performed

Commands run from `~/Projects/kern/windows` with `CARGO_TARGET_DIR=/tmp/opencode/kern-target`
(so no build artifacts were written into the repo):

- `cargo test --locked --workspace` -> 18 unit + 3 integration tests, 0 failures.
- `cargo run --locked --release -p kern-bench` -> reproduced the build report within ~3%:
  `doc_bytes=3789017`, `doc_chars=3781193`, `doc_lines=64263`, `rope_build_ms=3.15`,
  `parse_events=430114`, `parse_ms=31.7`, `edit_rope_ms=0.64`, `edit_flat_string_ms=2471`,
  `edit_equivalence=ok`. Repeated 4 times: rope edits 0.62-0.66 ms, parse 31.0-31.7 ms, flat ~2467-2472 ms (stable).
- `cargo clippy --locked --all-targets --workspace` -> 1 deny-by-default error, 3 warnings (F-TR-007).
- `cargo fmt --check` -> diffs (F-TR-015).
- `cargo doc --no-deps -p kern-core` -> builds without warnings.
- Scratch probes under `/tmp/opencode/lineindex-probe` (not part of the repo) for the line-index rebuild,
  ropey accessor comparison, parser option sets, rope clone cost and `Send` check.
