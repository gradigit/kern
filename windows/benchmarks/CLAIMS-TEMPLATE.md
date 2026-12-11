# Claims log

Every performance or behavior claim about the Windows app goes here, with its
evidence, before it is repeated anywhere else. A claim without a row is not
made. Copy this file to `claims.md` next to it (local, not committed) and add
rows as bring-up produces evidence.

## Rules

- **Status starts `unverified`.** Only a **host run** can set `verified`;
  `refuted` is a claim the run disproved (keep the row - it is the reason the
  sentence was dropped or corrected).
- **A host run is the Win32 app (`kern-shell.exe`) running on Windows.** The
  headless harnesses (`kern-bench`, `shell-bench`) are not host runs even when
  they run on Windows: their reports say `headless-mock-metrics` /
  `library-warm`. A headless run can support a statement about the headless
  layers only.
- **N >= 50 measured runs for a timing claim**, on a quiet machine on AC power
  at a fixed DPI. Fewer runs are a smoke check, not a claim - a passing
  variance gate does not change that.
- **One claim per row.** Small enough that one command or screenshot can
  settle it.
- **The claim quotes the statistic and its n** ("p50 118 ms over 50 runs"), not
  just a metric name.
- **Evidence is exact.** The command line that produced the report, the report
  file/hash, or the screenshot file name and what it shows. "It felt fast" is
  not evidence.
- **Numbers carry their machine and date.** A number without both is noise.
- **Bounded wording.** State the metric, the condition and the machine; no
  superlatives, no "instant", no cross-editor comparison without a run of both
  editors on the same machine.

## Status vocabulary

| Status | Meaning |
|---|---|
| `unverified` | Written down, no run yet. Default. |
| `verified` | A host run (command or screenshot attached) confirmed it. |
| `refuted` | A run contradicted it: do not repeat the original sentence. |

## Evidence classes

| Class | Example | Can verify |
|---|---|---|
| Host command | `kern-shell.exe` with `KERN_LATENCY_LOG` set, CSV attached | timing and behavior claims |
| Host screenshot | window capture showing the palette open | visual/interaction claims |
| Headless report | `shell-bench --json`, `kern-bench --json` | headless-layer statements only |
| Source reading | code path + test name | "implemented", never "fast" or "works on Windows" |

## Fields

| Field | Content |
|---|---|
| Claim | One bounded sentence, including the metric, the statistic and n. |
| Evidence | The exact command, report hash/file, or screenshot name. |
| Machine | OS build, CPU, RAM, GPU, DPI; "bring-up laptop" is not enough. |
| Date | ISO date of the run (`YYYY-MM-DD`). |
| Status | `unverified`, `verified` or `refuted`. |

## Example row (not a claim - delete before use)

| Claim | Evidence | Machine | Date | Status |
|---|---|---|---|---|
| EXAMPLE: p50 event handling <= 2 ms over 50 runs on the 3.8 MB fixture | EXAMPLE: `KERN_LATENCY_LOG` CSV attached; one `event` row per input | EXAMPLE: Win11 26100, i7-…, 32 GB, 100% DPI | 2026-12-12 | unverified |

## Allowed and forbidden wording

Allowed:

- "p50 open-to-first-layout was 118 ms on <machine> with the 3.8 MB fixture
  over 50 host runs (report attached)."
- "Ctrl+Shift+P opens the command palette on <machine> (screenshot
  `palette-2026-12-12.png`)."

Forbidden:

- "Fastest editor on Windows." / "Blazing fast." / "Instant."
- "Faster than <editor>." without a same-machine run of both.
- A number from a Linux report presented as a Windows result.
- A headless `shell-bench` number presented as a host/GDI result.
- A claim whose evidence cell is empty, "manual", or a feeling.
