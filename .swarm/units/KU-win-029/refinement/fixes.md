# KU-win-029 finding triage (2026-12-11)

## Accepted (fix now)
- **F-TR-001 / F-AR-001 / F-RR-001 (Medium/S3)** The status row is not excluded from mouse routing: a click moves the caret, Ctrl+click can open a link from the last line, and with the find bar open a status-row click focuses a find field (the branch uses `y >= strip_y` instead of a bounded strip region). Fix: intercept the status rect (and use bounded regions for the find strip/sheet), add tests.
- **F-TR-002 / F-AR-004 (Low/S3)** A successful save emits only `SetTitle`, no `Repaint`, so the dirty `*` and old path/encoding stay on screen. Fix: emit `Repaint` on save success (or invalidate in the host).
- **F-AR-002 (S3)** Ctrl+click in blank space (block gap, below all text) opens the nearest link because hit testing clamps to the nearest line. Fix: require the resolved offset to be inside a link span and the point to be inside the line's x bounds; test.
- **F-AR-003 (S3)** Widget targeting is inconsistent: standalone image links work only from the left half, nested images from neither. Fix the widget range resolution (whole widget clickable, policy documented) and correct the report.
- **F-AR-005 (S3, hardening)** Scheme policy accepts `http:`, `http://` without host, `http:\\host`, and URLs with interior NUL/control chars; `logo@2x.png` is mistaken for an email. Fix with one URL policy table: require `://` + non-empty host for http/https, `mailto:` with a valid address, reject control chars/backslashes and unsupported schemes; test the table.
- **F-TR follow-ups (Low)** `link_at` re-parsed per `WM_SETCURSOR` (8.58 ms per 1 MB block) - cache per block/caret; Latin-1 encoding scan per frame (2.52 ms per MB) - compute once; right-aligned status group must be bounded/elided so it cannot overpaint the path; find-strip/status overlap on tiny clients.
- **F-AR-007 (S4)** The seeded test never asserts a successful Ctrl+click and shares the production parser. Fix both.
- **F-AR-008 (S4)** `caret_line_column` on a raw CRLF buffer reports a position between `\r` and `\n`. Fix or document as unreachable.
- **F-TR coverage/report/doc omissions** Fill the gaps and correct the report.

## Deferred
- Readable-width insets (three-crate change), hover tooltip, keyboard open chord, relative-link resolution, quick open, outline, tabs, images, math/mermaid, DirectWrite backend, benchmark packet, Windows bring-up - later units.

## Rejected
- None.
