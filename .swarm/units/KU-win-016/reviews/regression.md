# KU-win-016 regression review

Reviewer: regression review of KU-win-016 (definition seam + view integration).
Baseline: `HEAD = ef0a47e` ("Add incremental layout engine (KU-win-015)") with the unit's
working-tree changes applied (18 modified files under `windows/` plus `.swarm/program.md`).
Scope reviewed: `windows/crates/kern-core`, `windows/crates/kern-layout`, `windows/crates/kern-view`
(including tests), against the KU-win-014 and KU-win-015 reconciliations.

Severity convention: S1 blocking, S2 major (silent wrong behavior), S3 moderate (edge case or
contained), S4 minor (test/tooling quality, documentation).
Confidence: high / medium / low, based on reproduction, not inspection alone.

## Findings

### F-RR-001 - Definitions stamp under-invalidates, so the view keeps a stale definition decoration

- Severity: S2
- Confidence: high (reproduced deterministically)
- Evidence:
  - Minimal repro: `EditorState::from_text("[a\nup\n]: /two\n\nuse [a up]\n", 80.0, 160.0)`,
    `set_caret(Caret::before(0))`, `apply(Command::Insert("x".to_string()))`.
    After the command the fresh index has no definitions (`spans() == []`) but the layout keeps
    the old definition hidden: block 1 is `display 4..4` in the engine vs `4..15` in a fresh
    `Layout`, block 2 is `4..13` vs `15..26`.
  - Same result at the engine level: after the edit `definitions_stamp(&index)` is byte-for-byte
    unchanged (`e8a3e79144187fb5` before and after on the larger fuzz document),
    `SyncStats::definitions_changed == false`, `blocks_reused == 4`, and block 1's height stays
    `860 px` against the fresh `1020 px` - so caret rects, viewport and scroll are wrong, not just
    hidden text.
  - The mismatch persists until the block is rebuilt (a reveal-changing command into it heals it:
    engine 98 lines == fresh 98 lines).
  - Broader search with the unit's own scratch fuzzer (`.swarm/scratch/KU-win-016/defs-fuzz`,
    `view` mode, 60 seeds x 300 commands): 4 unknown mismatches, all of the same multi-line
    definition shape (`[a\nup\n]: /two`); 1053 mismatches of the separate F-RR-003 class.
  - Why: the stamp folds only `(block.id, content_hash)` of blocks whose text `may_contain_definition`.
    `[a\nup\n]` is split by the block scanner into block A (`"[a\n"`, no `]:`) and block B
    (`"up\n]: /two"`). Editing A changes whether the multi-line definition is recognized, but A is
    not folded and B is unchanged, so the stamp cannot change. The engine then reuses slots whose
    `definitions_stamp` matches, and the slot key does not include the map actually used.
- Expected: `LayoutView` equals a fresh `Layout` after every command (the invariant this unit's
  differential test asserts); a definition that disappears must stop being hidden.
- Actual: the old definition span stays hidden and all following display offsets/heights shift
  until the affected block happens to be rebuilt.
- Note: the stamp itself is KU-win-015 code; what is new is that `kern-view` now runs on the engine,
  so this is a view-visible regression (HEAD's view rebuilt the full `Layout` per command and was
  correct here). The unit report's limitation 3 ("the engine rebuilds on the stamp change ... the
  differential test would catch any layout difference") does not hold for this class.
- Suggested direction: include multi-block definition neighbors in the stamp, or fold the
  definitions map identity actually used into the slot reuse key so an under-invalidating stamp can
  only cost a rebuild, never a wrong layout; extend `generate_markdown` with multi-line definitions.

### F-RR-002 - `LayoutEngine::new` double-applies `last_edit` when the index already has one edit

- Severity: S3
- Confidence: high (reproduced)
- Evidence: build an index from `"intro\n\n[a]: /url\n\nuse [a]\n"`, apply one edit at offset 0
  (`apply_edit(0..0, "X\n\n")`), then `LayoutEngine::new(&index, 100.0, ...)`:
  block 2 (`[a]: /url`) has `display 8..11` in the engine vs `8..8` in a fresh `Layout`, and
  block 3 is `11..17` vs `8..14`. `EditorState::new(index, ...)` on the same index shows the same
  2-block mismatch. An edit after the definition does not trigger it (spans before the edit are
  left untouched by `shift`).
- Why: `LayoutEngine::new` initializes `last_revision: 0`. The constructor's definitions were built
  from the text *after* the edit, but the first `sync` sees `index.revision() == 1 ==
  last_revision + 1` and calls `DefinitionMap::rebase` with that already-applied edit.
- Expected: an engine constructed from an index matches a fresh `Layout` for that index.
- Actual: retained definition spans are shifted a second time; the stamp is unchanged, so no
  rebuild corrects it.
- Suggested fix: initialize `last_revision` to `index.revision()` in `LayoutEngine::new` (one line)
  and add a regression test constructing an engine (and an `EditorState`) from an index with one
  prior edit.

### F-RR-003 - Cross-block definition spans are not hidden by the claim-free fast path

- Severity: S3
- Confidence: high (reproduced; pre-existing, newly reachable from the view)
- Evidence: `LayoutEngine::new(&BlockIndex::new("[a\nup\n]: /two\n\nuse [a up]\n"), 80.0, ...)`
  already disagrees with `Layout::build` on the unedited document: block 0 (`"[a\n"`) is shown
  (`display 0..3`) by the engine but hidden (`0..0`) by the fresh layout. `has_no_block_claims`
  returns true for block 0 (its text has no `]:`), so the block is decorated inline-only and the
  definition span crossing into it is never hidden. The defs-fuzz `view` mode reports 1053
  instances of this class.
- Expected: a block intersected by a definition span hides the intersection, like `decorate_block`.
- Actual: the bytes are shown. Heights are equal in the repro, so this is cosmetic for now, but it
  contradicts the "differential equality with the M0 `Layout` on every observable" rule the
  refinement notes call permanent.
- Note: this exists in the KU-win-015 engine; it is listed because the view now inherits it. No
  KU-win-016 code made it worse.

### F-RR-004 - `assert_caret_legal` compares block-relative entry ranges to absolute caret offsets

- Severity: S4
- Confidence: high
- Evidence: `windows/crates/kern-view/tests/common/mod.rs:132-143` now uses
  `layout.block_display_map(block)` (whose `entries()` are block-relative, per `BlockMap`'s docs)
  but still tests `entry.source.start < caret.offset && caret.offset < entry.source.end` with the
  absolute caret. For every block after the first the second comparison is almost always false,
  so the "caret is inside a widget" assertion silently stops firing.
  `motion_matrix.rs` and `state.rs` fix exactly this pattern by adding `map.block().start`; this
  helper was missed.
- Expected (HEAD): `Layout::display_map` returned absolute-source entries, so the check was sound.
- Actual: weakened for blocks > 0. `assert_valid` covers the same check correctly at most call
  sites, so impact is limited to call sites that use the helper alone.
- Fix: `let base = map.block().start;` and compare `base + entry.source.start` / `base + entry.source.end`.

### F-RR-005 - `decorate_block` / `decorate_block_cached` now force `index.definitions()` before the block check

- Severity: S4
- Confidence: high for the change, medium for impact
- Evidence: at HEAD both functions checked `block_byte_range` and empty range first; now
  `let definitions = index.definitions();` runs before `decorate_block_with_definitions` does that
  check. For an out-of-range or empty block the result is still an empty vector, but a full
  document definition parse is now forced as a side effect where it was previously avoided.
- Expected: output identical (it is); no extra work on the error/empty path.
- Actual: one extra full `DefinitionMap` build per document revision if a caller decorates an
  absent/empty block before any real block.
- Fix: move the `block_byte_range`/empty check into the wrappers (or make the definitions lookup lazy).

### F-RR-006 - `command-bench`'s `definition-rebuilds` counter cannot see a rebuild that starts from a populated cache

- Severity: S4
- Confidence: high
- Evidence: `measure` counts a rebuild only on a `cached_definitions()` false -> true transition.
  If the first command of a class drops and re-initializes the `OnceLock`, the transition is
  true -> true and nothing is counted. The unit tests' work proof (`cached_definitions().is_none()`
  after an edit and sync) does not have this weakness; only the benchmark's aggregate does.
- Expected: "definition-rebuilds 0" proves no full parse in the measured stream.
- Actual: it proves no full parse except possibly the first command of each class. The AC-3
  throughput result is unaffected (it is a timing gate), but the report's wording overstates it.

## Comparison against the baseline

| Check | Baseline (HEAD / KU-win-015) | KU-win-016 | Result |
|---|---|---|---|
| `cargo build --release` (windows) | pass | pass (`Finished release ... 0.10s`, cached) | pass |
| `cargo test --workspace` | 426 tests, 0 failures | 438 tests, 0 failures (kern-core 161 unit + 69 integration, kern-layout 76, kern-view 70, kern-bench 55 + 7) | pass, +12 |
| Tests removed / weakened | - | 0 removed; 12 added (`git diff -U0` shows only `+#[test]`); randomized view differential strengthened from every 10th command to every command | pass, except F-RR-004 |
| kern-core existing tests (definitions/decoration/display) | pass | pass; test sources untouched | pass |
| `decorate_block` A/B vs HEAD | - | 4,370 block/reveal pairs over 7 fixtures + a synthetic document, `decorate_block` **and** `decorate_block_cached` Debug-identical to a HEAD copy of `kern-core` | pass |
| kern-core API changes | - | additive only (`Edit`, `BlockIndex::{last_edit,revision,cached_definitions}`, `DefinitionMap::rebase`, `InlineCache::parse_tree_with`, `decorate_block_with_definitions`); no removal | pass |
| kern-layout incremental differential | 15 tests | 16 tests, pass (new claimed-block work proof) | pass |
| kern-view command semantics | 68 tests | 70 tests, pass; `EditorState::layout()` now returns `LayoutView<'_>` | pass on the suites, see F-RR-001/002 |
| `layout()` return-type change contained | - | no crate outside `kern-view` uses `kern_view::EditorState`; all in-repo consumers updated; `Layout` still exported as the oracle | pass |
| Clippy `-D warnings` / fmt | clean | clean (`cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check`) | pass |
| Scope (AC-5) | - | only `windows/crates/kern-{core,layout,view}/**` plus the orchestrator's `.swarm/program.md`; unit docs untracked | pass |
| `Cargo.toml` / `Cargo.lock` | - | unchanged | pass |
| Command throughput (AC-3) | 3.923 commands/s mixed (KU-win-014) | independent run: 109.018 commands/s = 27.8x (gate 10x); saved runs 111.09 / 112.99 / 96.95 | pass |
| Definitions work proof | - | claimed-block edit leaves `index.cached_definitions()` empty (kern-layout and kern-view tests); control rebuilds on a definition edit | pass |
| Engine vs fresh `Layout` under broad fuzz | - | 4 unknown mismatches (F-RR-001 class), 1053 inherited fast-path mismatches (F-RR-003) | findings |
| `DefinitionMap::rebase` soundness fuzz | - | 14,271 accepted / 729 refused; 191 stale maps all caught by the stamp; 0 holes where the stamp was unchanged | pass |

## Gate re-runs (reviewer)

- `cd windows && cargo test --workspace --no-fail-fast` - all suites pass, counts as above.
- `cd windows && cargo build --release` - pass.
- `cd windows && cargo clippy --workspace --all-targets -- -D warnings` - pass.
- `cd windows && cargo fmt --all --check` - clean.
- `./target/release/command-bench` - mixed 109.018 commands/s (`definition-rebuilds 0` per class).
- Scratch A/B and repro harnesses: `.swarm/scratch/KU-win-016/probe` (HEAD `kern-core` copy under
  `head-kern-core`), plus the unit's own `defs-fuzz` (one scratch-only compile fix applied).

## Verdict

**pass-with-findings**

No existing test is removed or weakened in substance (F-RR-004 is the one exception, in a test
helper), every previous suite passes with only new tests added, `decorate_block` is byte-identical
to HEAD, the API changes are additive, the scope and Cargo files are clean, and AC-3 is exceeded
(27.8x independently measured). The two layout-correctness findings, F-RR-001 (S2) and F-RR-002
(S3), are silent wrong-layout cases that the current differential generators do not cover;
F-RR-001 in particular falsifies a guard the report relies on and should be fixed (or explicitly
accepted as a known engine limitation) before the view integration is considered final.
