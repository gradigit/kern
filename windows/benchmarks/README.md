# Benchmark packet

How Kern's numbers are produced, what they are allowed to claim, and where the
evidence lives. Two harnesses feed this packet:

- `kern-bench` (core: rope, Markdown parse, edit latency) -
  `windows/crates/kern-bench`.
- `shell-bench` (shell: app events and the paint plan on a fixture) -
  `windows/crates/kern-shell/src/bin/shell-bench.rs`.

## Headless vs host

Every number produced on Linux is a **headless** number: `shell-bench` runs
`App<MockMetrics>` with no window, no GDI and no DirectWrite, and `kern-bench`
measures the portable core. They are honest for the state machine, the layout
engine and the paint plan, and they are **not** Windows performance claims.

A **host** number comes from a run on a Windows machine with the real GDI host.
Only host numbers may appear in a claim about the Windows app, and only with a
report attached (see [Claim rules](#claim-rules)).

## How to run

From `windows/`:

```bash
# Core rows (fixture: test-fixtures/native-editor-benchmark.md by default)
cargo run -p kern-bench --release -- --json

# Shell rows (headless, MockMetrics)
cargo run -p kern-shell --bin shell-bench --release -- --json

# Same, with an explicit fixture and more samples
cargo run -p kern-shell --bin shell-bench --release -- \
  --fixture ../test-fixtures/stress-test.md --runs 50 --warmup 5 --json

# Core rows under the opt-in median-precision variance policy
KERN_BENCH_MIN_BATCH_MS=500 cargo run -p kern-bench --release -- \
  --runs 50 --warmup 5 --json --gate-policy median
```

`KERN_BENCH_FIXTURE` overrides the fixture for both harnesses. Both write the
fixture SHA-256 and the environment into the report, so a number can never be
detached from the file and machine that produced it.

## Packet layout

```
windows/benchmarks/
  README.md          # this file: rows, rules, packet layout
  CLAIMS-TEMPLATE.md # the claims log: every claim with its evidence
  reports/           # local raw reports (git-ignored, never committed)
```

Reports are **not committed**: a baseline or a raw report is only meaningful
next to the machine that produced it. Attach the report (or its hash and the
command) to the claims row instead, and keep the raw file locally.

## Row catalog

### Shell rows (`shell-bench`, headless)

| Row | Unit | Question it answers |
|---|---|---|
| `open_to_first_layout_ms` | ms | How long from opening the fixture to the first complete frame (open, decode, layout, paint plan)? |
| `command_mix_ms` | ms | What does one fixed script of key/text events cost (insert, move, delete, undo, redo) applied 20 times? |
| `find_query_ms` | ms | What does opening find, setting a query and walking to the first match cost? |
| `decoration_sweep_ms` | ms | What do 20 paint plans spread over the whole document cost (decoration only, scrolling excluded)? |

### Core rows (`kern-bench`)

See `windows/crates/kern-bench/src/bench.rs` for the authoritative list; they
cover rope build and edits, Markdown parse, inline spans, decoration and layout
entry points. Core rows are unchanged by the shell packet.

## Claim rules

A claim is a sentence about the product backed by a run. To be claim-safe:

1. **Same machine, same session, same DPI.** Compare only numbers from one
   machine, one power state and one display scaling. A baseline from another
   machine is rejected, not compared.
2. **Quiet machine, AC power, fixed refresh rate.** Timing rows on a busy or
   battery-throttled machine are diagnostics, not claims.
3. **N >= 50 for a claim.** Both harnesses gate variance (`kern-bench` with
   its variance gate - CV by default, or the documented median-precision
   policy; `shell-bench` requires n >= 3 and CV <= 10%, and reports
   `claim_safe`), but a passing gate is a floor, not a sufficiency proof:
   short runs are for smoke checks only.
4. **Raw data published with the claim.** Attach the JSON report (or its
   SHA-256 plus the exact command) to the claims row.
5. **One fixture, machine and profile per report.** Never mix rows from
   different runs into one claim.
6. **Host claims need a host run.** A host run is the Win32 app
   (`kern-shell.exe`) running on Windows. The headless harnesses
   (`kern-bench`, `shell-bench`) are *not* host runs even on Windows - their
   `measurement_mode` says so. A Linux number can justify a headless
   statement ("the paint plan for 20 pages takes X ms with MockMetrics") but
   never a Windows statement.
7. **No claim without a row.** If it is not in `CLAIMS-TEMPLATE.md` with
   evidence, do not say it in a doc, a commit message or a release note.

## Variance policies

`kern-bench` decides its variance gate with one of two policies
(`--gate-policy strict|median`, echoed in every report as
`variance_gate.policy`):

| Policy | Statistic | Passes when | Use for a claim |
|---|---|---|---|
| `strict` (default) | Coefficient of variation of each metric's samples | `cv_pct <= 10%` for every metric | Yes: this is the claim-safe default. |
| `median` | 95% percentile-bootstrap CI of each metric's median: 10,000 resamples with replacement, fixed SplitMix64 seed, half-width relative to p50 | CI half-width `<= 5%` of the median for every metric | Only when the report states the policy and the strict failure is explained by sample spread, not by an unstable median. |

The median CI answers "how precisely is the p50 measured?", not "how spread
are the samples?": on a busy desktop the CV can exceed 10% while the median is
still pinned to a few percent. The median policy is a documented opt-in, never
a silent relaxation: a report that used it says so, and the strict verdict is
recorded alongside it. Non-finite statistics always fail under either policy.
A passing gate - under either policy - is a floor, not a sufficiency proof:
N >= 50 on a quiet machine is still required for a claim (see Claim rules).

## Baseline policy

No baseline is committed. A regression gate is a local comparison against a
baseline saved from the *same* machine (`kern-bench --save-baseline`,
`kern-bench --baseline <file>`). Do not gate noisy rows; do not compare across
machines.

## Bounded wording

State the metric, the condition and the machine. Never a superlative.

Allowed:

- "open-to-first-layout p50 was 18.5 ms on the bring-up laptop (headless
  MockMetrics, fixture SHA-256 …)."
- "On this machine, find-query p95 stayed under 2 ms across 50 runs."

Forbidden:

- "Kern is the fastest editor on Windows." (no evidence can support it yet)
- "Instant." / "Zero latency." (no metric, no condition)
- "Faster than X." (no cross-editor run exists on Windows)
- Any number copied from another machine's report.

## Latency log

`KERN_LATENCY_LOG=<path>` makes the app append a bounded CSV of phase timings
(`# kern-latency v1`, then `monotonic_us,event,phase,dur_us`). Rows nest and are
inclusive - the `event` row encloses every phase row of that event, so never sum
rows across phases. `monotonic_us` is the end of a section and continues across
launches that append sequentially; one logging instance at a time keeps it
ordered. The file is capped (8 MiB): at the cap it writes `# capped` and stops
rather than rotating under another instance. It is a diagnostic instrument for
a host session - it is not a benchmark report and its numbers are not claims.
See `windows/BRING-UP.md` for how to use it during bring-up.
