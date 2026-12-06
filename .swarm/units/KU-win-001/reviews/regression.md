# KU-win-001 regression review

- Unit: KU-win-001 (Windows Rust workspace: rope buffer, line index, Markdown baseline, bench)
- Reviewer role: independent regression reviewer
- Repo: `~/Projects/kern` @ `1da1b9d` (OKF bootstrap; nothing committed by the unit)
- Date: 2026-12-07
- Verdict: **pass-with-findings** (no blocking findings; no regression; evidence is comparable once the harness differences below are accounted for)

## Scope check

`git status --porcelain` shows only:

```
?? .swarm/
?? windows/
```

`git diff --stat` is empty. No tracked macOS source, test, fixture, wiki, or config file was modified or deleted. The newest files outside `windows/` are `.swarm/**` (07:32–07:53, the unit's own artifacts) and the OKF bootstrap files from 07:25–07:28, all predating the unit start (07:32). No existing test or fixture was weakened: no tracked test file changed at all.

`windows/.gitignore` contains only `/target`, so `windows/target/` is ignored while `Cargo.lock` is not. `cargo tree` shows exactly `ropey` + `pulldown-cmark` as direct deps and their transitive closure (`str_indices`, `smallvec`, `bitflags`, `getopts`, `unicode-width`, `memchr`, `pulldown-cmark-escape`, `unicase`) - no unexpected crates.

## Eval reproducibility

| Command | Run 1 | Run 2 | Builder report | Stable? |
|---|---|---|---|---|
| `cd windows && cargo test` | 18 unit + 3 integration + 0 doc, 0 failed | 18 + 3 + 0, 0 failed | 18 + 3 | yes |
| `cargo run --release -p kern-bench` - rope_build_ms | 3.080 | 3.172 | 3.135 | yes (±3%) |
| - parse_events | 430114 | 430114 | 430114 | yes |
| - parse_ms | 31.935 | 31.325 | 31.433 | yes |
| - edit_rope_ms | 0.630 | 0.658 | 0.624 | yes (~5% jitter) |
| - edit_flat_string_ms | 2463.625 | 2459.491 | 2460.117 | yes |
| - edit_equivalence | ok | ok | ok | yes |

The bench and test results are reproducible within normal run-to-run noise. `cargo build --release` succeeds (implicit in `cargo run`).

## Baseline comparison

The "wiki baseline" column is `wiki/windows-rewrite.md`'s recorded table, with the original harness `/tmp/opencode/kbench` re-run on this machine today (it still exists and reproduces the recorded numbers).

| Metric | Wiki baseline (recorded / re-run today) | KU-win-001 bench (2 runs) | Directly comparable? | Assessment |
|---|---|---|---|---|
| pulldown-cmark all events | 13.4 ms / **13.57 ms** (`Parser::new`, i.e. `Options::empty()`, 366,016 events) | **31.9 / 31.3 ms** (`Options::all()`, 430,114 events) | No - option set differs | **Explained.** Scratch repro with pulldown-cmark 0.13.6 on the same fixture: `Options::empty()` count = 13.75 ms; `Options::all()` count = 34.49 ms; 4 GFM flags (tables/footnotes/strikethrough/tasklists) count = 29.70 ms. Enabling extensions roughly doubles parse time and yields 17.5% more events. Not a red flag, no machine-load anomaly. |
| Rope, 2000 random edits | 2.4 ms / **2.45 ms** (includes `Rope::from_str`, 2000 insert+delete pairs = 4000 ops, 22-char insert) | **0.630 / 0.658 ms** (pre-built rope, 2000 mixed ops, 1–8 char inserts) | No - workload differs | Different op count and setup; both show rope edits in the sub-ms/low-ms range. No regression signal. |
| Flat `Vec<char>`, same edits | 310 ms / **302.8 ms** | flat `String`: **2463.6 / 2459.5 ms** | No - representation and edit list differ | **Explained, see F-RR-002.** Replaying the bench's exact seeded edit list: `Vec<char>` = 181 ms vs `String` = 2168 ms; the `char_indices()` char→byte scan alone = 1933 ms (~89% of the flat-String time). The UTF-8 resolution overhead is real and dominant. |
| Gap buffer, same edits | 484 ms / **482.0 ms** | not measured | n/a | Unchanged baseline; not re-measured by this unit. |
| comrak GFM AST | 33.8 ms / **34.76 ms** | not measured | n/a | Unchanged baseline; not re-measured by this unit. |
| Rope build from 3.8 MB | - / **1.12 ms** (best of 10, warm) | **3.08 / 3.17 ms** (best of 3, first thing in process) | Methodology only | Best-of-N and allocator warmth explain the gap; the bench number is the conservative one. Not a unit defect. |

## Findings

### F-RR-001 - parse_ms is not comparable to the wiki 13.4 ms figure; the real reason is the option set, not "a different harness"

- Severity: info
- Confidence: high
- Evidence: `windows/crates/kern-core/src/parser.rs:14` uses `Options::all()`; the baseline harness `/tmp/opencode/kbench/src/main.rs:39` uses `Parser::new` (`Options::empty()`). Scratch measurements on the same fixture: empty count 13.75 ms (366,016 events), all count 34.49 ms (430,114 events), 4 GFM flags 29.70 ms.
- Expected vs actual: expected the report to name the option difference when citing the baseline. Actual (`build/report.md` Known limitations) says only that the wiki figure "used a different harness", which understates a ~2.3x difference caused by `Options::all()`.
- Suggested fix: reword to "the 13.4 ms baseline was CommonMark-only (`Options::empty()`, 366K events); `parse_ms` is `Options::all()` (430K events)". No code change needed.

### F-RR-002 - the flat-String edit number is honest but not structurally comparable to the Vec\<char\> baseline

- Severity: low
- Confidence: high
- Evidence: `windows/crates/kern-bench/src/main.rs:99-120` resolves every char offset with a linear `char_indices()` scan before the `String` memmove. Replaying the bench's exact seeded edit list in a scratch harness: `String` 2168 ms, `Vec<char>` 181 ms, scan-only 1933 ms (~89%). The wiki's 310 ms came from a different workload (2000 insert+delete pairs of 22 chars over a char-indexed `Vec<char>`).
- Expected vs actual: expected the headline `edit_speedup_rope_vs_string = 3943.9x` to be read as rope-vs-UTF-8-String only, not as an improvement over the wiki's "~130x" buffer claim. The report does disclose the caveat, but the printed metric has no qualifier.
- Suggested fix: add a same-edit-list `Vec<char>` (or byte-addressed `String`) line to the bench so the structural comparison is visible, and/or label the metric `edit_speedup_rope_vs_charaddressed_string`. Note that even against `Vec<char>` the rope wins ~290x (181 ms / 0.63 ms), so the program's buffer claim is not harmed.

### F-RR-003 - parse_ms measures event counting, not the library's event-producing path

- Severity: info
- Confidence: high
- Evidence: `kern-bench/src/main.rs:141-147` times `count_events` (no allocation). `parse_markdown` collects `Vec<Event>`; scratch measurement with `Options::all()`: count 34.5 ms vs collect 49.7 ms.
- Expected vs actual: expected the parse metric to reflect the cost of the API the pipeline will actually consume. Actual understates it by ~40% if downstream code needs the events.
- Suggested fix: add a `parse_collect_ms` line (or rename the existing one to `parse_count_ms`). Non-blocking.

### F-RR-004 - Cargo.lock is present but uncommitted

- Severity: info
- Confidence: high
- Evidence: `windows/Cargo.lock` exists and is not ignored; the whole `windows/` tree is untracked because the unit commits nothing.
- Expected vs actual: expected it to be committed with the workspace since `kern-bench` is a binary. Actual is fine for this unit's contract (AC-5 only checks `git status`), and the report already flags it.
- Suggested fix: the parent/integration commit must `git add windows/` (including `Cargo.lock`). No action for the unit.

### F-RR-005 - wiki not updated (OKF "ship = update")

- Severity: info
- Confidence: high
- Evidence: `wiki/` is in the brief's DENY scope; `wiki/windows-rewrite.md` still holds only the pre-unit numbers.
- Expected vs actual: expected the durable knowledge base to record this unit's measurements. Actual is a deliberate scope exclusion, correctly called out in the report.
- Suggested fix: the parent session must update `wiki/windows-rewrite.md` (or append a `no-impact` entry to `wiki/log.md`) before the program's integration commit, otherwise the OKF stop/commit hooks will block. No action for the unit.

## Summary

Nothing was broken: no tracked file outside `windows/` changed, no test or fixture was weakened, the workspace builds, all 21 tests pass, and the bench is reproducible. The two large deltas against the wiki baseline - parse 31 ms vs 13.4 ms and flat-buffer 2460 ms vs 310 ms - are both fully explained by harness differences (option set; representation and edit workload) and were independently reproduced; neither hides a regression. The only improvements worth making are documentation/labelling (F-RR-001, F-RR-002, F-RR-003) and integration bookkeeping (F-RR-004, F-RR-005).
