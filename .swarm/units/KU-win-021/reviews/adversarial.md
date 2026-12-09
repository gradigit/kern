# KU-win-021 adversarial review - find bar

- **Unit:** KU-win-021 - find-in-document (matching, navigation, find-bar state machine, hit painting, Win32 strip)
- **Reviewer:** adversarial subagent
- **Date:** 2026-12-10
- **Scope reviewed:** `windows/crates/kern-view/src/{find,state}.rs`, `windows/crates/kern-view/tests/find.rs`, `windows/crates/kern-shell/src/{app,paint,gdi,win32}.rs`, `windows/crates/kern-shell/tests/find.rs`, `KU-win-021/{brief,plan,build/report}.md`
- **Severity:** S1 = blocking (wrong results, panic, data loss, security) · S2 = major · S3 = minor but worth fixing · S4 = nit / observation
- **Verdict:** **pass-with-findings** - no correctness break was found in matching, navigation, the state machine or hit geometry; the findings are one S3 resource issue and S4 design/doc/test-quality notes.

## Findings

### F-AR-001 - S3 - confidence: high

**Where:** `windows/crates/kern-view/src/find.rs:118-125` (`case_insensitive_matches`), reached per keystroke from `windows/crates/kern-shell/src/app.rs:1087-1095` (`set_find_query`) and `:1137-1144` (`refresh_find`).

**Evidence:** the case-insensitive path materializes the whole document twice: a folded `String` of the haystack plus `origins: Vec<(usize, usize, usize)>` with one 24-byte entry per haystack *char*. `Vec::with_capacity(haystack.len())` is a byte count, so for a 10 MiB ASCII document that is 10 M x 24 B = 240 MB for `origins` alone. Measured with `/proc/self/status` `VmHWM`: one `find_matches` call on a 10 MiB document peaks **256 000 kB above baseline** (12 800 kB -> 268 800 kB). The app repeats this on every query keystroke and every document edit while the bar is open, and additionally clones the document (`self.state.text()`) per keystroke.

**Repro:** `.swarm/scratch/KU-win-021/adversarial/tests/memory_probe.rs` - `cargo test --test memory_probe -- --nocapture` in `.swarm/scratch/KU-win-021/adversarial`.

**Expected / actual:** expected a bounded, roughly document-sized working set; actual ~25x the document size. On very large documents this is an OOM risk, not just a slowdown.

**Fix:** store source offsets compactly (u32, or only the offsets needed at match boundaries), map folded offsets to source lazily, or cap/skip the fold when the document exceeds a size threshold (fall back to a non-allocating char-wise scan). At minimum, borrow the document text instead of cloning it in `set_find_query`/`refresh_find`.

### F-AR-002 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/app.rs:1074-1084` (`close_find` restores `pre_find_selection` unconditionally).

**Evidence:** the stored selection is raw byte offsets. If the document is edited while the bar is open (the bar can stay open after a click in the editor), Escape restores stale offsets that now cover different text. Probe: pre-find selection `6..10` over `"alpha beta gamma"`; open find; click at offset 0; insert `"XXXXX"`; Escape restores `6..10`, which is now `"lpha"` instead of `" bet"`.

**Repro:** `.swarm/scratch/KU-win-021/adversarial/tests/finding_repros.rs::escape_after_an_edit_restores_stale_offsets`.

**Expected / actual:** expected the pre-find selection (or at least the same text) back; actual is a different text range at the old offsets. The report documents restoring after navigation/clicks (`build/report.md:284-287`) but not after edits.

**Fix:** remember a document revision with the bar and restore only if the document is unchanged; otherwise clamp to a caret or keep the current selection.

### F-AR-003 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/app.rs:847` (`Key::Backspace => self.pop_find_query(effects)` ignores modifiers); the Win32 host translates `VK_BACK` regardless of shortcut (`win32.rs:815`).

**Evidence:** with query `"alpha beta"`, `Key::Backspace` + CTRL leaves `"alpha bet"` - a one-char delete where a word delete (or no-op) is expected. Shift/Alt-Backspace behave the same.

**Repro:** `.swarm/scratch/KU-win-021/adversarial/tests/finding_repros.rs::ctrl_backspace_pops_one_char_from_the_query`.

**Expected / actual:** expected word deletion or the chord swallowed; actual one char deleted.

**Fix:** match on modifiers (`Backspace` with no ctrl/alt pops a char; other chords are swallowed or delete a word).

### F-AR-004 - S4 - confidence: high

**Where:** gate statement in `build/report.md:186-207` / AC-3 "`cargo test` passes".

**Evidence:** the report itself shows `cargo test --workspace` exiting 101 on `kern-bench --test cli_contract::json_combines_with_save_and_compare_baseline`, which passes when rerun alone. `.swarm/program.md:11` records it as pre-existing and timing-flaky. I reproduced the green runs for the two touched crates (`kern-view`, `kern-shell`: all targets pass, 117 + 106 tests) and verified `cargo fmt --check`, host `clippy -D warnings`, the GNU target check and the release build on this checkout.

**Repro:** `cd windows && cargo test -p kern-bench --test cli_contract` (intermittent under load).

**Expected / actual:** expected a single green `cargo test --workspace`; actual is green only after rerunning the flaky target. Not caused by this unit, but the AC should be read as "green modulo the known flaky kern-bench test".

**Fix:** none in this unit; fix the flaky test in a harness-maintenance unit (already scheduled in `program.md`).

### F-AR-005 - S4 - confidence: medium

**Where:** `windows/crates/kern-view/src/find.rs:205-210` (`set_query` resets `active`) and `windows/crates/kern-shell/src/app.rs:1086-1096`.

**Evidence:** after navigating to match N, changing the query keeps the editor selection at the old match while `active` resets to `None`; the next Enter selects match 0, which can jump backwards across the document. The macOS Kern anchors each query change at the caret and selects the first match at or after it (`KernApp/Sources/Editor/NativeEditorViewController.swift:6348-6360`).

**Repro:** open find on `"ab ab"`, query `"ab"`, Enter twice (active 1), change the query to `"ab "` - selection is still match 1, active is `None`.

**Expected / actual:** expected navigation to continue from the caret/selection; actual restarts at 0. This is documented (`build/report.md:288-290`), so it is a product decision, not a surprise.

**Fix:** on query change, seed `active` with the first match at/after the current selection (or select it), matching the macOS behavior.

### F-AR-006 - S4 - confidence: high

**Where:** `windows/crates/kern-view/src/find.rs:38-40` (`DEFAULT_MATCH_CAP`) and `windows/crates/kern-shell/src/gdi.rs:425-434`.

**Evidence:** the match list is silently capped at 10 000; the strip prints `"10000 matches"` with no truncation marker and next/prev wrap inside the truncated list, so matches past the cap are unreachable. Documented in `build/report.md:279-280`.

**Repro:** any document with more than 10 000 occurrences of a one-char query.

**Expected / actual:** expected an indication that the list is truncated; actual count looks exact.

**Fix:** carry a `truncated` flag in `FindStrip` and render `"10000+ matches"`.

### F-AR-007 - S4 - confidence: high

**Where:** `windows/crates/kern-view/src/find.rs:19-28` (module docs).

**Evidence:** the docs list `ẞ -> ß` as an example of a *multi-scalar* lowercase mapping; `'ẞ'.to_lowercase()` is the single scalar `'ß'`. Only `İ` (and context-dependent SpecialCasing entries) actually expand.

**Repro:** the unit's own test `simple_case_fold_is_documented_by_tests` (`windows/crates/kern-view/tests/find.rs:60-66`) pins `matches("ẞ", "ß") == [0..3]`, i.e. `fold('ẞ') == 'ß'` as one scalar - the very behavior the doc calls multi-scalar.

**Expected / actual:** expected accurate semantics documentation; actual overstates the approximation for `ẞ`.

**Fix:** reword to "`İ` (and a few context-dependent SpecialCasing entries) expand; `ẞ` simply folds to `ß`".

### F-AR-008 - S4 - confidence: medium

**Where:** `windows/crates/kern-shell/src/gdi.rs:339-371` (hits painted before the selection).

**Evidence:** `find_step` selects the active match (`app.rs:1120-1133`), and the selection is painted with an opaque brush *after* the hits. So the "stronger active color" is hidden exactly when a match is active; only the `n/m` label distinguishes it. The plan-level `HitSpan.active` flag is correct and tested.

**Repro:** open find, query with >= 2 matches, press Enter - the active hit rectangle is covered by the selection rectangle.

**Expected / actual:** expected a visually distinct active match; actual is the selection color.

**Fix:** paint the active hit after the selection, or make the selection translucent, or use a distinct decoration (outline) for the active hit.

### F-AR-009 - S4 - confidence: high

**Where:** `windows/crates/kern-view/tests/find.rs:123-173` (seeded randomized test).

**Evidence:** the reference matcher shares the same `fold` definition with the implementation (`fn fold` at 124-126), so a regression in fold semantics would pass. It does independently validate the byte-offset mapping and the left-to-right scan (I ran an extended 20 000-round fuzz with a fold-changing-length alphabet - `İ`, `ẞ`, `Σ/σ/ς`, Kelvin `K`, `Å`, titlecase `Ǆǅǆ`, Greek prosgegrammeni, Deseret astral pairs, combining marks - and it agreed, but it shares the same fold too).

**Repro:** change `fold` in the implementation and the test together - the randomized test still passes.

**Expected / actual:** expected the oracle to be independent of the code under test; actual shares the one piece that defines matching semantics.

**Fix:** add an independent oracle (e.g., compare against `to_lowercase()` string equality to document divergences) or property tests over `fold` (one char in, one char out; idempotent; equals the first scalar of `to_lowercase`), plus a few more pinned multi-scalar examples.

## What held up

I tried hard to break matching, navigation, the find-bar state machine and hit painting; everything below held:

- **Matching, against a naive char-wise reference:** 20 000 random documents x 3 queries (60 000 comparisons) with an alphabet of case-folding traps (`İ`, `ß/ẞ`, `Σ/σ/ς`, Kelvin `K`, Angstrom `Å`, titlecase `Ǆǅǆ`, Greek with prosgegrammeni, Deseret astral capital/lowercase, combining marks, NUL, CR/LF/tab, emoji, CJK) and cap in {0, 1, usize::MAX, random}. Every range was on char boundaries, sorted, non-overlapping and <= cap; case-sensitive ranges were exactly the needle; case-insensitive ranges folded to the needle.
- **Matching edge cases:** empty query, empty haystack, query == document, query longer than document, `"aa"` in `"aaa"`/`"aaaa"`, regex metacharacters literal, NUL in query and haystack, a 64 KiB query, newline-only and newline-spanning queries, CRLF not normalized at this layer.
- **Navigation:** next/prev wrap with 0, 1 and many matches; active index/range stay consistent; `refresh` keeps the active match exactly when the range survives and drops it otherwise; no-match navigation is a no-op.
- **Find-bar state machine:** 60 seeds x 500 random events (FindOpen/Close/QueryChanged/Next/Prev, keys incl. Enter/Shift+Enter/Backspace/Escape/Ctrl+F/AltGr, text, mouse in editor and strip, resize incl. NaN/negative/zero/tiny/400px, wheel, focus, copy/cut/paste/clipboard) against a model of open/focus/query/viewport accounting. No divergence: query text and focus matched the model, the viewport was always `max(0, client-height - 28)` while open and the full client height when closed, `SetFindStrip` was emitted exactly on transitions, the stored match list was never stale against `find_matches`, and the strip metadata always mirrored the bar.
- **Hit spans:** 3 000 random documents/widths/heights/scrolled viewports/queries against an independent char-counting oracle - exact spans, including soft wraps, hard line breaks, partial first/last lines, matches straddling the viewport top, and the empty-document synthetic caret line. 1 500 Markdown rounds (widgets, hidden markers, tables, quotes, code fences, NUL, astral chars) produced no panic and no out-of-line-width spans; hidden-only lines produce the documented one-space sliver.
- **Viewport strip:** shrink/restore incl. resize while open, window smaller than the strip, short documents (strip at the requested viewport height, not content height), click routing between editor and strip, Ctrl+F refocus, open-twice no double shrink, reopen cycles, opening another document restores the full height and drops the strip.
- **Escape restore:** exact restore of caret, forward and reversed multi-line selections; restore still happens after navigating matches.
- **Gates reproduced here:** `cargo test -p kern-view -p kern-shell` green; `cargo fmt --all -- --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo check --workspace --target x86_64-pc-windows-gnu` and `cargo build --release` succeed.

**Residual risk (not a finding):** the Win32 host changes (`gdi.rs` strip drawing, `VK_F` translation, `WM_KEYDOWN`/`WM_CHAR` routing, `SetFindStrip`) are only type-checked on this Linux host and were reviewed by reading. The routing logic looks sound (plain letters only arrive via `WM_CHAR`; Enter/Backspace/Escape/Tab are consumed on `WM_KEYDOWN` while the bar is open, so no double text; AltGr is passed through as Ctrl+Alt), but real-window behavior remains unvalidated until Windows bring-up.

## Verdict

**pass-with-findings.** Matching, navigation, the state machine and the hit-span geometry survived every adversarial probe I ran, including model-based and oracle-based fuzzing; no S1/S2 defect was found. The one S3 is the case-insensitive matcher's ~24-bytes-per-char origin table (measured 256 MB peak on a 10 MiB document, recomputed per keystroke), and the S4s are design/doc/test-quality nits: stale-selection restore after edits, Ctrl+Backspace deleting one char, the conditionally green workspace test gate, query-change navigation restarting at 0, the silent match cap, the `ẞ` doc inaccuracy, the active hit painted under the selection, and the randomized oracle sharing `fold` with the implementation.
