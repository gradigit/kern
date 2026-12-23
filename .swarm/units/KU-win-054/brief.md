# KU-win-054 brief

## Objective
Cut the Windows editor's open/find fixed costs at 37.9 MB: avoid re-encoding
the whole document on open just to decide whether original bytes must be kept,
remove redundant decode/normalize copies, and stop flattening the whole
document into a string for the find bar's haystack (search the rope snapshot
by chunk instead).

## Why
Profile on the 37.9 MB fixture showed `decode_file` (~660 ms) plus
`encode+compare` (~430 ms) under shared load: `decode_file` copies valid UTF-8
even when it could reuse the buffer, and `App::open_decoded` calls
`encode(&text, &meta) != bytes` on the full document to compute
`original_bytes`. The find bar's `ensure_find_haystack` also materializes
`state.text()` (a 38 MB `String`) on the first non-empty query and repeats it
after every edit while the bar is open.

## File scope
- OWN: `windows/crates/kern-core/src/buffer.rs`, `windows/crates/kern-view/src/find.rs`, `windows/crates/kern-view/src/lib.rs`, `windows/crates/kern-view/tests/find.rs`, `windows/crates/kern-shell/src/app.rs`, `windows/crates/kern-shell/src/encoding.rs`, `windows/crates/kern-shell/src/lib.rs`, `windows/crates/kern-shell/tests/{encoding,find}.rs`, `.swarm/units/KU-win-054/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `decode_file`/`decode_file_owned` produce identical `text`, `meta` and
  `repaired` to the current decoder across UTF-8/UTF-8 BOM/UTF-16LE/BE/
  Latin-1, LF/CRLF/CR/mixed/no-break, invalid sequences and empty input;
  `round_trips` equals `encode(text, meta) == original` for every case.
- AC-2: `App::open_path` skips the full re-encode comparison and keeps original
  bytes exactly when the document would not round-trip; `open_text` behavior
  is unchanged.
- AC-3: `normalize_line_endings` and `encode` produce identical bytes, with no
  extra full-document copies on already-LF UTF-8.
- AC-4: Find over a `TextBuffer` snapshot by chunk gives byte-identical
  matches to the `&str` path across ASCII/Unicode, chunk boundaries, smart
  case, caps, empty query and generated documents; `find_query_ms` improves
  and stays fast.
- AC-5: Full workspace tests, clippy host + `x86_64-pc-windows-gnu` `-D
  warnings`, GNU check and fmt are clean.
