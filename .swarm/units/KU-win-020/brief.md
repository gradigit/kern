# KU-win-020 brief

## Objective
Preserve file fidelity across open/save: detect and round-trip UTF-8 (with/without BOM), UTF-16 LE/BE (BOM), and a Latin-1 fallback, plus LF/CRLF/CR line endings, so opening and saving a Windows Markdown file does not silently corrupt its encoding or newlines.

## Why
KU-win-018 saves UTF-8 text unconditionally. Windows files are frequently UTF-16 or CRLF, and a silent rewrite is data corruption from the user's perspective.

## Non-goals
- No external-change watching or background save.
- No "Open as encoding" UI (auto-detect only; record the decision for a later menu).

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-020/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including a file-codec suite:
  - decode detects UTF-8 BOM, UTF-16 LE BOM, UTF-16 BE BOM, UTF-8 without BOM, and Latin-1 fallback for invalid UTF-8;
  - round-trip `decode -> encode` is byte-identical for every encoding, including BOM presence/absence;
  - line endings are detected (LF, CRLF, CR, mixed -> dominant) and restored on save; interior mixed endings are normalized to the dominant style on save and documented;
  - UTF-16 surrogate pairs (emoji) round-trip;
  - empty file, file without trailing newline, CRLF-only file, and the 3.8 MB fixture converted to UTF-16/CRLF all round-trip;
  - the shell open/save path uses the codec (dirty compares decoded text; save writes encoded bytes);
  - a malformed UTF-16 file (odd byte length / lone surrogate) falls back safely with a documented policy.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-020/build/report.md` with the codec API, detection table, round-trip evidence, and limitations.
