# Vendored pulldown-cmark 0.13.6

Source: crates.io `pulldown-cmark` 0.13.6 (MIT, `LICENSE` kept verbatim).
Only `src/`, `build.rs`, the license and a stripped manifest are vendored;
upstream tests, examples, benches and spec fixtures are omitted.

## Local patches

Kept intentionally small so every upstream update is a re-copy plus the same
capacity tuning:

- `src/firstpass.rs`: lower the `Tree::with_capacity` small-block floor
  from 128 to 32 nodes (`max(32, text.len() / 32)`), so ordinary blocks do
  not allocate a fixed 6 KiB node vector up front; blocks over 32 nodes grow
  automatically. The measured 37.9 MB fixture has 270,960 blocks; this keeps
  the common long paragraph in one allocation while allowing tiny blocks to
  start smaller.
- `src/parse.rs`: `Allocations::new` starts `links` as `Vec::new()` instead of
  pre-allocating 128 link slots (10 KiB) for every parser, including blocks
  with no links. Link-heavy blocks still grow the vector normally.

No parsing rules, event order, spans or token semantics are changed.
