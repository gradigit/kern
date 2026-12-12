# KU-win-035 plan

## Approach A (chosen)
- `ShapeStyle` as a small `Copy` struct with a `Default`; `shape_styled` default calls `shape`.
- `CachingMetrics` key: `(ShapeStyle, String)` for shaped runs and `(ShapeStyle, char)` for advances.
- `clusters_from_utf16(clusters: &[u32], text: &str) -> Result<Vec<Cluster>, ClusterError>`:
  - build a char index: `Vec<(char_start_byte, utf16_start)>`;
  - map each UTF-16 offset to a char boundary (error `InsideSurrogate`/`NotABoundary`);
  - require `clusters[0] == 0`, strictly increasing, last == total UTF-16 length (`Incomplete`/`NotMonotonic`/`OutOfRange`);
  - merge equal consecutive offsets; produce `Cluster { source: Range<usize>, utf16: Range<u32> }`.
- Fixture `kern-metrics-replay v2`: fields `version`, `text`, `clusters_utf16`, `advances`, `fallback_families`; hand-written JSON parser (as the current replay) or serde dev-dep.
- `FallbackMetrics<M>` with `family_for(char) -> Family` and a map `Family -> M`; default all to one family.

## Approach B (rejected)
- Going straight to a COM adapter: unverifiable on this host.

## Risks
- UTF-16 offsets vs byte offsets: keep both explicit newtypes.
- Cluster maps from DWrite can be non-monotonic in RTL runs: return a documented `RtlUnsupported` rather than wrong ranges.
- Merging equal clusters changes advances: keep the per-cluster advance from the fixture (sum on merge).
- Default A/B must be exact.

## Rollback
Revert the commit; the trait defaults preserve behavior.
