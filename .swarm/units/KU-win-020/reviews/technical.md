# Technical review - KU-win-020 (file fidelity M2: encoding and line endings)

Reviewer: technical subagent. Scope: `windows/crates/kern-shell/src/{encoding,app,file,win32,lib}.rs`,
`tests/{encoding,app,file_lifecycle,repro}.rs`, and the unit record (`brief.md`, `plan.md`,
`build/report.md`). Read-only review: no repo file was modified; probes live in
`.swarm/scratch/KU-win-020/technical-probe/`.

Verified locally (from `windows/`):

- `cargo test -p kern-shell` -> 13 unit, 6 app, 18 editing, 22 encoding, 20 file_lifecycle,
  10 paint_plan, 3 randomized, 8 repro: all pass, matching `build/report.md:115-128`.
- `cargo clippy -p kern-shell --all-targets -- -D warnings` clean; `cargo check --workspace
  --target x86_64-pc-windows-gnu` and the GNU-target clippy clean; `cargo fmt --all -- --check`
  clean. The report's gate claims reproduce.
- `.swarm/units/KU-win-020/build/logs/cargo-test-workspace.log` parses to 43 suites, 570 passed,
  0 failed, 1 ignored - exactly the report's numbers.
- An independent probe (`technical-probe/src/main.rs`) built against the real `kern-shell` path
  dependency exercised the codec and the `App` save path; its outputs are cited below.

## Findings

### F-TR-001 - BOM-less UTF-16 with CR/CRLF line endings is rewritten on save (the report says it is not)

- Severity: MEDIUM
- Confidence: HIGH (reproduced with the crate's own `decode`/`encode`)
- Evidence: `windows/crates/kern-shell/src/encoding.rs:136-152` (decode), `encoding.rs:160-165`
  (encode normalizes), `encoding.rs:231-233`; the claim is `build/report.md:166-167`
  ("The round trip is still byte-identical, so a save does not corrupt them"). Probe:
  `.swarm/scratch/KU-win-020/technical-probe/src/main.rs` section 1.
- Expected: for a BOM-less UTF-16 file, the report promises a byte-identical round trip, so a save
  never corrupts it. That holds for LF-only content (probe section 2: `true`) and for text without
  line breaks (`tests/encoding.rs:66-74`).
- Actual: `61 00 0D 00 0A 00 62 00 0D 00 0A 00` (`"a\r\nb\r\n"` as UTF-16 LE, no BOM) decodes as
  UTF-8 text `"a\0\n\0\n\0b\0\n\0\n\0"` with `line_ending: Cr` - the CR is followed by a NUL, not
  LF, so it is not a CRLF; CR and LF then tie and CR is seen first. `encode` writes
  `61 00 0D 00 0D 00 62 00 0D 00 0D 00`: every `0A 00` became `0D 00`, destroying the UTF-16 line
  structure. The Latin-1 path behaves the same, and big-endian too. The root cause is line-ending
  normalization applied to text that is a misdetected binary stream, and the existing BOM-less test
  has no line breaks to catch it.
- Fix: correct `build/report.md` and add a test pinning the real behavior. Better: do not normalize
  line endings for text containing NUL (a cheap "looks binary" guard in `decode`/`encode`), or
  refuse to save NUL-containing text (the binary guard the report already defers). The module
  explicitly does not support BOM-less UTF-16, so the honest minimal fix is docs + test.

### F-TR-002 - Tie-break is not "first seen" when the first-seen style is not among the maxima

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-shell/src/encoding.rs:183-228`. `first` records only the first
  style overall (`encoding.rs:187,194,199,204`); the tie logic (`encoding.rs:210-227`) falls back to
  the fixed `counts` order LF, CRLF, CR. Docs claim otherwise at `encoding.rs:34-35` and
  `encoding.rs:180-182`.
- Expected per the doc: "a tie goes to the style that appears first in the text".
- Actual: for `"a\nb\rc\r\nd\r\ne\r\n"` (LF=1 seen first, CR=2 seen before CRLF=2)
  `detect_line_ending` returns `CrLf`, not `Cr` (probe section 3).
- Fix: record the first index of each style and pick the earliest among the maxima, or reword the
  doc to state the fixed fallback order. The former is a few lines and matches the documented
  intent.

### F-TR-003 - `file_meta()` is stale after a Latin-1 -> UTF-8 upgrade save, and a later save can flip the file back

- Severity: LOW
- Confidence: HIGH (probe section 5)
- Evidence: `windows/crates/kern-shell/src/app.rs:406-412` ("How the open file is stored"),
  `app.rs:846-862` (meta never changes), `encoding.rs:154-159,172-175` (upgrade), acknowledged at
  `build/report.md:178-181`.
- Expected: the accessor's description, or a stable encoding after the upgrade.
- Actual: a Latin-1 file `caf\xE9\n` opens as Latin-1; inserting `🙂` and saving writes UTF-8
  (`F0 9F 99 82 63 61 66 C3 A9 0A`) while `file_meta()` still reports Latin-1; undo + save then writes
  Latin-1 again (`63 61 66 E9 0A`). The app's model of the file is wrong until reopen, and the
  on-disk encoding oscillates with content.
- Fix: have the pending save carry the encoding actually used (`encode` could return it, or compute
  it with `Encoding::can_represent`) and commit it on `Event::Saved`, so an upgraded file stays
  UTF-8. If the oscillation is intended, say so on `file_meta()` instead of only in the report.

### F-TR-004 - Malformed UTF-16 is repaired silently with no recorded flag

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-shell/src/encoding.rs:21-30` (policy), `encoding.rs:252-262`
  (`from_utf16_lossy`, `chunks_exact`), `plan.md:18` ("fall back to lossy with a recorded flag"),
  `build/report.md:169-170`; tests `tests/encoding.rs:224-248`.
- Expected: the plan's recorded flag, so the app could warn that the file was repaired.
- Actual: `FileMeta` carries no repair state; the first save replaces the original bytes (odd
  trailing byte dropped, surrogates -> U+FFFD) with no user-visible signal. The policy is
  documented and the brief accepts a documented fallback, so this is not a blocker.
- Fix: add `repaired: bool` to `FileMeta` (or return a richer decode result) and surface a warning
  on open; at minimum state on `decode` that the repair is not observable by callers.

### F-TR-005 - A CR inserted through `Event::Text` is saved as a line ending while the document is marked clean

- Severity: LOW
- Confidence: HIGH (reproduced); practical impact rare because `Event::Text` is a trusted-commit path
- Evidence: `windows/crates/kern-shell/src/app.rs:456-459` (inserted verbatim),
  `encoding.rs:160-165` (encode normalizes), `app.rs:825-828` and `app.rs:488-494` (dirty compares
  the buffer to the saved text).
- Expected: the saved file decodes back to the buffer text, or the app stays dirty.
- Actual (probe section 6): open `"a\r\nb"` -> buffer `"a\nb"`, meta CRLF; `Event::Text("\r")` ->
  buffer `"\ra\nb"`; save bytes `0D 0A 61 0D 0A 62`; after `Saved` `is_dirty()` is false, and
  reopening gives `"\na\nb"` != the buffer. Before this unit the host wrote the buffer bytes
  verbatim, so the mismatch is new.
- Fix: normalize line endings in the `Event::Text` arm (as `Event::Clipboard` does) or reject CR
  there; add a test. If verbatim insertion is required for IME, document that CR is reinterpreted
  on save.

### F-TR-006 - Coverage gaps: documented claims without a test

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-shell/tests/encoding.rs`.
- Gaps: BOM-less UTF-16 with line breaks (would have caught F-TR-001; `tests/encoding.rs:66-74`
  uses `h\x00i\x00` only); the UTF-8-BOM-with-invalid-body repair documented at `encoding.rs:27`
  (the malformed tests at `tests/encoding.rs:224-248` cover UTF-16 only); the app-level Latin-1
  upgrade (the codec test at `tests/encoding.rs:128-138` never goes through `App`/`Effect::Save`);
  Save As preserving the source meta (works - probe section 7 - but untested); the tie-break corner
  of F-TR-002.
- Fix: add those five cases. The first three each pin a documented claim and are cheap.

## Assessment by check area

- **API and ownership.** `Encoding`, `LineEnding` and `FileMeta` are small, `Copy`, documented and
  derive what a UI needs; `decode`/`encode`/`detect_line_ending`/`normalize_line_endings` are the
  right minimal set. `App` owning `FileMeta` is right: the encoding decision belongs to the
  document lifecycle, and the host only writes bytes. `Effect::Save { path, contents }` is the
  right shape - the bytes are fixed at request time and are exactly the text the save point will
  record, so the host never re-reads the document and cannot disagree with it. `file_meta()` is
  read-only and sufficient for tests/status display; a setter will be needed for a future "Open as
  encoding" menu (out of scope), and its doc overclaims after an upgrade save (F-TR-003).
- **Detection policy.** BOM-first, strict UTF-8, Latin-1 fallback is standard and documented; not
  guessing BOM-less UTF-16 is the right trade (a wrong guess corrupts far more often), and the
  UTF-32 caveat is stated. Malformed input never fails an open; the policy is documented
  (F-TR-004 concerns only the missing flag). Line-ending dominance is correct - CRLF counts once -
  and defensible; the tie-break sentence is slightly wrong (F-TR-002). The one real policy hole is
  the CR/NUL interaction of misdetected BOM-less UTF-16 (F-TR-001).
- **Save path.** Buffer LF -> restore the file's style is correct; the Latin-1 upgrade is
  defensible (never lose text) but the meta staleness should be fixed; Save As keeping the source
  encoding is a documented product choice (open question 4); `write_atomic_bytes` keeps the
  identity/permission/temp guarantees and now writes arbitrary bytes; failure consistency
  (pending dropped, dirty kept, one error) is correct and tested.
- **Dirty semantics.** Comparing the decoded text is right: opening a CRLF/UTF-16 file is clean
  although the bytes differ, and undo back to the save point is clean. Meta-only changes do not
  exist today; when an encoding setter arrives, decide explicitly whether it dirties (it probably
  should not, but it must reach the pending save). The Latin-1 upgrade is the one encoding change
  that bypasses dirty tracking (F-TR-003).
- **Tests.** Independent (unique scratch names, no shared state), fast, with real round-trip
  assertions in both directions, a genuine 3.8 MB fixture conversion, and app-level shell round
  trips that assert BOM/CRLF units and reopen. Gaps are listed in F-TR-006.
- **Docs/report honesty.** Strong overall: gate claims reproduce, the fixture size is accurate,
  and the limitations and open questions are candid. One claim is false (F-TR-001), and one
  limitation is understated (the encoding flip-back in F-TR-003).

## Strengths

- Clean, testable split: the codec is pure and platform-neutral; the Win32 save arm shrinks to
  `write_atomic_bytes` plus the `Saved`/`SaveFailed` dispatch, so the host no longer knows what a
  BOM is.
- Save-point-based dirty tracking stays correct through the encoded-save change, and the effect
  carries exactly the bytes the save point records.
- The detection policy is explicit, ordered and defensible, and malformed input never fails an
  open.
- The round-trip matrix (4 real encodings x 3 line endings), UTF-16 surrogate pairs, the full
  Latin-1 byte range and the 3.8 MB fixture conversion give real regression value.
- Atomic byte writes reuse the already-tested identity/permission/temp policy, and the failure
  paths are covered.
- No new dependency, no unsafe code added, `#![warn(missing_docs)]` clean.

## Verdict

**Accept with minor revisions.** The supported-encoding core is correct, documented and well
tested, and all gates reproduce. F-TR-001's false claim (and the missing test that would expose it)
should be fixed before acceptance; the remaining findings are tie-break accuracy, metadata
staleness, a plan deviation, an edge-case save mismatch and coverage polish.
