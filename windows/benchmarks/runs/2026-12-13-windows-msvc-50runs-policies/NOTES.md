# Windows kern-bench run - 2026-12-13 (50 runs, both variance policies)

Two 50-run packets with the 500 ms batch budget: one under the default
`strict` (CV) policy and one under the opt-in `median` (bootstrap median CI)
policy. The reports carry both statistics per metric (`cv_pct` and
`median_ci_pct`), so each verdict can be re-read under the other policy.

Commands (in `C:\kern-build`, sources synced from this repo's `windows/`):

```
set KERN_BENCH_MIN_BATCH_MS=500
cargo run --release -p kern-bench -- --runs 50 --warmup 5 --json --gate-policy strict
cargo run --release -p kern-bench -- --runs 50 --warmup 5 --json --gate-policy median
```

Machine: Windows 11 Pro 10.0.22631, AMD Ryzen 7 7800X3D (16 logical), 31.6 GiB
RAM, NVIDIA RTX 4070 Ti SUPER, rustc 1.96.0 MSVC. Fixture:
`test-fixtures/native-editor-benchmark.md`, SHA-256 `b353c617...364ca`,
3,789,017 bytes. `measurement_mode`: `library-warm`.

| Report | Policy | Gate | SHA-256 |
|---|---|---|---|
| `strict-report.json` | `strict` | **PASS** | `5053fc62...8719c7` |
| `median-report.json` | `median` | **FAIL** (`edit_rope_ms`) | `c3d2eee3...040a54` |

## Verdicts

- **Strict: PASS.** Every metric had CV <= 10% (worst `parse_ms` 5.76%,
  `incremental_reparse_ms` 3.38%, `edit_rope_ms` 2.37%). This is the first
  strict-gate pass of the 50x packet on this host; the earlier 2026-12-13 run
  failed on `edit_rope_ms` at CV 16.5%.
- **Median: FAIL.** `edit_rope_ms` had a 95% bootstrap median CI half-width of
  +/-19.7% (> 5%). Every other metric was <= 1.51%.

## Metrics (n=50, p50 ms / CV % / median CI half-width %)

| Metric | Strict run | Median run |
|---|---:|---:|
| parse_ms | 19.973 / 5.76 / 0.97 | 20.784 / 6.16 / 1.51 |
| inline_parse_ms | 0.411 / 1.76 / 0.27 | 0.420 / 2.98 / 0.98 |
| inline_tree_parse_ms | 0.581 / 1.81 / 0.14 | 0.594 / 4.00 / 0.87 |
| inline_cache_hit_ms | 0.027 / 1.05 / 0.17 | 0.028 / 2.85 / 0.36 |
| decoration_uncached_ms | 2.398 / 1.08 / 0.14 | 2.465 / 3.83 / 0.93 |
| decoration_cache_hit_ms | 1.382 / 0.88 / 0.30 | 1.429 / 3.03 / 0.94 |
| display_map_ms | 1.844 / 0.75 / 0.12 | 1.907 / 4.88 / 1.02 |
| incremental_reparse_ms | 0.164 / 3.38 / 0.35 | 0.169 / 9.04 / 0.47 |
| edit_rope_ms | 0.634 / 2.37 / 0.29 | 0.676 / **19.91** / **19.67 (fail)** |
| edit_flat_vec_char_ms | 591.202 / 0.63 / 0.20 | 599.274 / 1.71 / 0.43 |
| edit_flat_string_incl_utf8_index_ms | 2083.686 / 0.73 / 0.18 | 2169.524 / 4.87 / 0.54 |
| rope_build_ms | 0.955 / 1.19 / 0.20 | 0.968 / 4.20 / 1.16 |

## Interpretation

- The two policies **agree on each individual run**: on the strict run every
  median CI was <= 0.97% (median policy would also pass), and on the median run
  `edit_rope_ms` CV was 19.9% (strict would also fail). The opposite verdicts
  come from the machine getting noisier between the runs, not from one policy
  being looser.
- The median run's `edit_rope_ms` distribution was heavy-tailed and roughly
  bimodal (min 0.633, p50 0.676, max 1.037 ms): a cluster near 0.63-0.68 and a
  cluster near 1.0. When samples jump between modes, the bootstrap median CI is
  wide too - the median policy is not a blanket relaxation for outlier-heavy
  metrics, which is the honest limit of the "CV is noisy but the median is
  precise" argument.
- No cross-editor comparison is made. Per `CLAIMS-TEMPLATE.md`, a `kern-bench`
  run is not a host run even on Windows: it supports statements about the
  headless layers only.

## Environment notes

The host was shared with other work during both runs (load average ~5 on 16
CPUs; another agent's Rust test suite was running). That is exactly the busy-
desktop condition the median policy was proposed for. Neither run is a
claim-safe packet by itself: claim rules still require a quiet machine, and a
passing gate is a floor, not a sufficiency proof.
