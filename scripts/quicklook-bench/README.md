# quicklook-bench

Time-to-pixels benchmark for Quick Look (Finder spacebar) Markdown previewers: Kern's
`KernQuickLook` extension vs. QLMarkdown, or vs. an empty "floor" extension.

`QuickLookBench.swift` hosts the same `QLPreviewPanel` Finder uses, shows each file, and records the
panel window with ScreenCaptureKit. Per sample it reports:

- `firstContentMs`: first frame after the request that shows document content
- `visuallyCompleteMs`: first frame after which the panel no longer changes (a blank or loading
  panel never counts as settled)
- `phases`: Kern's own timing log (process start → `loadView`, read, render, appear)

Between samples the panel is parked on a one-character `.txt` file. `cold` samples kill the
extension process first, `warm` samples reuse the running one (Finder's usual case). Every sample
records which extension process served it, and invalid samples (wrong extension, wrong cold/warm
state, no content) are excluded from summaries.

## Run

Needs Screen Recording permission for the terminal. The Quick Look panel takes focus while it runs.

```bash
# Kern vs QLMarkdown, 5 rounds (previewer order alternates per round)
./scripts/quicklook-bench/run-quicklook-bench.sh /tmp/ql-bench 5

# Kern only (before/after comparisons), chosen fixtures
QL_BENCH_PREVIEWERS=kern QL_BENCH_FIXTURES="stress-test mega-stress-test" \
  ./scripts/quicklook-bench/run-quicklook-bench.sh /tmp/ql-after 5

# Kern vs the empty floor extension (build floor/ first: cd floor && xcodegen && xcodebuild ...,
# then lsregister -f QLFloor.app and pluginkit -a its appex)
QL_BENCH_PREVIEWERS="kern floor" ./scripts/quicklook-bench/run-quicklook-bench.sh /tmp/ql-floor 6

# Compare two Kern runs
python3 scripts/quicklook-bench/summarize.py --compare /tmp/ql-before/samples.jsonl /tmp/ql-after/samples.jsonl
```

The runner strips remote images from the fixtures (no network in either previewer), gives every
sample its own file copy, switches previewers with `pluginkit -e use/ignore`, and restores each
extension's previous election on exit. Final frames are saved under `<out>/frames/`.

## Results (2026-12-09/10, Apple silicon, macOS 27.2, machine not idle)

Medians, ms from request to fully drawn panel. Kern vs QLMarkdown 1.0.24 (3–4 rounds; the
574 KB row is from a separate 5-round run after the settle fix):

| File | Size | Kern warm | QLMarkdown warm | Kern cold | QLMarkdown cold |
|---|---:|---:|---:|---:|---:|
| native-editor-smoke | 1 KB | 156 | 285 | 685 | 1,158 |
| readme-showcase | 2 KB | 192 | 1,254 | 821 | 1,201 |
| stress-test | 8 KB | 237 | 971 | 901 | 1,478 |
| cross-editor-benchmark | 20 KB | 161 | 487 | 857 | 838 |
| ultimate-stress-test | 110 KB | 342 | 1,152 | 662 | 1,799 |
| mega-stress-test | 574 KB | 422 | 7,010 | 1,006 | 7,677 |

Kern-only optimization (5 rounds each, same session): removing an unused whole-document table
scan and staging previews above 64K characters cut warm time on the 110 KB file 146 → 103 ms and
on the 574 KB file 190 → 108 ms (cold 470 → 384 ms).

Cold-start floor (`floor/`, built separately and registered by hand; it claims the same Markdown
types, so unregister it afterwards with `pluginkit -r` and `lsregister -u`): an empty view-based Quick Look extension with the same sandbox took as long to
reach its first line of code as Kern's (start → `loadView` 462–513 ms vs. Kern's 411–436 ms in a
loaded run, interleaved). Kern's own cold-start cost is ~30–50 ms; the rest is macOS launching
the extension process. Absolute numbers roughly double under heavy system load, so compare runs
from the same session only.
