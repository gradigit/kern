# KU-win-020 adversarial review (file fidelity M2: encoding + line endings)

- Unit: KU-win-020
- Reviewer: adversarial subagent
- Date: 2026-12-10
- Scope reviewed: `windows/crates/kern-shell/src/{encoding,app,file,win32}.rs`,
  `windows/crates/kern-shell/tests/encoding.rs` and the touched tests,
  `.swarm/units/KU-win-020/{brief,plan}.md`, `build/report.md` and the gate logs.
- Verdict: **pass-with-findings** (no S1/S2; the codec is solid for the
  supported encodings; the two S3 findings are worth acting on)

Severity convention used here: **S1** blocker / data corruption in a supported
round trip; **S2** major functional gap; **S3** moderate: destructive-but-
documented behavior or documentation that contradicts the code; **S4** minor:
inherent ambiguity, stale metadata or an exotic input path.

## Method

- Built an independent probe crate at `.swarm/scratch/KU-win-020/probe/`
  (`cargo run --offline`) that depends on the **real** `kern-shell` by path -
  no logic was copied - and attacked the codec and the shell open/save path.
  Full output: `.swarm/scratch/KU-win-020/probe-output.txt`.
- Exhaustive 1- and 2-byte inputs (65,792), 50,000 random byte strings
  (0-39 bytes), 1,500 random valid texts x 15 encoding/line-ending metas, the
  full Latin-1 byte range, every BOM edge case listed in the brief, and the
  3,789,017-byte `test-fixtures/native-editor-benchmark.md` converted to
  UTF-16 LE/BE + CRLF and to Latin-1.
- Re-ran the unit's own suite independently (scratch target dir):
  `cargo test -p kern-shell --test encoding` -> **22 passed, 0 failed**
  (2.21 s). The recorded gate logs in `build/logs/` are present and show the
  same successful commands the report cites; I did not re-run clippy/fmt.
- No repository source file was modified. Scratch lives only under
  `.swarm/scratch/KU-win-020/`.

## Findings

### F-AR-001 - BOM-less UTF-16 does not round-trip byte-identically when it has line breaks (the report says it does)

- **Severity:** S3 **Confidence:** high
- **Where:** `encoding.rs` `decode`/`detect_line_ending`/`encode`
  (lines 136-152, 183-228); claim in `build/report.md` lines 166-168.
- **Expected:** report: "BOM-less UTF-16 is not detected ... The round trip is
  still byte-identical, so a save does not corrupt them."
- **Actual:** BOM-less UTF-16 opens as UTF-8 text with NULs. Every CR and LF is
  separated by a NUL, so the ending counter sees a CR/LF tie, the tie-break
  picks CR (first seen), and the save rewrites every line break to CR:
  - `0D 00 0A 00` (UTF-16 LE CRLF) -> text `"\n\0\n\0"`, meta `Utf8/Cr`,
    saved `0D 00 0D 00`;
  - `41 00 0D 00 0A 00 42 00` -> saved `41 00 0D 00 0D 00 42 00`;
  - `00 0D 00 0A` (UTF-16 BE CRLF) -> saved `00 0D 00 0D`.
- **Repro:** probe section 1 (`bomless utf16le crlf`, `... with text`,
  `bomless utf16be crlf`) - three of the probe's expectations fail. The
  unit's own `utf16_without_a_bom_is_not_guessed` test only uses `hi` with no
  line break, which is why it passes.
- **Fix:** correct the limitation text (the bytes are preserved only when the
  file has no line breaks), and consider a NUL/binary guard before writing
  (see F-AR-005). A heuristic UTF-16 detection is not recommended - the
  ambiguity argument in the plan is right - but the documented promise should
  match the behavior.

### F-AR-002 - Malformed input is repaired on open and the repair is silently written back on save

- **Severity:** S3 **Confidence:** high
- **Where:** `encoding.rs` `decode` line 139 (`from_utf8_lossy`),
  `decode_utf16` lines 252-262; module docs lines 21-30.
- **Expected:** brief AC-3: "a malformed UTF-16 file (odd byte length / lone
  surrogate) falls back safely with a documented policy." The policy is
  documented; "safely" is arguable because the save is destructive.
- **Actual:** opening and pressing Ctrl+S (no edit needed - `save()` always
  writes, `app.rs` 834-862) replaces the original bytes:
  - odd UTF-16 length `FF FE 41 00 42` -> saved `FF FE 41 00` (the trailing
    `42` is gone);
  - lone high surrogate `FF FE 00 D8` -> saved `FF FE FD FF`;
  - UTF-8 BOM + invalid body `EF BB BF FF FE 41` -> saved
    `EF BB BF EF BF BD EF BF BD 41` (6 -> 9 bytes).
  Note the inconsistency: the same invalid bytes **without** a BOM round-trip
  exactly through the Latin-1 fallback (`FF FE 41` -> `FF FE 41`), while a
  UTF-8 BOM switches to lossy repair.
- **Repro:** probe section 1 (`utf16le odd byte length`,
  `utf16le lone high surrogate`, `utf8 bom + invalid utf8`) and section 5
  (`documented: malformed UTF-16 is repaired and the repair is saved`).
- **Fix:** keep the display repair but make the save honest. Options, in
  order of preference: (a) record `Latin1` when UTF-16 decoding is lossy, so
  the bytes round-trip and the user sees byte-faithful text; (b) keep the
  encoding but refuse/warn before writing a repair; (c) at minimum surface
  the repair in the UI. The current policy silently destroys the tail of a
  file the user only opened.

### F-AR-003 - `App::file_meta()` goes stale after a Latin-1 -> UTF-8 upgrade save

- **Severity:** S4 **Confidence:** high
- **Where:** `encoding.rs` `encode` Latin-1 arm (172-175), `app.rs`
  `file_meta()` (410-412); documented in `build/report.md` 178-181.
- **Expected:** `file_meta()` describes how the open file is stored.
- **Actual:** after saving a Latin-1 file whose text gained an unrepresentable
  character, the file on disk is UTF-8 while `file_meta().encoding` still says
  `Latin1` until reopen. The next save re-encodes content-based, so bytes stay
  consistent, but the accessor lies to any future status bar / title. Undoing
  the character then flips the file back to Latin-1 on the next save.
- **Repro:** probe section 5 (`documented: Latin-1 upgrade writes UTF-8 while
  meta still says Latin-1`): `caf\xE9 CRLF` + `🙂` -> UTF-8 on disk,
  `file_meta().encoding == Latin1`, undo + save -> `caf\xE9 CRLF` again.
- **Fix:** have the encode step report the effective encoding (e.g.
  `encode` returning `(Vec<u8>, Encoding)`) and update `file_meta` on
  `Event::Saved`, or re-derive it from the written bytes.

### F-AR-004 - `Event::Text` bypasses line-ending normalization, so a clean document can disagree with disk

- **Severity:** S4 **Confidence:** high (low reachability)
- **Where:** `app.rs` `Event::Text` arm (456-459) vs `Event::Clipboard`
  (779-787); `encoding.rs` `encode` line 161.
- **Expected:** the dirty flag is derived from the save point and the save
  point equals what was written.
- **Actual:** `Event::Text` inserts verbatim. With a CR in the buffer
  (`"a\nb"` + `Event::Text("\r")` -> buffer `"\ra\nb"`), the save writes the
  normalized `"\na\nb"`, `Event::Saved` records `"\ra\nb"` as the save point,
  and `is_dirty()` is false while the buffer differs from the file. The Win32
  host never sends `Event::Text` (`WM_CHAR` goes through the keymap), so only
  embedders/tests can hit it.
- **Repro:** probe section 5 (`observed: Event::Text CR -> clean, but disk
  text differs from buffer`).
- **Fix:** normalize in the `Event::Text` arm (`Command::Insert(
  normalize_line_endings(&text))`), or document `Event::Text` as verbatim and
  exclude it from the dirty guarantee.

### F-AR-005 - A clean file is rewritten by a plain Ctrl+S: mixed endings and NUL/binary content change bytes without an edit

- **Severity:** S4 **Confidence:** high
- **Where:** `app.rs` `save()` (834-840) writes unconditionally;
  `encoding.rs` `encode`/`detect_line_ending`; module docs 32-38; report 174-177.
- **Expected:** the unit's motivation: "opening and saving a Windows Markdown
  file does not silently corrupt its encoding or newlines."
- **Actual:** the normalization policy is applied even when the document is
  clean:
  - mixed endings `61 0D 0A 62 0A 63 0D` -> `61 0D 0A 62 0D 0A 63 0D 0A`;
  - binary/NUL file `00 0A 41 0D 42 00` -> `00 0A 41 0A 42 00`.
  Both are documented (mixed endings are normalized on save; binary files open
  as garbage), and the dirty flag is text-based so these files count as clean.
- **Repro:** probe section 5 (`documented: clean mixed-ending file is
  rewritten by a plain save`, `documented: binary/NUL file save rewrites line
  endings`).
- **Fix:** skip the write when `!is_dirty()` (a clean save has nothing to
  save), or preserve per-line endings, and add a binary/NUL guard before
  writing. The first is a one-line app change and removes the no-edit
  corruption class entirely.

### F-AR-006 - BOM-signature ambiguity: Latin-1 text starting `FF FE` is decoded as UTF-16 and can lose bytes; a leading U+FEFF in UTF-8 text is re-read as a BOM

- **Severity:** S4 **Confidence:** high
- **Where:** `encoding.rs` `sniff` (236-247).
- **Expected:** a round trip should not drop characters.
- **Actual:** inherent to BOM-wins sniffing (standard behavior), but not
  spelled out:
  - Latin-1 text `FF FE 41` opens as UTF-16 LE with an odd body: text `""`,
    saved `FF FE` (the `41` is gone);
  - UTF-8 text that starts with U+FEFF and is saved without a BOM is written
    as `EF BB BF ...` and the character is stripped as a BOM on the next open
    (the probe's text property had to exempt this case).
- **Repro:** probe section 1 (`latin1 text starting FF FE (odd body)`) and
  section 3 (leading-BOM exemption).
- **Fix:** documentation only for now; the planned "Open as encoding" menu is
  the real escape hatch.

## What held up

- **Every supported encoding round-trips byte-identically** with uniform line
  endings: UTF-8 (with/without BOM), UTF-16 LE/BE (BOM) and Latin-1 across LF,
  CRLF and CR - confirmed for accents, CJK, emoji surrogate pairs, astral and
  max code points, embedded NULs, and a blank line.
- **BOM edge cases:** BOM-only files of all three BOMs, truncated BOMs (`EF`,
  `EF BB`, `FF`, `FE`), double BOMs and BOMs in the middle all round-trip.
- **Latin-1 is byte-faithful** for the whole 0..=255 range (CR excepted as a
  line ending) including the 0x80..0x9F C1 range; Windows-1252 is a meaning
  question, not a round-trip question.
- **Invalid UTF-8 without a BOM round-trips exactly** through Latin-1 (overlong
  `C0 AF`, invalid continuation `E2 28 A1`, lone `80`, 5-byte sequences).
- **Tightness:** exhaustive 2-byte inputs show exactly one non-identical pair,
  `[0A 0D]` (LF-then-CR mixed tie), i.e. no hidden special-casing beyond BOMs
  and line endings.
- **No panics:** 115,792 fuzz inputs (exhaustive 1-/2-byte plus 50,000 random
  strings) through `decode` and every `encode` meta - none panicked, and the
  `decode -> encode -> decode -> encode` property is byte-stable for all
  random texts (except the documented leading-U+FEFF case).
- **Line-ending detection** matches the report's table exactly, is
  deterministic, counts CRLF once, and `\r\r\n` / three-way ties behave as
  documented.
- **The shell path:** UTF-16 LE/CRLF open -> edit -> save -> write -> reopen
  reproduces text and meta; Save As keeps the source encoding; a failed save
  keeps meta, path and dirty state and retries with identical bytes; undo to
  the save point is clean; BOM-only and empty files save correctly.
- **The 3.8 MB fixture** round-trips as UTF-16 LE/CRLF, UTF-16 BE/CRLF and
  Latin-1 in 0.5-1.6 s (debug build) - no quadratic behavior.
- **Existing tests were not weakened** when `Effect::Save` gained contents:
  the diffs pin exact bytes where the bytes matter and only match the path
  where they do not. The 22 encoding tests all pass on this machine.

## Verdict

**pass-with-findings.** The codec is correct and byte-faithful for every
encoding it claims to support, with no S1/S2 defects found under exhaustive
2-byte inputs, 115k fuzz inputs and the 3.8 MB stress round trips. The
findings are about honesty at the edges: one report claim contradicted by the
probe (F-AR-001), silent destructive repair of malformed input on save
(F-AR-002), and three minor consistency gaps (F-AR-003..006). F-AR-001 and
F-AR-002 should be fixed (docs and save policy respectively) before the
limitations are treated as final.
