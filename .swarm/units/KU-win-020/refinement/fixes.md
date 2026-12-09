# KU-win-020 finding triage (2026-12-10)

## Accepted (fix now)
- **F-TR-001 / F-AR-001 (Medium/S3)** The report claims byte-identical round-trip for BOM-less UTF-16, but with line breaks `0D 00 0A 00` saves as `0D 00 0D 00` (CR/LF tie resolved to CR). Fix: keep the original bytes and, while the document is undirty, save them unchanged (no normalization, no repair). Add the BOM-less UTF-16 CRLF test. Correct the report.
- **F-AR-002 / F-TR-004 (S3/Low)** Malformed input is repaired on open and the repair is silently written on save (odd UTF-16 length drops a byte; lone surrogates; UTF-8 BOM + invalid body grows). Fix: record repair notes at decode, pass the original bytes through while undirty, warn on the first save after a lossy decode, and never silently destroy bytes with no edit. Add tests.
- **F-TR-002 (Low)** Tie-break doc says "first seen" but behavior differs for a mixed sample. Make the doc match the deterministic behavior (and test the corner).
- **F-TR-003 / F-AR-003 (Low/S4)** After a Latin-1 -> UTF-8 upgrade save, `file_meta()` still says Latin-1 and undo+save flips back. Fix by reporting the effective encoding and refreshing the meta on `Saved`.
- **F-TR-005 / F-AR-004 (Low/S4)** `Event::Text` can insert a CR so a "clean" document disagrees with disk. Normalize inserted text or mark the document correctly.
- **F-TR-006 (Low)** Coverage gaps: BOM-less UTF-16 with breaks, UTF-8-BOM invalid body, app-level Latin-1 upgrade, Save As meta, tie-break corner.
- **F-AR-005/006 (S4)** A clean mixed-ending/binary file is rewritten by plain Ctrl+S (covered by the original-bytes passthrough); document the inherent BOM ambiguity (`FF FE` Latin-1 prefix, leading U+FEFF).
- Consider the brainstorm's binary/NUL and UTF-32-BOM guards at open, documented if deferred.

## Deferred
- Windows-1252 fallback, "Open with encoding" UI, external-change watching, background save - later units.
- Find bar, IME, DPI, DirectWrite/D2D renderer, packaging, benchmark harness - later units.

## Rejected
- None.
