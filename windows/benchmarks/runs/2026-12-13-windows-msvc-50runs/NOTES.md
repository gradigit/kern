# Windows kern-bench run - 2026-12-13 (diagnostic)

Command (in `C:\kern-build`):

```
set KERN_BENCH_MIN_BATCH_MS=500
cargo run --release -p kern-bench -- --runs 50 --warmup 5 --json
```

Toolchain: rustc 1.96.0 MSVC on Windows 11 Pro 10.0.22631, AMD Ryzen 7 7800X3D, 31.6 GiB RAM.
Fixture: `test-fixtures/native-editor-benchmark.md`, SHA-256 `b353c617...364ca`, 3,789,017 bytes.
Report: `report.json` (SHA-256 `62fca708...2d9c6`).
`measurement_mode`: `library-warm`.

## Status: DIAGNOSTIC, not claim-safe

The variance gate **failed on one metric**: `edit_rope_ms` (CV 16.5%). Every other metric
passed (CV 1.8-7.0%). Under the packet rules a failed gate makes the run diagnostic only.

Per `CLAIMS-TEMPLATE.md`, a `kern-bench` run is not a host run even on Windows: it can
support statements about the headless layers only. No timing claim is marked `verified`.

## Metrics (p50 / p95 / CV, n=50)

| Metric | p50 ms | p95 ms | CV % |
|---|---:|---:|---:|
| parse_ms | 20.434 | 23.216 | 5.4 |
| inline_parse_ms | 0.426 | 0.451 | 2.6 |
| inline_tree_parse_ms | 0.600 | 0.638 | 3.5 |
| inline_cache_hit_ms | 0.028 | 0.030 | 2.7 |
| decoration_uncached_ms | 2.472 | 2.617 | 3.0 |
| decoration_cache_hit_ms | 1.373 | 1.424 | 1.8 |
| display_map_ms | 1.850 | 1.935 | 2.4 |
| incremental_reparse_ms | 0.168 | 0.177 | 2.3 |
| edit_rope_ms | 0.852 | 0.961 | **16.5 (gate fail)** |
| edit_flat_vec_char_ms | 601.772 | 640.893 | 2.4 |
| edit_flat_string_incl_utf8_index_ms | 2243.300 | 2352.508 | 2.6 |
| rope_build_ms | 0.984 | 1.151 | 7.0 |

## Interpretation

- The stable metrics show the core is fast on Windows: 20 ms full parse, 0.17 ms incremental
  block reparse, 1.85 ms display map, 2.47 ms uncached decoration.
- `edit_rope_ms` is a sub-millisecond, allocation-heavy metric; its variance is likely
  allocator/CPU-frequency noise on a desktop with background activity. A claim-safe run needs a
  quieter machine (or a pinned frequency) and a documented policy for this metric.
- No cross-editor comparison is made from this report. The cross-editor open timings recorded in
  `wiki/windows-bring-up.md` used a different metric (window readiness) and are labelled as such.

## Second run (report-loaded.json): environmental variance

A repeat 50-run run on the same machine failed the gate on **every** metric (CV 14.6-21.1%) while
the p50s stayed stable (edit_rope 0.85 vs 0.87 ms, parse 20.4 vs 19.9 ms). The Windows desktop was
in active use (HWiNFO64 sensor polling, the Paseo app, Firefox, Explorer), so the spread is
environmental, not metric-specific. It confirms that a claim-safe packet needs an idle machine, or
a gate policy based on the precision of the median rather than raw sample CV.

## What would make this claim-safe

1. Re-run on an idle machine with fixed refresh, AC power and a stable CPU frequency.
2. Either get `edit_rope_ms` under 10% CV or adopt an explicit policy for sub-millisecond metrics.
3. Keep the report, environment and command attached; fill `claims.md` rows only with statements
   the data supports.
