# Adversarial review - KU-win-034 (bring-up readiness packet)

- **Unit:** KU-win-034 - latency log, shell bench, claims template, BRING-UP rewrite
- **Role:** adversarial reviewer (subagent), read-only
- **Date:** 2026-12-12
- **Scope read:** `windows/crates/kern-shell/src/{latency,app,win32,lib}.rs`,
  `src/bin/shell-bench.rs`, `tests/{latency,shell_bench,benchmarks_packet,quick_open,common}`,
  `windows/benchmarks/{README.md,CLAIMS-TEMPLATE.md,.gitignore}`, `windows/BRING-UP.md`,
  `windows/scripts/{smoke-windows,package-windows}.ps1`, `.github/workflows/windows.yml`,
  `kern-bench/src/{env,metrics,cli}.rs`, `windows/Cargo.{toml,lock}` diff, and
  `.swarm/units/KU-win-034/{brief,plan,build/report}.md`.
- **Method:** full read of the packet and of every latency call site; the builder's own logs under
  `windows/.swarm/scratch/KU-win-034/` were used as evidence (test totals re-counted: 72 binaries,
  1070 passed, 0 failed, 4 ignored; the sample bench numbers in the report match `shell-bench.json`).
  No repository source was modified and no build was run.
- **Severity scale used here:** S1 = blocks the packet (wrong gate / failed acceptance criterion);
  S2 = likely to produce a dishonest claim or a lost first session; S3 = can mislead analysis or
  silently produce wrong data; S4 = minor documentation/test/edge-case gap.

## Findings

### F-AR-001 - One appended log, many timestamp epochs: the file is not monotonic across launches

- **Severity:** S3 - **Confidence:** high
- **Evidence:** `latency.rs:146-160` opens in append mode and sets `start: Instant::now()` on every
  `open`; `latency.rs:181` derives `monotonic_us` from `start.elapsed()`. The host attaches a fresh
  log every launch (`win32.rs:755-759`), so every launch appends rows restarting at ~0 to the same
  CSV. The builder's own report claims the opposite: "timestamps stay non-decreasing in file order"
  (`build/report.md:66`). The unit test `reopen_appends_without_a_second_header` (latency.rs:311-327)
  demonstrates the append-across-opens behavior but never checks the timestamps.
- **Repro:** `let a = LatencyLog::open(p); a.record(...); drop(a); let b =
  LatencyLog::open(p); b.record(...)` - the second row's timestamp is smaller than the first. On a
  host: run `kern-shell` twice with the same `KERN_LATENCY_LOG`, then
  `awk -F, '!/^#/ && $1 != "monotonic_us" {print $1}' log.csv` and observe the reset.
- **Expected vs actual:** Expected (per the report) timestamps never go back in file order. Actual:
  each process restarts the epoch, and the two rotated generations have independent epochs too, so
  rows cannot be merged or sorted by timestamp.
- **Fix:** Document `monotonic_us` as per-process (and per-generation), or write a session
  separator row on every open, or offset the new epoch by the last timestamp already in the file
  (with a documented saturation rule). Do not claim file-wide monotonicity.

### F-AR-002 - Two app instances on one log race rotation and silently lose rows

- **Severity:** S3 - **Confidence:** high
- **Evidence:** Nothing serializes writers. `bytes` is seeded from the file length at open
  (`latency.rs:149-150`) and never re-read, and `rotate` does `remove_file(.1)` + `rename(live, .1)`
  + recreate (`latency.rs:219-237`) while holding only its own handle. Rust opens files with
  `FILE_SHARE_DELETE` by default on Windows, so another process can rename/delete a file this one
  still has open - one instance then keeps appending into `<path>.1` (or a delete-pending file)
  while the other writes to the new live file. Two instances opening a fresh file can also both
  write the header (each saw an empty file).
- **Repro:** Two processes (or two `LatencyLog` values in one process) on the same path with a
  small cap; alternate `record`s until one rotates; check that rows from the other handle land in
  `<path>.1` and that `<path>.1` is replaced under it.
- **Expected vs actual:** Expected one bounded, ordered log. Actual: interleaved epochs, a
  duplicated header, and lost/overwritten generations - silently, because every error is swallowed.
- **Fix:** Take an exclusive lock (or open with a restricted share mode on Windows) and let the
  second instance run without a log; or include the pid in the default path; at minimum detect
  rotation (compare `metadata().len()` with `bytes`) before writing and document single-writer
  ownership in `latency.rs` and BRING-UP.

### F-AR-003 - The `open` phase excludes the file read and decode it is documented to include

- **Severity:** S3 - **Confidence:** high
- **Evidence:** `Phase::Open` is documented as "Opening a document (read, decode, install, first
  layout)" (`latency.rs:69-70`), but `open_path` reads and decodes the file first
  (`app.rs:965-971`) and only then calls `open_decoded`, where the timer starts and stops
  (`app.rs:1001-1004`, `app.rs:1044`). The build report's table is accurate ("document install:
  `open_decoded`", report.md:58) - the public doc is not.
- **Repro:** Open the 3.8 MB fixture in a latency-enabled session and compare the
  `event=open,phase=open` row with the enclosing `event=open,phase=event` row; the gap is read +
  decode, the dominant cost for a large file.
- **Expected vs actual:** Expected the `open` row to cover read+decode+install+layout. Actual: it
  covers only install+layout (and `remember_recent`/original-bytes re-encode).
- **Fix:** Start the timer in `open_path` before `std::fs::read` (and optionally split a
  `read`/`decode` sub-phase), or correct the `Phase::Open` doc and the BRING-UP wording to "install".

### F-AR-004 - Nested rows double-count: `event` encloses everything, and two phases share event names

- **Severity:** S3 - **Confidence:** high
- **Evidence:** `handle` times the whole dispatch (`app.rs:1483-1495`) around calls that record
  their own rows: `apply_edit`/`apply_layout` (`app.rs:2010-2025`), find wrappers
  (`app.rs:2549-2553`, `2661-2665`, `2741-2745`, `2779-2783`, `2814-2818`), save
  (`app.rs:2931-2935`) and paint (`app.rs:3603-3608`). `FindReplaceOne` therefore writes
  `find_replace_one/event`, `replace_one/find` and `replace_one/edit` for one user action - the same
  event name in two phases (`app.rs:2718-2724`). Nothing in the format, the README or BRING-UP says
  `event` rows are inclusive, and `find_refresh` is recorded on every document change even with the
  find bar closed (`app.rs:2814-2818` called from `note_outcome`), adding near-zero "find" rows.
  Parent durations also include the child rows' own file I/O.
- **Repro:** Inspect any differential-test log: for one `key` event, `dur(event)` >= `dur(edit)`;
  summing all rows for the script overcounts by roughly the event totals.
- **Expected vs actual:** Expected a consumer can sum rows per phase. Actual: summing double-counts,
  and the same event name appears under `find` and `edit`.
- **Fix:** Document that `event` rows are inclusive (or record exclusive durations by subtracting
  child time), give the replace rows distinct names per phase, and skip `find_refresh` when there
  is no find bar.

### F-AR-005 - `shell-bench` has no variance gate, but the packet says "the harness's variance gate"

- **Severity:** S3 - **Confidence:** high
- **Evidence:** `shell-bench` computes `cv_pct` but never thresholds it (`shell-bench.rs:298-322`,
  `run` at 517-575 has no gate). The README's claim rule 3 says "The harness's variance gate is a
  floor, not a sufficiency proof" (`README.md:81-82`), which reads as if shell rows were gated like
  `kern-bench` (which has a real CV/n gate in `kern-bench/src/gate.rs`). With `--runs 1`,
  `stats` returns `sd = 0` and `cv_pct = 0.0` (`shell-bench.rs:306-320`) - the table then shows a
  perfectly stable-looking row from a single sample.
- **Repro:** `shell-bench --runs 1 --json` on the default fixture: every row has `n: 1`,
  `sd: 0`, `cv_pct: 0` and the tool exits 0.
- **Expected vs actual:** Expected the tool or the packet to mark a run unusable for claims.
  Actual: a noisy run prints the same clean report shape as a quiet one.
- **Fix:** Either add the same variance gate (or at least `n >= 3` and a CV warning field) to
  `shell-bench`, or state explicitly in the README that shell rows have no gate and `cv_pct` at
  `n < 3` is meaningless. Consider refusing `--runs < 50` when `--json` is used for claims.

### F-AR-006 - The claims template alone permits a `verified` claim from one headless run

- **Severity:** S3 - **Confidence:** medium
- **Evidence:** `CLAIMS-TEMPLATE.md` is the file users copy and fill; it says only "Only a run on a
  Windows host can set `verified`" (lines 10-12) and "Host claims need host runs" (line 21), without
  defining "host" or repeating the `N >= 50` floor that lives only in the README. Its single example
  row (`CLAIMS-TEMPLATE.md:46`) uses `shell-bench --json` - a headless harness - as evidence for a
  Windows-app performance claim, which contradicts README rule 6. A `shell-bench` run on a Windows
  machine is still headless (`measurement_mode: headless-mock-metrics`), yet nothing in the template
  distinguishes it from a GDI host run.
- **Repro:** Copy the template, run `shell-bench` once on Windows, fill the example row's claim with
  the p50 and mark it `verified`. Every rule written in the template is satisfied.
- **Expected vs actual:** Expected the template to make this impossible or visibly wrong. Actual:
  the only concrete example teaches it.
- **Fix:** Define "host run" in the template, require `n` and the quoted statistic in the claim, put
  the `N >= 50` floor in the template's Rules, and make the example a latency-log host row (or a
  behavioral screenshot claim) instead of a headless benchmark.

### F-AR-007 - BRING-UP says both known flakes are excluded from Windows CI; only one is

- **Severity:** S4 - **Confidence:** high
- **Evidence:** `BRING-UP.md:63-66`: "Two known flakes under load, both excluded from Windows CI
  ... `kern-bench cli_contract` ... and the pid-dependent quick-open test." The Windows workflow
  runs `cargo test --workspace --exclude kern-bench --locked` (`.github/workflows/windows.yml:47`);
  the pid-dependent test is `tests/quick_open.rs` in `kern-shell` (`quick_open.rs:142-166`), so it
  runs in that CI, not excluded.
- **Repro:** Read the workflow line and the quick-open test path.
- **Expected vs actual:** Expected both flakes to be excluded as stated. Actual: a Windows CI
  failure of the quick-open test would contradict the doc.
- **Fix:** Say only the `kern-bench` flake is excluded from CI, and treat the quick-open one as
  rerun-on-failure locally (or mark it `#[ignore]`/fix the pid dependence).

### F-AR-008 - PowerShell 5.1 `>` writes UTF-16, so the documented JSON capture is not usable JSON

- **Severity:** S4 - **Confidence:** high
- **Evidence:** `BRING-UP.md:255-258` shows
  `cargo run -p kern-shell --bin shell-bench --release -- --json > shell-bench.json`, in a document
  that requires "PowerShell 5.1+" (`BRING-UP.md:40`). In Windows PowerShell 5.1 `>` is `Out-File`
  with the default Unicode (UTF-16LE) encoding; JSON tools, `jq`, and the claims evidence step will
  see a BOM/NUL-laden file.
- **Repro:** In PowerShell 5.1, run the documented command and inspect the first bytes of the file
  (`Format-Hex`): `FF FE` BOM, UTF-16 code units.
- **Expected vs actual:** Expected a machine-readable JSON report as the packet requires. Actual: a
  UTF-16 file on the exact host the packet targets.
- **Fix:** Use `| Out-File -Encoding utf8 shell-bench.json` (or `cmd /c ... > file`, or run it from
  Git Bash), and do the same for `kern-bench.json`.

### F-AR-009 - Script paths contradict the stated working directory

- **Severity:** S4 - **Confidence:** high
- **Evidence:** `BRING-UP.md:46` says "From `windows/`:", then `BRING-UP.md:72` invokes
  `windows\scripts\smoke-windows.ps1` - from `windows/` that resolves to
  `windows/windows/scripts/...`. The same path is used at `BRING-UP.md:241` for
  `package-windows.ps1` after the launch section has the reader `cd windows` (line 82). The scripts
  themselves document invocation from the repo root (`smoke-windows.ps1:22-24`,
  `package-windows.ps1:27-31`).
- **Repro:** `cd windows` then run the documented `powershell ... -File windows\scripts\smoke-windows.ps1`.
- **Expected vs actual:** Expected the command to work from the stated cwd. Actual: file-not-found.
- **Fix:** Use `scripts\smoke-windows.ps1` under `windows/`, or move the "From `windows/`" heading so
  it only covers the cargo block and say "from the repo root" for the scripts.

### F-AR-010 - An unusable `KERN_LATENCY_LOG` is silently ignored; the bring-up session may collect nothing

- **Severity:** S4 - **Confidence:** high
- **Evidence:** `from_env` returns `None` for any open error (`latency.rs:131-134` `.ok()`) - by
  design, so the app never fails. But `BRING-UP.md:264-274` tells the session to set the variable and
  never says to verify the file appeared. A typo, a missing directory, a read-only folder or a
  directory path all produce a running app with no log and no message.
- **Repro:** `KERN_LATENCY_LOG=C:\nonexistent\dir\log.csv kern-shell ...` - the app runs, no file is
  created, no warning.
- **Expected vs actual:** Expected the doc to make the silent failure visible. Actual: a session can
  finish with zero probe data believing it was logged.
- **Fix:** Add "check the CSV exists and grows; an unopenable path is ignored" to BRING-UP section
  14. Optionally show a one-time status-line message when `KERN_LATENCY_LOG` was set but the log
  could not be opened.

### F-AR-011 - Tests are shape-only: a broken timer or an empty packet passes

- **Severity:** S3 - **Confidence:** high
- **Evidence:**
  - `tests/latency.rs:107-137` only parses `duration` as `u64`; a `record` that always writes
    duration 0 passes every assertion (timestamps of all zeros are monotonic). It checks only the
    document path for privacy, never the find query/replacement text.
  - `tests/shell_bench.rs:69-85` asserts `n`, finiteness and `p50 <= p95 <= p99 <= max`; a row
    function that always returns `0.0` satisfies all of it. Nothing asserts a row is non-zero,
    that warmup happened, or that `KERN_BENCH_FIXTURE` is honored.
  - `tests/benchmarks_packet.rs:26-43` matches substrings anywhere: all required headings with
    empty bodies, or the string `N >= 50` in a sentence that also says it is not required, would
    pass. The unfinished-marker list misses common placeholders (`...`, `<...>`, "lorem").
  - The rotation test (`latency.rs:368-390`) never checks that `<path>.1` is the *latest* generation
    rather than the first one.
- **Repro:** Change `record` to write `Duration::ZERO` (or make `open_to_first_layout` return
  `Ok(0.0)`) and run the suites - they stay green.
- **Expected vs actual:** Expected the only guard on a platform that cannot be run here to catch a
  dead instrument. Actual: it catches format mistakes only.
- **Fix:** Assert at least one non-zero (and bounded) duration per phase, assert every event field
  is in the documented vocabulary, assert each bench row is `> 0`, validate packet section order
  and non-empty bodies, and check the backup's content after a second rotation.

### F-AR-012 - "Flush per row" overstates crash durability, and a torn row survives a crash

- **Severity:** S4 - **Confidence:** high
- **Evidence:** `latency.rs:204-210` calls `file.flush()`, which is a no-op for `std::fs::File`
  (only buffered writers flush). Data survives a process crash (it is in the OS cache) but not a
  power loss. A crash during `write_all` can leave a partial line; `open` appends to it without
  checking that the file ends with a newline (`latency.rs:146-156`), so the next run's first row is
  glued to the fragment. The build report says "append + flush per row" (`build/report.md:40`),
  which reads as durable.
- **Repro:** Truncate a log file mid-row, reopen with `LatencyLog::open`, record one row, and read
  the last two lines back - the last line is not four fields.
- **Expected vs actual:** Expected rows to stay parseable across a crash. Actual: one torn line
  corrupts the following row.
- **Fix:** On open, if the file is non-empty and does not end in `\n`, truncate to the last newline
  (or append a newline); document the durability honestly ("OS-buffered; not fsynced") or call
  `sync_data` on rotation only.

### F-AR-013 - `shell-bench` rows do not check their preconditions, so they can measure less than claimed

- **Severity:** S4 - **Confidence:** medium
- **Evidence:** `find_query` (`shell-bench.rs:471-478`) never checks that the fixture contains
  `the` or that a match was selected; a user fixture without matches turns the row into a query
  scan only. `command_mix` (`shell-bench.rs:458-468`) relies on Ctrl+Z/Ctrl+Y being undo/redo to
  keep the document size stable (the builder's own open question 2, `report.md:223-225`) but never
  records the resulting document size, so a keymap change silently changes what each iteration
  measures. `decoration_sweep` records nothing about how many pages were actually distinct.
- **Repro:** Run `shell-bench --fixture` on a file without "the": `find_query_ms` still reports a
  normal-looking row.
- **Expected vs actual:** Expected each row to record what it actually did. Actual: a row can
  degrade to a different measurement with no trace in the report.
- **Fix:** Record `find_matches` and the document byte length before/after the mix in the report
  (or assert them), and fail a row when its precondition is not met.

### F-AR-014 - `shell-bench` accepts unbounded `--runs`/`--warmup`

- **Severity:** S4 - **Confidence:** high
- **Evidence:** `shell-bench.rs:130-144` parses `usize` with no upper bound. `kern-bench` caps
  `--runs` at 10000 precisely because "a typo must be a usage error, not an hours-long run"
  (`kern-bench/src/cli.rs:13`).
- **Repro:** `shell-bench --runs 100000000` starts an effectively endless run.
- **Expected vs actual:** Expected the same typo protection as the sibling harness. Actual:
  none.
- **Fix:** Reuse `kern-bench`'s bound (1..=10000) and validate `--warmup` similarly.

## What held up

- **Privacy by construction is real where it matters.** `event` is `&'static str` from
  `Event::name()` and a handful of literals, `phase` is a closed enum (`latency.rs:61-107`), and the
  CSV sanitizes separators (`latency.rs:186-192`). I read every `latency_record` call site: none can
  carry a path, query, title or document text. The differential test's path assertion backs this
  for the opened document.
- **The disabled path is genuinely a no-op.** `handle` short-circuits on `None`
  (`app.rs:1487-1489`) and `latency_start` maps over the `Option` without evaluating `Instant::now`
  when detached (`app.rs:1376-1378`). The differential test asserts identical effects, paint plan,
  text, caret and dirty flag across a 16-event script (`tests/latency.rs:52-92`).
- **Single-process rotation is correct.** The cap is checked before every row, a row that cannot
  fit is dropped instead of looping, and `<path>.1` is replaced (`latency.rs:194-237`; test
  368-390). The header-only-on-empty policy and the append behavior are documented honestly.
- **`shell-bench` statistics match the sibling harness.** R type-7 percentiles are identical in
  formula to `kern-bench/src/metrics.rs` (verified), the fixture is identified by SHA-256, and the
  environment record is the same schema as `kern-bench/src/env.rs`. JSON and table output, exit
  codes and `--runs 0` rejection are tested; the sample numbers in the report match the builder's
  `shell-bench.json` exactly.
- **The packet's claim rules are a solid frame:** headless-vs-host split, same machine/session/DPI,
  quiet machine, raw report attachment, one fixture per report, host claims need host runs, no
  claim without a row, and bounded wording with concrete allowed/forbidden examples.
- **BRING-UP's feature matrix matches the code I spot-checked:** settings persistence on close,
  find/replace behavior, picker stacking and page switching, IME composition dropping under
  modals, readable width at DPI, dirty/save-point lifecycle, close prompts, `WM_QUERYENDSESSION`,
  packaging script requirements, and the known-limitations list (keyboard-only find/picker rows,
  GDI monospace, one document per window, etc.).
- **The host attaches the log before the first event** (`win32.rs:755-759`, open dispatched at
  `win32.rs:160-163`), so the startup document open *is* measured at the event level.
- **Gates in the report are backed by the builder's artifacts:** `test.log` really has 72
  `test result: ok` lines, 1070 passed, 0 failed, 4 ignored, and the new latency/shell-bench/packet
  tests are in it. `Cargo.lock` gained exactly the one `sha2` edge in `kern-shell`'s dependency
  list, already present in the workspace.
- **Scope:** the tracked source changes are within the unit's OWN paths (kern-shell, benchmarks,
  BRING-UP, `windows/Cargo.{toml,lock}`); the `.swarm/program.md` change is the orchestrator's
  status table, not the builder's.

## Verdict

**pass-with-findings**

No S1/S2 defect: the packet builds, the gates are real, and the latency log cannot leak document
content or change the app's behavior in the tested paths. The findings are about the packet being
*more trustworthy than its instruments*: the log's timestamp epoch resets across the very launches
it accumulates over (F-AR-001), concurrent instances corrupt rotation (F-AR-002), the `open` phase
under-measures what its doc says (F-AR-003), nested rows double-count without a marker (F-AR-004),
`shell-bench` has no variance gate while the README implies one (F-AR-005), and the claims template
can bless a single headless run (F-AR-006). Fix at least F-AR-001, F-AR-003, F-AR-005 and F-AR-006
before the first Windows session relies on this packet.
