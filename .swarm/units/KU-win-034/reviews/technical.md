# Technical review - KU-win-034 (bring-up readiness packet)

- Date: 2026-12-12
- Reviewer: technical reviewer subagent (read-only; no repo files modified)
- Scope: the unit diff in `windows/crates/kern-shell` (latency log, instrumentation,
  `shell-bench`), its tests, `windows/benchmarks/`, `windows/BRING-UP.md`, and the
  build report.
- Method: read every file listed in the brief; ran the new tests, clippy on the host
  and GNU targets, the GNU-target check, fmt, and a release `shell-bench` run on the
  3.8 MB fixture. Logs are under `.swarm/scratch/KU-win-034/` (`review-*.log`).

Verification results on this host:

| Command | Result |
|---|---|
| `cargo test -p kern-shell --lib latency` | 9 passed |
| `cargo test -p kern-shell --test latency --test shell_bench --test benchmarks_packet` | 1 **failed** (`shell_bench::json_report_carries_fixture_environment_and_rows`), 8 passed |
| same, `shell_bench` alone / repeated | passes alone; the parallel run failed 2 of 5 times (F-TR-001) |
| `cargo test -p kern-shell --no-fail-fast` | all passed (the race did not trigger in that run) |
| `cargo clippy -p kern-shell --all-targets -- -D warnings` | clean |
| `cargo clippy -p kern-shell --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean (only the pre-existing `windres` warning) |
| `cargo check -p kern-shell --target x86_64-pc-windows-gnu` | ok |
| `cargo fmt --all -- --check` | clean |
| `shell-bench --release --runs 1 --warmup 0 --json` (3.8 MB fixture) | JSON shape and fixture SHA-256 match the build report |

Summary: 1 Major, 9 Minor and 3 Trivial findings. The packet is substantively
complete and honest; the one Major finding is a newly introduced flaky test.

---

## Findings

### F-TR-001 - `shell_bench` tests race on one shared fixture file (flaky test)

- Severity: Major
- Confidence: High
- Evidence: `windows/crates/kern-shell/tests/shell_bench.rs:29-31` (fixture named
  only by pid), `:87-125` (four tests run in parallel in one process);
  `windows/crates/kern-shell/tests/common/mod.rs:46-56` (one shared tmp dir);
  observed failure at `tests/shell_bench.rs:106`.
- Expected: the four tests in the binary are independent, so `cargo test` is a
  reliable gate (AC-3).
- Actual: every test calls `fixture()`, which truncates and rewrites the *same*
  path (`std::fs::write`). While one test's `shell-bench` subprocess reads the
  file, another test can truncate it: the subprocess then reports
  `fixture.bytes == 0`. Reproduced here:

  ```text
  thread 'json_report_carries_fixture_environment_and_rows' panicked at crates/kern-shell/tests/shell_bench.rs:106:5:
  assertion `left == right` failed
    left: Number(0)
   right: 792
  ```

  It failed 2 of 5 parallel runs and always passed when the test ran alone.
- Fix: make the fixture path unique per test (the repo already has the pattern:
  `settings.rs:25-38` and `outline.rs:24-34` use an `AtomicU64` suffix), or write
  it once through a `OnceLock`. Do not key scratch files on pid alone when several
  tests in the same process share them.

### F-TR-002 - `event` rows include the cost of writing their nested rows

- Severity: Minor
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/app.rs:1483-1495` (`handle` starts the
  clock, calls `handle_event`, records after), `:2010-2025` (`apply_edit` /
  `apply_layout` record nested rows inside that dispatch);
  `windows/crates/kern-shell/src/latency.rs:180-213` (every row is a
  `write_all` syscall).
- Expected: the `event` row is the UI dispatch cost - the headline number of a UI
  latency probe.
- Actual: an `event` row is `dispatch + all nested row writes`. For a key that
  produces an `edit` row, the event row includes that row's write; for `open` it
  includes the `open` row write. Nested rows themselves exclude their own write,
  so the difference cannot be cleanly subtracted. The distortion is small
  (one small write per nested row, no `BufWriter`) but systematic, and it grows
  with the number of nested phases.
- Fix: buffer rows produced during one dispatch and flush them after the `event`
  row is computed (e.g. `record_deferred` + `flush` at the end of `handle`), so the
  event duration is measured before any of its rows hit the file.

### F-TR-003 - `Phase::Open` does not cover read/decode, contrary to its documentation

- Severity: Minor
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/latency.rs:69` ("Opening a document
  (read, decode, install, first layout)") vs
  `windows/crates/kern-shell/src/app.rs:965-971` (`open_path` reads and decodes
  *before* calling `open_decoded`) and `:1001-1044` (the timer starts inside
  `open_decoded`).
- Expected: the `open` row covers the whole open, as documented.
- Actual: it covers install, layout and metadata only; `std::fs::read` and
  `decode_file` are outside. On the 3.8 MB fixture those are a material share of
  open time. (The enclosing `event` row still covers them when the open comes
  through `handle`.)
- Fix: start the timer in `open_path`/`open_text` and pass it to `open_decoded`
  (or record a second row for read/decode), or correct the `Phase::Open` doc.

### F-TR-004 - `monotonic_us` restarts per log instance and is end-of-section, undocumented

- Severity: Minor
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/latency.rs:119-121` (`start:
  Instant`), `:141-164` (an existing file is appended to), `:180-181`
  (timestamp = `start.elapsed()` at record time);
  `windows/crates/kern-shell/src/latency.rs:312-327` (reopen appends without a
  header); `windows/BRING-UP.md:269-274` ("Timestamps are microseconds since the
  log was created").
- Expected: a column named `monotonic_us` is monotonic in file order, and its
  meaning is stated.
- Actual: monotonicity holds only within one `LatencyLog` instance. Reusing
  `C:\kern-latency.csv` across launches (or `set_latency_log` reattaching to the
  same path) appends rows that restart at 0, with no session marker to tell the
  sessions apart. The timestamp is also the section *end*, which is only
  documented in the build report, not in the module docs.
- Fix: on open of a non-empty file, either write a `# session` marker line and
  document the restart, or seed `start` from the last timestamp; document that
  `monotonic_us` is the end of the section (`start = monotonic_us - dur_us`).

### F-TR-005 - Setting `KERN_LATENCY_LOG` to an unopenable path silently produces no log

- Severity: Minor
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/latency.rs:131-134`
  (`Self::open(path).ok()`), `windows/crates/kern-shell/src/win32.rs:755-759`,
  `windows/BRING-UP.md:264-274`.
- Expected: a bring-up user who sets the variable gets a log, or learns why not.
- Actual: any open error (missing directory, permissions, path is a directory) is
  discarded; the app runs with no log and no feedback. The GUI has no console, so
  the user can believe the probe is capturing when nothing is written. There is
  also no test that goes from the env var to a file (`from_env` is untested;
  `latency.rs:409-416` only covers the pure path resolution).
- Fix: surface the failure (a `ShowWarning`/status message effect at startup, or a
  stderr line when one exists) and add one integration test for `from_env`.

### F-TR-006 - A rotation failure silently stops the log, and can lose the last generation

- Severity: Minor
- Confidence: Medium
- Evidence: `windows/crates/kern-shell/src/latency.rs:194-213` (each record
  retries rotation after a failure), `:219-237` (backup removed before rename;
  rename before reopen).
- Expected: the documented failure policy is "a row is dropped", not "logging is
  dead for the rest of the session".
- Actual: if `remove_file(backup)` or `rename` fails (backup open in another
  program, permissions, full disk), every later row retries and fails, with no
  indication. If the rename succeeded but opening the fresh file failed, the next
  attempt deletes the backup - the only remaining log data. The cap also only
  bounds what this process writes; an inherited oversized file becomes an
  oversized `.1` on first rotation.
- Fix: after a rotation failure, mark the log dead (or retry with backoff) instead
  of silently retrying forever; never remove a backup that is the only
  generation; add a test with a read-only backup path.

### F-TR-007 - A cap smaller than the header still writes the header

- Severity: Trivial
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/latency.rs:146-164`,
  `:392-399`.
- Expected: the file respects the cap.
- Actual: `open_with_cap(path, 10)` writes the ~49-byte header (the test only
  checks that the row is dropped). This is a test-only constructor, but the
  "bounded" guarantee is not true for it.
- Fix: clamp the cap to at least `header_len() + 1` (or reject smaller caps) and
  document that the cap bounds rows, not the header.

### F-TR-008 - The normal IME commit is not an `edit` row, though the report lists `composition`

- Severity: Minor
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/app.rs:2093-2101`
  (`commit_composition_with` is called directly; only the no-composition fallback
  uses `apply_edit`), `.swarm/units/KU-win-034/build/report.md:59` (edit event
  names include `composition`).
- Expected: the IME commit path - a primary editing path on the bring-up matrix -
  is timed like text/paste.
- Actual: it is only covered by the enclosing `event` row.
- Fix: wrap `commit_composition_with` in `apply_edit`-style timing (or remove
  `composition` from the documented edit vocabulary).

### F-TR-009 - `shell-bench` duplicates `kern-bench`'s statistics and environment helpers

- Severity: Minor
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/bin/shell-bench.rs:284-322` versus
  `windows/crates/kern-bench/src/metrics.rs:15-97`; `shell-bench.rs:327-392`
  versus `windows/crates/kern-bench/src/env.rs:16-120`.
- Expected: one R type-7 estimator and one environment record, as the plan says
  ("reuse the existing perf helpers where possible") and as the report claims
  ("the same estimator as `kern-bench`").
- Actual: two copies. They agree today; a fix to one will not reach the other.
  (`kern-bench` is bin-only, so reuse needs a small shared lib or moving the
  helpers - a real trade-off, but the copy should be acknowledged.)
- Fix: extract the helpers into a shared crate/module, or add a cross-check test
  and a comment naming the source of the copy.

### F-TR-010 - `shell-bench` has no variance gate, but the packet implies one; runs < 50 are not flagged

- Severity: Minor
- Confidence: High
- Evidence: `windows/benchmarks/README.md:81-82` ("The harness's variance gate is
  a floor..."), `windows/crates/kern-shell/src/bin/shell-bench.rs:53-55`
  (default 10 runs) and `:517-575` (no gate, no claim-safety warning);
  `windows/crates/kern-bench/src/report.rs:199-215` (kern-bench does gate).
- Expected: the README describes the tools as they are.
- Actual: `shell-bench` reports `cv_pct` but never gates or warns; its default
  run count is below the packet's own `N >= 50` claim floor. A user can produce a
  claim-looking report with 10 noisy runs and no hint.
- Fix: print a "diagnostic only" line when `runs < 50` or CV exceeds a threshold,
  and reword rule 3 to say which harness has a gate.

### F-TR-011 - `BRING-UP.md` repeats a stale flake claim and misses the new flake

- Severity: Minor
- Confidence: High
- Evidence: `windows/BRING-UP.md:63-67`; `.github/workflows/windows.yml:43-47`
  (only `kern-bench` is excluded from Windows CI);
  `windows/crates/kern-shell/tests/quick_open.rs:152-156` and
  `wiki/log.md` (KU-win-032: "pid-dependent test fixed after review").
- Expected: an accurate known-flake list for the first bring-up session.
- Actual: "Two known flakes... both excluded from Windows CI" - the quick-open
  test is not excluded, and its pid dependency was fixed in KU-win-032. Meanwhile
  the genuinely flaky new `shell_bench` test (F-TR-001) is not listed anywhere.
- Fix: correct the sentence (only `kern-bench` is excluded; drop or re-verify the
  quick-open claim) and fix F-TR-001 before mentioning it as a known flake.

### F-TR-012 - Packet policy is not backed by the ignore rules it relies on

- Severity: Trivial
- Confidence: High
- Evidence: `windows/benchmarks/.gitignore:1-2` (only `reports/`),
  `windows/benchmarks/CLAIMS-TEMPLATE.md:5-6` ("Copy this file to `claims.md`...
  local, not committed"), `windows/benchmarks/README.md:93-98` ("No baseline is
  committed").
- Expected: "local, not committed" files are ignored.
- Actual: `claims.md` and any saved baseline JSON are untracked but not ignored,
  so they show up in `git status` and can be committed by accident. The `N >= 50`
  floor is stated in the README but not in the template that a claim author edits.
- Fix: add `claims.md` and the baseline pattern(s) to `windows/benchmarks/.gitignore`;
  repeat the claim floor in `CLAIMS-TEMPLATE.md`.

### F-TR-013 - CLI resolution and bounds differ from `kern-bench`

- Severity: Trivial
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/bin/shell-bench.rs:126-129`
  (`--fixture` used as given), `:398-420` (`KERN_BENCH_FIXTURE` resolved against
  the repo root), `:130-144` (no upper bound), versus
  `windows/crates/kern-bench/src/cli.rs:13-15` (`MAX_RUNS`).
- Expected: the same path resolves the same way whichever flag supplies it, and a
  typo cannot start an hours-long run.
- Actual: `--fixture test-fixtures/x.md` is CWD-relative while
  `KERN_BENCH_FIXTURE=test-fixtures/x.md` is repo-relative; `--runs`/`--warmup`
  accept any `usize`.
- Fix: use one resolution rule for both, and add the same `MAX_RUNS` guard.

---

## Coverage notes (not defects)

Every event gets an `event` row, so UI latency is never invisible; phase detail is
a curated subset. Wheel/scrollbar/mouse, settings-sheet keys and composition
`Start`/`Update` are event-only, and the host's GDI paint/present is not
instrumented (stated honestly in the report and BRING-UP). That is an acceptable
v1 scope; the `Phase` docs could say "explicitly broken-out regions" so nobody
reads the list as exhaustive.

## Strengths

- **Opt-in with a genuinely cheap disabled path.** `latency_start` reads no clock
  when detached (`app.rs:1374-1385`), `handle` has one early branch
  (`app.rs:1487-1489`), and the differential test proves behavior is identical
  with the log on (`tests/latency.rs:51-138`). This is the right way to add an
  instrument to a UI state machine.
- **Privacy by construction.** `&'static str` plus a closed `Phase` enum, an
  exhaustive `Event::name` match that forces a name for every new variant
  (`app.rs:280-332`), and CSV separator sanitization (`latency.rs:186-192`).
- **Bounded, failure-tolerant log.** 8 MiB cap, one backup generation, append +
  per-row write, errors swallowed (`latency.rs:180-237`); the app never panics or
  fails because of the log.
- **Good rotation/low-level unit tests** (`latency.rs:269-417`): format, four
  fields, monotonic timestamps, CSV injection, rotation bounds, tiny cap, dir
  path, env resolution.
- **`shell-bench` is correctly scoped.** Headless `App<MockMetrics>`, no window,
  no GDI; the four rows are the right bring-up questions and each measures what
  it says (open outside the timing for mix/find/sweep). Fixture SHA-256 and
  environment are recorded, matching `kern-bench`'s field names and R type-7
  estimator, and the JSON is validated end-to-end by a subprocess test.
- **The benchmark packet is honest and specific.** Headless-vs-host split, no
  committed baseline, bounded wording with allowed/forbidden examples, status
  vocabulary and an EXAMPLE row that the test forces to stay `unverified`. The
  packet test mechanically checks sections, rows, commands, the claim floor and
  placeholder absence.
- **`BRING-UP.md` is a real bring-up document**: current feature list,
  prerequisites, build/test/lint, launch, a checkable matrix covering every area
  in the brief, known limitations explicitly marked "NOT regressions", probe
  capture and issue-filing. GDI-only behavior is consistently marked as
  type-checked-only.
- **`sha2` is justified.** It is already in `windows/Cargo.lock:257-260` through
  `kern-bench`; the shell edge adds no new package, and hashing the fixture is the
  same identity scheme the core harness uses (`kern-bench/src/env.rs:52-60`).
  Only the bin uses it, so the cost is compile time for lib consumers.
- **Thread safety is consistent with the existing design.** `LatencyLog` is
  `Send` but not `Sync` (`RefCell<File>`, `Cell<u64>`); `App` was already `!Sync`
  because of `latin1_fits: Cell<Option<bool>>` (`app.rs:925`), so no auto-trait
  regression. `record(&self)` uses interior mutability; the current call graph
  never re-enters `record` while the borrow is held, so the potential
  `borrow_mut` panic is theoretical - worth one doc sentence, not a finding.

## Verdict

**Conditional pass.** The delivery matches the brief: the latency API is small,
private by construction and bounded; the instrumentation is placed at the right
seams (with the caveats above); `shell-bench` is a sound headless harness whose
numbers are correctly labeled as non-claims; the packet and BRING-UP are honest,
specific and mechanically checked. `sha2` is justified, the GNU-target check,
clippy and fmt are clean, and the differential test is the right test for the
instrument.

Before acceptance:

1. Fix F-TR-001 (the `shell_bench` fixture race) - it is a new flaky gate.
2. Correct the `BRING-UP.md` flake sentence (F-TR-011).
3. Correct the `Phase::Open` documentation or the measured region (F-TR-003) and
   the timestamp semantics (F-TR-004); the event-row inflation (F-TR-002) is the
   most valuable non-blocking fix.
